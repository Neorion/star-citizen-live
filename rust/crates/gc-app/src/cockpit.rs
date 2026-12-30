//! The Cockpit tab: what the game's own telemetry says about you and your
//! ship right now, on one screen.
//!
//! Every reading has a fixed place ([`Grid`]), so you learn where to look. In a
//! ship: the ship and its shields (`cockpit_ship.rs`), flight numbers,
//! fuel, quantum travel, you, the contract you track, power, warning lights and
//! weapons. On foot, or on request in a ship: what you wear and carry, you, the
//! air around you and the contract (`cockpit_foot.rs`). A bottom line holds the
//! alerts. Below, with telemetry on or off: where you left your
//! ships ([`gc_travel::ships`]). Design: `rust/docs/cockpit-one-screen.md`.
//!
//! It reads the shared [`TelemetryHub`] and draws. The action buttons
//! (`cockpit_actions.rs`, off by default) are the one part that acts in the
//! game, on a click. Only
//! your own data is shown (the game sends no one else's), and your player
//! handle and balance are never read.

use egui::{vec2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use gc_insights::gear::{self, GearHandle};
use gc_screen::{Action, Cx, Screen};
use gc_telemetry::{
    ContractInfo, Light, QuantumInfo, ShipPanel, Snapshot, Status, Vitals, WeaponsPanel,
    LIGHT_NAMES, POWER_NAMES,
};
use gc_travel::ships::{self, ShipsHandle, ShipsPanel};
use gc_ui_kit::{theme, widgets};
use std::time::Duration;

use crate::cockpit_actions::ActionsPanel;
use crate::telemetry_view::TelemetryHub;

// Private to this tab: it draws what the Cockpit hands it and nothing else.
#[path = "cockpit_foot.rs"]
mod cockpit_foot;
#[path = "cockpit_look.rs"]
mod cockpit_look;
#[path = "cockpit_ship.rs"]
mod cockpit_ship;

/// The tab id.
pub const TAB: &str = "cockpit";
/// Its place in the tab strip: after Home (0), before Missions (10).
pub const ORDER: i32 = 5;
/// How often the tab redraws while it shows live numbers.
pub const REFRESH: Duration = Duration::from_millis(250);
/// Route that opens Settings > Game telemetry.
pub const SETTINGS_ROUTE: &str = "settings/app/telemetry";

pub struct CockpitScreen {
    hub: TelemetryHub,
    ships: ShipsHandle,
    ships_panel: ShipsPanel,
    actions: ActionsPanel,
    gear: GearHandle,
    foot: cockpit_foot::FootPage,
    /// The player asked for the On Foot page while in a ship.
    foot_in_ship: bool,
}

impl CockpitScreen {
    pub fn new(hub: TelemetryHub, ships: ShipsHandle, gear: GearHandle) -> Self {
        CockpitScreen {
            actions: ActionsPanel::new(hub.clone()),
            hub,
            ships,
            ships_panel: ShipsPanel::default(),
            gear,
            foot: Default::default(),
            foot_in_ship: false,
        }
    }
}

impl Screen for CockpitScreen {
    fn id(&self) -> &str {
        TAB
    }
    fn title(&self) -> &str {
        "Cockpit"
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        // Nothing saved and nothing heard yet: read the recent logs once.
        if self.gear.take_unread() {
            cx.actions.push(Action::Replay(gear::NAME.to_string()));
        }
        let outfit = self.gear.outfit();
        let status = self.hub.status();
        let snap = match status {
            Status::Connected { .. } => self.hub.snapshot(),
            _ => None,
        };
        if snap.is_none() {
            if !matches!(status, Status::Off) {
                // Notice when the game comes up.
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            if outfit.is_empty() {
                if not_connected(ui, &status) {
                    cx.actions
                        .push(Action::Navigate(SETTINGS_ROUTE.to_string()));
                }
                if self.actions.works_offline() {
                    ui.add_space(12.0);
                    self.actions.show(ui);
                }
                // Works from the game log too, so it shows either way.
                ui.add_space(12.0);
                egui::ScrollArea::vertical()
                    .id_salt("gc-cockpit-ships")
                    .show(ui, |ui| self.ships(ui));
                return;
            }
        } else {
            ui.ctx().request_repaint_after(REFRESH);
        }
        let in_ship = snap.as_ref().is_some_and(|s| s.ship.is_some());
        // Leaving the seat shows it anyway; the next ship starts on flight.
        self.foot_in_ship &= in_ship;
        let active = self.hub.active_alerts();
        let events = self.hub.events();
        let left = self.ships.ships();
        let now = ships::ms(&ships::now_stamp()).unwrap_or(0);
        // Every button is for a ship.
        let actions = if snap.is_some() {
            self.actions.is_on() && in_ship
        } else {
            self.actions.works_offline()
        };
        let room = if actions { ACTIONS_H + GAP } else { 0.0 };
        let height = ui.available_height() - room;
        egui::ScrollArea::vertical()
            .id_salt("gc-cockpit")
            .show(ui, |ui| {
                match &snap {
                    Some(s) if in_ship && !self.foot_in_ship => {
                        self.foot_in_ship = cockpit(ui, s, &active, height, now);
                    }
                    _ => {
                        let asked = self.foot.show(
                            ui,
                            &cockpit_foot::Foot {
                                outfit: &outfit,
                                gear_error: self.gear.error(),
                                snap: snap.as_ref(),
                                status: &status,
                                active: &active,
                                events: &events,
                                ships: &left,
                                now_ms: now,
                            },
                            height,
                        );
                        if asked.flight {
                            self.foot_in_ship = false;
                        }
                        if asked.settings {
                            cx.actions
                                .push(Action::Navigate(SETTINGS_ROUTE.to_string()));
                        }
                        if asked.reread {
                            cx.actions.push(Action::Replay(gear::NAME.to_string()));
                        }
                    }
                }
                ui.add_space(GAP);
                if actions {
                    self.actions.show(ui);
                    ui.add_space(GAP);
                }
                self.ships(ui);
            });
    }
}

impl CockpitScreen {
    fn ships(&mut self, ui: &mut Ui) {
        let now = ships::ms(&ships::now_stamp()).unwrap_or(0);
        self.ships_panel.show(ui, &self.ships, now);
    }
}

/// The empty state. Returns true when the player asked for the settings.
fn not_connected(ui: &mut Ui, status: &Status) -> bool {
    let (title, body) = match status {
        Status::Off => (
            "Cockpit is off",
            "Turn on Game telemetry in Settings to see your ship, shields, fuel and vitals here, \
             with alerts for missiles, low fuel and more.",
        ),
        Status::Connected { .. } | Status::Connecting => (
            "Waiting for the game",
            "Connected; the first numbers are on their way.",
        ),
        Status::GameNotRunning => (
            "Waiting for the game",
            "Start Star Citizen, and make sure Game Telemetry is on in the game's options.",
        ),
        Status::NeedsPassphrase | Status::WrongPassphrase => (
            "The game needs its passphrase",
            "Copy the passphrase from the game's options into Settings > Game telemetry.",
        ),
        Status::Error(_) => ("Telemetry stopped", "Settings > Game telemetry says why."),
    };
    let r = widgets::empty_state(ui, title, body, Some("Open Game telemetry settings"));
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(status.line()).small().color(theme::dim()));
    });
    r.is_some_and(|r| r.clicked())
}

/// Space between cells.
const GAP: f32 = 8.0;
/// The bottom line.
const STRIP_H: f32 = 38.0;
/// Room kept for the action buttons: a title line and two rows.
pub(crate) const ACTIONS_H: f32 = 82.0;
/// Power, warning lights and weapons.
const SYSTEMS_H: f32 = 126.0;
/// The same in a narrow window, where the lights need more rows.
const SYSTEMS_NARROW_H: f32 = 200.0;
/// The least the main rows get; a shorter window scrolls.
const MAIN_MIN_H: f32 = 430.0;
/// Below this width the grid stacks to two columns.
const WIDE: f32 = 960.0;

/// Where every cell of the ship view goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Grid {
    height: f32,
    /// The ship drawing.
    hero: Option<Rect>,
    speed: Option<Rect>,
    altitude: Option<Rect>,
    g_force: Option<Rect>,
    heading: Option<Rect>,
    /// Fuel and quantum.
    fuel: Option<Rect>,
    you: Option<Rect>,
    contract: Option<Rect>,
    power: Option<Rect>,
    lights: Option<Rect>,
    weapons: Option<Rect>,
    strip: Option<Rect>,
}

impl Grid {
    /// The layout for a page `w` wide with `h` to fill, measured from (0, 0).
    fn new(w: f32, h: f32) -> Grid {
        let mut g = Grid::default();
        let rect =
            |x: f32, y: f32, w: f32, h: f32| Some(Rect::from_min_size(Pos2::new(x, y), vec2(w, h)));
        let wide = w >= WIDE;
        let systems_h = if wide { SYSTEMS_H } else { SYSTEMS_NARROW_H };
        // Narrow: the top block, then you and the contract.
        let top = 440.0;
        let main = if wide {
            (h - systems_h - GAP - STRIP_H - GAP).max(MAIN_MIN_H)
        } else {
            top + GAP + 172.0
        };
        if wide {
            let left = ((w - 2.0 * GAP) * 0.38).floor();
            let right = ((w - 2.0 * GAP) * 0.27).floor();
            let mid = w - left - right - 2.0 * GAP;
            let (mx, rx) = (left + GAP, left + mid + 2.0 * GAP);
            g.contract = rect(rx, 0.0, right, main);
            let you_h = 132.0;
            g.hero = rect(0.0, 0.0, left, main - you_h - GAP);
            g.you = rect(0.0, main - you_h, left, you_h);
            g.dials(mx, 0.0, mid, main);
        } else {
            let half = ((w - GAP) / 2.0).floor();
            let (x2, low) = (half + GAP, main - top - GAP);
            g.hero = rect(0.0, 0.0, half, top);
            g.dials(x2, 0.0, w - x2, top);
            g.you = rect(0.0, top + GAP, half, low);
            g.contract = rect(x2, top + GAP, w - x2, low);
        }
        let mut y = main + GAP;
        let third = ((w - 2.0 * GAP) / 3.0).floor();
        g.power = rect(0.0, y, third, systems_h);
        g.lights = rect(third + GAP, y, third, systems_h);
        let x = 2.0 * (third + GAP);
        g.weapons = rect(x, y, w - x, systems_h);
        y += systems_h + GAP;
        g.strip = rect(0.0, y, w, STRIP_H);
        g.height = y + STRIP_H;
        g
    }

    /// Speed and altitude, G-force and heading, then fuel across both.
    fn dials(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let cw = ((w - GAP) / 2.0).floor();
        let ch = ((h - 2.0 * GAP) / 3.0).floor();
        let at = |cx: f32, row: f32, w: f32| {
            Some(Rect::from_min_size(
                Pos2::new(cx, y + row * (ch + GAP)),
                vec2(w, ch),
            ))
        };
        let x2 = x + cw + GAP;
        self.speed = at(x, 0.0, cw);
        self.altitude = at(x2, 0.0, w - cw - GAP);
        self.g_force = at(x, 1.0, cw);
        self.heading = at(x2, 1.0, w - cw - GAP);
        self.fuel = at(x, 2.0, w);
    }

    #[cfg(test)]
    fn cells(&self) -> Vec<Rect> {
        [
            self.hero,
            self.speed,
            self.altitude,
            self.g_force,
            self.heading,
            self.fuel,
            self.you,
            self.contract,
            self.power,
            self.lights,
            self.weapons,
            self.strip,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// The ship view, `height` tall when it fits. `now_ms` is UTC, for the
/// contract's time limit. Returns true when the player asked for the On Foot
/// page.
fn cockpit(
    ui: &mut Ui,
    s: &Snapshot,
    active: &[gc_telemetry::AlertKind],
    height: f32,
    now_ms: i64,
) -> bool {
    let grid = Grid::new(ui.available_width(), height);
    let (page, _) = ui.allocate_exact_size(vec2(ui.available_width(), grid.height), Sense::hover());
    let mut put = |r: Option<Rect>, title: &str, add: &mut dyn FnMut(&mut Ui)| {
        if let Some(r) = r {
            cell(ui, r.translate(page.min.to_vec2()), title, add);
        }
    };

    if let Some(ship) = &s.ship {
        put(grid.hero, "Ship", &mut |ui| ship_cell(ui, s, ship));
        put(grid.speed, "Speed", &mut |ui| {
            readout(
                ui,
                "Speed",
                ship.speed.map(|v| format!("{v:.0}")),
                "m/s",
                None,
            );
            let danger = if ship.boost_critical { 1.1 } else { 0.1 };
            bar(ui, "Boost", ship.boost_reserves, 0.3, danger);
        });
        put(grid.altitude, "Altitude", &mut |ui| altitude_cell(ui, ship));
        put(grid.g_force, "G-force", &mut |ui| {
            let c = ship
                .g_now
                .is_some_and(|g| g.abs() >= 7.0)
                .then_some(theme::warning());
            readout(ui, "G-force", ship.g_now.map(|g| format!("{g:.1}")), "G", c);
            if let Some(p) = ship.g_peak {
                note(ui, &format!("Peak {p:.1} G"));
            }
        });
        put(grid.heading, "Heading", &mut |ui| {
            let h = ship.heading.map(|h| h.rem_euclid(360.0));
            readout(ui, "Heading", h.map(|h| format!("{h:03.0}")), "°", None);
            if let Some(h) = h {
                compass(ui, h);
            }
        });
        put(grid.fuel, "Fuel and quantum", &mut |ui| {
            bar(ui, "Hydrogen fuel", ship.hydrogen_fuel, 0.3, 0.15);
            if ship.quantum_fuel.is_some() {
                bar(ui, "Quantum fuel", ship.quantum_fuel, 0.3, 0.15);
            }
            if let Some(q) = &s.quantum {
                quantum(ui, q);
            }
        });
        put(grid.you, "You", &mut |ui| match &s.vitals {
            Some(v) => vitals(ui, v),
            None => not_reported(ui),
        });
        put(grid.power, "Power", &mut |ui| power_cell(ui, ship));
        put(grid.lights, "Warning lights", &mut |ui| match ship.lights {
            Some(lights) => {
                let blink = blink_on(ui);
                ui.horizontal_wrapped(|ui| {
                    for (i, (code, name)) in LIGHT_NAMES.iter().enumerate() {
                        lamp(ui, code, name, lights[i], blink);
                    }
                });
            }
            None => not_reported(ui),
        });
        let title = match s.weapons.as_ref().and_then(|w| w.preset.as_deref()) {
            Some(p) if !p.is_empty() => format!("Weapons: {p}"),
            _ => "Weapons".to_string(),
        };
        put(grid.weapons, &title, &mut |ui| match &s.weapons {
            Some(w) => weapons_cell(ui, w),
            None => not_reported(ui),
        });
    }
    put(grid.contract, "Tracked contract", &mut |ui| {
        contract_cell(ui, s.contract.as_ref(), now_ms)
    });
    if let Some(r) = grid.strip {
        strip(ui, r.translate(page.min.to_vec2()), s, active);
    }
    grid.hero.is_some_and(|r| {
        cockpit_foot::corner_button(ui, r.translate(page.min.to_vec2()), "On foot")
    })
}

/// One titled cell in a fixed place. Its contents scroll if they don't fit, so
/// a long list never pushes another cell.
fn cell(ui: &mut Ui, rect: Rect, title: &str, add: &mut dyn FnMut(&mut Ui)) {
    let p = ui.painter();
    widgets::fx::surface(p, rect, theme::controls(), theme::hairline());
    widgets::fx::brackets(p, rect);
    let inner = rect.shrink2(vec2(12.0, 6.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt(("gc-cockpit-cell", rect.min.x as i32, rect.min.y as i32))
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.spacing_mut().interact_size.y = 18.0;
            widgets::section_label(ui, title);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| add(ui));
        },
    );
}

/// A big number with its unit. Says "not reported" when the game sends none.
fn readout(ui: &mut Ui, label: &str, value: Option<String>, unit: &str, color: Option<Color32>) {
    let Some(value) = value else {
        not_reported(ui);
        return;
    };
    let c = color.unwrap_or(theme::ink_strong());
    let size = if ui.available_width() >= 170.0 {
        42.0
    } else {
        32.0
    };
    let p = ui.painter();
    let v = p.layout_no_wrap(value.clone(), FontId::new(size, theme::display()), c);
    let u = p.layout_no_wrap(
        unit.to_string(),
        FontId::new(14.0, theme::mono()),
        theme::muted(),
    );
    let size = vec2(v.size().x + 6.0 + u.size().x, v.size().y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let up = vec2(v.size().x + 6.0, v.size().y - u.size().y - 6.0);
    let p = ui.painter();
    widgets::fx::glowing_text(p, rect.min, v, c);
    p.galley(rect.min + up, u, theme::muted());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label}: {value} {unit}"))
    });
}

fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::muted()));
}

fn not_reported(ui: &mut Ui) {
    ui.label(RichText::new("Not reported").color(theme::dim()));
}

fn ship_cell(ui: &mut Ui, s: &Snapshot, ship: &ShipPanel) {
    header(ui, s);
    let bars = 2.0 * 24.0 + 6.0;
    let h = (ui.available_height() - bars).max(120.0);
    let faces: Vec<f32> = if ship.shield_faces.is_empty() {
        ship.shield_level.into_iter().collect()
    } else {
        ship.shield_faces.clone()
    };
    let drawing = cockpit_ship::Drawing {
        kind: ship.kind,
        hull: ship.health,
        shields: faces
            .iter()
            .enumerate()
            .map(|(i, v)| (ShipPanel::face_name(faces.len(), i), *v))
            .collect(),
    };
    cockpit_ship::draw(ui, vec2(ui.available_width(), h), &drawing);
    bar(ui, "Hull", ship.health, 0.5, 0.3);
    bar(ui, "Shields", ship.shield_level, 0.5, 0.2);
}

fn altitude_cell(ui: &mut Ui, ship: &ShipPanel) {
    // The ground is what you can hit, so it leads when the game gives it.
    let (value, what) = match (ship.radar_altitude, ship.altitude) {
        (Some(a), _) => (Some(a), "above ground"),
        (None, a) => (a, "above sea level"),
    };
    let falling = ship.radar_altitude.is_some_and(|a| a < 150.0)
        && ship.vertical_speed.is_some_and(|v| v < -25.0);
    let shown = value.map(distance_m);
    let (number, unit) = match shown.as_deref().and_then(|t| t.rsplit_once(' ')) {
        Some((n, u)) => (Some(n.to_string()), u),
        None => (None, ""),
    };
    readout(
        ui,
        "Altitude",
        number,
        unit,
        falling.then_some(theme::hostile()),
    );
    if value.is_some() {
        note(ui, what);
    }
    if let (Some(_), Some(sea)) = (ship.radar_altitude, ship.altitude) {
        note(ui, &format!("{} above sea level", distance_m(sea)));
    }
    if let Some(v) = ship.vertical_speed {
        note(ui, &format!("Climb {v:+.0} m/s"));
    }
}

/// A strip of compass 90 degrees wide, centred on where you point.
fn compass(ui: &mut Ui, heading: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let per_deg = rect.width() / 90.0;
    p.hline(rect.x_range(), rect.top() + 3.0, theme::hairline());
    let first = ((heading - 50.0) / 15.0).ceil() as i32;
    for i in first..first + 8 {
        let deg = i * 15;
        let x = rect.center().x + (deg as f32 - heading) * per_deg;
        let name = match deg.rem_euclid(360) {
            0 => "N".to_string(),
            90 => "E".to_string(),
            180 => "S".to_string(),
            270 => "W".to_string(),
            d => d.to_string(),
        };
        p.vline(
            x,
            (rect.top() + 3.0)..=(rect.top() + 8.0),
            Stroke::new(1.0, theme::line_strong()),
        );
        // A name cut in half by the edge reads as another number.
        if (x - rect.center().x).abs() > rect.width() / 2.0 - 12.0 {
            continue;
        }
        p.text(
            Pos2::new(x, rect.top() + 10.0),
            egui::Align2::CENTER_TOP,
            name,
            FontId::new(10.0, theme::mono()),
            theme::muted(),
        );
    }
    p.vline(
        rect.center().x,
        rect.top()..=(rect.top() + 9.0),
        Stroke::new(2.0, theme::accent_ink()),
    );
}

fn quantum(ui: &mut Ui, q: &QuantumInfo) {
    ui.horizontal_wrapped(|ui| {
        widgets::pill(ui, q.state, theme::accent_ink());
        if let Some(d) = &q.destination {
            ui.label(RichText::new(format!("to {d}")).color(theme::ink()));
        }
        if let Some(e) = q.eta_seconds {
            note(ui, &format!("arrives in {}", duration(e)));
        }
        if let Some(km) = q.remaining_km {
            note(ui, &format!("{} left", distance_km(km)));
        }
    });
}

fn power_cell(ui: &mut Ui, ship: &ShipPanel) {
    let Some(power) = ship.power else {
        not_reported(ui);
        return;
    };
    ui.horizontal_wrapped(|ui| {
        for (on, name) in power.iter().zip(POWER_NAMES) {
            if *on {
                widgets::pill(ui, name, theme::success());
            } else {
                widgets::pill(ui, &format!("{name} off"), theme::faint());
            }
        }
    });
}

fn contract_cell(ui: &mut Ui, c: Option<&ContractInfo>, now_ms: i64) {
    let Some(c) = c else {
        ui.label(
            RichText::new("None. Track a contract in the game and it shows here.")
                .color(theme::dim()),
        );
        return;
    };
    ui.label(
        RichText::new(&c.title)
            .size(18.0)
            .strong()
            .color(theme::ink_strong()),
    );
    ui.add_space(4.0);
    if let Some(o) = &c.objective {
        note(ui, "Do now");
        ui.label(RichText::new(o).color(theme::ink()));
        ui.add_space(4.0);
    }
    if c.objectives_total > 0 {
        let (done, total) = (c.objectives_completed, c.objectives_total);
        note(ui, &format!("{done} of {total} steps done"));
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width().min(260.0), 8.0), Sense::hover());
        widgets::fx::meter(
            ui.painter(),
            rect,
            done as f32 / total as f32,
            theme::success(),
        );
        ui.add_space(4.0);
    }
    if let Some(end) = c.ends_at_ms {
        let left = (end - now_ms) as f32 / 1000.0;
        let (text, col) = if left <= 0.0 {
            ("Time is up".to_string(), theme::hostile())
        } else if left < 300.0 {
            (format!("{} left", duration(left)), theme::warning())
        } else {
            (format!("{} left", duration(left)), theme::muted())
        };
        ui.label(RichText::new(text).color(col));
    }
}

/// What an alert asks of you, in a few words. Advice to read, never an action.
fn advice(k: gc_telemetry::AlertKind) -> &'static str {
    use gc_telemetry::AlertKind as A;
    match k {
        A::IncomingMissile => "Incoming missile: use countermeasures",
        A::TakingHits => "Taking hits",
        A::ShieldFaceDown => "Shield face down: turn it away",
        A::HullCritical => "Hull critical: get out",
        A::PullUp => "Pull up",
        A::LowHydrogen => "Low hydrogen: refuel",
        A::LowQuantumFuel => "Low quantum fuel: refuel",
        A::LowOxygen => "Low oxygen: find air",
        A::LowHealth => "Low health: heal",
        A::CrimeStat => "CrimeStat went up",
        A::LeftArmistice => "You left the armistice zone",
    }
}

/// The bottom line: alerts on the left, the server on the right.
fn strip(ui: &mut Ui, rect: Rect, s: &Snapshot, active: &[gc_telemetry::AlertKind]) {
    let worst = active
        .iter()
        .max_by_key(|k| k.severity())
        .map(|k| crate::cockpit_alerts::color(k.severity()));
    let edge = worst.map_or(theme::hairline(), |c| Stroke::new(1.0, c));
    widgets::fx::surface(ui.painter(), rect, theme::controls(), edge);
    strip_words(ui, rect, s, active);
}

/// What the bottom line says, without its box.
fn strip_words(ui: &mut Ui, rect: Rect, s: &Snapshot, active: &[gc_telemetry::AlertKind]) {
    let mut net = Vec::new();
    if let Some(f) = s.server_fps {
        net.push(format!("Server {f:.0} fps"));
    }
    if let Some(p) = s.ping_ms {
        net.push(format!("Ping {p:.0} ms"));
    }
    if let Some(f) = s.client_fps {
        net.push(format!("Game {f:.0} fps"));
    }
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt("gc-cockpit-strip")
            .max_rect(rect.shrink2(vec2(12.0, 4.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            if !net.is_empty() {
                note(ui, &net.join("  ·  "));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if active.is_empty() {
                    ui.label(RichText::new("No alerts").color(theme::muted()));
                }
                for k in active {
                    widgets::pill(ui, advice(*k), crate::cockpit_alerts::color(k.severity()));
                }
            });
        },
    );
}

fn header(ui: &mut Ui, s: &Snapshot) {
    ui.horizontal_wrapped(|ui| {
        let title = s
            .vehicle
            .as_ref()
            .map(|v| {
                if v.name.is_empty() {
                    v.class_name.clone()
                } else {
                    v.name.clone()
                }
            })
            .unwrap_or_else(|| "On foot".to_string());
        ui.label(
            RichText::new(title)
                .font(egui::FontId::new(22.0, theme::display()))
                .color(theme::ink_strong()),
        );
        if let Some(v) = &s.vehicle {
            if !v.manufacturer.is_empty() {
                ui.label(RichText::new(&v.manufacturer).color(theme::muted()));
            }
        }
        if let Some(ship) = &s.ship {
            if let Some(m) = ship.master_mode {
                let c = if m == "NAV" {
                    theme::accent_ink()
                } else {
                    theme::friendly()
                };
                let text = if ship.master_spooled {
                    m.to_string()
                } else {
                    format!("{m} spooling")
                };
                widgets::pill(ui, &text, c);
            }
            if ship.landed {
                widgets::pill(ui, "Landed", theme::neutral());
            }
        }
        if let Some(r) = s.crew_role {
            widgets::pill(ui, r, theme::neutral());
        }
        if s.armistice {
            widgets::pill(ui, "Armistice zone", theme::success());
        }
        if s.crime_stat > 0 {
            widgets::pill(
                ui,
                &format!("CrimeStat {}", s.crime_stat),
                theme::crimestat(),
            );
        }
    });
    let mut place = s.place_line().unwrap_or_default();
    if let Some(j) = &s.jurisdiction {
        if !place.is_empty() {
            place.push_str("  ·  ");
        }
        place.push_str(j);
    }
    if !place.is_empty() {
        ui.label(RichText::new(place).color(theme::muted()));
    }
    ui.add_space(8.0);
}

fn weapons_cell(ui: &mut Ui, w: &WeaponsPanel) {
    if w.decoys.is_some() || w.noise.is_some() {
        ui.horizontal(|ui| {
            for (n, name) in [(w.decoys, "Decoys"), (w.noise, "Noise")] {
                if let Some(n) = n {
                    let c = if n == 0 {
                        theme::warning()
                    } else {
                        theme::ink_strong()
                    };
                    ui.label(RichText::new(name).color(theme::muted()));
                    ui.label(RichText::new(n.to_string()).size(18.0).strong().color(c));
                    ui.add_space(10.0);
                }
            }
        });
    }
    for weapon in &w.weapons {
        ui.horizontal(|ui| {
            let (word, c) = match (weapon.powered, weapon.ready) {
                (false, _) => ("off", theme::faint()),
                (true, true) => ("ready", theme::success()),
                (true, false) => ("not ready", theme::warning()),
            };
            widgets::pill(ui, word, c);
            let name = RichText::new(&weapon.name);
            ui.label(if weapon.in_preset {
                name.strong()
            } else {
                name.color(theme::muted())
            });
            if !weapon.in_preset {
                note(ui, "not in this preset");
            }
        });
    }
    if w.weapons.is_empty() {
        ui.label(RichText::new("No weapons reported for this seat.").color(theme::dim()));
    }
}

/// Your body: four bars, in two columns where there is room.
fn vitals(ui: &mut Ui, v: &Vitals) {
    let bars = [
        ("Health", v.health, 0.5, 0.3),
        ("Oxygen", v.oxygen, 0.4, 0.25),
        ("Hunger", v.hunger, 0.3, 0.1),
        ("Thirst", v.thirst, 0.3, 0.1),
    ];
    if ui.available_width() >= 400.0 {
        ui.spacing_mut().item_spacing.x = 24.0;
        ui.columns(2, |cols| {
            for (i, (name, value, warn, danger)) in bars.into_iter().enumerate() {
                bar(&mut cols[i / 2], name, value, warn, danger);
            }
        });
    } else {
        for (name, value, warn, danger) in bars {
            bar(ui, name, value, warn, danger);
        }
    }
    let mut line = Vec::new();
    if v.heart_rate > 0.0 {
        line.push(format!("Heart {:.0} bpm", v.heart_rate));
    }
    if let Some(t) = v.body_temp_c {
        line.push(format!("Body {t:.1} °C"));
    }
    if !line.is_empty() {
        note(ui, &line.join("  ·  "));
    }
}

/// A labelled bar for a 0-to-1 value that fills the width it is given, amber
/// below `warn` and red below `danger`. A missing value shows as "not
/// reported".
fn bar(ui: &mut Ui, label: &str, value: Option<f32>, warn: f32, danger: f32) {
    let w = ui.available_width();
    let label_w = (w * 0.36).clamp(56.0, 104.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let p = ui.painter();
    let mid = rect.center().y;
    p.text(
        Pos2::new(rect.left(), mid),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        theme::muted(),
    );
    let Some(v) = value else {
        p.text(
            Pos2::new(rect.left() + label_w, mid),
            egui::Align2::LEFT_CENTER,
            "not reported",
            FontId::proportional(11.0),
            theme::dim(),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{label} not reported"))
        });
        return;
    };
    let v = v.clamp(0.0, 1.0);
    let c = level_color(v, warn, danger);
    let pct = format!("{:.0} %", v * 100.0);
    p.text(
        Pos2::new(rect.right(), mid),
        egui::Align2::RIGHT_CENTER,
        &pct,
        FontId::new(13.0, theme::mono_bold()),
        c,
    );
    let gauge = Rect::from_min_max(
        Pos2::new(rect.left() + label_w, mid - 5.0),
        Pos2::new(rect.right() - 50.0, mid + 5.0),
    );
    // One bar, or segments in profiles that draw segmented gauges.
    if gauge.width() > 20.0 {
        widgets::fx::meter(p, gauge, v, c);
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::ProgressIndicator,
            true,
            format!("{label} {pct}"),
        )
    });
}

fn level_color(v: f32, warn: f32, danger: f32) -> Color32 {
    if v < danger {
        theme::hostile()
    } else if v < warn {
        theme::warning()
    } else {
        theme::success()
    }
}

/// Flashing lights blink about twice a second; asks for the frames to do it.
fn blink_on(ui: &Ui) -> bool {
    // With Settings > Appearance > Reduce motion, a flashing lamp stays lit.
    if theme::reduce_motion() {
        return true;
    }
    let t = ui.input(|i| i.time);
    ((t * 2.5) as i64) % 2 == 0
}

fn lamp(ui: &mut Ui, code: &str, name: &str, light: Light, blink: bool) {
    let (fill, ink, flashing) = match light {
        Light::Unknown => (theme::sunken(), theme::faint(), false),
        Light::Off => (theme::sunken(), theme::faint(), false),
        Light::Nominal => (theme::wash(), theme::muted(), false),
        Light::Minor { flashing } => (theme::warning().gamma_multiply(0.85), theme::bg(), flashing),
        Light::Major { flashing } => (theme::hostile(), theme::ink_strong(), flashing),
    };
    let (fill, ink) = if flashing && !blink {
        (theme::sunken(), theme::faint())
    } else {
        (fill, ink)
    };
    if flashing {
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(52.0, 26.0), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        3.0,
        fill,
        Stroke::new(1.0, theme::line()),
        StrokeKind::Inside,
    );
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        code,
        egui::FontId::new(11.0, theme::mono_bold()),
        ink,
    );
    let state = match light {
        Light::Unknown => "not reported",
        Light::Off => "off",
        Light::Nominal => "normal",
        Light::Minor { flashing: true } => "caution, flashing",
        Light::Minor { flashing: false } => "caution",
        Light::Major { flashing: true } => "warning, flashing",
        Light::Major { flashing: false } => "warning",
    };
    let resp = resp.on_hover_text(format!("{name}: {state}"));
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{name}: {state}"))
    });
}

fn duration(secs: f32) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

fn distance_m(m: f32) -> String {
    if m.abs() >= 10_000.0 {
        format!("{:.1} km", m / 1000.0)
    } else {
        format!("{m:.0} m")
    }
}

fn distance_km(km: f64) -> String {
    if km >= 1_000_000.0 {
        format!("{:.1} Gm", km / 1_000_000.0)
    } else if km >= 1000.0 {
        format!("{:.0} Mm", km / 1000.0)
    } else {
        format!("{km:.0} km")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_telemetry::{VehicleInfo, WeaponInfo};

    #[test]
    fn numbers_read_plainly() {
        assert_eq!(duration(75.4), "1m 15s");
        assert_eq!(duration(9.0), "9 s");
        assert_eq!(distance_m(120.4), "120 m");
        assert_eq!(distance_m(25_300.0), "25.3 km");
        assert_eq!(distance_km(950.0), "950 km");
        assert_eq!(distance_km(42_000.0), "42 Mm");
        assert_eq!(level_color(0.05, 0.5, 0.1), theme::hostile());
        assert_eq!(level_color(0.3, 0.5, 0.1), theme::warning());
        assert_eq!(level_color(0.9, 0.5, 0.1), theme::success());
    }

    #[test]
    fn no_cell_overlaps_another_or_leaves_the_page() {
        for w in [700.0, 959.0, 960.0, 1240.0, 2560.0] {
            for h in [300.0, 700.0, 1300.0] {
                {
                    let g = Grid::new(w, h);
                    let page = Rect::from_min_size(Pos2::ZERO, vec2(w, g.height)).expand(0.01);
                    let cells = g.cells();
                    for (i, a) in cells.iter().enumerate() {
                        assert!(page.contains_rect(*a), "{w}x{h} {a:?}");
                        assert!(a.width() > 80.0 && a.height() >= STRIP_H, "{w}x{h} {a:?}");
                        for b in &cells[i + 1..] {
                            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{a:?} {b:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_warning_light_shows_without_scrolling() {
        use egui_kittest::kittest::{NodeT, Queryable};
        for w in [700.0, 1240.0] {
            let s = ship_snapshot();
            let mut h = egui_kittest::Harness::builder()
                .with_size(vec2(w, 1000.0))
                .build_ui(move |ui| {
                    theme::apply(ui.ctx());
                    cockpit(ui, &s, &[], 700.0, 0);
                });
            h.run_steps(3);
            let strip = h.get_by_label("No alerts").rect().top();
            for (_, name) in LIGHT_NAMES {
                let lamp = h
                    .get_all_by_role(egui::Role::Image)
                    .find(|n| {
                        n.accesskit_node()
                            .label()
                            .is_some_and(|l| l.starts_with(&format!("{name}:")))
                    })
                    .unwrap_or_else(|| panic!("{name} at {w}"))
                    .rect();
                assert!(lamp.bottom() < strip - 15.0, "{name} at {w}: {lamp:?}");
            }
        }
    }

    #[test]
    fn a_normal_window_needs_no_scrolling() {
        // The window opens at 1280 x 820; the tabs and top bar take about 90.
        assert!(Grid::new(1240.0, 700.0).height <= 700.0);
        let room = 700.0 - ACTIONS_H - GAP;
        assert!(Grid::new(1240.0, room).height <= room);
    }

    fn ship_snapshot() -> Snapshot {
        let mut lights = [Light::Nominal; 10];
        lights[9] = Light::Major { flashing: true };
        Snapshot {
            game_state: "In the universe",
            places: vec!["Stanton".into(), "Hurston".into()],
            vehicle: Some(VehicleInfo {
                name: "Test Ship".into(),
                class_name: "TEST_Ship".into(),
                manufacturer: "Test Works".into(),
            }),
            ship: Some(ShipPanel {
                master_mode: Some("SCM"),
                master_spooled: true,
                shield_level: Some(0.6),
                shield_faces: vec![0.9, 0.05, 0.5, 0.5],
                health: Some(0.8),
                hydrogen_fuel: Some(0.12),
                speed: Some(180.0),
                lights: Some(lights),
                power: Some([true; 9]),
                ..Default::default()
            }),
            weapons: Some(WeaponsPanel {
                preset: Some("Guns".into()),
                weapons: vec![WeaponInfo {
                    name: "Test Repeater".into(),
                    powered: true,
                    ready: true,
                    in_preset: true,
                }],
                decoys: Some(8),
                noise: Some(0),
            }),
            contract: Some(ContractInfo {
                title: "Test contract".into(),
                objective: Some("Test objective".into()),
                objectives_completed: 1,
                objectives_total: 3,
                ends_at_ms: Some(125_000),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn the_ship_view_draws_every_part() {
        use egui_kittest::kittest::Queryable;
        let s = ship_snapshot();
        let mut h = egui_kittest::Harness::builder()
            .with_size(vec2(1000.0, 900.0))
            .build_ui(move |ui| {
                theme::apply(ui.ctx());
                cockpit(
                    ui,
                    &s,
                    &[gc_telemetry::AlertKind::IncomingMissile],
                    860.0,
                    0,
                );
            });
        h.run_steps(2);
        h.get_by_label("Test Ship");
        h.get_by_label("Hull 80 %");
        h.get_by_label("Shields: Front 90 %, Back 5 %, Left 50 %, Right 50 %");
        h.get_by_label("Incoming missile: warning, flashing");
        h.get_by_label("Test Repeater");
        h.get_by_label("Speed: 180 m/s");
        h.get_by_label("Incoming missile: use countermeasures");
        h.get_by_label("Boost not reported");
        h.get_by_label("Test contract");
        h.get_by_label("1 of 3 steps done");
        h.get_by_label("2m 05s left");
        h.get_by_label_contains("Stanton");
    }

    #[test]
    fn off_shows_the_way_to_settings() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::new_ui(|ui| {
            theme::apply(ui.ctx());
            not_connected(ui, &Status::Off);
        });
        h.run();
        h.get_by_label("Open Game telemetry settings");
        h.get_by_label("Cockpit is off");
    }

    /// Pictures of the tab in every look, for a person to check. Run with
    /// `cargo test -p gc-app --features pictures --lib -- --ignored cockpit_pictures`.
    #[cfg(feature = "pictures")]
    #[test]
    #[ignore = "writes pictures for a person to look at"]
    fn cockpit_pictures() {
        use gc_ui_kit::theme::{Look, Profile, BRIDGE_ACCENTS};
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/cockpit-pictures");
        std::fs::create_dir_all(&dir).unwrap();
        let vitals = Vitals {
            health: Some(1.0),
            oxygen: Some(0.92),
            hunger: Some(0.6),
            thirst: Some(0.28),
            body_temp_c: Some(36.9),
            heart_rate: 74.0,
            gravity: 1.0,
            outside_temp_c: Some(18.0),
            breathable: Some(true),
            ..Default::default()
        };
        let mut calm = ship_snapshot();
        calm.vitals = Some(vitals.clone());
        calm.server_fps = Some(29.0);
        calm.ping_ms = Some(85.0);
        calm.quantum = Some(QuantumInfo {
            state: "Travelling",
            destination: Some("Test Station".into()),
            eta_seconds: Some(75.0),
            remaining_km: Some(42_000.0),
        });
        if let Some(p) = calm.ship.as_mut() {
            p.kind = Some("Spaceship");
            p.shield_faces = vec![1.0, 0.9, 1.0, 0.45];
            p.shield_level = Some(0.84);
            p.health = Some(1.0);
            p.hydrogen_fuel = Some(0.78);
            p.quantum_fuel = Some(0.55);
            p.boost_reserves = Some(0.9);
            p.g_now = Some(1.6);
            p.g_peak = Some(4.2);
            p.radar_altitude = Some(1200.0);
            p.altitude = Some(1850.0);
            p.vertical_speed = Some(12.0);
            p.heading = Some(89.0);
            p.lights = Some([Light::Nominal; 10]);
        }
        let mut hurt = calm.clone();
        if let Some(p) = hurt.ship.as_mut() {
            p.health = Some(0.24);
            p.shield_faces = vec![0.3, 0.05, 0.6, 0.0];
            p.shield_level = Some(0.24);
            p.kind = Some("Ground");
        }
        let foot = Snapshot {
            vitals: Some(vitals),
            ..Default::default()
        };
        use gc_telemetry::AlertKind as A;
        let shots = [
            ("ship", calm.clone(), vec![], vec2(1256.0, 716.0)),
            (
                "hurt",
                hurt,
                vec![A::HullCritical, A::ShieldFaceDown],
                vec2(1256.0, 716.0),
            ),
            ("foot", foot.clone(), vec![], vec2(1256.0, 716.0)),
            ("narrow", calm, vec![], vec2(700.0, 840.0)),
            ("foot-narrow", foot, vec![], vec2(700.0, 840.0)),
        ];
        for profile in Profile::ALL {
            for (name, s, active, size) in shots.clone() {
                if profile != Profile::Hologram && name != "ship" {
                    continue;
                }
                theme::set_look(Look::new(profile, BRIDGE_ACCENTS[0].1));
                let hub = TelemetryHub::default();
                hub.set_actions(&crate::settings::ActionSettings {
                    enabled: true,
                    key_presses: true,
                    keys: [("v_lights", "l"), ("v_toggle_landing_system", "n")]
                        .map(|(a, k)| (a.to_string(), k.to_string()))
                        .into(),
                });
                let mut actions = ActionsPanel::new(hub);
                let mut page = cockpit_foot::FootPage::default();
                let mut themed = false;
                let mut h = egui_kittest::Harness::builder()
                    .with_size(size)
                    .renderer(gc_ui_kit::soft_render::SoftRenderer::new())
                    .build_ui(move |ui| {
                        if !themed {
                            theme::apply(ui.ctx());
                            themed = true;
                            return;
                        }
                        let rect = ui.max_rect();
                        widgets::fx::backdrop(ui.painter(), rect, 3.0);
                        let height = ui.available_height();
                        let room = if s.ship.is_some() {
                            ACTIONS_H + GAP
                        } else {
                            0.0
                        };
                        if s.ship.is_some() {
                            cockpit(ui, &s, &active, height - room, 0);
                            ui.add_space(GAP);
                            actions.show(ui);
                        } else {
                            let foot = cockpit_foot::Foot {
                                outfit: &cockpit_foot::tests::full(),
                                gear_error: None,
                                snap: Some(&s),
                                status: &Status::Off,
                                active: &active,
                                now_ms: cockpit_foot::tests::NOW,
                            };
                            page.show(ui, &foot, height);
                        }
                    });
                h.run_steps(3);
                let file = dir.join(format!("{name}-{}.png", profile.id()));
                h.render().unwrap().save(file).unwrap();
            }
        }
        theme::set_look(Look::default());
    }
}
