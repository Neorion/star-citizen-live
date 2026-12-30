//! The Cockpit's On Foot page: what you wear and carry, your body, the air
//! around you, what just happened and the contract you track.
//!
//! What you wear comes from `Game.log` ([`gc_insights::gear`]), so it shows
//! with telemetry off or the game closed. The rest is the game's telemetry.
//! The figure (`figure3d.rs`) shows filled slots and their weight, not the
//! exact item; the boxes beside it name the item. Drawn with the Cockpit's
//! own kit (`cockpit_look.rs`).

use egui::{pos2, vec2, Align2, Color32, Rect, RichText, Sense, Stroke, Ui};
use gc_insights::gear::{ago, item_name, Outfit, Slot, Weight};
use gc_telemetry::{AlertKind, ContractInfo, Event, Severity, Snapshot, Status, Vitals};
use gc_travel::ships::{place_text, Fate, ShipSpot};
use gc_ui_kit::theme;
use std::time::{Duration, Instant};

use super::cockpit_look::{self as look, caps, plain, px, strong, Dial, Icon, Tile};
use super::{advice, duration, level_color, net_words, GAP, STRIP_H, WIDE};
use crate::figure3d::{floor_ring, Figure, Part, Stage, View};

/// The page the sizes here are drawn for. A larger one grows them all.
const DESIGN: egui::Vec2 = vec2(1216.0, 700.0);
/// The least the main rows get; a shorter window scrolls.
const MAIN_MIN_H: f32 = 520.0;
/// The personal panel's lines above and below the figure.
const PLACE_H: f32 = 24.0;
const BODY_H: f32 = 74.0;
const LOG_H: f32 = 20.0;

/// Kept between frames.
#[derive(Default)]
pub struct FootPage {
    stage: Stage,
    view: View,
    /// The box the pointer is on: its part lights up on the figure.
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
    /// What just happened, newest first.
    pub events: &'a [Event],
    /// Where you left your ships, newest first.
    pub ships: &'a [ShipSpot],
    /// UTC, in milliseconds.
    pub now_ms: i64,
}

impl Foot<'_> {
    fn vitals(&self) -> Option<&Vitals> {
        self.snap?.vitals.as_ref()
    }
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

/// Where every panel goes, measured from (0, 0).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    height: f32,
    personal: Rect,
    /// Five across, two down: your body, then the air around you.
    tiles: [Rect; 10],
    status: Rect,
    events: Rect,
    contract: Rect,
    ships: Rect,
    strip: Rect,
}

impl Grid {
    fn new(w: f32, h: f32) -> Grid {
        let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
        let tiles = |x: f32, y: f32, w: f32, h: f32| -> [Rect; 10] {
            let tw = ((w - 4.0 * GAP) / 5.0).floor();
            std::array::from_fn(|i| {
                let (col, row) = ((i % 5) as f32, (i / 5) as f32);
                // The last one takes what rounding left.
                let tw = if i % 5 == 4 { w - 4.0 * (tw + GAP) } else { tw };
                let left = x + col * (((w - 4.0 * GAP) / 5.0).floor() + GAP);
                rect(left, y + row * (h + GAP), tw, h)
            })
        };
        let (personal, ten, status, events, contract, ships, main);
        if w >= WIDE {
            main = (h - STRIP_H - GAP).max(MAIN_MIN_H);
            let left = ((w - GAP) * 0.425).floor();
            let (x, right) = (left + GAP, w - left - GAP);
            let th = (main * 0.15).clamp(88.0, 128.0).floor();
            personal = rect(0.0, 0.0, left, main);
            ten = tiles(x, 0.0, right, th);
            let y = 2.0 * (th + GAP);
            let low = main - y;
            let mid = ((right - GAP) * 0.54).floor();
            let sh = (low * 0.44).clamp(140.0, 230.0).floor();
            status = rect(x, y, mid, sh);
            events = rect(x, y + sh + GAP, mid, low - sh - GAP);
            let (x, w) = (x + mid + GAP, right - mid - GAP);
            let ch = (low * 0.56).floor().max(210.0);
            contract = rect(x, y, w, ch);
            ships = rect(x, y + ch + GAP, w, low - ch - GAP);
        } else {
            let (top, th, low) = (500.0, 92.0, 240.0);
            let half = ((w - GAP) / 2.0).floor();
            personal = rect(0.0, 0.0, w, top);
            ten = tiles(0.0, top + GAP, w, th);
            let y = top + GAP + 2.0 * (th + GAP);
            status = rect(0.0, y, half, low);
            events = rect(0.0, y + low + GAP, half, low);
            contract = rect(half + GAP, y, w - half - GAP, low);
            ships = rect(half + GAP, y + low + GAP, w - half - GAP, low);
            main = y + 2.0 * low + GAP;
        }
        Grid {
            height: main + GAP + STRIP_H,
            personal,
            tiles: ten,
            status,
            events,
            contract,
            ships,
            strip: rect(0.0, main + GAP, w, STRIP_H),
        }
    }

    /// The same page `k` times as large, on whole points so lines stay sharp.
    fn scaled(self, k: f32) -> Grid {
        let big = |r: Rect| Rect::from_min_max((r.min * k).round(), (r.max * k).round());
        Grid {
            height: (self.height * k).round(),
            personal: big(self.personal),
            tiles: self.tiles.map(big),
            status: big(self.status),
            events: big(self.events),
            contract: big(self.contract),
            ships: big(self.ships),
            strip: big(self.strip),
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
        let w = ui.available_width();
        // Everything on the page is drawn `k` times as large as designed.
        let k = look::growth(vec2(w, height), DESIGN);
        let _k = look::Scaled::new(k);
        let grid = Grid::new(w / k, height / k).scaled(k);
        let size = vec2(w, grid.height);
        let (page, _) = ui.allocate_exact_size(size, Sense::hover());
        let at = |r: Rect| r.translate(page.min.to_vec2());
        // Panels place their own parts. Drawn in a child, they can't move
        // where the tab puts what comes below the page.
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(page));

        self.personal(ui, at(grid.personal), f, &mut asked);
        for (r, t) in grid.tiles.iter().zip(tiles(f)) {
            look::tile(ui, at(*r), &t);
        }
        asked.settings = status(ui, at(grid.status), f);
        events(ui, at(grid.events), f);
        contract(ui, at(grid.contract), f);
        ships(ui, at(grid.ships), f);

        let r = at(grid.strip);
        look::panel(ui.painter(), r);
        match f.snap {
            Some(s) => strip(ui, r, s, f.active),
            None => {
                let line = format!("Game telemetry: {}", f.status.line());
                let t = plain(14.0, theme::muted());
                let left = r.left_center() + vec2(px(14.0), 0.0);
                let room = (r.width() - px(28.0), 1);
                let said = look::text_in(ui.painter(), left, Align2::LEFT_CENTER, &line, t, room);
                look::label(ui, said, &line);
            }
        }
        asked
    }

    /// The figure between what you wear and what you carry, and your heart.
    fn personal(&mut self, ui: &mut Ui, r: Rect, f: &Foot<'_>, asked: &mut Asked) {
        look::panel(ui.painter(), r);
        let in_ship = f.snap.is_some_and(|s| s.ship.is_some());
        let doing = f
            .snap
            .and_then(|s| s.vehicle.as_ref().map(|v| v.name.as_str()).or(s.locomotion))
            .unwrap_or_default();
        let right = if in_ship { "" } else { doing };
        let accent = theme::accent_ink();
        let inner = look::title(ui, r, Icon::Person, "On foot", right, accent);
        if in_ship {
            asked.flight = corner_button(ui, r, "Back to flight");
        }
        place_line(ui, inner, f);

        let foot = Rect::from_min_max(pos2(inner.left(), inner.bottom() - px(BODY_H)), inner.max);
        body_line(ui, foot, f.vitals());
        let log = Rect::from_min_max(
            pos2(inner.left(), foot.top() - px(LOG_H)),
            pos2(inner.right(), foot.top()),
        );
        let mid = Rect::from_min_max(
            pos2(inner.left(), inner.top() + px(PLACE_H)),
            pos2(inner.right(), log.top() - px(4.0)),
        );
        if let Some(e) = &f.gear_error {
            line_in(ui, log, e, theme::hostile());
        } else {
            log_line(ui, log, f);
        }

        // The boxes first: the one under the pointer lights the figure.
        let mut pointed = None;
        let col = (mid.width() * 0.26).clamp(px(108.0), px(210.0)).floor();
        let boxes = |x: f32, n: usize, i: usize| {
            let h = ((mid.height() - px(5.0) * (n - 1) as f32) / n as f32).floor();
            Rect::from_min_size(pos2(x, mid.top() + i as f32 * (h + px(5.0))), vec2(col, h))
        };
        let worn = Slot::WORN;
        for (i, s) in worn.into_iter().enumerate() {
            let r = boxes(mid.left(), worn.len(), i);
            gear_box(ui, r, f, s, s.label(), &mut pointed);
        }
        let held = match (f.outfit.get(Slot::RightHand), f.outfit.get(Slot::LeftHand)) {
            (None, Some(_)) => Slot::LeftHand,
            _ => Slot::RightHand,
        };
        let carried = [
            (held, "In hand"),
            (Slot::LongGun1, Slot::LongGun1.label()),
            (Slot::LongGun2, Slot::LongGun2.label()),
            (Slot::Sidearm, Slot::Sidearm.label()),
            (Slot::Tool1, Slot::Tool1.label()),
            (Slot::Tool2, Slot::Tool2.label()),
        ];
        for (i, (s, name)) in carried.into_iter().enumerate() {
            let r = boxes(mid.right() - col, carried.len(), i);
            gear_box(ui, r, f, s, name, &mut pointed);
        }
        if pointed != self.pointed {
            self.pointed = pointed;
            ui.ctx().request_repaint();
        }

        let stage = Rect::from_min_max(
            pos2(mid.left() + col + px(4.0), mid.top()),
            pos2(mid.right() - col - px(4.0), mid.bottom()),
        );
        let health = f.vitals().and_then(|v| v.health);
        let c = health.map_or(accent, |h| level_color(h, 0.5, 0.3));
        let time = moving(ui);
        floor_ring(ui.painter(), stage, &self.view, health, c, time);
        let fig = figure(f.outfit, self.pointed);
        let label = figure_label(f.outfit);
        self.stage.show(ui, stage, &fig, &mut self.view, &label);

        if let Some(e) = self.stage.error() {
            let said = format!("The 3D figure can't be drawn here: {e}.");
            line_in(ui, stage.shrink(px(6.0)), &said, theme::warning());
        }
        if f.outfit.is_empty() {
            // Over the figure's feet, which wears nothing yet.
            let w = stage.width().min(px(210.0));
            let r = Rect::from_center_size(
                stage.center_bottom() - vec2(0.0, px(44.0)),
                vec2(w, px(80.0)),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("The game log lists your gear each time you spawn.")
                            .font(plain(13.0, theme::muted()).font())
                            .color(theme::muted()),
                    );
                    asked.reread = look::button(ui, "Read the game logs again").clicked();
                });
            });
        }
    }
}

/// Seconds for things that move, or 0 when they should hold still. Asks for
/// the next frame while they move.
fn moving(ui: &Ui) -> f64 {
    if !theme::motion() {
        return 0.0;
    }
    ui.ctx().request_repaint_after(Duration::from_millis(33));
    ui.input(|i| i.time)
}

/// A small button in the top right corner of a cell.
pub(super) fn corner_button(ui: &mut Ui, cell: Rect, text: &str) -> bool {
    let small = egui::TextStyle::Small.resolve(ui.style()).size * look::scale();
    let size = vec2(px(110.0), px(22.0));
    let rect = Rect::from_min_size(cell.right_top() + vec2(-size.x - px(8.0), px(5.0)), size);
    let b = egui::Button::new(RichText::new(text).size(small).color(theme::accent_ink()))
        .fill(theme::controls())
        .stroke(theme::hairline());
    ui.put(rect, b).clicked()
}

/// The bottom line: what needs you now, and how the connection does.
fn strip(ui: &mut Ui, r: Rect, s: &Snapshot, active: &[AlertKind]) {
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let y = r.center().y;
    let net = net_words(s);
    let t = plain(14.0, theme::muted());
    let end = pos2(r.right() - px(14.0), y);
    let n = look::text(&p, end, Align2::RIGHT_CENTER, &net, t);
    if !net.is_empty() {
        look::label(ui, n, &net);
    }
    let mut x = r.left() + px(14.0);
    let left = Align2::LEFT_CENTER;
    if active.is_empty() {
        let said = look::text(&p, pos2(x, y), left, "No alerts", t);
        look::label(ui, said, "No alerts");
    }
    // The connection stays readable; alerts beyond it are cut.
    let p = p.with_clip_rect(r.with_max_x(n.left() - px(10.0)).intersect(p.clip_rect()));
    for k in active {
        let c = crate::cockpit_alerts::color(k.severity());
        let back = p.add(egui::Shape::Noop);
        let words = advice(*k);
        let at = pos2(x + px(9.0), y);
        let said = look::text(&p, at, left, &words.to_uppercase(), caps(11.5, c));
        let tag = said.expand2(vec2(px(9.0), px(4.0)));
        let line = Stroke::new(px(1.0), c);
        let fill = theme::lerp(look::fill(), c, 0.16);
        let shape = egui::epaint::RectShape::new(tag, 0.0, fill, line, egui::StrokeKind::Inside);
        p.set(back, shape);
        look::label(ui, tag, words);
        x = tag.right() + px(8.0);
    }
}

/// One line of words that fills `r`, cut where it ends.
fn line_in(ui: &mut Ui, r: Rect, words: &str, c: Color32) {
    let (at, room) = (r.left_center(), (r.width(), 1));
    let t = plain(12.5, c);
    let said = look::text_in(ui.painter(), at, Align2::LEFT_CENTER, words, t, room);
    look::label(ui, said, words);
}

/// Where you are, from the widest place to the nearest.
fn place_line(ui: &mut Ui, r: Rect, f: &Foot<'_>) {
    let place = f.snap.and_then(Snapshot::place_line);
    let c = if place.is_some() {
        theme::muted()
    } else {
        theme::faint()
    };
    let words = place.unwrap_or_else(|| "Place not reported".to_string());
    let y = r.top() + px(6.0);
    look::icon(
        ui.painter(),
        Icon::Pin,
        pos2(r.left() + px(8.0), y),
        px(15.0),
        c,
    );
    let at = pos2(r.left() + px(24.0), y);
    let t = plain(14.5, c);
    let room = (r.width() - px(28.0), 1);
    let said = look::text_in(ui.painter(), at, Align2::LEFT_CENTER, &words, t, room);
    look::label(ui, said, &words);
}

/// Supplies, how old the list is, and what it can't know.
fn log_line(ui: &mut Ui, r: Rect, f: &Foot<'_>) {
    let Some(at) = f.outfit.last_seen() else {
        return;
    };
    let mut words: Vec<String> = f
        .outfit
        .supplies()
        .iter()
        .map(|(name, n)| format!("{name} {n}"))
        .collect();
    words.push(format!("Gear from the game log, {}", ago(at, f.now_ms)));
    words.push("dropped items can linger".to_string());
    let words = words.join("  ·  ");
    let t = plain(12.5, theme::dim());
    let (at, room) = (r.center(), (r.width(), 1));
    let said = look::text_in(ui.painter(), at, Align2::CENTER_CENTER, &words, t, room);
    look::label(ui, said, &words).on_hover_text(
        "The log does not say when you drop, sell or use something, so that can stay here until \
         you next spawn. Supplies are what it last listed.",
    );
}

/// Your health as a ring, and your heart.
fn body_line(ui: &mut Ui, r: Rect, v: Option<&Vitals>) {
    let health = v.and_then(|v| v.health);
    let c = health.map_or(theme::faint(), |h| level_color(h, 0.5, 0.3));
    let ring = pos2(r.left() + px(36.0), r.center().y + px(3.0));
    let p = ui.painter().clone();
    p.hline(
        r.x_range(),
        r.top(),
        Stroke::new(px(1.0), theme::fade(look::edge(), 0.7)),
    );
    look::ring(&p, ring, px(28.0), health, c);
    let percent = health.map(|h| format!("{:.0}", h * 100.0));
    let number = percent.as_deref().unwrap_or("—");
    let ink = theme::ink_strong();
    let mid = Align2::CENTER_CENTER;
    look::text(
        &p,
        ring - vec2(0.0, px(4.0)),
        mid,
        number,
        strong(20.0, ink),
    );
    let under = ring + vec2(0.0, px(11.0));
    look::text(&p, under, mid, "HEALTH", caps(8.5, theme::muted()));
    let said = match &percent {
        Some(n) => format!("Health {n} %"),
        None => "Health not reported".to_string(),
    };
    let around = Rect::from_center_size(ring, vec2(px(60.0), px(60.0)));
    look::label(ui, around, &said);

    let bpm = v.map_or(0.0, |v| v.heart_rate);
    let x = r.left() + px(82.0);
    // This app's own words for the rate; the game sends the number only.
    let (word, c) = match bpm {
        b if b <= 0.0 => ("Heart rate", theme::faint()),
        b if b < 100.0 => ("Heart rate · calm", theme::accent_ink()),
        b if b < 140.0 => ("Heart rate · raised", theme::warning()),
        _ => ("Heart rate · high", theme::hostile()),
    };
    let left = Align2::LEFT_CENTER;
    let top = pos2(x, r.center().y - px(12.0));
    let head = look::text(
        &p,
        top,
        left,
        &word.to_uppercase(),
        caps(11.5, theme::muted()),
    );
    let number = if bpm > 0.0 {
        format!("{bpm:.0}")
    } else {
        "—".to_string()
    };
    let n = look::text(
        &p,
        pos2(x, r.center().y + px(12.0)),
        left,
        &number,
        strong(27.0, ink),
    );
    if bpm > 0.0 {
        let unit = pos2(n.right() + px(5.0), n.bottom() - px(6.0));
        look::text(
            &p,
            unit,
            Align2::LEFT_BOTTOM,
            "bpm",
            plain(12.5, theme::dim()),
        );
    }
    let said = if bpm > 0.0 {
        format!("{word}, {bpm:.0} bpm")
    } else {
        "Heart rate not reported".to_string()
    };
    look::label(ui, head.union(n), &said);
    let trace = Rect::from_min_max(
        pos2(x + px(142.0), r.top() + px(10.0)),
        pos2(r.right(), r.bottom() - px(2.0)),
    );
    if trace.width() > px(40.0) {
        let time = if bpm > 0.0 { moving(ui) } else { 0.0 };
        look::heart_line(&p, trace, bpm, time, c);
    }
}

/// One slot: its name, the item, and its weight as one to three marks.
fn gear_box(ui: &mut Ui, r: Rect, f: &Foot<'_>, s: Slot, name: &str, pointed: &mut Option<Slot>) {
    let o = f.outfit;
    let item = o.get(s);
    let hand = matches!(s, Slot::RightHand | Slot::LeftHand);
    let held = o.in_hand(s) || (hand && item.is_some());
    let resp = ui.interact(r, ui.scope_id().with(("gc-gear", s.port())), Sense::hover());
    let lit = resp.hovered() && item.is_some();
    if lit && !hand {
        *pointed = Some(s);
    }
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let line = if lit {
        theme::warning()
    } else if held {
        theme::success()
    } else {
        look::edge()
    };
    let back = if item.is_some() {
        look::inset()
    } else {
        look::fill()
    };
    p.rect(
        r,
        0.0,
        back,
        Stroke::new(px(1.0), line),
        egui::StrokeKind::Inside,
    );
    let side = if lit || held { line } else { theme::accent() };
    if item.is_some() {
        let bar = Rect::from_min_max(r.min, pos2(r.left() + px(2.0), r.bottom()));
        p.rect_filled(bar, 0.0, side);
    }
    let x = r.left() + px(10.0);
    let weight = item.and_then(|i| Weight::of(&i.class));
    // Name and item sit together, in the middle of the box.
    let two = r.height() >= px(56.0);
    let big = r.height() >= px(100.0);
    let top = r.center().y - if two { px(21.0) } else { px(15.0) };
    let head = caps(9.5, if lit { line } else { theme::muted() });
    let room = (r.width() - px(40.0), 1);
    look::text_in(
        &p,
        pos2(x, top),
        Align2::LEFT_TOP,
        &name.to_uppercase(),
        head,
        room,
    );
    let Some(item) = item else {
        let t = plain(13.0, theme::faint());
        look::text(&p, pos2(x, top + px(13.0)), Align2::LEFT_TOP, "—", t);
        let said = format!("{name}: none");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
        return;
    };
    if let Some(w) = weight {
        let n = match w {
            Weight::Light => 1,
            Weight::Medium => 2,
            Weight::Heavy => 3,
        };
        for i in 0..3 {
            let at = pos2(r.right() - px(22.0) + i as f32 * px(5.0), top + px(2.0));
            let c = if i < n {
                theme::accent_ink()
            } else {
                look::edge()
            };
            p.rect_filled(Rect::from_min_size(at, vec2(px(3.0), px(7.0))), 0.0, c);
        }
    }
    let full = item_name(&item.class);
    let t = strong(if big { 15.0 } else { 13.0 }, theme::ink_strong());
    let room = (r.width() - px(16.0), if two { 2 } else { 1 });
    look::text_in(
        &p,
        pos2(x, top + px(13.0)),
        Align2::LEFT_TOP,
        &full,
        t,
        room,
    );
    let tag = if held && !hand {
        Some("in hand")
    } else {
        weight.map(Weight::label)
    };
    let said = match tag {
        Some(t) => format!("{name}: {full}, {t}"),
        None => format!("{name}: {full}"),
    };
    let more = tag.map(|t| format!(" ({t})")).unwrap_or_default();
    let resp = resp.on_hover_text(format!(
        "{full}{more}\nThe game's name: {}\nLast seen {}",
        item.class,
        ago(&item.at, f.now_ms)
    ));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
}

/// Your body, then the air around you.
fn tiles(f: &Foot<'_>) -> [Tile<'static>; 10] {
    let v = f.vitals();
    let level = |icon, name, value: Option<f32>, warn, danger| Tile {
        icon,
        name,
        value: value.map(|v| format!("{:.0}", v * 100.0)),
        unit: "%",
        dial: value.map(Dial::Level),
        words: None,
        color: value
            .map(|v| level_color(v, warn, danger))
            .filter(|c| *c != theme::success()),
    };
    let scale = |icon, name, value: Option<String>, unit, dial| Tile {
        icon,
        name,
        value,
        unit,
        dial,
        words: None,
        color: None,
    };
    let air = v.and_then(|v| v.breathable);
    let zone = f.snap.map(|s| s.armistice);
    let body = v.and_then(|v| v.body_temp_c);
    let outside = v.and_then(|v| v.outside_temp_c);
    let pressure = v.map(|v| v.pressure_atm);
    let gravity = v.map(|v| v.gravity);
    let rays = v.and_then(|v| v.radiation);
    [
        level(Icon::Air, "Oxygen", v.and_then(|v| v.oxygen), 0.4, 0.25),
        scale(
            Icon::Thermometer,
            "Body",
            body.map(|t| format!("{t:.1}")),
            "°C",
            body.map(|t| Dial::Scale {
                at: (t - 30.0) / 14.0,
                good: (0.43, 0.57),
            }),
        ),
        level(Icon::Drop, "Water", v.and_then(|v| v.thirst), 0.3, 0.1),
        level(Icon::Food, "Food", v.and_then(|v| v.hunger), 0.3, 0.1),
        Tile {
            icon: Icon::Leaf,
            name: "Air",
            value: air.map(|a| if a { "Safe" } else { "Unsafe" }.to_string()),
            unit: "",
            dial: None,
            words: Some(match air {
                Some(true) => "Helmet optional",
                Some(false) => "Keep your helmet on",
                None => "Not reported",
            }),
            color: air.map(|a| {
                if a {
                    theme::success()
                } else {
                    theme::warning()
                }
            }),
        },
        scale(
            Icon::Thermometer,
            "Outside",
            outside.map(|t| format!("{t:.0}")),
            "°C",
            outside.map(|t| Dial::Heat((t + 100.0) / 240.0)),
        ),
        scale(
            Icon::Gauge,
            "Pressure",
            pressure.map(|p| format!("{p:.2}")),
            "atm",
            pressure.map(|p| Dial::Scale {
                at: p / 2.0,
                good: (0.35, 0.65),
            }),
        ),
        scale(
            Icon::Down,
            "Gravity",
            gravity.map(|g| format!("{g:.2}")),
            "G",
            gravity.map(|g| Dial::Scale {
                at: g / 2.0,
                good: (0.35, 0.65),
            }),
        ),
        Tile {
            color: rays.filter(|r| *r > 0.0).map(|_| theme::warning()),
            ..scale(
                Icon::Rays,
                "Radiation",
                rays.map(|r| format!("{r:.1}")),
                "",
                rays.map(|r| Dial::Level(r / 10.0)),
            )
        },
        Tile {
            icon: Icon::Shield,
            name: "Zone",
            value: zone.map(|z| if z { "Armistice" } else { "Open" }.to_string()),
            unit: "",
            dial: None,
            words: Some(match zone {
                Some(true) => "Weapons locked",
                Some(false) => "Weapons free",
                None => "Not reported",
            }),
            color: zone.map(|z| {
                if z {
                    theme::success()
                } else {
                    theme::warning()
                }
            }),
        },
    ]
}

/// The law, drink and drugs, and quantum travel. Without telemetry, how to
/// turn it on. Returns true when the player asked for its settings.
fn status(ui: &mut Ui, r: Rect, f: &Foot<'_>) -> bool {
    look::panel(ui.painter(), r);
    let accent = theme::accent_ink();
    let inner = look::title(ui, r, Icon::Shield, "Status", "", accent);
    let Some(s) = f.snap else {
        let mut asked = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            ui.spacing_mut().item_spacing.y = px(7.0);
            words(
                ui,
                "Your body, the air, your contract and what happens come from the game.",
                plain(14.0, theme::muted()),
            );
            asked = look::button(ui, "Game telemetry settings").clicked();
        });
        return asked;
    };
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));

    let high = s.vitals.as_ref().map(|v| v.intoxication.clamp(0, 3));
    let (word, c) = match high {
        Some(0) => ("Sober", theme::ink_strong()),
        Some(1) => ("Mild", theme::warning()),
        Some(2) => ("Intoxicated", theme::warning()),
        Some(_) => ("Overdose", theme::hostile()),
        None => ("—", theme::faint()),
    };
    let y = inner.top() + px(10.0);
    pair(ui, &p, inner.x_range(), y, "Drink and drugs", word, c);
    let bar = Rect::from_min_size(
        pos2(inner.left(), y + px(15.0)),
        vec2((inner.width() - px(6.0)) / 3.0, px(6.0)),
    );
    for i in 0..3 {
        let on = high.is_some_and(|h| i < h);
        let step = bar.translate(vec2(i as f32 * (bar.width() + px(3.0)), 0.0));
        p.rect_filled(step, 0.0, if on { c } else { look::edge() });
    }

    let crime = match s.crime_stat {
        0 => ("None".to_string(), theme::ink_strong()),
        n => (n.to_string(), theme::crimestat()),
    };
    let law = s.jurisdiction.clone();
    let seat = s.seat.clone().or(s.crew_role.map(str::to_string));
    let menu = if s.menu_open {
        "Menu open"
    } else {
        s.game_state
    };
    let known = |v: Option<String>| match v {
        Some(v) => (v, theme::ink_strong()),
        None => ("—".to_string(), theme::faint()),
    };
    let rows = [
        ("CrimeStat", crime),
        ("Law here", known(law)),
        ("Seat", known(seat)),
        ("Game", known(Some(menu.to_string()))),
    ];
    let half = (inner.width() - px(20.0)) / 2.0;
    let first = bar.bottom() + px(20.0);
    let step = ((inner.bottom() - first) / 2.0).clamp(px(24.0), px(36.0));
    for (i, (name, (value, c))) in rows.iter().enumerate() {
        let x = inner.left() + (i % 2) as f32 * (half + px(20.0));
        let y = first + (i / 2) as f32 * step;
        pair(ui, &p, egui::Rangef::new(x, x + half), y, name, value, *c);
        p.hline(
            x..=(x + half),
            y + px(13.0),
            Stroke::new(px(1.0), look::edge()),
        );
    }
    // Aboard someone's ship in quantum: where it goes, if there is room.
    if let Some(q) = &s.quantum {
        let y = first + 2.0 * step;
        if y + px(8.0) < r.bottom() {
            let to = q.destination.as_deref().unwrap_or("quantum");
            let eta = q
                .eta_seconds
                .map(|e| format!(" in {}", duration(e)))
                .unwrap_or_default();
            let (name, value) = (q.state, format!("{to}{eta}"));
            pair(ui, &p, inner.x_range(), y, name, &value, accent);
        }
    }
    false
}

/// A name on the left and its value on the right.
fn pair(
    ui: &mut Ui,
    p: &egui::Painter,
    x: egui::Rangef,
    y: f32,
    name: &str,
    value: &str,
    c: Color32,
) {
    let head = caps(11.5, theme::muted());
    let left = pos2(x.min, y);
    let n = look::text(p, left, Align2::LEFT_CENTER, &name.to_uppercase(), head);
    let room = ((x.max - n.right() - px(10.0)).max(px(20.0)), 1);
    let t = strong(17.0, c);
    let v = look::text_in(p, pos2(x.max, y), Align2::RIGHT_CENTER, value, t, room);
    look::label(ui, n.union(v), &format!("{name}: {value}"));
}

/// Words that wrap, in the kit's type.
fn words(ui: &mut Ui, s: &str, t: look::Type) {
    ui.label(t.job(s));
}

/// How long ago, in the fewest words.
fn since(at: Instant) -> String {
    match at.elapsed().as_secs() {
        0..=9 => "now".to_string(),
        s @ 10..=59 => format!("{s} s"),
        s @ 60..=3599 => format!("{} min", s / 60),
        s => format!("{} h", s / 3600),
    }
}

/// What just happened. The whole list scrolls.
fn events(ui: &mut Ui, r: Rect, f: &Foot<'_>) {
    look::panel(ui.painter(), r);
    let n = f.events.len();
    let count = match n {
        0 => String::new(),
        1 => "1 entry".to_string(),
        n => format!("{n} entries"),
    };
    let accent = theme::accent_ink();
    let inner = look::title(ui, r, Icon::List, "Event log", &count, accent);
    if n == 0 {
        let none = if f.snap.is_some() {
            "Nothing yet. Alerts, places, ships and contract steps show here."
        } else {
            "Nothing yet"
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            words(ui, none, plain(14.0, theme::dim()));
        });
        return;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt("gc-foot-events")
            .auto_shrink([false, false])
            .show_rows(ui, px(25.0), n, |ui, rows| {
                for e in &f.events[rows] {
                    event_row(ui, e);
                }
            });
    });
}

fn event_row(ui: &mut Ui, e: &Event) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), px(25.0)), Sense::hover());
    let c = match e.severity {
        None => theme::success(),
        Some(Severity::Notice) => theme::accent_ink(),
        Some(Severity::Warning) => theme::warning(),
        Some(Severity::Danger) => theme::hostile(),
    };
    let p = ui.painter();
    let y = r.center().y;
    p.circle_filled(pos2(r.left() + px(5.0), y), px(7.0), look::light(c, 0.18));
    p.circle_filled(pos2(r.left() + px(5.0), y), px(3.5), c);
    let when = since(e.at);
    let left = Align2::LEFT_CENTER;
    look::text(
        p,
        pos2(r.left() + px(20.0), y),
        left,
        &when,
        plain(13.0, theme::dim()),
    );
    let room = (r.width() - px(74.0), 1);
    let t = plain(15.0, theme::ink());
    look::text_in(p, pos2(r.left() + px(68.0), y), left, &e.text, t, room);
    let said = format!("{when}: {}", e.text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
}

/// Where you left your ships: as many as fit. The whole list is below the page.
fn ships(ui: &mut Ui, r: Rect, f: &Foot<'_>) {
    look::panel(ui.painter(), r);
    let accent = theme::accent_ink();
    let n = f.ships.len();
    let inner = look::title(ui, r, Icon::Ship, "Your ships", "Last left", accent);
    if n == 0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            let none = "None yet. Leave a pilot seat and it shows here.";
            words(ui, none, plain(14.0, theme::dim()));
        });
        return;
    }
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let row = px(43.0);
    let fit = ((inner.height() + px(6.0)) / row).floor().max(1.0) as usize;
    for (i, s) in f.ships.iter().take(fit).enumerate() {
        let y = inner.top() + i as f32 * row;
        let (left, room) = (pos2(inner.left(), y + px(8.0)), inner.width());
        let (tag, c) = match s.fate {
            Fate::Left => ("", accent),
            Fate::Stored => ("STORED", theme::muted()),
            Fate::Destroyed => ("DESTROYED", theme::hostile()),
        };
        let end = pos2(inner.right(), y + px(8.0));
        let t = look::text(&p, end, Align2::RIGHT_CENTER, tag, caps(9.5, c));
        let name = strong(15.0, theme::ink_strong());
        let w = (t.left() - left.x - px(8.0), 1);
        look::text_in(&p, left, Align2::LEFT_CENTER, &s.name, name, w);
        let place = place_text(s, f.now_ms);
        let at = left + vec2(0.0, px(17.0));
        let t = plain(13.0, theme::muted());
        look::text_in(&p, at, Align2::LEFT_CENTER, &place, t, (room, 1));
        if i + 1 < fit.min(n) {
            let line = Stroke::new(px(1.0), theme::fade(look::edge(), 0.7));
            p.hline(inner.x_range(), y + px(35.5), line);
        }
        let all = Rect::from_min_size(pos2(inner.left(), y), vec2(room, row - px(8.0)));
        look::label(ui, all, &format!("{}: {place}", s.name));
    }
}

/// The contract you track, on a card that stands out.
fn contract(ui: &mut Ui, r: Rect, f: &Foot<'_>) {
    look::panel(ui.painter(), r);
    let c = theme::warning();
    let tracked = f.snap.and_then(|s| s.contract.as_ref());
    let right = if tracked.is_some() { "Tracked" } else { "" };
    let inner = look::title(ui, r, Icon::Clipboard, "Contract", right, c);
    let Some(k) = tracked else {
        let none = if f.snap.is_some() {
            "None. Track a contract in the game and it shows here."
        } else {
            "Not reported"
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            words(ui, none, plain(14.0, theme::dim()));
        });
        return;
    };
    let back = ui.painter().add(egui::Shape::Noop);
    let out = ui.scope_builder(
        egui::UiBuilder::new().max_rect(inner.shrink2(vec2(px(14.0), px(12.0)))),
        |ui| {
            // Long contract text scrolls instead of leaving the card.
            egui::ScrollArea::vertical()
                .id_salt("gc-foot-contract")
                .auto_shrink([false, true])
                .show(ui, |ui| contract_words(ui, k, f.now_ms));
        },
    );
    let mut card = inner;
    card.set_bottom((out.response.rect.bottom() + px(12.0)).min(inner.bottom()));
    let mut m = egui::Mesh::default();
    let (warm, cool) = (theme::lerp(look::inset(), c, 0.13), look::fill());
    for (at, col) in [
        (card.left_top(), warm),
        (card.right_top(), theme::lerp(warm, cool, 0.6)),
        (card.right_bottom(), cool),
        (card.left_bottom(), theme::lerp(warm, cool, 0.6)),
    ] {
        m.colored_vertex(at, col);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    let bar = Rect::from_min_max(card.min, pos2(card.left() + px(3.0), card.bottom()));
    let line = Stroke::new(px(1.0), theme::lerp(look::fill(), c, 0.35));
    ui.painter().set(
        back,
        egui::Shape::Vec(vec![
            egui::Shape::mesh(m),
            egui::Shape::rect_stroke(card, 0.0, line, egui::StrokeKind::Inside),
            egui::Shape::rect_filled(bar, 0.0, c),
        ]),
    );
}

fn contract_words(ui: &mut Ui, k: &ContractInfo, now_ms: i64) {
    let c = theme::warning();
    ui.spacing_mut().item_spacing.y = px(4.0);
    // Rows as tall as the large time, so what stands beside it is centred.
    ui.spacing_mut().interact_size.y = px(29.0);
    words(ui, &k.title, strong(20.0, theme::ink_strong()));
    if let Some(o) = &k.objective {
        ui.add_space(px(6.0));
        words(ui, "DO NOW", caps(11.0, theme::muted()));
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(px(20.0), px(20.0)), Sense::hover());
            look::icon(ui.painter(), Icon::Target, r.center(), px(18.0), c);
            ui.vertical(|ui| words(ui, o, plain(16.0, theme::ink())));
        });
    }
    if k.objectives_total > 0 {
        let (done, total) = (k.objectives_completed, k.objectives_total);
        ui.add_space(px(8.0));
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), px(6.0)), Sense::hover());
        // One piece per step; many steps share one bar.
        let n = if total <= 12 { total } else { 1 };
        let w = (r.width() - px(3.0) * (n - 1) as f32) / n as f32;
        for i in 0..n {
            let at = pos2(r.left() + i as f32 * (w + px(3.0)), r.top());
            let step = Rect::from_min_size(at, vec2(w, r.height()));
            ui.painter().rect_filled(step, 0.0, look::edge());
            let part = (done as f32 / total as f32 * n as f32 - i as f32).clamp(0.0, 1.0);
            let lit = Rect::from_min_size(at, vec2(w * part, r.height()));
            ui.painter().rect_filled(lit, 0.0, c);
        }
        let said = format!("{done} of {total} steps done");
        resp.on_hover_text(&said);
        words(ui, &said, plain(13.5, theme::muted()));
    }
    if let Some(end) = k.ends_at_ms {
        ui.add_space(px(8.0));
        let left = (end - now_ms) as f32 / 1000.0;
        let (value, c) = if left <= 0.0 {
            ("Time is up".to_string(), theme::hostile())
        } else if left < 300.0 {
            (duration(left), theme::warning())
        } else {
            (duration(left), theme::ink_strong())
        };
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(px(18.0), px(18.0)), Sense::hover());
            look::icon(
                ui.painter(),
                Icon::Clock,
                r.center(),
                px(16.0),
                theme::muted(),
            );
            words(ui, "TIME LEFT", caps(11.5, theme::muted()));
            words(ui, &value, strong(24.0, c));
        });
    }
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
                let page = Rect::from_min_size(egui::Pos2::ZERO, vec2(w, g.height)).expand(0.01);
                let mut cells = vec![g.personal, g.status, g.events, g.contract, g.ships, g.strip];
                cells.extend(g.tiles);
                for (i, a) in cells.iter().enumerate() {
                    assert!(page.contains_rect(*a), "{w}x{h} {a:?}");
                    assert!(a.width() > 95.0 && a.height() >= STRIP_H, "{w}x{h} {a:?}");
                    for b in &cells[i + 1..] {
                        assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{a:?} {b:?}");
                    }
                }
            }
        }
        // The window opens at 1280 x 820; tabs and top bar take about 90.
        assert!(Grid::new(1240.0, 700.0).height <= 700.0);
        // Grown, it still fits, fills the width and keeps its cells apart.
        for size in [
            vec2(1876.0, 976.0),
            vec2(2536.0, 1300.0),
            vec2(3816.0, 2000.0),
        ] {
            let k = look::growth(size, DESIGN);
            assert!(k > 1.3, "{size:?} {k}");
            let g = Grid::new(size.x / k, size.y / k).scaled(k);
            assert!(g.height <= size.y + 1.0, "{size:?} {}", g.height);
            assert!((g.strip.right() - size.x).abs() <= 1.0);
            assert!(g.contract.top() > g.tiles[9].bottom());
        }
    }

    fn harness(
        o: Outfit,
        snap: Option<Snapshot>,
    ) -> egui_kittest::Harness<'static, (FootPage, Asked)> {
        harness_with(o, snap, Vec::new(), Vec::new())
    }

    fn harness_with(
        o: Outfit,
        snap: Option<Snapshot>,
        events: Vec<Event>,
        ships: Vec<ShipSpot>,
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
                        events: &events,
                        ships: &ships,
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
        h.get_by_label_contains("Gear from the game log, 2 h ago");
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
        h.get_by_label_contains("Water: 70 %");
        h.get_by_label_contains("Air: Unsafe");
        h.get_by_label_contains("Pressure: 0.98 atm");
        // Never a made-up number for what the game did not send.
        h.get_by_label_contains("Oxygen: not reported");
        h.get_by_label("None. Track a contract in the game and it shows here.");
        h.get_by_label("No alerts");
        assert!(h.query_by_label("Back to flight").is_none());
    }

    #[test]
    fn it_lists_what_happened_the_contract_and_the_ships() {
        let snap = Snapshot {
            contract: Some(ContractInfo {
                title: "Test contract".into(),
                objective: Some("Test objective".into()),
                objectives_completed: 1,
                objectives_total: 3,
                ends_at_ms: Some(NOW + 60_000),
            }),
            ..Default::default()
        };
        let event = Event {
            at: Instant::now(),
            text: "Test event".into(),
            severity: Some(Severity::Warning),
        };
        let ship = ShipSpot {
            class: "TEST_Ship".into(),
            name: "Test Ship".into(),
            place: Some("Test Place".into()),
            place_at: None,
            at: "2026-01-02T10:00:00.000Z".into(),
            source: gc_travel::ships::Source::Game,
            fate: Fate::Stored,
            landed: None,
            jurisdiction: None,
            shard: None,
        };
        let mut h = harness_with(full(), Some(snap), vec![event], vec![ship]);
        h.run_steps(2);
        h.get_by_label("now: Test event");
        h.get_by_label("Test objective");
        h.get_by_label("1 of 3 steps done");
        h.get_by_label_contains("Test Ship: Test Place, left 2 h");
    }

    #[test]
    fn what_comes_next_starts_below_the_page() {
        for snap in [None, Some(Snapshot::default())] {
            let mut h = egui_kittest::Harness::builder()
                .with_size(vec2(1240.0, 900.0))
                .build_ui_state(
                    move |ui, below: &mut f32| {
                        theme::apply(ui.ctx());
                        let f = Foot {
                            outfit: &Outfit::default(),
                            gear_error: None,
                            snap: snap.as_ref(),
                            status: &Status::Off,
                            active: &[],
                            events: &[],
                            ships: &[],
                            now_ms: NOW,
                        };
                        let top = ui.cursor().top();
                        FootPage::default().show(ui, &f, 700.0);
                        *below = ui.cursor().top() - top;
                    },
                    0.0,
                );
            h.run_steps(2);
            assert!(*h.state() >= 700.0, "{}", h.state());
        }
    }
}
