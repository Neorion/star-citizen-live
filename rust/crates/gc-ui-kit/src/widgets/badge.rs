//! Badges and pills: small coloured labels.

use egui::{vec2, Color32, Response, Sense, Stroke, StrokeKind, Ui};

use crate::theme::{self, Status};
use crate::widgets::text::caps;

/// A status badge: mono caps in the status colour on a tinted chip. Not interactive.
pub fn badge(ui: &mut Ui, text: &str, status: Status) -> Response {
    chip(ui, text, status.color(), 2.0)
}

/// A rounded pill in an arbitrary `color`, e.g. for counts and tags. Not interactive.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    chip(ui, text, color, 9.0)
}

fn chip(ui: &mut Ui, text: &str, color: Color32, radius: f32) -> Response {
    let galley = caps(ui, text, 9.5, theme::mono_bold(), 0.9, color);
    let size = galley.size() + vec2(12.0, 6.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        radius,
        theme::fade(color, 0.14),
        Stroke::new(1.0, theme::fade(color, 0.45)),
        StrokeKind::Inside,
    );
    p.galley(rect.center() - galley.size() / 2.0, galley, color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
    resp
}
