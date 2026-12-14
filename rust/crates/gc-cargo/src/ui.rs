//! The Cargo tab: the hauling board and its suggested route.

use crate::route::{self, Hub, Leg, Route};
use crate::CargoHandle;
use egui::{RichText, Ui};
use gc_screen::{Cx, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, panel, secondary_button, stat_tile};
use serde_json::json;

/// Preference: the ship's hold size in SCU (0 or missing: not set).
pub const PREF_SHIP_SCU: &str = "cargo.shipScu";

pub struct CargoScreen {
    h: CargoHandle,
    seen: Option<u64>,
    wake_set: bool,
    ship_scu: u32,
    ship_loaded: bool,
    route: Route,
    route_for: Option<(u64, u32)>,
    message: Option<String>,
}

impl CargoScreen {
    pub fn new(h: CargoHandle) -> Self {
        CargoScreen {
            h,
            seen: None,
            wake_set: false,
            ship_scu: 0,
            ship_loaded: false,
            route: Route::default(),
            route_for: None,
            message: None,
        }
    }

    /// The route on screen (for tests).
    pub fn route(&self) -> &Route {
        &self.route
    }

    fn refresh(&mut self, ui: &Ui, cx: &Cx<'_>) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            self.h.set_repaint(move || ctx.request_repaint());
            self.wake_set = true;
        }
        if !self.ship_loaded {
            self.ship_loaded = true;
            self.ship_scu = cx
                .prefs
                .get(PREF_SHIP_SCU)
                .and_then(serde_json::Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0);
        }
        let v = self.h.version();
        self.seen = Some(v);
        if self.route_for != Some((v, self.ship_scu)) {
            let hold = (self.ship_scu > 0).then_some(self.ship_scu);
            self.route = route::build(&self.h.board(), hold);
            self.route_for = Some((v, self.ship_scu));
        }
    }
}

fn sub(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(12.0).color(theme::MUTED));
}

fn place(name: Option<&str>, body: Option<&str>, missing: &str) -> String {
    match (name, body) {
        (Some(n), Some(b)) if !n.contains(b) => format!("{n} ({b})"),
        (Some(n), _) => n.to_string(),
        (None, _) => missing.to_string(),
    }
}

fn leg_line(n: usize, l: &Leg) -> String {
    let to = place(
        l.dropoff.as_deref(),
        l.body.as_deref(),
        "drop-off not in log yet",
    );
    match (l.scu, &l.commodity) {
        (Some(scu), Some(c)) => format!("{n}. Drop {scu} SCU {c} at {to}"),
        _ => format!("{n}. {to}: cargo not picked up yet"),
    }
}

fn hub_title(i: usize, h: &Hub) -> String {
    let from = place(h.pickup.as_deref(), h.body.as_deref(), "Pickup not in log");
    let from = if h.pickup.is_some() {
        format!("Pick up at {from}")
    } else {
        from
    };
    format!("Stop group {}: {from} \u{b7} {} SCU", i + 1, h.collect_scu)
}

impl Screen for CargoScreen {
    fn id(&self) -> &str {
        "cargo"
    }
    fn title(&self) -> &str {
        "Cargo"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.refresh(ui, cx);
        ui.label(RichText::new("Cargo").size(20.0).color(theme::INK_STRONG));
        sub(
            ui,
            "Hauling contracts from this game launch's log, grouped into a suggested route. \
             The order is a planet-by-planet grouping, not a shortest path. Stays on this PC.",
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Ship hold (SCU)").id;
            let r = ui
                .add(
                    egui::DragValue::new(&mut self.ship_scu)
                        .range(0..=10_000)
                        .speed(1.0),
                )
                .labelled_by(label);
            if r.changed() {
                cx.prefs.set(PREF_SHIP_SCU, json!(self.ship_scu));
            }
            sub(ui, "0 = not set");
            ui.add_space(16.0);
            if self.route.carried_over > 0 && secondary_button(ui, "Clear carried over").clicked() {
                let n = self.h.clear_carried_over();
                self.message = Some(format!("Cleared {n} carried-over contract(s)."));
            }
            if !self.route.done.is_empty() && secondary_button(ui, "Clear finished").clicked() {
                let n = self.h.clear_finished();
                self.message = Some(format!("Cleared {n} finished contract(s)."));
            }
        });
        if let Some(m) = &self.message {
            sub(ui, m.clone());
        }
        if let Some(e) = self.h.last_error() {
            ui.label(RichText::new(format!("Storage: {e}")).color(theme::WARNING));
        }
        // Edits above can change the board this frame.
        self.refresh(ui, cx);
        ui.add_space(8.0);
        if self.route.is_empty() {
            empty_state(
                ui,
                "No hauling contracts yet",
                "Accept a hauling contract in game. It shows here as the game log records it; \
                 the cargo lines appear once you pick the cargo up.",
                None,
            );
            return;
        }
        let r = self.route.clone();
        ui.horizontal_wrapped(|ui| {
            stat_tile(ui, &r.missions.to_string(), "Active contracts", None);
            stat_tile(ui, &r.hubs.len().to_string(), "Pickups", None);
            stat_tile(ui, &r.dropoffs.to_string(), "Drop-offs", None);
            stat_tile(
                ui,
                &r.total_scu.to_string(),
                "SCU to move",
                Some(theme::ACCENT),
            );
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .id_salt("cargo-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !r.hubs.is_empty() {
                    panel(ui, "Suggested route", |ui| {
                        let mut n = 0;
                        for (i, h) in r.hubs.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(6.0);
                            }
                            let mut title = RichText::new(hub_title(i, h)).strong();
                            if h.carried_over {
                                title = title.color(theme::MUTED);
                            }
                            ui.label(title);
                            for l in &h.legs {
                                n += 1;
                                ui.horizontal_wrapped(|ui| {
                                    ui.add_space(12.0);
                                    let mut t = RichText::new(leg_line(n, l));
                                    if l.carried_over {
                                        t = t.color(theme::MUTED);
                                    }
                                    ui.label(t);
                                    let mut tail = l.contract_type.clone();
                                    if let Some(rw) = &l.reward {
                                        tail.push_str(&format!(" \u{b7} {rw}"));
                                    }
                                    if l.carried_over {
                                        tail.push_str(" \u{b7} carried over");
                                    }
                                    sub(ui, tail);
                                });
                            }
                        }
                    });
                    ui.add_space(8.0);
                }
                if !r.notes.is_empty() {
                    panel(ui, "Worth knowing", |ui| {
                        for note in &r.notes {
                            sub(ui, format!("\u{2022} {note}"));
                        }
                    });
                    ui.add_space(8.0);
                }
                if !r.done.is_empty() {
                    panel(ui, "Finished", |ui| {
                        for d in &r.done {
                            let to = d.dropoff.as_deref().unwrap_or("drop-off not named");
                            sub(
                                ui,
                                format!("{} to {to}: {}", d.contract_type, d.outcome.label()),
                            );
                        }
                    });
                }
            });
    }
}
