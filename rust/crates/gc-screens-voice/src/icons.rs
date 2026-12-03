//! Small vector glyphs for the voice buttons (the kit's fonts carry no
//! emoji, so Electron's 👥 🎤 🎙 🎧 ✕ are drawn instead).

use egui::{pos2, vec2, Color32, Painter, Rect, Shape, Stroke};

fn stroke(c: Color32) -> Stroke {
    Stroke::new(1.6, c)
}

/// Two heads and shoulders (the group).
pub fn people(p: &Painter, r: Rect, c: Color32) {
    let s = r.width();
    let c1 = r.center() + vec2(-s * 0.16, -s * 0.12);
    let c2 = r.center() + vec2(s * 0.2, -s * 0.06);
    p.circle_stroke(c1, s * 0.13, stroke(c));
    p.circle_stroke(c2, s * 0.11, stroke(c));
    let base = r.center().y + s * 0.34;
    p.add(arc(c1.x, base, s * 0.24, c));
    p.add(arc(c2.x + s * 0.02, base, s * 0.2, c));
}

fn arc(cx: f32, base: f32, rad: f32, c: Color32) -> Shape {
    let pts = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (i as f32 / 12.0);
            pos2(cx - rad * a.cos(), base - rad * a.sin())
        })
        .collect();
    Shape::line(pts, stroke(c))
}

/// A microphone; `slash` draws it struck through (muted).
pub fn mic(p: &Painter, r: Rect, c: Color32, slash: bool) {
    let s = r.width();
    let body = Rect::from_center_size(r.center() + vec2(0.0, -s * 0.12), vec2(s * 0.26, s * 0.42));
    p.rect_stroke(body, s * 0.13, stroke(c), egui::StrokeKind::Middle);
    // The cradle under the capsule.
    let pts = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (i as f32 / 12.0);
            pos2(
                r.center().x - s * 0.24 * a.cos(),
                r.center().y + s * 0.02 + s * 0.2 * a.sin(),
            )
        })
        .collect();
    p.add(Shape::line(pts, stroke(c)));
    let stem_top = pos2(r.center().x, r.center().y + s * 0.22);
    p.line_segment([stem_top, stem_top + vec2(0.0, s * 0.14)], stroke(c));
    p.line_segment(
        [
            stem_top + vec2(-s * 0.12, s * 0.14),
            stem_top + vec2(s * 0.12, s * 0.14),
        ],
        stroke(c),
    );
    if slash {
        p.line_segment(
            [
                r.left_top() + vec2(s * 0.2, s * 0.18),
                r.right_bottom() - vec2(s * 0.2, s * 0.18),
            ],
            Stroke::new(2.0, c),
        );
    }
}

/// A microphone with sound waves (push-to-talk or voice activity).
pub fn talk(p: &Painter, r: Rect, c: Color32) {
    let s = r.width();
    let inner = Rect::from_center_size(r.center() - vec2(s * 0.08, 0.0), r.size() * 0.85);
    mic(p, inner, c, false);
    for (i, rad) in [s * 0.16, s * 0.26].into_iter().enumerate() {
        let cx = inner.center().x + s * 0.12;
        let cy = inner.center().y - s * 0.1;
        let pts = (0..=8)
            .map(|k| {
                let a = -0.9 + 1.8 * (k as f32 / 8.0);
                pos2(cx + rad * a.cos(), cy + rad * a.sin())
            })
            .collect();
        let w = if i == 0 { 1.4 } else { 1.2 };
        p.add(Shape::line(pts, Stroke::new(w, c)));
    }
}

/// Headphones; `slash` draws them struck through (deafened).
pub fn headphones(p: &Painter, r: Rect, c: Color32, slash: bool) {
    let s = r.width();
    let cx = r.center().x;
    let cy = r.center().y + s * 0.04;
    let rad = s * 0.28;
    let pts = (0..=16)
        .map(|i| {
            let a = std::f32::consts::PI * (i as f32 / 16.0);
            pos2(cx - rad * a.cos(), cy - rad * a.sin())
        })
        .collect();
    p.add(Shape::line(pts, stroke(c)));
    for x in [cx - rad, cx + rad] {
        let cup = Rect::from_center_size(pos2(x, cy + s * 0.14), vec2(s * 0.22, s * 0.36));
        p.rect_filled(cup, s * 0.06, c);
    }
    if slash {
        p.line_segment(
            [
                r.left_top() + vec2(s * 0.2, s * 0.18),
                r.right_bottom() - vec2(s * 0.2, s * 0.18),
            ],
            Stroke::new(2.0, c),
        );
    }
}
