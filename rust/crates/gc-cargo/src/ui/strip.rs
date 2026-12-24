//! The route strip on the Cargo tab: stops left to right, grouped by area,
//! with the hold between them. Drag a stop onto another to put it there,
//! or use Earlier and Later.

use super::{sub, CargoScreen};
use crate::legs::{self, LegTime, Suggestion};
use crate::strip::{self, Move, Strip, StripStop};
use egui::{Color32, Frame, Margin, RichText, Stroke, Ui};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, primary_button, secondary_button};
use std::time::{Duration, Instant};

/// How often the leg times are looked up again (trips are learned while
/// the player flies).
const LEGS_EVERY: Duration = Duration::from_secs(5);

/// "1 min 47 s, yours" or "no time yet".
fn leg_words(t: Option<&LegTime>) -> String {
    match t {
        Some(t) => format!("{}, {}", legs::words(t.secs), t.source),
        None => "no time yet".to_string(),
    }
}

/// How wide a stop card is.
const CARD_W: f32 = 190.0;

fn move_line(m: &Move, verb: &str) -> String {
    let scu = m
        .scu
        .map_or_else(|| "? SCU".to_string(), |s| format!("{s} SCU"));
    let what = m.commodity.as_deref().unwrap_or("cargo");
    format!("{verb} {scu} {what} ({})", m.contract)
}

/// A small hold bar between stops, with the travel time of the leg after
/// it when travel times are on (`Some(None)`: no time yet).
fn hold_chip(ui: &mut Ui, load: u32, unknown: usize, hold: u32, leg: Option<Option<&LegTime>>) {
    ui.vertical(|ui| {
        ui.set_width(86.0);
        if let Some(t) = leg {
            ui.label(
                RichText::new(format!("\u{2192} {}", leg_words(t)))
                    .size(11.0)
                    .color(if t.is_some() {
                        theme::accent()
                    } else {
                        theme::muted()
                    }),
            );
        }
        let text = if hold > 0 {
            format!("{load} / {hold}")
        } else {
            format!("{load} SCU")
        };
        let over = hold > 0 && load > hold;
        ui.label(RichText::new(text).size(11.0).color(if over {
            theme::warning()
        } else {
            theme::muted()
        }));
        if hold > 0 {
            ui.add(
                egui::ProgressBar::new((load as f32 / hold as f32).min(1.0))
                    .desired_width(64.0)
                    .desired_height(6.0)
                    .fill(if over {
                        theme::warning()
                    } else {
                        theme::accent()
                    }),
            );
        }
        if unknown > 0 {
            ui.label(
                RichText::new(format!("+{unknown} unknown"))
                    .size(10.0)
                    .color(theme::muted()),
            );
        }
        if over {
            ui.label(
                RichText::new("over the hold")
                    .size(10.0)
                    .color(theme::warning()),
            );
        }
    });
}

/// What the strip asks for: a new order, or a suggestion.
pub(super) enum StripAsk {
    Order(Vec<String>),
    Reset,
    /// Work out a quicker order (shown, not taken).
    Suggest,
    /// Take the suggested order.
    Use(Vec<String>),
    /// Put the suggestion away.
    Dismiss,
}

/// A stop's card: its words are the drag handle; Earlier and Later sit
/// below, outside it, so a press is never taken for a drag.
fn stop_card(
    ui: &mut Ui,
    n: usize,
    s: &StripStop,
    last: usize,
    here: bool,
) -> Option<(usize, usize)> {
    let mut mv = None;
    Frame::new()
        .fill(theme::wash())
        .stroke(Stroke::new(
            1.0,
            if here { theme::accent() } else { theme::line() },
        ))
        .corner_radius(theme::radius())
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(CARD_W);
            if here {
                ui.label(
                    RichText::new("You are here")
                        .size(11.0)
                        .color(theme::accent()),
                );
            }
            let id = egui::Id::unique(("cargo-strip-stop", n));
            ui.dnd_drag_source(id, n, |ui| {
                ui.set_width(CARD_W);
                ui.label(
                    RichText::new(format!("{}. {}", n + 1, s.label))
                        .strong()
                        .color(theme::ink_strong()),
                );
                for m in &s.pickups {
                    ui.label(RichText::new(move_line(m, "Pick up")).size(12.0));
                }
                for m in &s.drops {
                    ui.label(RichText::new(move_line(m, "Drop")).size(12.0));
                }
                for c in &s.early {
                    ui.label(
                        RichText::new(format!("! Drops {c} before its pickup"))
                            .size(12.0)
                            .color(theme::warning()),
                    );
                }
            });
            ui.horizontal(|ui| {
                if n > 0 && ghost_button(ui, "Earlier").clicked() {
                    mv = Some((n, n - 1));
                }
                if n < last && ghost_button(ui, "Later").clicked() {
                    mv = Some((n, n + 1));
                }
            });
        });
    mv
}

impl CargoScreen {
    /// Looks the leg times up again when the strip changed or every few
    /// seconds.
    pub(super) fn legs_tick(&mut self, now: Instant) {
        let Some(t) = self.travel.clone() else {
            self.legs = None;
            return;
        };
        if self
            .legs_at
            .is_some_and(|at| now.duration_since(at) < LEGS_EVERY)
        {
            return;
        }
        self.legs_at = Some(now);
        self.legs = Some(legs::legs(&self.strip, t.as_ref()));
    }

    pub(super) fn suggest_order(&mut self) {
        if let Some(t) = self.travel.clone() {
            self.suggestion = Some(legs::suggest(
                &self.places,
                &self.stop_order,
                self.hold(),
                t.as_ref(),
            ));
        }
    }

    /// The travel line under the strip's heading, and the suggestion.
    fn travel_lines(&self, ui: &mut Ui, ask: &mut Option<StripAsk>) {
        let Some(l) = &self.legs else {
            return;
        };
        let n = l.times.len();
        let known = n - l.unknown;
        let mut line = if known == 0 {
            format!("Travel: no leg has a time yet ({n} legs). Times come from trips you fly.")
        } else {
            format!(
                "Known travel: {} over {known} of {n} legs.",
                legs::words(l.known_secs)
            )
        };
        if known > 0 && l.unknown > 0 {
            line.push_str(&format!(
                " {} with no time yet, not counted.",
                plural(l.unknown, "leg", "legs")
            ));
        }
        ui.horizontal_wrapped(|ui| {
            sub(ui, line);
            if n > 0
                && secondary_button(ui, "Suggest order")
                    .on_hover_text(
                        "Works out an order with fewer unknown legs and less known travel time, \
                 keeping pickups before their drop-offs and the hold from overfilling. \
                 It replaces your order only if you press Use this order.",
                    )
                    .clicked()
            {
                *ask = Some(StripAsk::Suggest);
            }
        });
        if !l.unmatched.is_empty() {
            sub(
                ui,
                format!(
                    "Not matched to any trip you have flown: {}. Never flown from or to there, \
                     or the log names it differently.",
                    l.unmatched.join(", ")
                ),
            );
        }
        let Some(sg) = &self.suggestion else {
            return;
        };
        match sg {
            Suggestion::Better {
                order,
                legs: new,
                now,
            } => {
                ui.label(
                    RichText::new(format!("Suggested: {}", order.join(" \u{2192} "))).strong(),
                );
                let mut words = format!(
                    "Known travel {} instead of {}",
                    legs::words(new.known_secs),
                    legs::words(now.known_secs)
                );
                if new.unknown != now.unknown {
                    words.push_str(&format!(
                        "; legs with no time: {} instead of {}",
                        new.unknown, now.unknown
                    ));
                } else if new.unknown > 0 {
                    words.push_str(&format!(
                        "; {} with no time yet, not counted",
                        plural(new.unknown, "leg", "legs")
                    ));
                }
                words.push('.');
                sub(ui, words);
                ui.horizontal(|ui| {
                    if primary_button(ui, "Use this order").clicked() {
                        *ask = Some(StripAsk::Use(order.clone()));
                    }
                    if ghost_button(ui, "Not now").clicked() {
                        *ask = Some(StripAsk::Dismiss);
                    }
                });
            }
            other => {
                let text = match other {
                    Suggestion::AlreadyBest => {
                        "This order is already the quickest one the known times show.".to_string()
                    }
                    Suggestion::NoTimes => {
                        "No leg between these stops has a time yet, so there is nothing to \
                         compare. Fly them and the app learns."
                            .to_string()
                    }
                    Suggestion::NoValidOrder => format!(
                        "No order keeps every pickup before its drop-offs and the hold within \
                         {} SCU.",
                        self.hold()
                    ),
                    _ => "Too few stops to reorder.".to_string(),
                };
                ui.horizontal_wrapped(|ui| {
                    sub(ui, text);
                    if ghost_button(ui, "OK").clicked() {
                        *ask = Some(StripAsk::Dismiss);
                    }
                });
            }
        }
    }

    /// The strip, in a panel. Returns a new order when the player moved a
    /// stop.
    pub(super) fn strip_panel(&self, ui: &mut Ui) -> Option<StripAsk> {
        let s: &Strip = &self.strip;
        if s.stops.is_empty() {
            return None;
        }
        let hold = self.hold();
        let mut ask = None;
        panel(ui, "Route order", |ui| {
            ui.horizontal_wrapped(|ui| {
                sub(
                    ui,
                    if s.custom {
                        "Your order. Drag a stop onto another, or use Earlier and Later. The \
                         last stop's cargo goes deepest in the hold."
                    } else {
                        "Suggested order: one area at a time, pickups before their drop-offs. \
                         Drag a stop onto another, or use Earlier and Later."
                    },
                );
                if s.custom && ghost_button(ui, "Back to the suggested order").clicked() {
                    ask = Some(StripAsk::Reset);
                }
            });
            if self.travel.is_none() {
                sub(ui, "Travel times are not available here.");
            }
            self.travel_lines(ui, &mut ask);
            if hold > 0 && s.peak() > hold {
                ui.label(
                    RichText::new(format!(
                        "! At its fullest the hold carries {} SCU, more than the {hold} SCU it \
                         holds.",
                        s.peak()
                    ))
                    .color(theme::warning()),
                );
            }
            egui::ScrollArea::horizontal()
                .id_salt("cargo-strip")
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("Aboard").size(11.0).color(theme::muted()));
                            hold_chip(ui, s.start_load, s.start_unknown, hold, None);
                        });
                        let last = s.stops.len() - 1;
                        let mut i = 0;
                        while i < s.stops.len() {
                            let body = s.stops[i].body.clone();
                            let mut j = i;
                            while j < s.stops.len() && s.stops[j].body == body {
                                j += 1;
                            }
                            // One area: a faint frame with its name.
                            Frame::new()
                                .stroke(Stroke::new(1.0, Color32::from_white_alpha(24)))
                                .corner_radius(theme::radius())
                                .inner_margin(Margin::same(4))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(
                                                body.as_deref().unwrap_or("Area not known"),
                                            )
                                            .size(11.0)
                                            .color(theme::muted()),
                                        );
                                        ui.horizontal_top(|ui| {
                                            for k in i..j {
                                                let stop = &s.stops[k];
                                                let here = self
                                                    .position
                                                    .as_ref()
                                                    .is_some_and(|p| p.at(&stop.label));
                                                let (pressed, dropped) = ui
                                                    .dnd_drop_zone::<usize, _>(
                                                        Frame::new(),
                                                        |ui| {
                                                            // The strip lays out left to
                                                            // right; a card's own lines
                                                            // stack.
                                                            ui.vertical(|ui| {
                                                                stop_card(ui, k, stop, last, here)
                                                            })
                                                            .inner
                                                        },
                                                    );
                                                if let Some((from, to)) = pressed.inner {
                                                    ask = Some(StripAsk::Order(strip::moved(
                                                        s, from, to,
                                                    )));
                                                }
                                                if let Some(from) = dropped {
                                                    if *from != k {
                                                        ask = Some(StripAsk::Order(strip::moved(
                                                            s, *from, k,
                                                        )));
                                                    }
                                                }
                                                let leg = self.legs.as_ref().and_then(|l| {
                                                    l.times.get(k).map(Option::as_ref)
                                                });
                                                hold_chip(
                                                    ui,
                                                    stop.load_after,
                                                    stop.unknown_after,
                                                    hold,
                                                    leg,
                                                );
                                            }
                                        });
                                    });
                                });
                            i = j;
                        }
                    });
                });
        });
        ask
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}
