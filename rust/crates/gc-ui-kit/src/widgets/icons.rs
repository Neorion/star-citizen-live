//! A handful of vector glyphs drawn with strokes, so they never depend on font coverage.

use egui::{pos2, Color32, Painter, Pos2, Rect, Stroke};

/// Check mark inside `rect`.
pub fn check(p: &Painter, rect: Rect, color: Color32) {
    let s = Stroke::new(1.6, color);
    let c = rect.center();
    let u = rect.width() / 2.0;
    p.line_segment(
        [
            pos2(c.x - 0.6 * u, c.y),
            pos2(c.x - 0.15 * u, c.y + 0.45 * u),
        ],
        s,
    );
    p.line_segment(
        [
            pos2(c.x - 0.15 * u, c.y + 0.45 * u),
            pos2(c.x + 0.65 * u, c.y - 0.45 * u),
        ],
        s,
    );
}

/// An X inside `rect`.
pub fn cross(p: &Painter, rect: Rect, color: Color32) {
    let s = Stroke::new(1.6, color);
    let r = rect.shrink(rect.width() * 0.2);
    p.line_segment([r.left_top(), r.right_bottom()], s);
    p.line_segment([r.right_top(), r.left_bottom()], s);
}

/// An exclamation mark inside `rect`.
pub fn exclaim(p: &Painter, rect: Rect, color: Color32) {
    let s = Stroke::new(1.8, color);
    let c = rect.center();
    let u = rect.height() / 2.0;
    p.line_segment([pos2(c.x, c.y - 0.6 * u), pos2(c.x, c.y + 0.15 * u)], s);
    p.circle_filled(pos2(c.x, c.y + 0.55 * u), 1.1, color);
}

/// A filled triangle pointing up (`up = true`) or down, centred at `c`, `size` wide.
pub fn caret(p: &Painter, c: Pos2, size: f32, up: bool, color: Color32) {
    let h = size * 0.6;
    let (a, b) = if up {
        (c.y + h / 2.0, c.y - h / 2.0)
    } else {
        (c.y - h / 2.0, c.y + h / 2.0)
    };
    p.add(egui::Shape::convex_polygon(
        vec![
            pos2(c.x - size / 2.0, a),
            pos2(c.x + size / 2.0, a),
            pos2(c.x, b),
        ],
        color,
        Stroke::NONE,
    ));
}
