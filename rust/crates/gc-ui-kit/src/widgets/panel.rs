//! Panels: bordered surfaces with an optional header strip.

use egui::{Frame, InnerResponse, Margin, Stroke, Ui};

use crate::theme;
use crate::widgets::text::section_label;

/// The frame used by [`panel`]: controls surface, hairline, 3 px corners.
pub fn panel_frame() -> Frame {
    Frame::new()
        .fill(theme::CONTROLS)
        .stroke(Stroke::new(1.0, theme::LINE))
        .corner_radius(theme::RADIUS)
}

/// A card with a `title` header over a hairline, then `add_body` inside padding. Fills the
/// available width.
pub fn panel<R>(ui: &mut Ui, title: &str, add_body: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    panel_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        Frame::new()
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                section_label(ui, title);
            });
        let y = ui.cursor().top();
        let x = ui.max_rect().x_range();
        ui.painter().hline(x, y, theme::hairline());
        Frame::new()
            .inner_margin(Margin::same(12))
            .show(ui, add_body)
            .inner
    })
}
