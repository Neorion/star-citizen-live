//! The Stability tab: session health per game build and ship usage, from
//! the `stability` observer's store (gc-stability). Ports the fork's
//! "Stability" panel (`feature/stability-session-health`) and the Session
//! health and Ship usage sections (`feat/stability-ship-usage`).
//!
//! Draws from a cached [`Snapshot`], re-read only when the store's version
//! moves; the store wakes the window once per change, so the tab costs
//! nothing while idle. Every column says whether it is verified (from an
//! explicit log line) or inferred.

use crate::widgets::{short_date_time, sub};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Screen, ScreenClass};
use gc_stability::{Basis, BuildRow, ServerHealth, Snapshot, StabilityHandle, NAME};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, panel, primary_button, stat_tile, tab_bar};

/// Tab order: after Deaths (14) and Ledger (16), before Map (20).
pub const STABILITY_TAB_ORDER: i32 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Health,
    Ships,
    Server,
}

pub struct StabilityScreen {
    store: StabilityHandle,
    seen: Option<u64>,
    snap: Snapshot,
    server: ServerHealth,
    view: View,
    asked_replay: bool,
    wake_set: bool,
}

impl StabilityScreen {
    pub fn new(store: StabilityHandle) -> Self {
        StabilityScreen {
            store,
            seen: None,
            snap: Snapshot::default(),
            server: ServerHealth::default(),
            view: View::Health,
            asked_replay: false,
            wake_set: false,
        }
    }

    /// The figures on screen (for tests).
    pub fn snapshot(&self) -> &Snapshot {
        &self.snap
    }

    fn refresh(&mut self, ui: &Ui) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            self.store.set_repaint(move || ctx.request_repaint());
            self.wake_set = true;
        }
        let v = self.store.version();
        if self.seen != Some(v) {
            self.seen = Some(v);
            self.snap = self.store.snapshot();
            self.server = self.store.server_health();
        }
    }

    fn header(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.label(
            RichText::new("Stability")
                .size(20.0)
                .color(theme::ink_strong()),
        );
        sub(
            ui,
            "Crashes and disconnects per game build, and the ships you fly, from your own Game.log. Kept on this computer only.",
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!self.snap.replaying, |ui| {
                if primary_button(ui, "Rescan logs").clicked() {
                    cx.actions.push(Action::Replay(NAME.into()));
                }
            });
            if self.snap.replaying {
                sub(ui, "Reading your saved logs\u{2026}");
            }
            if let Some(e) = &self.snap.error {
                ui.colored_label(theme::hostile(), e);
            }
        });
        ui.add_space(8.0);
    }

    fn health(&self, ui: &mut Ui) {
        let s = &self.snap;
        let t = &s.totals;
        ui.horizontal_wrapped(|ui| {
            stat_tile(ui, &t.sessions.to_string(), "Sessions", None);
            stat_tile(
                ui,
                &t.crashes_verified.to_string(),
                "Crashes, verified",
                (t.crashes_verified > 0).then_some(theme::hostile()),
            );
            stat_tile(
                ui,
                &t.crashes_inferred.to_string(),
                "Crashes, inferred",
                (t.crashes_inferred > 0).then_some(theme::warning()),
            );
            stat_tile(ui, &t.disconnects.to_string(), "Disconnects", None);
        });
        if s.in_progress > 0 {
            sub(
                ui,
                "The live log's current session is counted but not judged until the game starts a new log.",
            );
        }
        ui.add_space(8.0);
        panel(ui, "By game build \u{2014} newest first", |ui| {
            egui::Grid::new("stability-builds")
                .striped(true)
                .spacing([18.0, 6.0])
                .show(ui, |ui| {
                    for h in [
                        "Build",
                        "Sessions",
                        "Crashes (verified)",
                        "Crashes (inferred)",
                        "Disconnects",
                        "Avg session (inferred)",
                        "By category",
                    ] {
                        ui.label(RichText::new(h).size(11.0).color(theme::faint()));
                    }
                    ui.end_row();
                    for b in &s.builds {
                        build_row(ui, b);
                        ui.end_row();
                    }
                });
        });
        ui.add_space(8.0);
        panel(ui, "Recent crashes (cause 30013, verified)", |ui| {
            if s.crashes.is_empty() {
                sub(ui, "No crash lines in your logs.");
                return;
            }
            egui::Grid::new("stability-crashes")
                .striped(true)
                .spacing([18.0, 6.0])
                .show(ui, |ui| {
                    for h in ["When (UTC)", "Build", "Up for", "Signal"] {
                        ui.label(RichText::new(h).size(11.0).color(theme::faint()));
                    }
                    ui.end_row();
                    for c in &s.crashes {
                        ui.label(c.at.as_deref().map(short_date_time).unwrap_or_default());
                        ui.label(&c.build);
                        ui.label(
                            c.crash_uptime_secs
                                .map(|x| minutes(x as f64 / 60.0))
                                .unwrap_or_else(|| "\u{2014}".into()),
                        );
                        ui.label(c.signal.as_deref().unwrap_or("\u{2014}"));
                        ui.end_row();
                    }
                });
        });
        ui.add_space(8.0);
        self.legend(
            ui,
            &[
                "sessions",
                "crashesVerified",
                "disconnects",
                "byCategory",
                "crashesInferred",
                "avgSessionMinutes",
            ],
        );
    }

    fn ships(&self, ui: &mut Ui) {
        let s = &self.snap;
        ui.horizontal_wrapped(|ui| {
            stat_tile(ui, &s.ships.len().to_string(), "Ships", None);
            stat_tile(
                ui,
                &s.totals.ship_hours.to_string(),
                "Hours, inferred",
                None,
            );
        });
        ui.add_space(8.0);
        panel(ui, "Hours per ship \u{2014} most first", |ui| {
            if s.ships.is_empty() {
                sub(ui, "No ship seat releases in your logs yet.");
                return;
            }
            egui::Grid::new("stability-ships")
                .striped(true)
                .spacing([18.0, 6.0])
                .show(ui, |ui| {
                    for h in ["Ship", "Hours (inferred)", "Sessions", "Last flown (UTC)"] {
                        ui.label(RichText::new(h).size(11.0).color(theme::faint()));
                    }
                    ui.end_row();
                    for r in &s.ships {
                        ui.label(RichText::new(&r.ship).color(theme::ink_strong()));
                        ui.label(r.hours.to_string());
                        ui.label(r.sessions.to_string());
                        ui.label(
                            r.last_flown
                                .as_deref()
                                .map(short_date_time)
                                .unwrap_or_default(),
                        );
                        ui.end_row();
                    }
                });
        });
        ui.add_space(8.0);
        sub(
            ui,
            "Hours are hour-bucket presence: each clock hour in which you left the seat of that ship counts once. Not measured flight time.",
        );
        ui.add_space(4.0);
        self.legend(ui, &["shipHours"]);
    }

    fn legend(&self, ui: &mut Ui, metrics: &[&str]) {
        sub(
            ui,
            "Verified: counted from explicit log lines. Inferred: a heuristic that can have another cause.",
        );
        for l in self
            .snap
            .labels
            .iter()
            .filter(|l| metrics.contains(&l.metric))
        {
            ui.horizontal_wrapped(|ui| {
                let c = match l.basis {
                    Basis::Verified => theme::success(),
                    Basis::Inferred => theme::warning(),
                };
                ui.label(RichText::new(l.basis.as_str()).size(11.0).color(c));
                ui.label(RichText::new(l.note).size(11.0).color(theme::faint()));
            });
        }
    }
}

/// `24.3`, or a dash.
fn num(v: Option<f64>) -> String {
    v.map_or_else(|| "\u{2014}".into(), |v| format!("{v:.1}"))
}

/// The game's own figures, once a minute (gc-stability's `health`).
fn server_view(ui: &mut Ui, h: &ServerHealth) {
    let Some(last) = h.recent.last() else {
        empty_state(
            ui,
            "No server figures yet",
            "Turn on Game telemetry in Settings, and the Debug Info option beside Game Telemetry in the game. One line a minute is then kept here while you play.",
            None,
        );
        return;
    };
    ui.horizontal_wrapped(|ui| {
        // A server simulating below about 15 frames a second feels it.
        let slow = last.server_fps.is_some_and(|f| f < 15.0);
        stat_tile(
            ui,
            &num(last.server_fps),
            "Server frames/s",
            slow.then_some(theme::warning()),
        );
        stat_tile(ui, &num(last.ping_ms), "Ping, ms", None);
        stat_tile(ui, &num(last.loss_percent), "Packet loss, %", None);
        stat_tile(
            ui,
            &last
                .hitches
                .map_or_else(|| "\u{2014}".into(), |n| n.to_string()),
            "Slow server frames",
            None,
        );
        stat_tile(ui, &num(last.client_fps), "Your frames/s", None);
    });
    sub(
        ui,
        format!(
            "Latest minute, {} UTC, on {}. Reported by the game.",
            short_date_time(&last.at),
            last.shard.as_deref().unwrap_or("an unnamed server")
        ),
    );
    ui.add_space(8.0);
    panel(ui, "Server frames a second, last hour of play", |ui| {
        chart(ui, h);
    });
    ui.add_space(8.0);
    panel(ui, "By server \u{2014} last played first", |ui| {
        egui::Grid::new("stability-servers")
            .striped(true)
            .spacing([18.0, 6.0])
            .show(ui, |ui| {
                for t in [
                    "Server",
                    "Minutes",
                    "Server frames/s",
                    "Lowest",
                    "Ping, ms",
                    "Last played (UTC)",
                ] {
                    ui.label(RichText::new(t).size(11.0).color(theme::faint()));
                }
                ui.end_row();
                for r in &h.servers {
                    ui.label(
                        RichText::new(r.shard.as_deref().unwrap_or("not named"))
                            .color(theme::ink_strong()),
                    );
                    ui.label(r.minutes.to_string());
                    ui.label(num(r.server_fps));
                    ui.label(num(r.server_fps_low));
                    ui.label(num(r.ping_ms));
                    ui.label(short_date_time(&r.last_at));
                    ui.end_row();
                }
            });
    });
    ui.add_space(4.0);
    sub(ui, "Kept 30 days, on this computer only.");
}

/// One bar a minute, oldest left; its text says the same for a reader.
fn chart(ui: &mut Ui, h: &ServerHealth) {
    let top = h
        .recent
        .iter()
        .filter_map(|s| s.server_fps)
        .fold(30.0f64, f64::max);
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().min(640.0), 80.0),
        egui::Sense::hover(),
    );
    let step = rect.width() / h.recent.len().max(20) as f32;
    for (i, s) in h.recent.iter().enumerate() {
        let Some(f) = s.server_fps else { continue };
        let x = rect.left() + i as f32 * step;
        let y = rect.bottom() - rect.height() * (f / top) as f32;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x, y),
                egui::pos2(x + (step - 2.0).max(1.0), rect.bottom()),
            ),
            1.0,
            if f < 15.0 {
                theme::warning()
            } else {
                theme::accent()
            },
        );
    }
    let low = h
        .recent
        .iter()
        .filter_map(|s| s.server_fps)
        .fold(f64::MAX, f64::min);
    let text = if low == f64::MAX {
        "The game reported no server frame rate.".to_string()
    } else {
        format!(
            "Between {low:.0} and {:.0} over {} minutes. Orange is below 15.",
            h.recent
                .iter()
                .filter_map(|s| s.server_fps)
                .fold(0.0, f64::max),
            h.recent.len()
        )
    };
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &text));
    sub(ui, text);
}

fn build_row(ui: &mut Ui, b: &BuildRow) {
    ui.label(RichText::new(&b.build).color(theme::ink_strong()));
    ui.label(b.sessions.to_string());
    let crash =
        |n: u32, c| RichText::new(n.to_string()).color(if n > 0 { c } else { theme::ink() });
    ui.label(crash(b.crashes_verified, theme::hostile()));
    ui.label(crash(b.crashes_inferred, theme::warning()));
    ui.label(b.disconnects.to_string());
    ui.label(
        b.avg_session_minutes
            .map(minutes)
            .unwrap_or_else(|| "\u{2014}".into()),
    );
    let cats: Vec<String> = b
        .by_category
        .iter()
        .map(|(k, v)| format!("{} {v}", k.as_str()))
        .collect();
    ui.label(
        RichText::new(if cats.is_empty() {
            "\u{2014}".to_string()
        } else {
            cats.join(" \u{b7} ")
        })
        .size(12.0)
        .color(theme::muted()),
    );
}

/// `2h 30m`, `45m`, `<1m`.
pub fn minutes(m: f64) -> String {
    let m = m.round() as i64;
    match m {
        i64::MIN..=0 => "<1m".into(),
        1..=59 => format!("{m}m"),
        _ => format!("{}h {}m", m / 60, m % 60),
    }
}

impl Screen for StabilityScreen {
    fn id(&self) -> &str {
        "stability"
    }
    fn title(&self) -> &str {
        "Stability"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.refresh(ui);
        if self.snap.needs_replay && !self.asked_replay {
            // An install that read its logs before this tab existed: read
            // them once more for this module only.
            self.asked_replay = true;
            cx.actions.push(Action::Replay(NAME.into()));
        }
        egui::ScrollArea::vertical()
            .id_salt("stability-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.header(ui, cx);
                tab_bar(
                    ui,
                    &mut self.view,
                    &[
                        (View::Health, "Session health"),
                        (View::Ships, "Ship usage"),
                        (View::Server, "Server health"),
                    ],
                );
                ui.add_space(8.0);
                if self.view != View::Server
                    && self.snap.totals.sessions == 0
                    && self.snap.ships.is_empty()
                {
                    let body = if self.snap.replaying || self.snap.needs_replay {
                        "Reading your saved logs; sessions appear as they are found."
                    } else {
                        "Sessions appear as your game logs are read. Rescan logs reads your saved logs again."
                    };
                    empty_state(ui, "No sessions yet", body, None);
                    return;
                }
                match self.view {
                    View::Health => self.health(ui),
                    View::Ships => self.ships(ui),
                    View::Server => server_view(ui, &self.server),
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_minutes() {
        assert_eq!(minutes(0.2), "<1m");
        assert_eq!(minutes(45.0), "45m");
        assert_eq!(minutes(150.0), "2h 30m");
    }
}
