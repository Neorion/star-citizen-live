//! Small pieces of the Plan cards: the status shape, the step meter, tags,
//! the compact buttons and the plain text a compact card shows.
//!
//! Colour is only ever a second signal: every status shape differs in form
//! as well as colour, and every coloured tag is a word. Shapes and icons are
//! painted, so they never depend on a font having the glyph.
//!
//! These widgets live here until they settle; they may move into the
//! design kit later.

use crate::board::{not_log_note, AmountFrom, Outcome};
use crate::route::{Card, Stage};
use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Response, RichText, Sense, Stroke, Ui};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{focus_ring, icons};
use std::collections::{HashMap, HashSet};

/// Height of one line of a compact card.
pub(crate) const LINE_H: f32 = 24.0;

/// The colour of a stage: on its status shape, its column title and its
/// step meter, never on its own.
pub(crate) fn stage_color(s: Stage) -> Color32 {
    match s {
        Stage::Accepted => theme::neutral(),
        Stage::Carrying => theme::accent_ink(),
        Stage::PartlyDelivered => theme::friendly(),
        Stage::Done => theme::success(),
    }
}

/// How much of a circle a stage's shape fills.
fn stage_fill(s: Stage) -> f32 {
    match s {
        Stage::Accepted => 0.0,
        Stage::Carrying => 1.0 / 3.0,
        Stage::PartlyDelivered => 2.0 / 3.0,
        Stage::Done => 1.0,
    }
}

/// The words a status shape stands for.
pub(crate) fn status_words(stage: Stage, outcome: Option<Outcome>) -> String {
    match outcome {
        Some(o) => format!("Done, {}", o.label()),
        None => stage.label().to_string(),
    }
}

/// The status shape: a hollow circle (Accepted), a third filled
/// (Carrying), two thirds filled (Partly delivered), filled with a check
/// (Done, completed), or a hollow circle with a cross (abandoned or failed).
pub(crate) fn status_shape(ui: &mut Ui, stage: Stage, outcome: Option<Outcome>) -> Response {
    let words = status_words(stage, outcome);
    status_shape_as(ui, stage, outcome, words)
}

/// The same status shape, read out and hovered as `words` (the Contracts
/// tab uses its own words for the same shapes).
pub(crate) fn status_shape_as(
    ui: &mut Ui,
    stage: Stage,
    outcome: Option<Outcome>,
    words: String,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = 5.5;
    let ended = matches!(outcome, Some(Outcome::Abandoned | Outcome::Failed));
    let color = if ended {
        theme::muted()
    } else {
        stage_color(stage)
    };
    p.circle_stroke(c, r, Stroke::new(1.5, color));
    if ended {
        icons::cross(p, Rect::from_center_size(c, vec2(9.0, 9.0)), color);
    } else if stage == Stage::Done {
        p.circle_filled(c, r, color);
        icons::check(
            p,
            Rect::from_center_size(c, vec2(8.0, 8.0)),
            theme::controls(),
        );
    } else {
        pie(p, c, r, stage_fill(stage), color);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &words));
    resp.on_hover_text(words)
}

/// Fills `frac` of a circle, clockwise from the top, in pieces of at most
/// half a circle so each piece is convex.
fn pie(p: &Painter, c: Pos2, r: f32, frac: f32, color: Color32) {
    let frac = frac.clamp(0.0, 1.0);
    let mut from = 0.0_f32;
    while from < frac - 1e-3 {
        let to = (from + 0.5).min(frac);
        let steps = 12;
        let mut pts = vec![c];
        for i in 0..=steps {
            let t = from + (to - from) * i as f32 / steps as f32;
            let a = t * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            pts.push(pos2(c.x + r * a.cos(), c.y + r * a.sin()));
        }
        p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        from = to;
    }
}

/// A row of small segments, one per stop, `done` of them filled in
/// `color`. Past ten stops it is one bar filled in proportion.
pub(crate) fn step_meter(ui: &mut Ui, done: usize, total: usize, color: Color32) -> Response {
    let (seg, gap, cap) = (7.0, 2.0, 10);
    let n = total.min(cap).max(1);
    let width = n as f32 * seg + (n - 1) as f32 * gap;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 8.0), Sense::hover());
    let p = ui.painter();
    let empty = Stroke::new(1.0, theme::line_strong());
    if total > cap {
        p.rect_stroke(rect, 1.0, empty, egui::StrokeKind::Inside);
        let w = rect.width() * done as f32 / total as f32;
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(w, rect.height())),
            1.0,
            color,
        );
    } else {
        for i in 0..total {
            let x = rect.left() + i as f32 * (seg + gap);
            let r = Rect::from_min_size(pos2(x, rect.top()), vec2(seg, rect.height()));
            if i < done {
                p.rect_filled(r, 1.0, color);
            } else {
                p.rect_stroke(r, 1.0, empty, egui::StrokeKind::Inside);
            }
        }
    }
    resp
}

/// A small coloured word, 12 px.
pub(crate) fn tag(ui: &mut Ui, text: &str, color: Color32) -> Response {
    ui.label(RichText::new(text).size(12.0).color(color))
}

/// Something the player needs to do or check: a painted "!" and words,
/// in amber, as one piece (so it reads the same in any layout direction).
pub(crate) fn needs_you(ui: &mut Ui, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        egui::FontId::proportional(12.0),
        theme::warning(),
    );
    let size = vec2(galley.size().x + 12.0, galley.size().y.max(14.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    let icon = Rect::from_min_size(rect.min, vec2(8.0, rect.height()));
    icons::exclaim(p, icon, theme::warning());
    let at = pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0);
    p.galley(at, galley, theme::warning());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    resp
}

/// The colour of a tag saying where an amount came from.
pub(crate) fn source_color(shot: u32) -> Color32 {
    if shot > 0 {
        theme::shot()
    } else {
        theme::muted()
    }
}

/// A small outlined button with 12 px text, `color` ink, and a painted
/// "!" in front when `bang`. Keyboard: focusable, Enter or Space.
pub(crate) fn small_button(ui: &mut Ui, text: &str, color: Color32, bang: bool) -> Response {
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), color);
    let lead = if bang { 10.0 } else { 0.0 };
    let size = vec2(galley.size().x + 16.0 + lead, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    let fill = if resp.hovered() {
        theme::wash_hover()
    } else {
        Color32::TRANSPARENT
    };
    p.rect(
        rect,
        theme::radius(),
        fill,
        Stroke::new(1.0, theme::line_strong()),
        egui::StrokeKind::Inside,
    );
    if bang {
        let r = Rect::from_center_size(pos2(rect.left() + 11.0, rect.center().y), vec2(8.0, 12.0));
        icons::exclaim(p, r, color);
    }
    let at = pos2(
        rect.left() + 8.0 + lead,
        rect.center().y - galley.size().y / 2.0,
    );
    p.galley(at, galley, color);
    if resp.has_focus() {
        focus_ring(p, rect);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A square, flat, focusable control drawn by `paint`, read out as `label`.
fn icon_button(ui: &mut Ui, label: &str, paint: impl FnOnce(&Painter, Rect, Color32)) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let p = ui.painter();
    let ink = if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, theme::radius(), theme::wash_hover());
        theme::ink()
    } else {
        theme::muted()
    };
    paint(p, rect, ink);
    if resp.has_focus() {
        focus_ring(p, rect);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The expand caret: pointing right when closed, down when open.
pub(crate) fn caret_button(ui: &mut Ui, open: bool) -> Response {
    let label = if open { "Hide details" } else { "Show details" };
    icon_button(ui, label, |p, rect, ink| {
        let c = rect.center();
        if open {
            icons::caret(p, c, 9.0, false, ink);
        } else {
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - 2.5, c.y - 4.5),
                    pos2(c.x + 3.0, c.y),
                    pos2(c.x - 2.5, c.y + 4.5),
                ],
                ink,
                Stroke::NONE,
            ));
        }
    })
    .on_hover_text(label)
}

/// Three dots that open the card's menu, read out as `label`.
pub(crate) fn dots_button(ui: &mut Ui, label: &str) -> Response {
    icon_button(ui, label, |p, rect, ink| {
        let c = rect.center();
        for dx in [-5.0, 0.0, 5.0] {
            p.circle_filled(pos2(c.x + dx, c.y), 1.6, ink);
        }
    })
}

/// A small picture frame: this contract has a screenshot saved with it.
/// Clicking it opens the card, where the picture is.
pub(crate) fn picture_icon(ui: &mut Ui) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(16.0, 14.0), Sense::click());
    let p = ui.painter();
    let r = rect.shrink2(vec2(1.0, 2.0));
    let ink = if resp.hovered() || resp.has_focus() {
        theme::ink()
    } else {
        theme::muted()
    };
    if resp.has_focus() {
        focus_ring(p, rect);
    }
    p.rect_stroke(r, 1.0, Stroke::new(1.2, ink), egui::StrokeKind::Inside);
    p.add(egui::Shape::convex_polygon(
        vec![
            pos2(r.left() + 2.0, r.bottom() - 2.0),
            pos2(r.left() + 6.0, r.top() + 4.0),
            pos2(r.left() + 10.0, r.bottom() - 2.0),
        ],
        ink,
        Stroke::NONE,
    ));
    p.circle_filled(pos2(r.right() - 3.5, r.top() + 3.0), 1.3, ink);
    let label = "Picture of the contract screen";
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("A screenshot of this contract's screen is saved with it. Click to see it.")
}

/// A two-way (or more) switch of small cells; returns true when it
/// changed. Each cell reads out as its label and whether it is selected.
pub(crate) fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    selected: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (value, label) in options {
            let on = *selected == *value;
            let ink = if on {
                theme::ink_strong()
            } else {
                theme::muted()
            };
            let galley = ui.painter().layout_no_wrap(
                label.to_string(),
                egui::FontId::proportional(12.0),
                ink,
            );
            let size = vec2(galley.size().x + 20.0, 24.0);
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            let p = ui.painter();
            let fill = if on {
                theme::wash_selected()
            } else if resp.hovered() {
                theme::wash()
            } else {
                Color32::TRANSPARENT
            };
            p.rect(
                rect,
                theme::radius(),
                fill,
                Stroke::new(
                    1.0,
                    if on {
                        theme::line_strong()
                    } else {
                        theme::line()
                    },
                ),
                egui::StrokeKind::Inside,
            );
            p.galley(rect.center() - galley.size() / 2.0, galley, ink);
            if resp.has_focus() {
                focus_ring(p, rect);
            }
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *label)
            });
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
                && !on
            {
                *selected = *value;
                changed = true;
            }
        }
    });
    changed
}

/// A place name cut short for a compact line, at " at the ", " above "
/// or " on ": "Checkmate at the L4 Lagrange of Pyro II" becomes
/// "Checkmate". For display only; the full name goes on hover.
pub(crate) fn short_place(name: &str) -> &str {
    [" at the ", " above ", " on "]
        .iter()
        .filter_map(|cut| name.find(cut))
        .min()
        .map_or(name, |i| &name[..i])
}

/// SCU on a contract, from every source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Volume {
    pub delivered: u32,
    pub total: u32,
    /// The part of `total` not from the log.
    pub not_log: u32,
    /// The part of `not_log` read from screenshots.
    pub shot: u32,
    /// Stops still to deliver with no amount at all.
    pub missing: usize,
}

impl Volume {
    /// "typed in", "from screenshot" or both, when part of the amount is
    /// not from the log.
    pub fn note(&self) -> Option<&'static str> {
        (self.not_log > 0).then(|| not_log_note(self.not_log, self.shot))
    }
}

/// What a card's amounts add up to: the log's own counts, plus amounts
/// typed in or read from a screenshot (a stop with one of those counts as
/// delivered in full once it is done).
pub(crate) fn volume(c: &Card) -> Volume {
    let mut v = Volume {
        delivered: c.scu_done,
        total: c.scu_total,
        ..Volume::default()
    };
    for s in &c.stops {
        match s.amount {
            Some((n, from)) if from != AmountFrom::Log => {
                v.total += n;
                v.not_log += n;
                if from == AmountFrom::Shot {
                    v.shot += n;
                }
                if s.done {
                    v.delivered += n;
                }
            }
            Some(_) => {}
            None if !s.done => v.missing += 1,
            None => {}
        }
    }
    v
}

/// Stop places, by (mission id, drop-off id).
pub(crate) type Labels = HashMap<(String, String), String>;

/// Stops whose place a contract screenshot named, by (mission id,
/// drop-off id).
pub(crate) type ShotStops = HashSet<(String, String)>;

/// Adds `name` to `out` once; a screenshot mark on any of its stops
/// marks it.
fn add_name(out: &mut Vec<(String, bool)>, name: &str, shot: bool) {
    match out.iter_mut().find(|o| o.0 == name) {
        Some(o) => o.1 |= shot,
        None => out.push((name.to_string(), shot)),
    }
}

/// A card's drop-off names, each with whether a contract screenshot named
/// it: the log's, else the stops' place labels.
fn drop_names(c: &Card, labels: &Labels, shot: &ShotStops) -> Vec<(String, bool)> {
    if !c.dropoffs.is_empty() {
        return c.dropoffs.iter().map(|d| (d.clone(), false)).collect();
    }
    let mut out = Vec::new();
    for s in &c.stops {
        let k = (c.mission_id.clone(), s.drop_key.clone());
        match (labels.get(&k), &s.station) {
            (Some(l), _) => add_name(&mut out, l, shot.contains(&k)),
            (None, Some(st)) => add_name(&mut out, st, false),
            (None, None) => {}
        }
    }
    out
}

/// The "To" lines of an open card: the log's drop-off names, then the
/// places a contract screenshot named for stops the log does not name.
/// True beside a name read from a screenshot.
pub(crate) fn drop_lines(c: &Card, labels: &Labels, shot: &ShotStops) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = c.dropoffs.iter().map(|d| (d.clone(), false)).collect();
    for s in c.stops.iter().filter(|s| s.station.is_none()) {
        let k = (c.mission_id.clone(), s.drop_key.clone());
        // A name the log already gives stays the log's.
        let name = labels.get(&k).filter(|_| shot.contains(&k));
        if let Some(l) = name.filter(|l| !out.iter().any(|o| &o.0 == *l)) {
            out.push((l.clone(), true));
        }
    }
    out
}

/// Where a contract's cargo is picked up, short and in full: the
/// pickup's name, or "2 pickups" for a contract a screenshot listed
/// several pickups for ("2 pickups: Orbituary, Gaslight" in full).
/// `None` when neither the log nor a screenshot names it.
pub(crate) fn pickup_text(c: &Card) -> Option<(String, String)> {
    if let Some(p) = &c.pickup {
        return Some((p.clone(), p.clone()));
    }
    if c.shot_pickups.is_empty() {
        return None;
    }
    // The markers may show a place the screenshot's text did not.
    let n = c.shot_pickups.len().max(c.pickup_places);
    Some((
        format!("{n} pickups"),
        format!("{n} pickups: {}", c.shot_pickups.join(", ")),
    ))
}

/// True when the card's pickup (or pickups) came from a screenshot.
pub(crate) fn pickup_from_shot(c: &Card) -> bool {
    (c.pickup.is_some() && c.pickup_shot) || (c.pickup.is_none() && !c.shot_pickups.is_empty())
}

/// The second line of a compact card in parts, so a view can colour what
/// a contract screenshot filled in: the pickup, a right arrow, then the
/// first drop-off and "+2" for two more stops (or "3 stops" when none is
/// named), then the cargo. `full` is the whole route for hover, and says
/// in words which parts came from a screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteLine {
    pub from: String,
    pub from_shot: bool,
    pub to: String,
    pub to_shot: bool,
    /// " \u{b7} Waste", or empty.
    pub cargo: String,
    pub cargo_shot: bool,
    pub full: String,
}

impl RouteLine {
    /// The line as plain text.
    #[cfg(test)]
    pub fn short(&self) -> String {
        format!("{} \u{2192} {}{}", self.from, self.to, self.cargo)
    }
}

/// The second line of a compact card (see [`RouteLine`]). A drop-off name
/// is marked as read from a screenshot when `shot` has its stop.
pub(crate) fn route_parts(c: &Card, labels: &Labels, shot: &ShotStops) -> RouteLine {
    let (from, from_full) = pickup_text(c).unwrap_or_else(|| {
        let none = "Pickup not in log".to_string();
        (none.clone(), none)
    });
    let from_shot = pickup_from_shot(c);
    let from_full = if from_shot {
        format!("{from_full} (pickup from screenshot)")
    } else {
        from_full
    };
    let names = drop_names(c, labels, shot);
    let stops = c.stops_total.max(names.len());
    let (to, to_shot, full) = match names.first() {
        Some((first, first_shot)) => {
            let more = stops.saturating_sub(1);
            let tail = if more > 0 {
                format!(" +{more}")
            } else {
                String::new()
            };
            let full: Vec<String> = names
                .iter()
                .map(|(n, s)| {
                    if *s {
                        format!("{n} (name from your contract screenshot)")
                    } else {
                        n.clone()
                    }
                })
                .collect();
            (
                format!("{}{tail}", short_place(first)),
                *first_shot,
                full.join(", "),
            )
        }
        None if stops == 1 => (
            "1 stop".to_string(),
            false,
            "1 stop, not named in the log".into(),
        ),
        None if stops > 1 => (
            format!("{stops} stops"),
            false,
            format!("{stops} stops, not named in the log"),
        ),
        None => (
            "drop-offs not in the log".to_string(),
            false,
            "drop-offs not in the log".to_string(),
        ),
    };
    let cargo = c
        .commodity
        .as_deref()
        .map_or_else(String::new, |k| format!(" \u{b7} {k}"));
    let cargo_shot = c.cargo_shot && !cargo.is_empty();
    let cargo_full = if cargo_shot {
        format!("{cargo} (cargo from screenshot)")
    } else {
        cargo.clone()
    };
    RouteLine {
        full: format!("From {from_full} to {full}{cargo_full}"),
        from,
        from_shot,
        to,
        to_shot,
        cargo,
        cargo_shot,
    }
}

/// The second line of a compact card as plain text, and the full text
/// for hover (see [`route_parts`]).
#[cfg(test)]
pub(crate) fn route_line(c: &Card, labels: &Labels, shot: &ShotStops) -> (String, String) {
    let r = route_parts(c, labels, shot);
    (r.short(), r.full)
}

/// A made-up open contract with three stops and no amounts (tests).
#[cfg(test)]
pub(crate) fn sample() -> Card {
    use crate::route::CardStop;
    Card {
        mission_id: "m".into(),
        stage: Stage::Accepted,
        contract_type: "Stellar Medium Haul".into(),
        reward: None,
        pickup: Some("Ruin Station".into()),
        pickup_shot: false,
        shot_pickups: Vec::new(),
        pickup_places: 1,
        dropoffs: Vec::new(),
        scu_done: 0,
        scu_total: 0,
        commodity: Some("Waste".into()),
        cargo_shot: false,
        stops_done: 0,
        stops_total: 3,
        pickups_done: 0,
        pickups_total: 0,
        outcome: None,
        carried_over: false,
        set_by_you: false,
        hand_mark: false,
        ended_in_log: false,
        details_known: true,
        quiet_minutes: None,
        open_parcels: Vec::new(),
        stops: ["a", "b", "c"]
            .iter()
            .map(|k| CardStop {
                drop_key: (*k).into(),
                station: None,
                amount: None,
                done: false,
                seen: None,
            })
            .collect(),
        scu_typed: 0,
        loose: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Card {
        sample()
    }

    #[test]
    fn short_place_cuts_at_the_first_joining_word() {
        assert_eq!(
            short_place("Checkmate at the L4 Lagrange of Pyro II"),
            "Checkmate"
        );
        assert_eq!(short_place("Orbituary above Pyro III"), "Orbituary");
        assert_eq!(short_place("Outpost on Bloom"), "Outpost");
        assert_eq!(short_place("Ruin Station"), "Ruin Station");
    }

    #[test]
    fn route_line_counts_unnamed_stops() {
        let c = card();
        let none = HashMap::new();
        let (line, full) = route_line(&c, &none, &HashSet::new());
        assert_eq!(line, "Ruin Station \u{2192} 3 stops \u{b7} Waste");
        assert!(full.contains("not named in the log"));
        let mut c = card();
        c.dropoffs = vec![
            "Endgame".into(),
            "Checkmate at the L4 Lagrange of Pyro II".into(),
        ];
        let (line, full) = route_line(&c, &none, &HashSet::new());
        assert_eq!(line, "Ruin Station \u{2192} Endgame +2 \u{b7} Waste");
        assert!(full.contains("Checkmate at the L4 Lagrange of Pyro II"));
        // A stop named on this PC counts as a name.
        let c = card();
        let labels = HashMap::from([(("m".to_string(), "b".to_string()), "Checkmate".to_string())]);
        assert_eq!(
            route_line(&c, &labels, &HashSet::new()).0,
            "Ruin Station \u{2192} Checkmate +2 \u{b7} Waste"
        );
    }

    #[test]
    fn route_line_says_a_pickup_is_from_a_screenshot() {
        let none = HashMap::new();
        let mut c = card();
        c.pickup_shot = true;
        let (line, full) = route_line(&c, &none, &HashSet::new());
        assert_eq!(line, "Ruin Station \u{2192} 3 stops \u{b7} Waste");
        assert!(full.starts_with("From Ruin Station (pickup from screenshot) to"));
        // Several pickups: counted on the card, listed on hover; the
        // markers count a place the text missed.
        c.pickup = None;
        c.pickup_shot = false;
        c.shot_pickups = vec!["Placeholder Yard".into(), "Placeholder Dock".into()];
        c.pickup_places = 3;
        let (line, full) = route_line(&c, &none, &HashSet::new());
        assert_eq!(line, "3 pickups \u{2192} 3 stops \u{b7} Waste");
        assert!(full.starts_with(
            "From 3 pickups: Placeholder Yard, Placeholder Dock (pickup from screenshot) to"
        ));
        c.shot_pickups.clear();
        assert!(route_line(&c, &none, &HashSet::new())
            .0
            .starts_with("Pickup not in log"));
    }

    #[test]
    fn route_line_marks_what_a_screenshot_named() {
        let mut c = card();
        let key = ("m".to_string(), "b".to_string());
        let labels = HashMap::from([(key.clone(), "Checkmate at the L4 Lagrange".to_string())]);
        let shot = HashSet::from([key]);
        let r = route_parts(&c, &labels, &shot);
        assert_eq!(r.short(), "Ruin Station \u{2192} Checkmate +2 \u{b7} Waste");
        assert!(r.to_shot && !r.from_shot && !r.cargo_shot);
        assert!(r
            .full
            .contains("Checkmate at the L4 Lagrange (name from your contract screenshot)"));
        // Not named by a screenshot: no mark.
        let plain = route_parts(&c, &labels, &HashSet::new());
        assert!(!plain.to_shot);
        assert!(!plain.full.contains("screenshot"));
        // Cargo read from a screenshot says so on hover.
        c.cargo_shot = true;
        let r = route_parts(&c, &labels, &HashSet::new());
        assert!(r.cargo_shot);
        assert!(r.full.ends_with("Waste (cargo from screenshot)"));
        // The open card lists the screenshot's name after the log's.
        c.dropoffs = vec!["Endgame".into()];
        assert_eq!(
            drop_lines(&c, &labels, &shot),
            [
                ("Endgame".to_string(), false),
                ("Checkmate at the L4 Lagrange".to_string(), true)
            ]
        );
        assert_eq!(
            drop_lines(&c, &labels, &HashSet::new()),
            [("Endgame".to_string(), false)]
        );
    }

    #[test]
    fn volume_adds_every_source_and_says_which() {
        let mut c = card();
        assert_eq!(volume(&c).missing, 3);
        assert_eq!(volume(&c).note(), None);
        c.scu_total = 10;
        c.scu_done = 4;
        c.stops[0].amount = Some((10, AmountFrom::Log));
        c.stops[1].amount = Some((5, AmountFrom::Typed));
        c.stops[1].done = true;
        c.stops[2].amount = Some((7, AmountFrom::Shot));
        let v = volume(&c);
        assert_eq!((v.delivered, v.total, v.missing), (9, 22, 0));
        assert_eq!(v.note(), Some("typed in or from screenshot"));
        c.stops[1].amount = None;
        assert_eq!(volume(&c).note(), Some("from screenshot"));
    }
}
