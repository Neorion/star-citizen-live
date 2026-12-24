//! Painted charts: the mission-outcome donut (`MissionOutcomesChart`), the
//! stacked outcome bars (by type, by faction) and the "When you fly"
//! heatmap (`ActivityHeatmap`). Each is a free function, reusable by other
//! screens (profile pages use the heatmap).

use crate::model::{outcome_label, HeatCell, Mission, OUTCOMES};
use egui::{
    pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
};
use gc_ui_kit::theme;
use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};

/// Colour of an outcome (`OC[o].c`).
pub fn outcome_color(o: &str) -> Color32 {
    match o {
        "Complete" => theme::success(),
        "Abandon" => theme::warning(),
        "Fail" => theme::hostile(),
        _ => theme::neutral(),
    }
}

fn selected(sel: &Option<BTreeSet<String>>, v: &str) -> bool {
    sel.as_ref().is_none_or(|s| s.is_empty() || s.contains(v))
}

/// Outcome counts in display order, zero counts left out.
pub fn outcome_counts(missions: &[Mission]) -> Vec<(&'static str, usize)> {
    OUTCOMES
        .iter()
        .map(|o| {
            (
                *o,
                missions
                    .iter()
                    .filter(|m| m.outcome.as_deref() == Some(*o))
                    .count(),
            )
        })
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// Missions with no outcome yet (still open, or the log ended before one
/// was written). The bars count them, the donut does not.
pub fn open_count(missions: &[Mission]) -> usize {
    missions
        .iter()
        .filter(|m| m.outcome.as_deref().is_none_or(|o| !OUTCOMES.contains(&o)))
        .count()
}

fn wedge(center: Pos2, r: f32, a0: f32, a1: f32, fill: Color32) -> Vec<Shape> {
    // Split into convex pieces of at most 30 degrees.
    let steps = (((a1 - a0) / (PI / 6.0)).ceil() as usize).max(1);
    let mut out = Vec::with_capacity(steps);
    for i in 0..steps {
        let s0 = a0 + (a1 - a0) * i as f32 / steps as f32;
        let s1 = a0 + (a1 - a0) * (i + 1) as f32 / steps as f32;
        let mut pts = vec![center];
        let segs = 8;
        for k in 0..=segs {
            let a = s0 + (s1 - s0) * k as f32 / segs as f32;
            pts.push(center + vec2(a.cos(), a.sin()) * r);
        }
        out.push(Shape::convex_polygon(pts, fill, Stroke::NONE));
    }
    out
}

/// The outcome donut with its legend. Slices and legend rows of outcomes
/// outside `sel` are dimmed. Returns the outcome the user clicked.
pub fn outcomes_donut(
    ui: &mut Ui,
    missions: &[Mission],
    sel: &Option<BTreeSet<String>>,
) -> Option<&'static str> {
    let counts = outcome_counts(missions);
    let total: usize = counts.iter().map(|c| c.1).sum();
    if total == 0 {
        ui.label(egui::RichText::new("no ended missions in range yet").color(theme::muted()));
        return None;
    }
    let mut clicked = None;
    ui.horizontal(|ui| {
        let size = 150.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
        let c = rect.center();
        let r = size / 2.0 - 6.0;
        let mut a = -PI / 2.0;
        let mut spans = Vec::new();
        let p = ui.painter();
        for (o, n) in &counts {
            let a1 = a + *n as f32 / total as f32 * TAU;
            let op = if selected(sel, o) { 1.0 } else { 0.3 };
            for s in wedge(c, r, a, a1, theme::fade(outcome_color(o), op)) {
                p.add(s);
            }
            spans.push((*o, a, a1));
            a = a1;
        }
        p.circle_filled(c, r * 0.6, theme::controls());
        p.text(
            c - vec2(0.0, 6.0),
            Align2::CENTER_CENTER,
            total.to_string(),
            FontId::new(21.0, theme::display()),
            theme::ink_strong(),
        );
        p.text(
            c + vec2(0.0, 12.0),
            Align2::CENTER_CENTER,
            "ended",
            FontId::proportional(10.0),
            theme::muted(),
        );
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Unknown,
                true,
                format!("Mission outcomes: {total} ended missions"),
            )
        });
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let v = pos - c;
                if v.length() <= r && v.length() >= r * 0.6 {
                    let mut ang = v.y.atan2(v.x);
                    if ang < -PI / 2.0 {
                        ang += TAU;
                    }
                    clicked = spans
                        .iter()
                        .find(|(_, a0, a1)| ang >= *a0 && ang < *a1)
                        .map(|s| s.0);
                }
            }
        }
        ui.add_space(12.0);
        ui.vertical(|ui| {
            for (o, n) in &counts {
                let on = selected(sel, o);
                let label = format!("{}: {n}", outcome_label(o));
                let (rect, resp) = ui.allocate_exact_size(vec2(170.0, 22.0), Sense::click());
                let p = ui.painter();
                let ink = if on { theme::ink() } else { theme::faint() };
                p.rect_filled(
                    Rect::from_center_size(
                        pos2(rect.left() + 6.0, rect.center().y),
                        vec2(11.0, 11.0),
                    ),
                    2.0,
                    theme::fade(outcome_color(o), if on { 1.0 } else { 0.3 }),
                );
                p.text(
                    pos2(rect.left() + 18.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    outcome_label(o),
                    FontId::proportional(12.0),
                    ink,
                );
                p.text(
                    pos2(rect.right(), rect.center().y),
                    Align2::RIGHT_CENTER,
                    n.to_string(),
                    FontId::proportional(12.0),
                    if on {
                        theme::ink_strong()
                    } else {
                        theme::faint()
                    },
                );
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone())
                });
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    clicked = Some(*o);
                }
            }
        });
    });
    clicked
}

/// Stacked horizontal outcome bars per group (`rBarsHtml`, `rFactionHtml`).
/// `group` maps a mission to its row key; `row_on` dims rows outside the
/// row filter; `sort_by_total` orders rows by count (factions) instead of
/// first-seen (types). Returns the clicked row key.
pub fn outcome_bars(
    ui: &mut Ui,
    id: &str,
    missions: &[Mission],
    group: impl Fn(&Mission) -> &str,
    row_on: impl Fn(&str) -> bool,
    outcome_on: impl Fn(&str) -> bool,
    sort_by_total: bool,
) -> Option<String> {
    let mut order: Vec<String> = Vec::new();
    let mut by: BTreeMap<String, ([usize; 4], usize)> = BTreeMap::new();
    for m in missions {
        let k = group(m).to_string();
        if !by.contains_key(&k) {
            order.push(k.clone());
        }
        let e = by.entry(k).or_default();
        if let Some(i) = m
            .outcome
            .as_deref()
            .and_then(|o| OUTCOMES.iter().position(|x| *x == o))
        {
            e.0[i] += 1;
        }
        e.1 += 1;
    }
    if order.is_empty() {
        ui.label(egui::RichText::new("no missions in range yet").color(theme::muted()));
        return None;
    }
    if sort_by_total {
        order.sort_by(|a, b| by[b].1.cmp(&by[a].1));
    }
    let max = by.values().map(|v| v.1).max().unwrap_or(1).max(1) as f32;
    let mut clicked = None;
    let w = ui.available_width().min(520.0);
    let label_w = (w * 0.38).clamp(90.0, 200.0);
    let bar_w = (w - label_w - 40.0).max(60.0);
    for k in &order {
        let (counts, tot) = by[k];
        let on = row_on(k);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, 2.0, theme::wash());
        }
        let ink = if on { theme::muted() } else { theme::faint() };
        let galley = p.layout(k.clone(), FontId::proportional(11.0), ink, label_w - 8.0);
        p.galley(
            pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0),
            galley,
            ink,
        );
        let mut x = rect.left() + label_w;
        for (i, o) in OUTCOMES.iter().enumerate() {
            let bw = counts[i] as f32 / max * bar_w;
            if bw > 0.0 {
                let op = if on && outcome_on(o) { 1.0 } else { 0.4 };
                p.rect_filled(
                    Rect::from_min_size(pos2(x, rect.center().y - 6.5), vec2(bw, 13.0)),
                    0.0,
                    theme::fade(outcome_color(o), op),
                );
                x += bw;
            }
        }
        // Missions with no outcome yet (still open, or the log ends first):
        // counted in the total like the JS, drawn as a hollow tail so the
        // bar length matches the number beside it.
        let open = tot - counts.iter().sum::<usize>();
        if open > 0 {
            let bw = open as f32 / max * bar_w;
            p.rect(
                Rect::from_min_size(pos2(x, rect.center().y - 6.5), vec2(bw, 13.0)),
                0.0,
                theme::fade(theme::neutral(), if on { 0.18 } else { 0.08 }),
                Stroke::new(
                    1.0,
                    theme::fade(theme::neutral(), if on { 0.6 } else { 0.25 }),
                ),
                StrokeKind::Inside,
            );
        }
        p.text(
            pos2(rect.left() + label_w + bar_w + 6.0, rect.center().y),
            Align2::LEFT_CENTER,
            tot.to_string(),
            FontId::proportional(11.0),
            if on {
                theme::ink_strong()
            } else {
                theme::faint()
            },
        );
        let label = format!("{id} {k}: {tot}");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            clicked = Some(k.clone());
        }
    }
    clicked
}

pub const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Sum heat cells into a 7x24 grid; returns the grid and its maximum.
pub fn heat_grid(cells: &[HeatCell]) -> ([[f64; 24]; 7], f64) {
    let mut g = [[0f64; 24]; 7];
    for c in cells {
        if (0..7).contains(&c.d) && (0..24).contains(&c.h) {
            g[c.d as usize][c.h as usize] += c.n;
        }
    }
    let mx = g.iter().flatten().copied().fold(0.0, f64::max);
    (g, mx)
}

/// Accent opacity of a heatmap cell (`renderHeatSvg`): 0 when empty, then
/// 0.15 rising to 1.0 at the busiest cell. On the dark theme a busier cell
/// is brighter, so the legend says "brighter = busier".
pub fn heat_opacity(v: f64, mx: f64) -> f32 {
    if v > 0.0 && mx > 0.0 {
        0.15 + 0.85 * (v / mx) as f32
    } else {
        0.0
    }
}

/// The "When you fly" week-by-hour heatmap (`renderHeatSvg`). Brighter =
/// busier. Shows an empty note when there is no activity.
pub fn activity_heatmap(ui: &mut Ui, cells: &[HeatCell]) -> Response {
    let (g, mx) = heat_grid(cells);
    if mx <= 0.0 {
        return ui.label(egui::RichText::new("no activity in range yet").color(theme::muted()));
    }
    let lw = 34.0;
    let top = 16.0;
    let avail = ui.available_width().min(760.0);
    let cw = ((avail - lw) / 24.0).clamp(10.0, 28.0);
    let ch = 16.0;
    let size = vec2(lw + 24.0 * cw, top + 7.0 * ch + 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    for h in [0, 6, 12, 18] {
        p.text(
            pos2(rect.left() + lw + h as f32 * cw, rect.top() + 6.0),
            Align2::LEFT_CENTER,
            format!("{h}:00"),
            FontId::proportional(10.0),
            theme::faint(),
        );
    }
    let mut hovered: Option<(usize, usize)> = None;
    let pointer = resp.hover_pos();
    for (d, row) in g.iter().enumerate() {
        let y = rect.top() + top + d as f32 * ch;
        p.text(
            pos2(rect.left(), y + ch / 2.0 - 1.0),
            Align2::LEFT_CENTER,
            DAYS[d],
            FontId::proportional(10.5),
            theme::muted(),
        );
        for (h, v) in row.iter().enumerate() {
            let cell = Rect::from_min_size(
                pos2(rect.left() + lw + h as f32 * cw, y),
                vec2(cw - 2.0, ch - 2.0),
            );
            let op = heat_opacity(*v, mx);
            p.rect(
                cell,
                2.0,
                theme::fade(theme::accent(), op),
                Stroke::new(0.5, theme::line()),
                StrokeKind::Inside,
            );
            if pointer.is_some_and(|pp| cell.contains(pp)) {
                hovered = Some((d, h));
            }
        }
    }
    let busiest = g
        .iter()
        .enumerate()
        .flat_map(|(d, r)| r.iter().enumerate().map(move |(h, v)| (d, h, *v)))
        .fold((0, 0, 0.0), |a, b| if b.2 > a.2 { b } else { a });
    let summary = format!(
        "When you fly: busiest {} {}:00 ({})",
        DAYS[busiest.0], busiest.1, busiest.2
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, true, summary.clone()));
    if let Some((d, h)) = hovered {
        resp.clone()
            .on_hover_text(format!("{} {h}:00 \u{2014} {}", DAYS[d], g[d][h]));
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_sums_and_ignores_out_of_range() {
        let cells = [
            HeatCell { d: 2, h: 7, n: 2.0 },
            HeatCell { d: 2, h: 7, n: 3.0 },
            HeatCell { d: 9, h: 1, n: 5.0 },
        ];
        let (g, mx) = heat_grid(&cells);
        assert_eq!(g[2][7], 5.0);
        assert_eq!(mx, 5.0);
    }

    #[test]
    fn counts_skip_zero_outcomes() {
        let m = |o: &str| Mission {
            outcome: Some(o.into()),
            ..Default::default()
        };
        let c = outcome_counts(&[m("Fail"), m("Complete"), m("Fail")]);
        assert_eq!(c, vec![("Complete", 1), ("Fail", 2)]);
    }

    #[test]
    fn busier_heat_cells_are_brighter() {
        assert_eq!(heat_opacity(0.0, 4.0), 0.0);
        assert!(heat_opacity(1.0, 4.0) < heat_opacity(2.0, 4.0));
        assert_eq!(heat_opacity(4.0, 4.0), 1.0);
        // On the dark panel the busiest cell is the brightest.
        let lum = |c: Color32| c.r() as u32 + c.g() as u32 + c.b() as u32;
        let cell = |v| {
            theme::blend(
                theme::panel(),
                theme::fade(theme::accent(), heat_opacity(v, 4.0)),
            )
        };
        assert!(lum(cell(4.0)) > lum(cell(1.0)));
    }

    #[test]
    fn donut_total_plus_open_equals_bar_total() {
        let m = |o: Option<&str>| Mission {
            outcome: o.map(Into::into),
            ..Default::default()
        };
        let ms = [m(Some("Complete")), m(None), m(Some("Fail")), m(None)];
        let ended: usize = outcome_counts(&ms).iter().map(|c| c.1).sum();
        assert_eq!(ended, 2);
        assert_eq!(open_count(&ms), 2);
        assert_eq!(ended + open_count(&ms), ms.len());
    }
}
