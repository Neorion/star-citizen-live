//! Empty state.

use egui::{Align, Layout, Response, RichText, Ui};

use crate::theme;
use crate::widgets::button::secondary_button;

/// A centred placeholder: `title`, a muted `body`, and an optional action button whose
/// [`Response`] is returned.
pub fn empty_state(ui: &mut Ui, title: &str, body: &str, action: Option<&str>) -> Option<Response> {
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.add_space(24.0);
        ui.label(
            RichText::new(title)
                .font(egui::FontId::new(16.0, theme::display()))
                .color(theme::ink()),
        );
        ui.label(RichText::new(body).color(theme::muted()));
        ui.add_space(8.0);
        let resp = action.map(|a| secondary_button(ui, a));
        ui.add_space(24.0);
        resp
    })
    .inner
}
