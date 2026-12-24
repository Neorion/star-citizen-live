//! Panels: bordered surfaces with an optional header strip.

use egui::{Frame, InnerResponse, Margin, Stroke, Ui};

use crate::theme;
use crate::widgets::fx;
use crate::widgets::text::section_label;

/// The frame used by [`panel`]: controls surface, hairline, the profile's corners and glow.
/// Show it with [`fx::show`] to get cut corners and brackets as well.
pub fn panel_frame() -> Frame {
    let frame = Frame::new()
        .fill(theme::controls())
        .stroke(Stroke::new(1.0, theme::line()))
        .corner_radius(theme::radius());
    match fx::glow() {
        Some(g) => frame.shadow(g),
        None => frame,
    }
}

/// A card with a `title` header over a hairline, then `add_body` inside padding. Fills the
/// available width.
pub fn panel<R>(ui: &mut Ui, title: &str, add_body: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    fx::show(ui, panel_frame(), |ui| {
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
