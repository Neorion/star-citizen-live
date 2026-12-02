//! Painter helpers shared by the three map layers.

use crate::model::{pal, Speck};
use crate::util::with_alpha;
use egui::epaint::{Mesh, Vertex};
use egui::{
    Align2, Color32, FontId, Id, Painter, Pos2, Rect, Response, Sense, Shape, TextureId, Ui, Vec2,
    WidgetInfo, WidgetType,
};

/// The square a `viewBox="0 0 100 100"` SVG with `xMidYMid meet` draws in.
pub fn fit_square(stage: Rect) -> Rect {
    fit_ratio(stage, 1.0)
}

/// The largest `w:h = ratio` rect centred in `stage`.
pub fn fit_ratio(stage: Rect, ratio: f32) -> Rect {
    let w = stage.width().min(stage.height() * ratio).max(1.0);
    let h = (w / ratio).max(1.0);
    Rect::from_center_size(stage.center(), Vec2::new(w, h))
}

/// A point in 0..100 viewBox units inside `sq`.
pub fn at(sq: Rect, x: f32, y: f32) -> Pos2 {
    Pos2::new(
        sq.left() + x / 100.0 * sq.width(),
        sq.top() + y / 100.0 * sq.height(),
    )
}

/// viewBox units to pixels.
pub fn unit(sq: Rect) -> f32 {
    sq.width() / 100.0
}

/// The procedural backdrop (JS `buildStarfieldDataUrl`) over `rect`.
pub fn starfield(p: &Painter, rect: Rect, specks: &[Speck], nebula: Color32, opacity: f32) {
    let side = rect.width().max(rect.height());
    let origin = rect.center() - Vec2::splat(side / 2.0);
    let p = p.with_clip_rect(rect.intersect(p.clip_rect()));
    for s in specks {
        match *s {
            Speck::Blob { x, y, rx, ry, a } => {
                p.add(Shape::ellipse_filled(
                    origin + Vec2::new(x, y) * side,
                    Vec2::new(rx, ry) * side,
                    with_alpha(nebula, a * opacity),
                ));
            }
            Speck::Star { x, y, r, a } => {
                p.circle_filled(
                    origin + Vec2::new(x, y) * side,
                    (r * side).max(0.4),
                    with_alpha(pal::STARDUST, a * opacity),
                );
            }
        }
    }
}

/// A tile stretched over `rect` (cropped to keep its aspect, like
/// `preserveAspectRatio="xMidYMid slice"`, when `slice` is set).
pub fn image(p: &Painter, rect: Rect, tex: TextureId, tex_aspect: f32, slice: bool, a: f32) {
    let uv = if slice {
        let ra = rect.width() / rect.height().max(1.0);
        if tex_aspect > ra {
            let w = ra / tex_aspect;
            Rect::from_min_max(Pos2::new(0.5 - w / 2.0, 0.0), Pos2::new(0.5 + w / 2.0, 1.0))
        } else {
            let h = tex_aspect / ra;
            Rect::from_min_max(Pos2::new(0.0, 0.5 - h / 2.0), Pos2::new(1.0, 0.5 + h / 2.0))
        }
    } else {
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
    };
    p.image(tex, rect, uv, with_alpha(Color32::WHITE, a));
}

/// A disk filled with a texture (a planet orb or the globe). `uv` is the
/// part of the texture mapped onto the disk's bounding square.
pub fn textured_disk(p: &Painter, c: Pos2, r: f32, tex: TextureId, uv: Rect, a: f32) {
    let n = 48usize;
    let mut mesh = Mesh::with_texture(tex);
    let tint = with_alpha(Color32::WHITE, a);
    let uv_at = |dx: f32, dy: f32| {
        Pos2::new(
            uv.left() + (dx * 0.5 + 0.5) * uv.width(),
            uv.top() + (dy * 0.5 + 0.5) * uv.height(),
        )
    };
    mesh.vertices.push(Vertex {
        pos: c,
        uv: uv_at(0.0, 0.0),
        color: tint,
    });
    for i in 0..=n {
        let t = i as f32 / n as f32 * std::f32::consts::TAU;
        let (dy, dx) = t.sin_cos();
        mesh.vertices.push(Vertex {
            pos: c + Vec2::new(dx, dy) * r,
            uv: uv_at(dx, dy),
            color: tint,
        });
    }
    for i in 1..=n as u32 {
        mesh.add_triangle(0, i, i + 1);
    }
    p.add(Shape::mesh(mesh));
}

/// A clickable, labelled hit area over a marker (screen readers and
/// tests see it as a button named `label`).
pub fn hit(ui: &mut Ui, id: Id, c: Pos2, r: f32, label: &str) -> Response {
    let r = r.max(5.0);
    let rect = Rect::from_center_size(c, Vec2::splat(r * 2.0));
    let resp = ui.interact(rect, id, Sense::click());
    let text = label.to_string();
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &text));
    resp
}

/// Text centred at `pos`.
pub fn label(p: &Painter, pos: Pos2, text: &str, size: f32, color: Color32) {
    p.text(
        pos,
        Align2::CENTER_TOP,
        text,
        FontId::proportional(size.clamp(8.0, 16.0)),
        color,
    );
}
