//! The Cargo tab, in two views (Neo's choice, 2026-12-14):
//!
//! - **Fly**: the next stop in a large card, the hold, then the rest of the
//!   route. For the cockpit.
//! - **Plan**: every contract as a card in four columns (Accepted, Carrying,
//!   Partly delivered, Done). For the contract terminal. Cards move only
//!   from the log; there is no dragging, so the board cannot disagree with
//!   the game.
//!
//! The last view used is remembered.

use crate::route::{self, Card, Hub, Leg, Position, Route, Stage, Stop, StopKind};
use crate::CargoHandle;
use egui::{Color32, Layout, Margin, RichText, Ui};
use gc_screen::{Cx, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, panel, panel_frame, secondary_button, stat_tile, tab_bar};
use serde_json::json;

/// Preference: the ship's hold size in SCU (0 or missing: not set).
pub const PREF_SHIP_SCU: &str = "cargo.shipScu";
/// Preference: the last view, `fly` or `plan`.
pub const PREF_VIEW: &str = "cargo.view";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Fly,
    Plan,
}

impl View {
    fn key(self) -> &'static str {
        match self {
            View::Fly => "fly",
            View::Plan => "plan",
        }
    }
}

pub struct CargoScreen {
    h: CargoHandle,
    wake_set: bool,
    loaded: bool,
    view: View,
    ship_scu: u32,
    route: Route,
    cards: Vec<Card>,
    stops: Vec<Stop>,
    position: Option<Position>,
    built_for: Option<(u64, u32)>,
    message: Option<String>,
}

impl CargoScreen {
    pub fn new(h: CargoHandle) -> Self {
        CargoScreen {
            h,
            wake_set: false,
            loaded: false,
            view: View::Fly,
            ship_scu: 0,
            route: Route::default(),
            cards: Vec::new(),
            stops: Vec::new(),
            position: None,
            built_for: None,
            message: None,
        }
    }

    /// The route on screen (for tests).
    pub fn route(&self) -> &Route {
        &self.route
    }

    /// The view on screen.
    pub fn view(&self) -> View {
        self.view
    }

    fn refresh(&mut self, ui: &Ui, cx: &Cx<'_>) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            self.h.set_repaint(move || ctx.request_repaint());
            self.wake_set = true;
        }
        if !self.loaded {
            self.loaded = true;
            self.ship_scu = cx
                .prefs
                .get(PREF_SHIP_SCU)
                .and_then(serde_json::Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0);
            if cx.prefs.str(PREF_VIEW) == Some("plan") {
                self.view = View::Plan;
            }
        }
        let v = self.h.version();
        if self.built_for != Some((v, self.ship_scu)) {
            let board = self.h.board();
            let hold = (self.ship_scu > 0).then_some(self.ship_scu);
            self.route = route::build(&board, hold);
            self.cards = route::cards(&board);
            self.stops = route::stops(&self.route);
            self.position = self.h.position();
            self.built_for = Some((v, self.ship_scu));
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.horizontal_wrapped(|ui| {
            let before = self.view;
            tab_bar(
                ui,
                &mut self.view,
                &[(View::Fly, "Fly"), (View::Plan, "Plan")],
            );
            if self.view != before {
                cx.prefs.set(PREF_VIEW, json!(self.view.key()));
            }
            ui.add_space(16.0);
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
    }

    fn fly(&self, ui: &mut Ui) {
        let r = &self.route;
        let next = route::next_stop(&self.stops, self.position.as_ref());
        next_card(
            ui,
            next.map(|i| (&self.stops[i], i)),
            self.stops.len(),
            self.position.as_ref(),
        );
        ui.add_space(8.0);
        hold_bar(ui, route::carrying_scu(r), self.ship_scu);
        ui.add_space(8.0);
        if !r.hubs.is_empty() {
            panel(ui, "Route", |ui| {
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
                        leg_row(ui, n, l);
                    }
                }
            });
            ui.add_space(8.0);
        }
        notes(ui, r);
    }

    fn plan(&self, ui: &mut Ui) {
        let r = &self.route;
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
        // Four columns on a wide window, two on a narrow one.
        let per_row = if ui.available_width() >= 760.0 { 4 } else { 2 };
        for row in Stage::ALL.chunks(per_row) {
            ui.columns(per_row, |cols| {
                for (col, stage) in cols.iter_mut().zip(row) {
                    col.with_layout(Layout::top_down(egui::Align::Min), |col| {
                        column(col, *stage, &self.cards);
                    });
                }
            });
            ui.add_space(8.0);
        }
        notes(ui, r);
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

fn hub_title(i: usize, h: &Hub) -> String {
    let from = place(h.pickup.as_deref(), h.body.as_deref(), "Pickup not in log");
    let from = if h.pickup.is_some() {
        format!("Pick up at {from}")
    } else {
        from
    };
    format!("Stop group {}: {from} \u{b7} {} SCU", i + 1, h.collect_scu)
}

fn leg_row(ui: &mut Ui, n: usize, l: &Leg) {
    let to = place(
        l.dropoff.as_deref(),
        l.body.as_deref(),
        "drop-off not in log yet",
    );
    let text = match (l.scu, &l.commodity) {
        (Some(scu), Some(c)) => format!("{n}. Drop {scu} SCU {c} at {to}"),
        _ => format!("{n}. {to}: cargo not picked up yet"),
    };
    ui.horizontal_wrapped(|ui| {
        ui.add_space(12.0);
        let mut t = RichText::new(text);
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

fn next_card(ui: &mut Ui, next: Option<(&Stop, usize)>, total: usize, at: Option<&Position>) {
    panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let Some((s, i)) = next else {
            ui.label(RichText::new("No stop to fly to").size(18.0).strong());
            sub(
                ui,
                "Every named stop is done, or the log has not named one yet.",
            );
            return;
        };
        let here = at.is_some_and(|p| p.at(&s.place));
        let head = match (here, s.kind) {
            (true, _) => "You are here",
            (false, StopKind::Pickup) => "Next: pick up",
            (false, StopKind::Dropoff) => "Next: drop off",
        };
        ui.label(RichText::new(head).size(12.0).color(theme::ACCENT));
        ui.label(
            RichText::new(place(Some(&s.place), s.body.as_deref(), ""))
                .size(22.0)
                .strong()
                .color(theme::INK_STRONG),
        );
        let verb = match s.kind {
            StopKind::Pickup => "Pick up",
            StopKind::Dropoff => "Drop",
        };
        ui.label(format!("{verb}: {}", s.items.join(", ")));
        let left = total.saturating_sub(i + 1);
        sub(
            ui,
            format!("Stop {} of {total} \u{b7} {left} after this", i + 1),
        );
        match at {
            Some(p) => sub(ui, format!("Location from {}.", p.source)),
            None => sub(
                ui,
                "Location: not known. Advances as the log reports pickups and deliveries; \
                 live location needs the game's 5.0 data feed.",
            ),
        }
    });
}

fn hold_bar(ui: &mut Ui, carrying: u32, hold: u32) {
    ui.horizontal(|ui| {
        if hold == 0 {
            ui.label(format!("Carrying about {carrying} SCU"));
            sub(
                ui,
                "(inferred from the log; set your ship hold to see the fill)",
            );
            return;
        }
        let frac = carrying as f32 / hold as f32;
        let color = if carrying > hold {
            theme::WARNING
        } else {
            theme::ACCENT
        };
        ui.label(format!("Hold: about {carrying} / {hold} SCU"));
        ui.add(
            egui::ProgressBar::new(frac.min(1.0))
                .desired_width(220.0)
                .fill(color),
        );
        if carrying > hold {
            sub(ui, "more than the hold: more than one load");
        } else {
            sub(ui, "inferred from the log");
        }
    });
}

fn stage_color(s: Stage) -> Color32 {
    match s {
        Stage::Accepted => theme::MUTED,
        Stage::Carrying => theme::ACCENT,
        Stage::PartlyDelivered => theme::WARNING,
        Stage::Done => theme::SUCCESS,
    }
}

fn column(ui: &mut Ui, stage: Stage, cards: &[Card]) {
    let mine: Vec<&Card> = cards.iter().filter(|c| c.stage == stage).collect();
    ui.label(
        RichText::new(format!("{} ({})", stage.label(), mine.len()))
            .strong()
            .color(stage_color(stage)),
    );
    if mine.is_empty() {
        sub(ui, "None");
    }
    for c in mine {
        panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(&c.contract_type).strong());
            if let Some(p) = &c.pickup {
                sub(ui, format!("From {p}"));
            }
            if c.dropoffs.is_empty() {
                sub(ui, "Drop-off not in log yet");
            }
            for d in &c.dropoffs {
                sub(ui, format!("To {d}"));
            }
            if c.scu_total > 0 {
                sub(
                    ui,
                    format!("{} / {} SCU delivered", c.scu_done, c.scu_total),
                );
            }
            if let Some(o) = c.outcome {
                sub(ui, o.label());
            }
            if let Some(rw) = &c.reward {
                sub(ui, rw.clone());
            }
            if c.carried_over {
                ui.label(
                    RichText::new("carried over")
                        .size(12.0)
                        .color(theme::WARNING),
                );
            }
        });
        ui.add_space(4.0);
    }
}

fn notes(ui: &mut Ui, r: &Route) {
    if r.notes.is_empty() {
        return;
    }
    panel(ui, "Worth knowing", |ui| {
        for note in &r.notes {
            sub(ui, format!("\u{2022} {note}"));
        }
    });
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
            "Hauling contracts from this game launch's log. Fly shows the next stop; Plan shows \
             every contract by status. The order is a planet-by-planet grouping, not a shortest \
             path. Stays on this PC.",
        );
        ui.add_space(6.0);
        self.toolbar(ui, cx);
        if let Some(m) = &self.message {
            sub(ui, m.clone());
        }
        if let Some(e) = self.h.last_error() {
            ui.label(RichText::new(format!("Storage: {e}")).color(theme::WARNING));
        }
        // The toolbar can change the board this frame.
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
        egui::ScrollArea::vertical()
            .id_salt("cargo-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| match self.view {
                View::Fly => self.fly(ui),
                View::Plan => self.plan(ui),
            });
    }
}
