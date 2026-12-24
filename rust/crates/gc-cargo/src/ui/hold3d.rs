//! The 3D load plan view: the ship's grids with height, the planned boxes,
//! and bow, stern, ramp, port, starboard and up always marked.
//!
//! Drawn with egui's own painter, which the app's window draws through its
//! OpenGL (glow) backend: the 3D maths (an orthographic camera, faces
//! sorted far to near) is done here in Rust, so the same drawing shows in
//! the screen tests and needs no shader. Drag empty space to turn the view,
//! the mouse wheel to zoom, and drag a box to move it on its grid.

use crate::layouts::{Layout, Ramp, Side};
use crate::loadplan::{self, Placed};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

/// The camera: turn about the up axis, tilt, zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Cam {
    pub(super) yaw: f32,
    pub(super) pitch: f32,
    pub(super) zoom: f32,
}

impl Default for Cam {
    /// Seen from behind the stern, a little to port and above, as Erec's
    /// guide draws ships from the ramp.
    fn default() -> Self {
        Cam {
            yaw: std::f32::consts::PI + 0.55,
            pitch: 0.55,
            zoom: 1.0,
        }
    }
}

/// Ship space (cells: x across from port, y up, z along from the stern) to
/// the screen.
#[derive(Debug, Clone, Copy)]
pub(super) struct Proj {
    cam: Cam,
    mid: [f32; 3],
    scale: f32,
    center: Pos2,
}

impl Proj {
    /// Fits the ship's extent into `rect`.
    pub(super) fn fit(cam: Cam, extent: (u32, u32, u32), rect: Rect) -> Proj {
        let (mx, my, mz) = (extent.0 as f32, extent.1 as f32, extent.2 as f32);
        let mid = [mx / 2.0, my / 2.0, mz / 2.0];
        let mut p = Proj {
            cam,
            mid,
            scale: 1.0,
            center: rect.center(),
        };
        // Extent of the box corners (plus room for the markers) at scale 1.
        let pad = 3.0;
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for x in [-pad, mx + pad] {
            for y in [0.0, my + pad] {
                for z in [-pad, mz + pad] {
                    let (s, _) = p.raw([x, y, z]);
                    lo = lo.min(s);
                    hi = hi.max(s);
                }
            }
        }
        let size = (hi - lo).max(Vec2::splat(1.0));
        p.scale = (rect.width() / size.x).min(rect.height() / size.y) * cam.zoom;
        p.center = rect.center() - (lo + hi) / 2.0 * p.scale;
        p
    }

    /// Screen offset at scale 1 and depth (larger is nearer).
    fn raw(&self, p: [f32; 3]) -> (Vec2, f32) {
        let (x, y, z) = (p[0] - self.mid[0], p[1] - self.mid[1], p[2] - self.mid[2]);
        let (sy, cy) = self.cam.yaw.sin_cos();
        let (sp, cp) = self.cam.pitch.sin_cos();
        let x1 = x * cy - z * sy;
        let z1 = x * sy + z * cy;
        let y2 = y * cp - z1 * sp;
        let z2 = y * sp + z1 * cp;
        (Vec2::new(x1, -y2), z2)
    }

    pub(super) fn at(&self, p: [f32; 3]) -> Pos2 {
        let (s, _) = self.raw(p);
        self.center + s * self.scale
    }

    fn depth(&self, p: [f32; 3]) -> f32 {
        self.raw(p).1
    }

    /// A normal turned into view space: its depth part (> 0 faces the
    /// viewer).
    fn facing(&self, n: [f32; 3]) -> f32 {
        let (sy, cy) = self.cam.yaw.sin_cos();
        let (sp, cp) = self.cam.pitch.sin_cos();
        let z1 = n[0] * sy + n[2] * cy;
        n[1] * sp + z1 * cp
    }

    /// A move on screen as cells across and along the deck (None when the
    /// deck is seen edge on).
    pub(super) fn deck_delta(&self, d: Vec2) -> Option<(f32, f32)> {
        let o = self.at([0.0, 0.0, 0.0]);
        let ex = self.at([1.0, 0.0, 0.0]) - o;
        let ez = self.at([0.0, 0.0, 1.0]) - o;
        let det = ex.x * ez.y - ex.y * ez.x;
        if det.abs() < 1e-3 {
            return None;
        }
        let a = (d.x * ez.y - d.y * ez.x) / det;
        let b = (ex.x * d.y - ex.y * d.x) / det;
        Some((a, b))
    }
}

/// The colour of a contract's commodity.
pub(super) fn kind_color(commodity: Option<&str>) -> Color32 {
    let [r, g, b] = loadplan::kind(commodity).rgb();
    Color32::from_rgb(r, g, b)
}

fn shade(c: Color32, light: f32) -> Color32 {
    let f = 0.45 + 0.55 * light.clamp(0.0, 1.0);
    Color32::from_rgb(
        (c.r() as f32 * f) as u8,
        (c.g() as f32 * f) as u8,
        (c.b() as f32 * f) as u8,
    )
}

/// The six faces of a box: outward normal and corner indexes (corner bit 0
/// = +x, bit 1 = +y, bit 2 = +z).
const FACES: [([f32; 3], [usize; 4]); 6] = [
    ([-1.0, 0.0, 0.0], [0, 2, 6, 4]),
    ([1.0, 0.0, 0.0], [1, 5, 7, 3]),
    ([0.0, -1.0, 0.0], [0, 4, 5, 1]),
    ([0.0, 1.0, 0.0], [2, 3, 7, 6]),
    ([0.0, 0.0, -1.0], [0, 1, 3, 2]),
    ([0.0, 0.0, 1.0], [4, 6, 7, 5]),
];

fn corners(o: [f32; 3], s: [f32; 3]) -> [[f32; 3]; 8] {
    let mut c = [[0.0; 3]; 8];
    for (i, k) in c.iter_mut().enumerate() {
        *k = [
            o[0] + if i & 1 != 0 { s[0] } else { 0.0 },
            o[1] + if i & 2 != 0 { s[1] } else { 0.0 },
            o[2] + if i & 4 != 0 { s[2] } else { 0.0 },
        ];
    }
    c
}

/// A box in ship space.
pub(super) fn ship_box(layout: &Layout, b: &Placed) -> ([f32; 3], [f32; 3]) {
    let g = &layout.grids[b.grid];
    (
        [(g.x + b.x) as f32, (g.y + b.y) as f32, (g.z + b.z) as f32],
        [b.dx as f32, b.dy as f32, b.dz as f32],
    )
}

fn inside(poly: &[Pos2], p: Pos2) -> bool {
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let c = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        if c.abs() < f32::EPSILON {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// One box to draw: its place, fill, the contract's letter and whether its
/// contract is picked.
pub(super) struct Drawn<'a> {
    pub(super) placed: &'a Placed,
    pub(super) fill: Color32,
    pub(super) letter: char,
    pub(super) picked: bool,
}

/// What happened in the view this frame.
#[derive(Debug, Default)]
pub(super) struct ViewOut {
    /// A box was dragged and let go: its index and the new place on its
    /// grid (x, z).
    pub(super) moved: Option<(usize, u32, u32)>,
    /// A box was clicked: its index.
    pub(super) clicked: Option<usize>,
}

/// A box being dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct BoxDrag {
    pub(super) idx: usize,
    pub(super) total: Vec2,
}

/// A face to paint: depth, corners on screen, fill, edge, and the box it
/// belongs to (none for a grid floor).
type Face = (f32, Vec<Pos2>, Color32, Stroke, Option<usize>);

/// Draws the view and handles the mouse. `drag` is kept between frames.
pub(super) fn show(
    ui: &mut Ui,
    layout: &Layout,
    boxes: &[Drawn<'_>],
    cam: &mut Cam,
    drag: &mut Option<BoxDrag>,
    height: f32,
) -> ViewOut {
    let mut out = ViewOut::default();
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height),
        Sense::click_and_drag(),
    );
    // Screen readers (and the screen tests) get the marks in words: the
    // painted labels are not widgets.
    let words = format!(
        "3D view of the hold, {} boxes. Marked: {}.",
        boxes.len(),
        marker_names(layout)
            .into_iter()
            .map(str::to_string)
            .chain(load_marks(layout).into_iter().map(|m| m.2))
            .collect::<Vec<_>>()
            .join(", ")
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &words));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, gc_ui_kit::theme::sunken());
    let ext = loadplan::extent(layout);
    let proj = Proj::fit(*cam, ext, rect);
    let light = [0.35f32, 0.85, -0.4];
    // Faces of grids (floors) and boxes, far to near.
    let mut faces: Vec<Face> = Vec::new();
    for g in &layout.grids {
        let o = [g.x as f32, g.y as f32, g.z as f32];
        let c = corners(o, [g.w as f32, 0.0, g.l as f32]);
        let pts: Vec<Pos2> = [0, 1, 5, 4].iter().map(|i| proj.at(c[*i])).collect();
        let d = proj.depth([o[0] + g.w as f32 / 2.0, o[1], o[2] + g.l as f32 / 2.0]) - 1000.0;
        faces.push((
            d,
            pts,
            Color32::from_white_alpha(10),
            Stroke::new(1.0, Color32::from_white_alpha(60)),
            None,
        ));
    }
    let lifted = drag.and_then(|d| proj.deck_delta(d.total).map(|v| (d.idx, v)));
    for (i, b) in boxes.iter().enumerate() {
        let (mut o, s) = ship_box(layout, b.placed);
        if let Some((idx, (a, c))) = lifted {
            if idx == i {
                o[0] += a.round();
                o[2] += c.round();
            }
        }
        let cs = corners(o, s);
        for (n, idx) in FACES {
            if proj.facing(n) <= 0.0 {
                continue;
            }
            let pts: Vec<Pos2> = idx.iter().map(|k| proj.at(cs[*k])).collect();
            let centre = [
                o[0] + s[0] / 2.0 + n[0] * s[0] / 2.0,
                o[1] + s[1] / 2.0 + n[1] * s[1] / 2.0,
                o[2] + s[2] / 2.0 + n[2] * s[2] / 2.0,
            ];
            let l = n[0] * light[0] + n[1] * light[1] + n[2] * light[2];
            let stroke = if b.picked {
                Stroke::new(2.0, Color32::WHITE)
            } else {
                Stroke::new(1.0, Color32::from_black_alpha(160))
            };
            faces.push((proj.depth(centre), pts, shade(b.fill, l), stroke, Some(i)));
        }
    }
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Grid cell lines on the floors, under the boxes.
    for g in &layout.grids {
        let y = g.y as f32;
        for x in 1..g.w {
            let x = (g.x + x) as f32;
            painter.line_segment(
                [
                    proj.at([x, y, g.z as f32]),
                    proj.at([x, y, (g.z + g.l) as f32]),
                ],
                Stroke::new(0.5, Color32::from_white_alpha(22)),
            );
        }
        for z in 1..g.l {
            let z = (g.z + z) as f32;
            painter.line_segment(
                [
                    proj.at([g.x as f32, y, z]),
                    proj.at([(g.x + g.w) as f32, y, z]),
                ],
                Stroke::new(0.5, Color32::from_white_alpha(22)),
            );
        }
    }
    for (_, pts, fill, stroke, _) in &faces {
        painter.add(Shape::convex_polygon(pts.clone(), *fill, *stroke));
    }
    // Grid volumes as thin outlines, and grid numbers.
    for (k, g) in layout.grids.iter().enumerate() {
        let c = corners(
            [g.x as f32, g.y as f32, g.z as f32],
            [g.w as f32, g.h as f32, g.l as f32],
        );
        for (a, b) in [
            (0, 1),
            (1, 5),
            (5, 4),
            (4, 0),
            (2, 3),
            (3, 7),
            (7, 6),
            (6, 2),
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7),
        ] {
            painter.line_segment(
                [proj.at(c[a]), proj.at(c[b])],
                Stroke::new(1.0, Color32::from_white_alpha(45)),
            );
        }
        painter.text(
            proj.at([g.x as f32 + 0.3, g.y as f32, g.z as f32 + 0.3]),
            Align2::LEFT_TOP,
            format!("Grid {}", k + 1),
            FontId::proportional(11.0),
            Color32::from_white_alpha(150),
        );
    }
    // Each contract's letter on its highest box.
    let mut top: Vec<(char, [f32; 3], f32)> = Vec::new();
    for b in boxes {
        let (o, s) = ship_box(layout, b.placed);
        let p = [o[0] + s[0] / 2.0, o[1] + s[1], o[2] + s[2] / 2.0];
        match top.iter_mut().find(|t| t.0 == b.letter) {
            Some(t) if t.2 >= p[1] => {}
            Some(t) => *t = (b.letter, p, p[1]),
            None => top.push((b.letter, p, p[1])),
        }
    }
    for (letter, p, _) in top {
        let at = proj.at(p);
        painter.circle_filled(at, 9.0, Color32::from_black_alpha(170));
        painter.text(
            at,
            Align2::CENTER_CENTER,
            letter,
            FontId::proportional(12.0),
            Color32::WHITE,
        );
    }
    markers(&painter, &proj, layout, ext);
    let ink = Color32::from_rgb(0xe8, 0xed, 0xf5);
    for (face, out, words) in load_marks(layout) {
        let (a, b) = (proj.at(out), proj.at(face));
        painter.arrow(a, b - a, Stroke::new(2.0, gc_ui_kit::theme::accent()));
        let short = words.split(" loads").next().unwrap_or("").to_string();
        let galley =
            painter.layout_no_wrap(format!("LOAD {short}"), FontId::proportional(11.0), ink);
        let r = Rect::from_center_size(a, galley.size() + Vec2::new(8.0, 4.0));
        painter.rect_filled(r, 3.0, Color32::from_black_alpha(180));
        painter.galley(r.min + Vec2::new(4.0, 2.0), galley, ink);
    }
    // Mouse: wheel zooms; dragging a box moves it; dragging space turns.
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            cam.zoom = (cam.zoom * (scroll * 0.002).exp()).clamp(0.4, 4.0);
        }
    }
    let hit = |p: Pos2| {
        faces
            .iter()
            .rev()
            .find(|f| f.4.is_some() && inside(&f.1, p))
            .and_then(|f| f.4)
    };
    if resp.drag_started() {
        let at = resp.interact_pointer_pos();
        *drag = at.and_then(hit).map(|idx| BoxDrag {
            idx,
            total: Vec2::ZERO,
        });
    }
    if resp.dragged() {
        let d = resp.drag_delta();
        match drag.as_mut() {
            Some(bd) => bd.total += d,
            None => {
                cam.yaw -= d.x * 0.01;
                cam.pitch = (cam.pitch + d.y * 0.01).clamp(-0.3, 1.5);
            }
        }
    }
    if resp.drag_stopped() {
        if let Some(bd) = drag.take() {
            if let Some((a, c)) = proj.deck_delta(bd.total) {
                let b = boxes[bd.idx].placed;
                let x = (b.x as f32 + a.round()).max(0.0) as u32;
                let z = (b.z as f32 + c.round()).max(0.0) as u32;
                if (x, z) != (b.x, b.z) {
                    out.moved = Some((bd.idx, x, z));
                }
            }
        }
    }
    if resp.clicked() {
        out.clicked = resp.interact_pointer_pos().and_then(hit);
    }
    out
}

/// Bow, stern, port, starboard, up and the ramp, around the ship.
/// An arrow into each grid that loads by its own side (not the ship's
/// ramp): the point on its face, a point outside, and the words.
fn load_marks(layout: &Layout) -> Vec<([f32; 3], [f32; 3], String)> {
    let mut out = Vec::new();
    for (i, g) in layout.grids.iter().enumerate() {
        let Some(side) = g.load_from else {
            continue;
        };
        let (x0, y0, z0) = (g.x as f32, g.y as f32, g.z as f32);
        let (x1, y1, z1) = (x0 + g.w as f32, y0 + g.h as f32, z0 + g.l as f32);
        let (cx, cy, cz) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (z0 + z1) / 2.0);
        let (face, outp) = match side {
            Side::Rear => ([cx, cy, z0], [cx, cy, z0 - 1.5]),
            Side::Front => ([cx, cy, z1], [cx, cy, z1 + 1.5]),
            Side::Port => ([x0, cy, cz], [x0 - 1.5, cy, cz]),
            Side::Starboard => ([x1, cy, cz], [x1 + 1.5, cy, cz]),
            Side::Top => ([cx, y1, cz], [cx, y1 + 1.5, cz]),
            Side::Below => ([cx, y0, cz], [cx, y0 - 1.5, cz]),
        };
        out.push((
            face,
            outp,
            format!("Grid {} loads from the {}", i + 1, side.label()),
        ));
    }
    out
}

/// The marks drawn around the hold, in the order they are drawn.
fn marker_names(layout: &Layout) -> Vec<&'static str> {
    let mut v = if layout.ramp == Ramp::Unknown {
        vec!["BOW? (unknown)", "STERN? (unknown)"]
    } else {
        vec!["BOW", "STERN"]
    };
    v.extend(["PORT", "STARBOARD", "UP"]);
    match layout.ramp {
        Ramp::Stern | Ramp::Bow => v.push("RAMP"),
        Ramp::Port | Ramp::Starboard => v.push("DOOR"),
        Ramp::Outside => v.push("loaded from outside"),
        Ramp::Unknown => {}
    }
    v
}

fn markers(painter: &egui::Painter, proj: &Proj, layout: &Layout, ext: (u32, u32, u32)) {
    let (mx, my, mz) = (ext.0 as f32, ext.1 as f32, ext.2 as f32);
    let ink = Color32::from_rgb(0xe8, 0xed, 0xf5);
    let unknown = layout.ramp == Ramp::Unknown;
    let label = |p: [f32; 3], t: &str| {
        let at = proj.at(p);
        let galley = painter.layout_no_wrap(t.to_string(), FontId::proportional(12.0), ink);
        let r = Rect::from_center_size(at, galley.size() + Vec2::new(8.0, 4.0));
        painter.rect_filled(r, 3.0, Color32::from_black_alpha(180));
        painter.galley(r.min + Vec2::new(4.0, 2.0), galley, ink);
    };
    let (bow, stern) = if unknown {
        ("BOW? (unknown)", "STERN? (unknown)")
    } else {
        ("BOW", "STERN")
    };
    label([mx / 2.0, 0.0, mz + 2.0], bow);
    label([mx / 2.0, 0.0, -2.0], stern);
    label([-2.0, 0.0, mz / 2.0], "PORT");
    label([mx + 2.0, 0.0, mz / 2.0], "STARBOARD");
    let base = [-1.0, 0.0, -1.0];
    let tip = [-1.0, my + 2.0, -1.0];
    painter.arrow(
        proj.at(base),
        proj.at(tip) - proj.at(base),
        Stroke::new(1.5, ink),
    );
    label(tip, "UP");
    match layout.ramp {
        Ramp::Stern => label([mx / 2.0, my / 2.0, -0.6], "RAMP"),
        Ramp::Bow => label([mx / 2.0, my / 2.0, mz + 0.6], "RAMP"),
        Ramp::Port => label([-0.6, my / 2.0, mz / 2.0], "DOOR"),
        Ramp::Starboard => label([mx + 0.6, my / 2.0, mz / 2.0], "DOOR"),
        Ramp::Outside => label([mx / 2.0, my + 1.0, -0.6], "loaded from outside"),
        Ramp::Unknown => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 400.0))
    }

    #[test]
    fn the_ship_fits_the_view_and_up_is_up() {
        let p = Proj::fit(Cam::default(), (6, 4, 12), rect());
        for x in [0.0, 6.0] {
            for y in [0.0, 4.0] {
                for z in [0.0, 12.0] {
                    assert!(rect().expand(1.0).contains(p.at([x, y, z])));
                }
            }
        }
        assert!(p.at([3.0, 4.0, 6.0]).y < p.at([3.0, 0.0, 6.0]).y);
        // Looking down from above the stern: the top and the stern face show.
        assert!(p.facing([0.0, 1.0, 0.0]) > 0.0);
        assert!(p.facing([0.0, 0.0, -1.0]) > 0.0);
        assert!(p.facing([0.0, -1.0, 0.0]) < 0.0);
        // The stern is nearer than the bow.
        assert!(p.depth([3.0, 0.0, 0.0]) > p.depth([3.0, 0.0, 12.0]));
    }

    #[test]
    fn a_screen_drag_maps_back_to_deck_cells() {
        let p = Proj::fit(Cam::default(), (6, 4, 12), rect());
        let d = p.at([2.0, 0.0, 3.0]) - p.at([0.0, 0.0, 0.0]);
        let (a, b) = p.deck_delta(d).unwrap();
        assert!((a - 2.0).abs() < 1e-3 && (b - 3.0).abs() < 1e-3);
    }

    #[test]
    fn points_in_a_face() {
        let sq = [
            Pos2::new(0.0, 0.0),
            Pos2::new(10.0, 0.0),
            Pos2::new(10.0, 10.0),
            Pos2::new(0.0, 10.0),
        ];
        assert!(inside(&sq, Pos2::new(5.0, 5.0)));
        assert!(!inside(&sq, Pos2::new(15.0, 5.0)));
    }
}
