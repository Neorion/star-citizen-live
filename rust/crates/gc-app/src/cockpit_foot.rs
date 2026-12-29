//! The Cockpit's On Foot page: what you wear and carry, your body, the air
//! around you and the contract you track.
//!
//! What you wear comes from `Game.log` ([`gc_insights::gear`]), so it shows
//! with telemetry off or the game closed. The rest is the game's telemetry.
//! The figure (`figure3d.rs`) shows filled slots and their weight, not the
//! exact item; the list beside it names the item.

use egui::{vec2, Color32, Pos2, Rect, RichText, Sense, Ui};
use gc_insights::gear::{ago, item_name, Outfit, Slot, Weight};
use gc_telemetry::{AlertKind, Snapshot, Status, Vitals};
use gc_ui_kit::{theme, widgets};

use super::{
    cell, contract_cell, header, level_color, not_reported, note, quantum, strip, vitals, GAP,
    STRIP_H, WIDE,
};
use crate::figure3d::{floor_ring, Figure, Part, Stage, View};

/// The least the figure gets; a shorter window scrolls.
const MAIN_MIN_H: f32 = 430.0;

/// Kept between frames.
#[derive(Default)]
pub struct FootPage {
    stage: Stage,
    view: View,
    /// The row the pointer is on: its part lights up on the figure.
    pointed: Option<Slot>,
}

/// What the page shows.
pub struct Foot<'a> {
    pub outfit: &'a Outfit,
    pub gear_error: Option<String>,
    /// `None` while the game sends nothing; `status` then says why.
    pub snap: Option<&'a Snapshot>,
    pub status: &'a Status,
    pub active: &'a [AlertKind],
    /// UTC, in milliseconds.
    pub now_ms: i64,
}

/// What the player asked for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub settings: bool,
    /// Read the game logs again for the outfit.
    pub reread: bool,
    /// Back to the ship's instruments.
    pub flight: bool,
}

/// Where every cell goes, measured from (0, 0).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    height: f32,
    figure: Rect,
    gear: Rect,
    you: Rect,
    around: Rect,
    contract: Rect,
    strip: Rect,
}

impl Grid {
    fn new(w: f32, h: f32) -> Grid {
        let rect =
            |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(Pos2::new(x, y), vec2(w, h));
        let wide = w >= WIDE;
        let (figure, gear, you, around, contract, main);
        if wide {
            main = (h - STRIP_H - GAP).max(MAIN_MIN_H);
            let left = ((w - 2.0 * GAP) * 0.36).floor();
            let right = ((w - 2.0 * GAP) * 0.31).floor();
            let mid = w - left - right - 2.0 * GAP;
            let rx = left + mid + 2.0 * GAP;
            figure = rect(0.0, 0.0, left, main);
            gear = rect(left + GAP, 0.0, mid, main);
            let you_h = 150.0;
            let around_h = 146.0;
            you = rect(rx, 0.0, right, you_h);
            around = rect(rx, you_h + GAP, right, around_h);
            let y = you_h + around_h + 2.0 * GAP;
            contract = rect(rx, y, right, main - y);
        } else {
            let half = ((w - GAP) / 2.0).floor();
            let (x2, top, low) = (half + GAP, 440.0, 160.0);
            figure = rect(0.0, 0.0, half, top);
            gear = rect(x2, 0.0, w - x2, top);
            you = rect(0.0, top + GAP, half, low);
            around = rect(x2, top + GAP, w - x2, low);
            contract = rect(0.0, top + low + 2.0 * GAP, w, 130.0);
            main = top + low + 130.0 + 2.0 * GAP;
        }
        Grid {
            height: main + GAP + STRIP_H,
            figure,
            gear,
            you,
            around,
            contract,
            strip: rect(0.0, main + GAP, w, STRIP_H),
        }
    }
}

/// How far heavier plates stand out from the body, in metres.
fn bulk(class: &str) -> f32 {
    match Weight::of(class) {
        Some(Weight::Heavy) => 0.006,
        Some(Weight::Medium) => 0.003,
        Some(Weight::Light) | None => 0.0,
    }
}

/// The figure for an outfit. `pointed` lights that slot's part.
fn figure(o: &Outfit, pointed: Option<Slot>) -> Figure {
    let mut f = Figure::default();
    f.parts[Part::Undersuit as usize].shown = true;
    f.parts[Part::Head as usize].shown = o.get(Slot::Helmet).is_none();
    // A gun hangs where the back ends: backpack, back plate or body.
    let (pack, plate) = (o.get(Slot::Backpack), o.get(Slot::Torso));
    let forward = match (pack.is_some(), plate.is_some()) {
        (true, _) => 0.0,
        (false, true) => 0.10,
        (false, false) => 0.15,
    };
    for (slot, part) in [
        (Slot::Undersuit, Part::Undersuit),
        (Slot::Helmet, Part::Helmet),
        (Slot::Helmet, Part::Visor),
        (Slot::Torso, Part::Torso),
        (Slot::Arms, Part::Arms),
        (Slot::Legs, Part::Legs),
        (Slot::Backpack, Part::Backpack),
        (Slot::LongGun1, Part::LongGun1),
        (Slot::LongGun2, Part::LongGun2),
        (Slot::Sidearm, Part::Sidearm),
        (Slot::Tool1, Part::Tool),
        (Slot::Tool2, Part::Tool),
    ] {
        let look = &mut f.parts[part as usize];
        if let Some(i) = o.get(slot) {
            // Taken in hand, it is not on the back or hip.
            look.shown |= !o.in_hand(slot);
            look.bulk = if part == Part::Visor {
                0.0
            } else {
                bulk(&i.class)
            };
        }
        if matches!(part, Part::LongGun1 | Part::LongGun2) {
            // The second one hangs behind the first, so they don't cross.
            look.forward = forward - if part == Part::LongGun2 { 0.045 } else { 0.0 };
        }
        look.lit |= pointed == Some(slot);
    }
    f
}

/// The figure in words, for screen readers.
fn figure_label(o: &Outfit) -> String {
    let worn: Vec<&str> = Slot::WORN
        .into_iter()
        .filter(|s| o.get(*s).is_some())
        .map(Slot::label)
        .collect();
    if worn.is_empty() {
        "Figure: no armour known".to_string()
    } else {
        format!("Figure wearing: {}", worn.join(", "))
    }
}

impl FootPage {
    /// Draws the page, `height` tall when it fits.
    pub fn show(&mut self, ui: &mut Ui, f: &Foot<'_>, height: f32) -> Asked {
        let mut asked = Asked::default();
        let grid = Grid::new(ui.available_width(), height);
        let size = vec2(ui.available_width(), grid.height);
        let (page, _) = ui.allocate_exact_size(size, Sense::hover());
        let at = |r: Rect| r.translate(page.min.to_vec2());

        // The list first: the row under the pointer lights the figure.
        let mut pointed = None;
        cell(ui, at(grid.gear), "What you have on", &mut |ui| {
            gear_cell(ui, f, &mut pointed, &mut asked.reread);
        });
        if pointed != self.pointed {
            self.pointed = pointed;
            ui.ctx().request_repaint();
        }

        let r = at(grid.figure);
        cell(ui, r, "On foot", &mut |ui| {
            if let Some(s) = f.snap {
                header(ui, s);
                if s.ship.is_none() && (s.is_piloting() || s.vehicle.is_some()) {
                    note(
                        ui,
                        "In a ship, but the game sends no instruments for this seat.",
                    );
                }
            }
            if let Some(e) = self.stage.error() {
                note(ui, &format!("The 3D figure can't be drawn here: {e}."));
            }
            let (_, box_) = ui.allocate_space(ui.available_size());
            let health = f.snap.and_then(|s| s.vitals.as_ref()?.health);
            let c = health.map_or(theme::line(), |h| level_color(h, 0.5, 0.3));
            floor_ring(ui.painter(), box_, &self.view, health, c);
            let fig = figure(f.outfit, self.pointed);
            let label = figure_label(f.outfit);
            self.stage.show(ui, box_, &fig, &mut self.view, &label);
        });
        if f.snap.is_some_and(|s| s.ship.is_some()) {
            asked.flight = corner_button(ui, r, "Back to flight");
        }

        cell(ui, at(grid.you), "You", &mut |ui| match f.snap {
            Some(s) => match &s.vitals {
                Some(v) => vitals(ui, v),
                None => not_reported(ui),
            },
            None => {
                note(ui, "Health, oxygen, hunger and thirst come from the game.");
                note(ui, &format!("Game telemetry: {}", f.status.line()));
                ui.add_space(4.0);
                if widgets::secondary_button(ui, "Game telemetry settings").clicked() {
                    asked.settings = true;
                }
            }
        });
        cell(ui, at(grid.around), "Around you", &mut |ui| {
            match f.snap.and_then(|s| s.vitals.as_ref()) {
                Some(v) => surroundings(ui, v),
                None => not_reported(ui),
            }
            if let Some(q) = f.snap.and_then(|s| s.quantum.as_ref()) {
                ui.add_space(6.0);
                quantum(ui, q);
            }
        });
        cell(
            ui,
            at(grid.contract),
            "Tracked contract",
            &mut |ui| match f.snap {
                Some(s) => contract_cell(ui, s.contract.as_ref(), f.now_ms),
                None => not_reported(ui),
            },
        );
        if let Some(s) = f.snap {
            strip(ui, at(grid.strip), s, f.active);
        }
        asked
    }
}

/// A small button in the top right corner of a cell.
pub(super) fn corner_button(ui: &mut Ui, cell: Rect, text: &str) -> bool {
    let size = vec2(110.0, 22.0);
    let rect = Rect::from_min_size(cell.right_top() + vec2(-size.x - 8.0, 5.0), size);
    let b = egui::Button::new(RichText::new(text).small().color(theme::accent_ink()))
        .fill(theme::controls())
        .stroke(theme::hairline());
    ui.put(rect, b).clicked()
}

fn gear_cell(ui: &mut Ui, f: &Foot<'_>, pointed: &mut Option<Slot>, reread: &mut bool) {
    let o = f.outfit;
    if o.is_empty() {
        ui.label(
            RichText::new("Nothing read yet. The game log lists your gear each time you spawn.")
                .color(theme::dim()),
        );
        ui.add_space(4.0);
        *reread = widgets::secondary_button(ui, "Read the game logs again").clicked();
        return;
    }
    for s in Slot::WORN {
        row(ui, o, s, f.now_ms, pointed);
    }
    ui.add_space(8.0);
    widgets::section_label(ui, "What you carry");
    let mut any = false;
    for s in Slot::CARRIED {
        if o.get(s).is_some() {
            row(ui, o, s, f.now_ms, pointed);
            any = true;
        }
    }
    if !any {
        ui.label(RichText::new("Nothing").color(theme::dim()));
    }
    let supplies: Vec<String> = o
        .supplies()
        .iter()
        .map(|(name, n)| format!("{name} {n}"))
        .collect();
    if !supplies.is_empty() {
        ui.add_space(4.0);
        note(ui, &format!("When last listed: {}", supplies.join("  ·  ")));
    }
    ui.add_space(6.0);
    if let Some(at) = o.last_seen() {
        note(
            ui,
            &format!(
                "From the game log, {}. It does not say when you drop, sell or use something, \
                 so that can stay here until you next spawn.",
                ago(at, f.now_ms)
            ),
        );
    }
    if let Some(e) = &f.gear_error {
        ui.colored_label(theme::hostile(), e);
    }
}

fn weight_color(w: Weight) -> Color32 {
    match w {
        Weight::Light => theme::muted(),
        Weight::Medium => theme::accent_ink(),
        Weight::Heavy => theme::ink_strong(),
    }
}

/// One slot: its name, the item, and its weight or "in hand" on the right.
fn row(ui: &mut Ui, o: &Outfit, s: Slot, now_ms: i64, pointed: &mut Option<Slot>) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
    let item = o.get(s);
    if resp.hovered() && item.is_some() {
        *pointed = Some(s);
        ui.painter().rect_filled(rect, 3.0, theme::wash_hover());
    }
    let p = ui.painter();
    let mid = rect.center().y;
    let text = |x: f32, align, t: &str, size: f32, c| {
        let font = egui::FontId::proportional(size);
        p.text(Pos2::new(x, mid), align, t, font, c)
    };
    let left = egui::Align2::LEFT_CENTER;
    text(rect.left() + 4.0, left, s.label(), 12.5, theme::muted());
    let x = rect.left() + 88.0;
    let Some(item) = item else {
        text(x, left, "none", 13.0, theme::dim());
        let said = format!("{}: none", s.label());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
        return;
    };
    let tag = if o.in_hand(s) {
        Some(("in hand", theme::success()))
    } else {
        Weight::of(&item.class).map(|w| (w.label(), weight_color(w)))
    };
    let mut right = rect.right() - 4.0;
    if let Some((t, c)) = tag {
        right = text(right, egui::Align2::RIGHT_CENTER, t, 12.0, c).left() - 8.0;
    }
    let name = item_name(&item.class);
    // One line, cut with "…" where the column is narrow.
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.clone(),
        egui::FontId::proportional(13.5),
        theme::ink_strong(),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(20.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let y = mid - galley.size().y / 2.0;
    ui.painter()
        .galley(Pos2::new(x, y), galley, theme::ink_strong());
    let said = match tag {
        Some((t, _)) => format!("{}: {name}, {t}", s.label()),
        None => format!("{}: {name}", s.label()),
    };
    let resp = resp.on_hover_text(format!(
        "{name}\nThe game's name: {}\nLast seen {}",
        item.class,
        ago(&item.at, now_ms)
    ));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
}

fn surroundings(ui: &mut Ui, v: &Vitals) {
    let mut tiles: Vec<(String, &str, Option<Color32>)> = Vec::new();
    match v.breathable {
        Some(true) => tiles.push(("Yes".into(), "breathable", Some(theme::success()))),
        Some(false) => tiles.push(("No".into(), "breathable", Some(theme::warning()))),
        None => {}
    }
    if let Some(t) = v.outside_temp_c {
        tiles.push((format!("{t:.0} °C"), "outside", None));
    }
    tiles.push((format!("{:.2} atm", v.pressure_atm), "pressure", None));
    tiles.push((format!("{:.2} G", v.gravity), "gravity", None));
    if let Some(r) = v.radiation {
        let c = (r > 0.0).then_some(theme::warning());
        tiles.push((format!("{r:.1}"), "radiation", c));
    }
    // Three across, all the same size.
    let w = ((ui.available_width() - 2.0 * 6.0) / 3.0).floor();
    egui::Grid::new("gc-foot-around")
        .spacing(vec2(6.0, 6.0))
        .show(ui, |ui| {
            for (i, (value, label, c)) in tiles.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
                let p = ui.painter();
                p.rect_filled(r, 3.0, theme::sunken());
                p.text(
                    r.center_top() + vec2(0.0, 5.0),
                    egui::Align2::CENTER_TOP,
                    value,
                    egui::FontId::new(16.0, theme::mono_bold()),
                    c.unwrap_or(theme::ink_strong()),
                );
                p.text(
                    r.center_bottom() - vec2(0.0, 4.0),
                    egui::Align2::CENTER_BOTTOM,
                    label,
                    egui::FontId::proportional(11.0),
                    theme::muted(),
                );
                let said = format!("{label} {value}");
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, true, said.clone())
                });
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    /// A made-up outfit, through the same file format the app saves.
    pub fn outfit(items: &[(Slot, &str)]) -> Outfit {
        let items: serde_json::Map<String, serde_json::Value> = items
            .iter()
            .map(|(s, class)| {
                let item = serde_json::json!({"class": class, "at": "2026-01-02T10:00:00.000Z"});
                (s.port().to_string(), item)
            })
            .collect();
        serde_json::from_value(serde_json::json!({ "items": items })).unwrap()
    }

    pub fn full() -> Outfit {
        outfit(&[
            (Slot::Helmet, "qrt_utility_heavy_helmet_01_04_01"),
            (Slot::Torso, "qrt_utility_heavy_core_01_04_01"),
            (Slot::Arms, "qrt_utility_medium_arms_01_04_01"),
            (Slot::Legs, "qrt_utility_light_legs_01_04_01"),
            (Slot::Backpack, "qrt_utility_heavy_backpack_01_05_01"),
            (Slot::Undersuit, "rsi_odyssey_undersuit_01_01_01"),
            (Slot::LongGun1, "volt_rifle_energy_01"),
            (Slot::LongGun2, "grin_tractor_01"),
            (Slot::Sidearm, "crlf_medgun_01"),
            (Slot::Tool1, "grin_multitool_01"),
        ])
    }

    /// 2 h after [`outfit`]'s time.
    pub const NOW: i64 = 1_767_355_200_000;

    fn shown(f: &Figure, p: Part) -> bool {
        f.parts[p as usize].shown
    }

    #[test]
    fn the_figure_shows_what_is_worn_and_nothing_else() {
        let f = figure(&full(), None);
        assert!(!shown(&f, Part::Head) && shown(&f, Part::Helmet) && shown(&f, Part::Visor));
        assert!(shown(&f, Part::LongGun1) && shown(&f, Part::Tool));
        let bulk = |p: Part| f.parts[p as usize].bulk;
        assert!(bulk(Part::Torso) > bulk(Part::Arms) && bulk(Part::Arms) > bulk(Part::Legs));

        let f = figure(&outfit(&[(Slot::Undersuit, "x_undersuit_01")]), None);
        assert!(shown(&f, Part::Undersuit) && shown(&f, Part::Head));
        assert_eq!(f.parts.iter().filter(|p| p.shown).count(), 2);
    }

    #[test]
    fn a_gun_in_the_hand_leaves_the_back() {
        let gun = "volt_rifle_energy_01";
        let o = outfit(&[(Slot::LongGun1, gun), (Slot::RightHand, gun)]);
        assert!(!shown(&figure(&o, None), Part::LongGun1));
    }

    #[test]
    fn pointing_at_the_helmet_lights_helmet_and_visor_only() {
        let f = figure(&full(), Some(Slot::Helmet));
        let lit: Vec<usize> = (0..f.parts.len()).filter(|i| f.parts[*i].lit).collect();
        assert_eq!(lit, [Part::Helmet as usize, Part::Visor as usize]);
    }

    #[test]
    fn no_cell_overlaps_another_or_leaves_the_page() {
        for w in [700.0, 959.0, 960.0, 1240.0, 2560.0] {
            for h in [300.0, 700.0, 1300.0] {
                let g = Grid::new(w, h);
                let page = Rect::from_min_size(Pos2::ZERO, vec2(w, g.height)).expand(0.01);
                let cells = [g.figure, g.gear, g.you, g.around, g.contract, g.strip];
                for (i, a) in cells.iter().enumerate() {
                    assert!(page.contains_rect(*a), "{w}x{h} {a:?}");
                    assert!(a.width() > 200.0 && a.height() >= STRIP_H, "{w}x{h} {a:?}");
                    for b in &cells[i + 1..] {
                        assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{a:?} {b:?}");
                    }
                }
            }
        }
        // The window opens at 1280 x 820; tabs and top bar take about 90.
        assert!(Grid::new(1240.0, 700.0).height <= 700.0);
    }

    fn harness(
        o: Outfit,
        snap: Option<Snapshot>,
    ) -> egui_kittest::Harness<'static, (FootPage, Asked)> {
        egui_kittest::Harness::builder()
            .with_size(vec2(1240.0, 720.0))
            .build_ui_state(
                move |ui, (page, asked): &mut (FootPage, Asked)| {
                    theme::apply(ui.ctx());
                    let f = Foot {
                        outfit: &o,
                        gear_error: None,
                        snap: snap.as_ref(),
                        status: &Status::Off,
                        active: &[],
                        now_ms: NOW,
                    };
                    let a = page.show(ui, &f, 700.0);
                    asked.settings |= a.settings;
                    asked.reread |= a.reread;
                    asked.flight |= a.flight;
                },
                (FootPage::default(), Asked::default()),
            )
    }

    #[test]
    fn gear_shows_with_telemetry_off() {
        let mut h = harness(full(), None);
        h.run_steps(2);
        h.get_by_label("Helmet: Quirinus Tech utility helmet, Heavy");
        h.get_by_label("Legs: Quirinus Tech utility legs, Light");
        h.get_by_label("Long gun 1: VOLT energy rifle");
        h.get_by_label("Figure wearing: Helmet, Torso, Arms, Legs, Backpack, Undersuit");
        h.get_by_label_contains("From the game log, 2 h ago");
        h.get_by_label("Game telemetry settings").click();
        h.run_steps(2);
        assert!(h.state().1.settings);
    }

    #[test]
    fn an_empty_page_offers_to_read_the_logs() {
        let mut h = harness(Outfit::default(), None);
        h.run_steps(2);
        h.get_by_label("Read the game logs again").click();
        h.run_steps(2);
        assert!(h.state().1.reread && !h.state().1.flight);
    }

    #[test]
    fn pointing_at_a_row_lights_it() {
        let mut h = harness(full(), None);
        h.run_steps(2);
        h.get_by_label("Torso: Quirinus Tech utility core, Heavy")
            .hover();
        h.run_steps(3);
        assert_eq!(h.state().0.pointed, Some(Slot::Torso));
    }

    #[test]
    fn with_telemetry_it_shows_the_body_and_the_air() {
        let snap = Snapshot {
            game_state: "In the universe",
            vitals: Some(Vitals {
                health: Some(0.25),
                thirst: Some(0.7),
                gravity: 1.0,
                pressure_atm: 0.98,
                breathable: Some(false),
                radiation: Some(0.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut h = harness(full(), Some(snap));
        h.run_steps(2);
        h.get_by_label("Health 25 %");
        h.get_by_label("Thirst 70 %");
        h.get_by_label("breathable No");
        h.get_by_label("pressure 0.98 atm");
        h.get_by_label("No alerts");
        assert!(h.query_by_label("Back to flight").is_none());
    }
}
