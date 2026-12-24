//! Upper-case mono labels (the "HUD label" of the design language).

use std::sync::Arc;

use egui::{Color32, FontFamily, FontId, Galley, Response, Sense, Ui};

use crate::theme;

/// `text` laid out upper case in `family`, `spacing` points between letters.
pub fn caps(
    ui: &Ui,
    text: &str,
    size: f32,
    family: FontFamily,
    spacing: f32,
    color: Color32,
) -> Arc<Galley> {
    let format = egui::TextFormat {
        font_id: FontId::new(size, family),
        color,
        extra_letter_spacing: spacing,
        ..Default::default()
    };
    ui.painter()
        .layout_job(egui::text::LayoutJob::single_section(
            text.to_uppercase(),
            format,
        ))
}

/// A small upper-case mono label in `color`. Exposed to accessibility under its original text.
pub fn hud(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let galley = caps(
        ui,
        text,
        theme::HUD_SIZE,
        theme::mono(),
        theme::LABEL_SPACING,
        color,
    );
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    resp
}

/// A section heading: bold mono caps in the profile's label colour (muted ink in Clean).
pub fn section_label(ui: &mut Ui, text: &str) -> Response {
    let color = theme::label();
    let galley = caps(
        ui,
        text,
        theme::HUD_SIZE,
        theme::mono_bold(),
        theme::LABEL_SPACING,
        color,
    );
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(galley.size().x, 22.0), Sense::hover());
    ui.painter().galley(
        egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    resp
}
