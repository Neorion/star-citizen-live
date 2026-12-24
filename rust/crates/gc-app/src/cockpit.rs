//! The Cockpit tab: what the game's own telemetry says about you and your
//! ship right now, on one screen.
//!
//! In a ship: master mode, shields by face, hull, fuel, boost, flight
//! numbers, the warning lights, power, weapons, countermeasures and quantum
//! travel. On foot: your vitals and the air around you. Both show where you
//! are and the alerts that hold now. Below, with telemetry on or off: where
//! you left your ships ([`gc_travel::ships`]).
//!
//! It reads the shared [`TelemetryHub`] and draws; it sends nothing to the
//! game or to anyone else. Only
//! your own data is shown (the game sends no one else's), and your player
//! handle and balance are never read.

use egui::{vec2, Color32, Pos2, RichText, Sense, Stroke, StrokeKind, Ui};
use gc_screen::{Action, Cx, Screen};
use gc_telemetry::{
    Light, ShipPanel, Snapshot, Status, Vitals, WeaponsPanel, LIGHT_NAMES, POWER_NAMES,
};
use gc_travel::ships::{self, ShipsHandle, ShipsPanel};
use gc_ui_kit::{theme, widgets};
use std::time::Duration;

use crate::telemetry_view::TelemetryHub;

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
}

impl CockpitScreen {
    pub fn new(hub: TelemetryHub, ships: ShipsHandle) -> Self {
        CockpitScreen {
            hub,
            ships,
            ships_panel: ShipsPanel::default(),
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
        let status = self.hub.status();
        let snap = match (&status, self.hub.snapshot()) {
            (Status::Connected { .. }, Some(s)) => s,
            _ => {
                if not_connected(ui, &status) {
                    cx.actions
                        .push(Action::Navigate(SETTINGS_ROUTE.to_string()));
                }
                if !matches!(status, Status::Off) {
                    // Notice when the game comes up.
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                // Works from the game log too, so it shows either way.
                ui.add_space(12.0);
                egui::ScrollArea::vertical()
                    .id_salt("gc-cockpit-ships")
                    .show(ui, |ui| self.ships(ui));
                return;
            }
        };
        ui.ctx().request_repaint_after(REFRESH);
        let active = self.hub.active_alerts();
        egui::ScrollArea::vertical()
            .id_salt("gc-cockpit")
            .show(ui, |ui| {
                cockpit(ui, &snap, &active);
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

fn cockpit(ui: &mut Ui, s: &Snapshot, active: &[gc_telemetry::AlertKind]) {
    header(ui, s);
    if !active.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for k in active {
                widgets::pill(ui, k.label(), crate::cockpit_alerts::color(k.severity()));
            }
        });
        ui.add_space(6.0);
    }
    match (&s.ship, s.is_piloting() || s.vehicle.is_some()) {
        (Some(ship), _) => {
            ship_view(ui, ship);
            if let Some(w) = &s.weapons {
                weapons_view(ui, w);
            }
        }
        (None, true) => {
            ui.label(
                RichText::new("In a ship, but the game sends no instruments for this seat.")
                    .color(theme::dim()),
            );
        }
        (None, false) => {}
    }
    if let Some(q) = &s.quantum {
        widgets::panel(ui, "Quantum travel", |ui| {
            ui.horizontal_wrapped(|ui| {
                widgets::stat_tile(ui, q.state, "state", Some(theme::accent_ink()));
                if let Some(d) = &q.destination {
                    widgets::stat_tile(ui, d, "to", None);
                }
                if let Some(e) = q.eta_seconds {
                    widgets::stat_tile(ui, &duration(e), "arrives in", None);
                }
                if let Some(km) = q.remaining_km {
                    widgets::stat_tile(ui, &distance_km(km), "left", None);
                }
            });
        });
        ui.add_space(6.0);
    }
    if let Some(v) = &s.vitals {
        vitals_view(ui, v, s.ship.is_none());
    }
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

fn ship_view(ui: &mut Ui, ship: &ShipPanel) {
    ui.horizontal_top(|ui| {
        widgets::panel(ui, "Shields", |ui| {
            shield_drawing(ui, &ship.shield_faces, ship.shield_level);
        });
        widgets::panel(ui, "Ship", |ui| {
            ui.set_min_width(260.0);
            bar(ui, "Hull", ship.health, 0.5, 0.3);
            bar(ui, "Shields", ship.shield_level, 0.5, 0.2);
            bar(ui, "Hydrogen fuel", ship.hydrogen_fuel, 0.3, 0.15);
            if ship.quantum_fuel.is_some() {
                bar(ui, "Quantum fuel", ship.quantum_fuel, 0.3, 0.15);
            }
            if ship.boost_reserves.is_some() {
                let danger = if ship.boost_critical { 1.1 } else { 0.1 };
                bar(ui, "Boost", ship.boost_reserves, 0.3, danger);
            }
        });
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if let Some(v) = ship.speed {
            widgets::stat_tile(ui, &format!("{v:.0} m/s"), "speed", None);
        }
        if let Some(g) = ship.g_now {
            let peak = ship
                .g_peak
                .map(|p| format!(" (peak {p:.1})"))
                .unwrap_or_default();
            let c = (g.abs() >= 7.0).then_some(theme::warning());
            widgets::stat_tile(ui, &format!("{g:.1} G{peak}"), "g-force", c);
        }
        if let Some(a) = ship.radar_altitude {
            let c = (a < 150.0 && ship.vertical_speed.is_some_and(|v| v < -25.0))
                .then_some(theme::hostile());
            widgets::stat_tile(ui, &distance_m(a), "above ground", c);
        }
        if let Some(a) = ship.altitude {
            widgets::stat_tile(ui, &distance_m(a), "above sea level", None);
        }
        if let Some(v) = ship.vertical_speed {
            widgets::stat_tile(ui, &format!("{v:+.0} m/s"), "climb", None);
        }
        if let Some(h) = ship.heading {
            widgets::stat_tile(
                ui,
                &format!("{:03.0}°", h.rem_euclid(360.0)),
                "heading",
                None,
            );
        }
    });
    if let Some(lights) = ship.lights {
        ui.add_space(6.0);
        widgets::panel(ui, "Warning lights", |ui| {
            let blink = blink_on(ui);
            ui.horizontal_wrapped(|ui| {
                for (i, (code, name)) in LIGHT_NAMES.iter().enumerate() {
                    lamp(ui, code, name, lights[i], blink);
                }
            });
        });
    }
    if let Some(power) = ship.power {
        ui.add_space(6.0);
        widgets::panel(ui, "Power", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (on, name) in power.iter().zip(POWER_NAMES) {
                    let c = if *on {
                        theme::success()
                    } else {
                        theme::faint()
                    };
                    let text = if *on {
                        name.to_string()
                    } else {
                        format!("{name} off")
                    };
                    widgets::pill(ui, &text, c);
                }
            });
        });
    }
    ui.add_space(6.0);
}

fn weapons_view(ui: &mut Ui, w: &WeaponsPanel) {
    let title = match &w.preset {
        Some(p) if !p.is_empty() => format!("Weapons: {p}"),
        _ => "Weapons".to_string(),
    };
    widgets::panel(ui, &title, |ui| {
        if w.decoys.is_some() || w.noise.is_some() {
            ui.horizontal(|ui| {
                if let Some(d) = w.decoys {
                    let c = (d == 0).then_some(theme::warning());
                    widgets::stat_tile(ui, &d.to_string(), "decoys", c);
                }
                if let Some(n) = w.noise {
                    let c = (n == 0).then_some(theme::warning());
                    widgets::stat_tile(ui, &n.to_string(), "noise", c);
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
                    ui.label(
                        RichText::new("not in this preset")
                            .small()
                            .color(theme::dim()),
                    );
                }
            });
        }
        if w.weapons.is_empty() {
            ui.label(RichText::new("No weapons reported for this seat.").color(theme::dim()));
        }
    });
    ui.add_space(6.0);
}

fn vitals_view(ui: &mut Ui, v: &Vitals, on_foot: bool) {
    widgets::panel(ui, "You", |ui| {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_min_width(260.0);
                bar(ui, "Health", v.health, 0.5, 0.3);
                bar(ui, "Oxygen", v.oxygen, 0.4, 0.25);
                if on_foot {
                    bar(ui, "Hunger", v.hunger, 0.3, 0.1);
                    bar(ui, "Thirst", v.thirst, 0.3, 0.1);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if v.heart_rate > 0.0 {
                    widgets::stat_tile(ui, &format!("{:.0} bpm", v.heart_rate), "heart rate", None);
                }
                if let Some(t) = v.body_temp_c {
                    widgets::stat_tile(ui, &format!("{t:.1} °C"), "body", None);
                }
                if let Some(t) = v.outside_temp_c {
                    widgets::stat_tile(ui, &format!("{t:.0} °C"), "outside", None);
                }
                match v.breathable {
                    Some(true) => {
                        widgets::stat_tile(ui, "yes", "breathable air", Some(theme::success()));
                    }
                    Some(false) => {
                        widgets::stat_tile(ui, "no", "breathable air", Some(theme::warning()));
                    }
                    None => {}
                }
                if let Some(r) = v.radiation.filter(|r| *r > 0.0) {
                    widgets::stat_tile(ui, &format!("{r:.1}"), "radiation", Some(theme::warning()));
                }
                if on_foot {
                    widgets::stat_tile(ui, &format!("{:.2} G", v.gravity), "gravity", None);
                }
            });
        });
    });
}

/// A labelled bar for a 0-to-1 value, amber below `warn` and red below
/// `danger`. A missing value shows as "not reported".
fn bar(ui: &mut Ui, label: &str, value: Option<f32>, warn: f32, danger: f32) {
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(110.0, 18.0),
            egui::Label::new(RichText::new(label).color(theme::muted())),
        );
        let Some(v) = value else {
            ui.label(RichText::new("not reported").small().color(theme::dim()));
            return;
        };
        let v = v.clamp(0.0, 1.0);
        let c = level_color(v, warn, danger);
        let (rect, resp) = ui.allocate_exact_size(vec2(150.0, 10.0), Sense::hover());
        // One bar, or segments in profiles that draw segmented gauges.
        widgets::fx::meter(ui.painter(), rect, v, c);
        let pct = format!("{:.0} %", v * 100.0);
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::ProgressIndicator,
                true,
                format!("{label} {pct}"),
            )
        });
        ui.label(RichText::new(pct).monospace().color(c));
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

/// Arcs around a dot: one ring for a bubble shield, halves for two faces,
/// quarters (front at the top) for four. Each arc is coloured by its level.
fn shield_drawing(ui: &mut Ui, faces: &[f32], level: Option<f32>) {
    let size = 150.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = size * 0.38;
    p.circle_filled(c, 7.0, theme::line_strong());
    let faces: Vec<f32> = if faces.is_empty() {
        level.into_iter().collect()
    } else {
        faces.to_vec()
    };
    if faces.is_empty() {
        p.circle_stroke(c, r, Stroke::new(1.0, theme::line()));
        p.text(
            c + vec2(0.0, r + 14.0),
            egui::Align2::CENTER_CENTER,
            "no shields reported",
            egui::FontId::proportional(11.0),
            theme::dim(),
        );
        return;
    }
    // Angles in degrees, 0 = up, clockwise; gaps of 8 degrees between faces.
    let spans: Vec<(f32, f32)> = match faces.len() {
        1 => vec![(0.0, 360.0)],
        2 => vec![(-86.0, 86.0), (94.0, 266.0)],
        _ => vec![(-41.0, 41.0), (139.0, 221.0), (229.0, 311.0), (49.0, 131.0)],
    };
    let mut info = Vec::new();
    for (i, v) in faces.iter().enumerate().take(spans.len()) {
        let (a0, a1) = spans[i];
        let v = v.clamp(0.0, 1.0);
        let col = level_color(v, 0.5, 0.1);
        let pts = arc(c, r, a0, a1);
        p.add(egui::Shape::line(
            pts.clone(),
            Stroke::new(3.0, theme::line()),
        ));
        // Thicker the fuller the face.
        p.add(egui::Shape::line(
            pts,
            Stroke::new(3.0 + 6.0 * v, col.gamma_multiply(0.35 + 0.65 * v)),
        ));
        let name = ShipPanel::face_name(faces.len(), i);
        let mid = (a0 + a1) / 2.0;
        let lp = polar(c, r + 18.0, mid);
        if faces.len() > 1 {
            p.text(
                lp,
                egui::Align2::CENTER_CENTER,
                format!("{:.0}", v * 100.0),
                egui::FontId::monospace(11.0),
                col,
            );
        }
        info.push(format!("{name} {:.0} %", v * 100.0));
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Image,
            true,
            format!("Shields: {}", info.join(", ")),
        )
    });
}

fn polar(c: Pos2, r: f32, deg: f32) -> Pos2 {
    let t = (deg - 90.0).to_radians();
    c + vec2(r * t.cos(), r * t.sin())
}

fn arc(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let steps = ((a1 - a0).abs() / 4.0).ceil().max(2.0) as usize;
    (0..=steps)
        .map(|i| polar(c, r, a0 + (a1 - a0) * i as f32 / steps as f32))
        .collect()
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
    fn arcs_start_at_the_top_and_turn_clockwise() {
        let c = Pos2::new(0.0, 0.0);
        let top = polar(c, 10.0, 0.0);
        let right = polar(c, 10.0, 90.0);
        assert!(top.x.abs() < 1e-4 && (top.y + 10.0).abs() < 1e-4);
        assert!((right.x - 10.0).abs() < 1e-4 && right.y.abs() < 1e-4);
        assert_eq!(arc(c, 10.0, 0.0, 90.0).len(), 24);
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
                cockpit(ui, &s, &[gc_telemetry::AlertKind::IncomingMissile]);
            });
        h.run_steps(2);
        h.get_by_label("Test Ship");
        h.get_by_label("Hull 80 %");
        h.get_by_label("Shields: Front 90 %, Back 5 %, Left 50 %, Right 50 %");
        h.get_by_label("Incoming missile: warning, flashing");
        h.get_by_label("Test Repeater");
        h.get_by_label_contains("Stanton");
    }

    #[test]
    fn on_foot_shows_vitals() {
        use egui_kittest::kittest::Queryable;
        let s = Snapshot {
            game_state: "In the universe",
            vitals: Some(Vitals {
                health: Some(0.25),
                oxygen: Some(1.0),
                hunger: Some(0.7),
                thirst: Some(0.7),
                heart_rate: 72.0,
                gravity: 1.0,
                breathable: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut h = egui_kittest::Harness::builder()
            .with_size(vec2(1000.0, 700.0))
            .build_ui(move |ui| {
                theme::apply(ui.ctx());
                cockpit(ui, &s, &[]);
            });
        h.run_steps(2);
        h.get_by_label("On foot");
        h.get_by_label("Health 25 %");
        h.get_by_label("Thirst 70 %");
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
}
