//! Cockpit alerts in the app window: cards at the top of the window, a red
//! edge while a danger alert holds, a short sound, and (only when the player
//! turns it on) a desktop notification.
//!
//! The rules that decide an alert live in `gc_telemetry::alerts` and run on
//! the reader thread. This file only shows and sounds what that thread
//! reports. Nothing here sends anything to the game or to anyone else: the
//! game's terms allow displays and alerts, never actions.

use egui::{vec2, Align2, Color32, Id, LayerId, Order, RichText, Stroke, StrokeKind, Ui};
use gc_audio::chime::{self, Tone};
use gc_telemetry::{Alert, AlertKind, Severity};
use gc_ui_kit::{theme, widgets};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::settings::AlertSettings;
use crate::telemetry_view::TelemetryHub;

/// How long a card stays after its alert started, if the alert has cleared.
pub const CARD_TIME: Duration = Duration::from_secs(6);

pub fn tone(s: Severity) -> Tone {
    match s {
        Severity::Notice => Tone::Notice,
        Severity::Warning => Tone::Warning,
        Severity::Danger => Tone::Danger,
    }
}

pub fn color(s: Severity) -> Color32 {
    match s {
        Severity::Notice => theme::accent_ink(),
        Severity::Warning => theme::warning(),
        Severity::Danger => theme::hostile(),
    }
}

/// What to do with the alerts that just started.
#[derive(Debug, Default, PartialEq)]
pub struct Started {
    /// The most urgent sound to play once (one sound per batch).
    pub sound: Option<Tone>,
    /// Desktop notifications to send: (title, body).
    pub notify: Vec<(String, String)>,
}

/// The cards the window shows, and which the player closed.
#[derive(Default)]
pub struct AlertsUi {
    /// The latest start of each alert kind, with its text.
    recent: BTreeMap<AlertKind, (Alert, Instant)>,
    /// Closed by the player; shows again when that alert starts again.
    closed: Vec<AlertKind>,
}

impl AlertsUi {
    /// Take what started from the reader and decide what to sound and
    /// notify. Runs while the window is hidden too, so a missile warning
    /// still sounds with the app in the tray.
    pub fn take(
        &mut self,
        hub: &TelemetryHub,
        settings: &AlertSettings,
        notifications_on: bool,
        now: Instant,
    ) -> Started {
        self.started(hub.take_alerts(), settings, notifications_on, now)
    }

    fn started(
        &mut self,
        alerts: Vec<Alert>,
        settings: &AlertSettings,
        notifications_on: bool,
        now: Instant,
    ) -> Started {
        let mut out = Started::default();
        let mut worst: Option<Severity> = None;
        for a in alerts {
            // The reader already skips switched-off alerts; this guards the
            // moment between a switch and the reader hearing of it.
            if !settings.is_on(a.kind) {
                continue;
            }
            worst = worst.max(Some(a.severity));
            if settings.desktop && notifications_on && a.severity >= Severity::Warning {
                out.notify.push(("GoonCitizen".to_string(), a.text.clone()));
            }
            self.closed.retain(|k| *k != a.kind);
            self.recent.insert(a.kind, (a, now));
        }
        if settings.sound && settings.volume > 0.0 {
            out.sound = worst.map(tone);
        }
        out
    }

    /// The cards to show now, most urgent first: every alert that still
    /// holds, and any that started in the last [`CARD_TIME`].
    pub fn cards(&mut self, active: &[AlertKind], now: Instant) -> Vec<Alert> {
        self.recent
            .retain(|k, (_, t)| active.contains(k) || now.duration_since(*t) < CARD_TIME);
        self.closed.retain(|k| self.recent.contains_key(k));
        let mut v: Vec<Alert> = self
            .recent
            .iter()
            .filter(|(k, _)| !self.closed.contains(k))
            .map(|(_, (a, _))| a.clone())
            .collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.severity));
        v
    }

    /// Draw the cards and, while a danger alert holds, a pulsing red edge.
    /// Asks for frames only while something shows.
    pub fn draw(&mut self, ctx: &egui::Context, hub: &TelemetryHub, now: Instant) {
        let active = hub.active_alerts();
        let cards = self.cards(&active, now);
        if cards.is_empty() {
            return;
        }
        let danger = active.iter().any(|k| k.severity() == Severity::Danger);
        if danger {
            let t = ctx.input(|i| i.time) as f32;
            // Reduce motion (Settings > Appearance): a steady red edge instead of a pulse.
            let pulse = if theme::reduce_motion() {
                1.0
            } else {
                0.55 + 0.45 * (t * std::f32::consts::TAU * 1.5).sin().abs()
            };
            let rect = ctx.content_rect();
            let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("gc-alert-edge")));
            let c = theme::hostile().gamma_multiply(pulse);
            p.rect_stroke(
                rect.shrink(1.0),
                0.0,
                Stroke::new(5.0, c),
                StrokeKind::Inside,
            );
            ctx.request_repaint_after(Duration::from_millis(40));
        } else {
            // Repaint when the oldest card is due to go.
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        egui::Area::new(Id::unique("gc-alert-cards"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 58.0))
            .interactable(true)
            .show(ctx, |ui| {
                for a in &cards {
                    if card(ui, a) {
                        self.closed.push(a.kind);
                    }
                    ui.add_space(4.0);
                }
            });
    }
}

/// One alert card. Returns true when its Close button was pressed.
fn card(ui: &mut Ui, a: &Alert) -> bool {
    let c = color(a.severity);
    let mut close = false;
    egui::Frame::new()
        .fill(theme::panel())
        .stroke(Stroke::new(1.5, c))
        .corner_radius(theme::radius())
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_min_width(300.0);
            ui.horizontal(|ui| {
                let word = match a.severity {
                    Severity::Danger => "DANGER",
                    Severity::Warning => "WARNING",
                    Severity::Notice => "NOTICE",
                };
                widgets::pill(ui, word, c);
                ui.label(
                    RichText::new(&a.text)
                        .strong()
                        .size(16.0)
                        .color(theme::ink_strong()),
                );
                if ui
                    .small_button("Close")
                    .on_hover_text("Hide this card until the alert starts again")
                    .clicked()
                {
                    close = true;
                }
            });
        });
    close
}

/// Settings > Game telemetry > Cockpit alerts. Returns true when
/// `settings` changed (save them).
pub fn settings_ui(ui: &mut Ui, settings: &mut AlertSettings, hub: &TelemetryHub) -> bool {
    let mut changed = false;
    ui.add_space(10.0);
    widgets::section_label(ui, "Cockpit alerts");
    ui.label(
        RichText::new(
            "Alerts show at the top of this window and play a short sound. They only show and \
             sound: they never press anything or act in the game. Each one can be turned off.",
        )
        .small()
        .color(theme::dim()),
    );
    ui.horizontal(|ui| {
        changed |= ui.checkbox(&mut settings.sound, "Play a sound").changed();
        ui.add_enabled_ui(settings.sound, |ui| {
            changed |= ui
                .add(egui::Slider::new(&mut settings.volume, 0.0..=1.0).text("Volume"))
                .changed();
            for (label, s) in [
                ("Test notice", Severity::Notice),
                ("Test warning", Severity::Warning),
                ("Test danger", Severity::Danger),
            ] {
                if ui.small_button(label).clicked() {
                    chime::play(tone(s), settings.volume);
                }
            }
        });
    });
    changed |= ui
        .checkbox(
            &mut settings.desktop,
            "Also show a desktop notification for warnings and dangers",
        )
        .changed();
    ui.label(
        RichText::new("Desktop notifications also need Settings > General > Notifications on.")
            .small()
            .color(theme::dim()),
    );
    ui.add_space(4.0);
    let mut switches = false;
    for kind in AlertKind::ALL {
        let mut on = settings.is_on(kind);
        ui.horizontal(|ui| {
            if ui.checkbox(&mut on, kind.label()).changed() {
                settings.set_on(kind, on);
                switches = true;
            }
            ui.label(
                RichText::new(severity_word(kind.severity()))
                    .small()
                    .color(color(kind.severity())),
            );
        });
    }
    if switches {
        hub.set_alerts_off(settings.off_set());
        changed = true;
    }
    changed
}

fn severity_word(s: Severity) -> &'static str {
    match s {
        Severity::Notice => "notice",
        Severity::Warning => "warning",
        Severity::Danger => "danger",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(kind: AlertKind) -> Alert {
        Alert {
            kind,
            severity: kind.severity(),
            text: kind.label().to_string(),
        }
    }

    #[test]
    fn one_sound_per_batch_and_the_most_urgent_wins() {
        let mut ui = AlertsUi::default();
        let s = AlertSettings::default();
        let now = Instant::now();
        let out = ui.started(
            vec![
                alert(AlertKind::LeftArmistice),
                alert(AlertKind::IncomingMissile),
            ],
            &s,
            true,
            now,
        );
        assert_eq!(out.sound, Some(Tone::Danger));
        // Desktop notifications are off by default.
        assert!(out.notify.is_empty());
    }

    #[test]
    fn switched_off_alerts_and_sound_stay_quiet() {
        let mut ui = AlertsUi::default();
        let mut s = AlertSettings::default();
        s.set_on(AlertKind::PullUp, false);
        let now = Instant::now();
        let out = ui.started(vec![alert(AlertKind::PullUp)], &s, true, now);
        assert_eq!(out, Started::default());
        assert!(ui.cards(&[], now).is_empty());
        s.sound = false;
        let out = ui.started(vec![alert(AlertKind::LowHydrogen)], &s, true, now);
        assert_eq!(out.sound, None);
    }

    #[test]
    fn desktop_notifications_need_both_switches_and_skip_notices() {
        let mut ui = AlertsUi::default();
        let s = AlertSettings {
            desktop: true,
            ..Default::default()
        };
        let now = Instant::now();
        let both = vec![
            alert(AlertKind::LeftArmistice),
            alert(AlertKind::HullCritical),
        ];
        let out = ui.started(both.clone(), &s, false, now);
        assert!(out.notify.is_empty(), "the app's notifications are off");
        let out = ui.started(both, &s, true, now);
        assert_eq!(out.notify.len(), 1);
        assert_eq!(out.notify[0].1, AlertKind::HullCritical.label());
    }

    #[test]
    fn cards_stay_while_the_alert_holds_and_go_after_it_clears() {
        let mut ui = AlertsUi::default();
        let s = AlertSettings::default();
        let t0 = Instant::now();
        ui.started(
            vec![
                alert(AlertKind::LowQuantumFuel),
                alert(AlertKind::IncomingMissile),
            ],
            &s,
            true,
            t0,
        );
        let cards = ui.cards(&[AlertKind::IncomingMissile], t0);
        assert_eq!(cards[0].kind, AlertKind::IncomingMissile, "danger first");
        assert_eq!(cards.len(), 2);
        let later = t0 + CARD_TIME + Duration::from_secs(1);
        let cards = ui.cards(&[AlertKind::IncomingMissile], later);
        assert_eq!(cards.len(), 1, "the cleared one went, the held one stays");
        assert!(ui.cards(&[], later).is_empty());
    }

    #[test]
    fn a_closed_card_comes_back_when_its_alert_starts_again() {
        let mut ui = AlertsUi::default();
        let s = AlertSettings::default();
        let t0 = Instant::now();
        ui.started(vec![alert(AlertKind::TakingHits)], &s, true, t0);
        ui.closed.push(AlertKind::TakingHits);
        assert!(ui.cards(&[AlertKind::TakingHits], t0).is_empty());
        ui.started(vec![alert(AlertKind::TakingHits)], &s, true, t0);
        assert_eq!(ui.cards(&[AlertKind::TakingHits], t0).len(), 1);
    }
}
