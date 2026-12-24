//! Profile decorations: cut corners, corner brackets, glow, text halos and segmented meters.
//!
//! Every function here draws the plain Clean look when the active profile has the decoration
//! off, so screens can call them unconditionally.

use egui::epaint::{PathShape, PathStroke};
use egui::{
    pos2, vec2, Color32, Frame, Galley, InnerResponse, Painter, Pos2, Rect, Shape, Stroke,
    StrokeKind, Ui,
};
use std::sync::Arc;

use crate::theme;

/// The glow shadow of the active profile, if it has one.
pub fn glow() -> Option<egui::epaint::Shadow> {
    theme::effects().glow.map(|color| egui::epaint::Shadow {
        offset: [0, 0],
        blur: 16,
        spread: 0,
        color,
    })
}

/// The eight corners of `rect` with its top-left and bottom-right corners cut by `cut`, clockwise
/// from the top left.
pub fn chamfer_points(rect: Rect, cut: f32) -> Vec<Pos2> {
    let c = cut
        .min(rect.width() / 3.0)
        .min(rect.height() / 3.0)
        .max(0.0);
    vec![
        pos2(rect.left() + c, rect.top()),
        rect.right_top(),
        pos2(rect.right(), rect.bottom() - c),
        pos2(rect.right() - c, rect.bottom()),
        rect.left_bottom(),
        pos2(rect.left(), rect.top() + c),
    ]
}

/// A surface for `rect` in the active profile: cut corners or rounded, `fill` and a hairline of
/// `stroke`, with the profile's glow underneath.
pub fn surface_shapes(rect: Rect, fill: Color32, stroke: Stroke) -> Vec<Shape> {
    let fx = theme::effects();
    let mut out = Vec::with_capacity(3);
    if let Some(g) = glow() {
        out.push(g.as_shape(rect, theme::radius()).into());
    }
    if fx.chamfer > 0.0 {
        let pts = chamfer_points(rect.shrink(stroke.width / 2.0), fx.chamfer);
        out.push(Shape::Path(PathShape {
            points: pts,
            closed: true,
            fill,
            stroke: PathStroke::new(stroke.width, stroke.color),
        }));
    } else {
        out.push(Shape::rect_filled(rect, theme::radius(), fill));
        if stroke.width > 0.0 {
            out.push(Shape::rect_stroke(
                rect,
                theme::radius(),
                stroke,
                StrokeKind::Inside,
            ));
        }
    }
    out
}

/// Paints [`surface_shapes`] now.
pub fn surface(p: &Painter, rect: Rect, fill: Color32, stroke: Stroke) {
    p.extend(surface_shapes(rect, fill, stroke));
}

/// Corner brackets around `rect` when the profile has them.
pub fn brackets(p: &Painter, rect: Rect) {
    let Some(color) = theme::effects().brackets else {
        return;
    };
    let len = 10.0_f32.min(rect.width() / 4.0).min(rect.height() / 4.0);
    let s = Stroke::new(1.5, color);
    let r = rect.shrink(0.5);
    for (corner, dx, dy) in [
        (r.left_top(), 1.0, 1.0),
        (r.right_top(), -1.0, 1.0),
        (r.right_bottom(), -1.0, -1.0),
        (r.left_bottom(), 1.0, -1.0),
    ] {
        p.line_segment([corner, corner + vec2(dx * len, 0.0)], s);
        p.line_segment([corner, corner + vec2(0.0, dy * len)], s);
    }
}

/// Shows `add` inside `frame`, drawing the frame as a profile surface (cut corners, glow,
/// brackets) instead of the plain rounded rectangle.
pub fn show<R>(ui: &mut Ui, frame: Frame, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let fx = theme::effects();
    if fx.chamfer <= 0.0 && fx.glow.is_none() && fx.brackets.is_none() {
        return frame.show(ui, add);
    }
    let fill = frame.fill;
    let stroke = frame.stroke;
    let bg = ui.painter().add(Shape::Noop);
    let inner = Frame {
        fill: Color32::TRANSPARENT,
        stroke: Stroke::NONE,
        shadow: egui::epaint::Shadow::NONE,
        ..frame
    }
    .show(ui, add);
    let rect = inner.response.rect;
    ui.painter()
        .set(bg, Shape::Vec(surface_shapes(rect, fill, stroke)));
    brackets(ui.painter(), rect);
    inner
}

/// Paints `galley` at `pos` in `color`, with a soft halo when the profile has text glow.
pub fn glowing_text(p: &Painter, pos: Pos2, galley: Arc<Galley>, color: Color32) {
    if theme::effects().text_glow {
        let halo = theme::fade(color, 0.16);
        for (dx, dy) in [
            (-1.5, 0.0),
            (1.5, 0.0),
            (0.0, -1.5),
            (0.0, 1.5),
            (-1.0, -1.0),
            (1.0, 1.0),
            (-1.0, 1.0),
            (1.0, -1.0),
        ] {
            p.galley_with_override_text_color(pos + vec2(dx, dy), galley.clone(), halo);
        }
    }
    p.galley(pos, galley, color);
}

/// A gauge in `rect` filled to `value` (0 to 1) in `color` over the sunken well: one bar, or
/// segments when the profile draws segmented gauges.
pub fn meter(p: &Painter, rect: Rect, value: f32, color: Color32) {
    let v = value.clamp(0.0, 1.0);
    if theme::effects().segmented {
        let n = ((rect.width() / 9.0).floor() as usize).clamp(4, 24);
        let gap = 2.0;
        let w = (rect.width() - gap * (n as f32 - 1.0)) / n as f32;
        let lit = (v * n as f32).round() as usize;
        for i in 0..n {
            let x = rect.left() + i as f32 * (w + gap);
            let seg = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
            let c = if i < lit { color } else { theme::sunken() };
            p.rect_filled(seg, 0.0, c);
        }
        return;
    }
    let r = theme::radius().nw.max(2) as f32;
    p.rect_filled(rect, r, theme::sunken());
    let mut fill = rect;
    fill.set_width(rect.width() * v);
    p.rect_filled(fill, r, color);
}

// ----- window-wide effects -----

/// How long the Bridge start-up sequence runs, in seconds.
pub const BOOT_SECS: f32 = 1.4;

/// How often to redraw while something moves (about 30 frames a second), or `None` when the
/// active look has nothing moving now.
pub fn repaint_interval() -> Option<std::time::Duration> {
    let fx = theme::effects();
    (theme::motion() && (fx.sweep || fx.stars)).then(|| std::time::Duration::from_millis(33))
}

/// A small, fixed pseudo-random sequence (so the star field is the same on every run).
fn hash(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    (x & 0xffff) as f32 / 65535.0
}

/// A soft round blob: `color` in the middle fading to nothing at `radius`.
fn blob(center: Pos2, radius: f32, color: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    let n = 40;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(
            center + vec2(a.cos(), a.sin()) * radius,
            Color32::TRANSPARENT,
        );
    }
    for i in 1..=n as u32 {
        mesh.add_triangle(0, i, i + 1);
    }
    Shape::mesh(mesh)
}

/// Paints the profile's backdrop over `rect` (Bridge: background colour, nebula and a drifting
/// star field). Does nothing for profiles without one. Call it before any panel is drawn.
/// `time` is in seconds; the field stands still while [`theme::motion`] is off.
pub fn backdrop(p: &Painter, rect: Rect, time: f64) {
    if !theme::effects().stars {
        return;
    }
    let t = if theme::motion() { time as f32 } else { 0.0 };
    p.rect_filled(rect, 0.0, theme::bg());
    let accent = theme::accent();
    p.add(blob(
        rect.lerp_inside(vec2(0.18, 0.22)),
        rect.width().max(rect.height()) * 0.45,
        theme::fade(Color32::from_rgb(0x5b, 0x3d, 0xc8), 0.16),
    ));
    p.add(blob(
        rect.lerp_inside(vec2(0.85, 0.75)),
        rect.width().max(rect.height()) * 0.4,
        theme::fade(accent, 0.07),
    ));
    for i in 0..180u32 {
        let depth = 0.3 + hash(i * 3 + 2) * 0.7;
        let x = (hash(i * 3) * rect.width() + t * 4.0 * depth).rem_euclid(rect.width());
        let y = hash(i * 3 + 1) * rect.height();
        let twinkle = 0.65 + 0.35 * ((t * (0.6 + depth) + i as f32).sin());
        let a = (0.25 + 0.55 * depth) * twinkle;
        p.circle_filled(
            pos2(rect.left() + x, rect.top() + y),
            0.5 + depth * 0.9,
            theme::fade(Color32::WHITE, a),
        );
    }
}

/// Paints the profile's screen effects over `rect`: scan lines, and while motion is allowed a
/// slow band of light sweeping down. Paint on a foreground layer, after everything else.
pub fn screen_effects(p: &Painter, rect: Rect, time: f64) {
    let fx = theme::effects();
    if fx.scan_lines {
        let line = Color32::from_black_alpha(34);
        let mut y = rect.top() + 1.0;
        while y < rect.bottom() {
            p.hline(rect.x_range(), y, Stroke::new(1.0, line));
            y += 3.0;
        }
    }
    if fx.sweep && theme::motion() {
        let period = 7.0;
        let band = 160.0;
        let phase = (time % period) as f32 / period as f32;
        let y = rect.top() - band + phase * (rect.height() + band * 2.0);
        let c = theme::fade(theme::accent(), 0.06);
        let mut mesh = egui::Mesh::default();
        let (l, r) = (rect.left(), rect.right());
        for (yy, col) in [
            (y - band, Color32::TRANSPARENT),
            (y, c),
            (y + band * 0.25, Color32::TRANSPARENT),
        ] {
            mesh.colored_vertex(pos2(l, yy), col);
            mesh.colored_vertex(pos2(r, yy), col);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 2, 3);
        mesh.add_triangle(2, 3, 4);
        mesh.add_triangle(3, 4, 5);
        p.add(Shape::mesh(mesh));
    }
}

/// Paints the Bridge start-up sequence `elapsed` seconds after the profile was switched on.
/// Returns `true` while it is still running. Skipped (returns `false`) when the profile has no
/// start-up or motion is off.
pub fn boot(p: &Painter, rect: Rect, elapsed: f32) -> bool {
    if !theme::effects().boot || theme::reduce_motion() || elapsed >= BOOT_SECS {
        return false;
    }
    let k = elapsed / BOOT_SECS;
    // Hold dark, then fade out over the last 40 %.
    let veil = if k < 0.6 { 1.0 } else { 1.0 - (k - 0.6) / 0.4 };
    p.rect_filled(rect, 0.0, theme::fade(theme::bg(), veil));
    let accent = theme::accent();
    let c = rect.center();
    let w = (rect.width() * 0.4) * (k / 0.6).min(1.0);
    p.hline(
        (c.x - w / 2.0)..=(c.x + w / 2.0),
        c.y + 22.0,
        Stroke::new(2.0, theme::fade(accent, veil)),
    );
    let text = if k < 0.3 {
        "INITIALIZING"
    } else {
        "BRIDGE ONLINE"
    };
    p.text(
        c,
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::new(22.0, theme::display()),
        theme::fade(theme::ink_strong(), veil),
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Look, Profile, BRIDGE_ACCENTS};

    #[test]
    fn clean_surface_is_one_rounded_rect_and_stroke() {
        theme::set_look(Look::default());
        let s = surface_shapes(
            Rect::from_min_size(Pos2::ZERO, vec2(100.0, 40.0)),
            Color32::RED,
            Stroke::new(1.0, Color32::BLUE),
        );
        assert_eq!(s.len(), 2);
        assert!(glow().is_none());
    }

    #[test]
    fn flight_deck_cuts_two_corners() {
        theme::set_look(Look::new(Profile::FlightDeck, BRIDGE_ACCENTS[0].1));
        let s = surface_shapes(
            Rect::from_min_size(Pos2::ZERO, vec2(100.0, 40.0)),
            Color32::RED,
            Stroke::new(1.0, Color32::BLUE),
        );
        assert_eq!(s.len(), 1);
        assert!(matches!(&s[0], Shape::Path(p) if p.points.len() == 6 && p.closed));
        theme::set_look(Look::default());
    }

    #[test]
    fn hologram_adds_a_glow() {
        theme::set_look(Look::new(Profile::Hologram, BRIDGE_ACCENTS[0].1));
        assert!(glow().is_some());
        theme::set_look(Look::default());
    }
}
