//! The route strip on the Cargo tab: stops left to right, grouped by area,
//! with the hold between them. Drag a stop onto another to put it there,
//! or use Earlier and Later.

use super::{sub, CargoScreen};
use crate::strip::{self, Move, Strip, StripStop};
use egui::{Color32, Frame, Margin, RichText, Stroke, Ui};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel};

/// How wide a stop card is.
const CARD_W: f32 = 190.0;

fn move_line(m: &Move, verb: &str) -> String {
    let scu = m
        .scu
        .map_or_else(|| "? SCU".to_string(), |s| format!("{s} SCU"));
    let what = m.commodity.as_deref().unwrap_or("cargo");
    format!("{verb} {scu} {what} ({})", m.contract)
}

/// A small hold bar between stops.
fn hold_chip(ui: &mut Ui, load: u32, unknown: usize, hold: u32) {
    ui.vertical(|ui| {
        ui.set_width(70.0);
        let text = if hold > 0 {
            format!("{load} / {hold}")
        } else {
            format!("{load} SCU")
        };
        let over = hold > 0 && load > hold;
        ui.label(RichText::new(text).size(11.0).color(if over {
            theme::WARNING
        } else {
            theme::MUTED
        }));
        if hold > 0 {
            ui.add(
                egui::ProgressBar::new((load as f32 / hold as f32).min(1.0))
                    .desired_width(64.0)
                    .desired_height(6.0)
                    .fill(if over { theme::WARNING } else { theme::ACCENT }),
            );
        }
        if unknown > 0 {
            ui.label(
                RichText::new(format!("+{unknown} unknown"))
                    .size(10.0)
                    .color(theme::MUTED),
            );
        }
        if over {
            ui.label(
                RichText::new("over the hold")
                    .size(10.0)
                    .color(theme::WARNING),
            );
        }
    });
}

/// What the strip asks for: a new order.
pub(super) enum StripAsk {
    Order(Vec<String>),
    Reset,
}

/// A stop's card: its words are the drag handle; Earlier and Later sit
/// below, outside it, so a press is never taken for a drag.
fn stop_card(ui: &mut Ui, n: usize, s: &StripStop, last: usize) -> Option<(usize, usize)> {
    let mut mv = None;
    Frame::new()
        .fill(theme::WASH)
        .stroke(Stroke::new(1.0, theme::LINE))
        .corner_radius(theme::RADIUS)
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(CARD_W);
            let id = egui::Id::unique(("cargo-strip-stop", n));
            ui.dnd_drag_source(id, n, |ui| {
                ui.set_width(CARD_W);
                ui.label(
                    RichText::new(format!("{}. {}", n + 1, s.label))
                        .strong()
                        .color(theme::INK_STRONG),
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
                            .color(theme::WARNING),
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
                         Drag a stop onto another, or use Earlier and Later. No distances yet."
                    },
                );
                if s.custom && ghost_button(ui, "Back to the suggested order").clicked() {
                    ask = Some(StripAsk::Reset);
                }
            });
            if hold > 0 && s.peak() > hold {
                ui.label(
                    RichText::new(format!(
                        "! At its fullest the hold carries {} SCU, more than the {hold} SCU it \
                         holds.",
                        s.peak()
                    ))
                    .color(theme::WARNING),
                );
            }
            egui::ScrollArea::horizontal()
                .id_salt("cargo-strip")
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("Aboard").size(11.0).color(theme::MUTED));
                            hold_chip(ui, s.start_load, s.start_unknown, hold);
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
                                .corner_radius(theme::RADIUS)
                                .inner_margin(Margin::same(4))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(
                                                body.as_deref().unwrap_or("Area not known"),
                                            )
                                            .size(11.0)
                                            .color(theme::MUTED),
                                        );
                                        ui.horizontal_top(|ui| {
                                            for k in i..j {
                                                let stop = &s.stops[k];
                                                let (pressed, dropped) = ui
                                                    .dnd_drop_zone::<usize, _>(
                                                        Frame::new(),
                                                        |ui| stop_card(ui, k, stop, last),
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
                                                hold_chip(
                                                    ui,
                                                    stop.load_after,
                                                    stop.unknown_after,
                                                    hold,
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
