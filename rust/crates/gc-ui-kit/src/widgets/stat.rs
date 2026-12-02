//! Stat tile: a big number over a small label.

use egui::{vec2, Color32, FontId, Response, Sense, Stroke, StrokeKind, Ui};

use crate::theme;
use crate::widgets::text::caps;

/// A tile with `value` in the display face and `label` in mono caps beneath. `accent` tints the
/// value (for example a status colour); `None` uses the normal ink.
pub fn stat_tile(ui: &mut Ui, value: &str, label: &str, accent: Option<Color32>) -> Response {
    let value_color = accent.unwrap_or(theme::INK_STRONG);
    let v = ui.painter().layout_no_wrap(
        value.to_owned(),
        FontId::new(28.0, theme::display()),
        value_color,
    );
    let l = caps(
        ui,
        label,
        theme::HUD_SIZE,
        theme::mono(),
        theme::LABEL_SPACING,
        theme::MUTED,
    );
    let size = vec2(
        (v.size().x.max(l.size().x) + 28.0).max(110.0),
        v.size().y + l.size().y + 26.0,
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        theme::RADIUS,
        theme::CONTROLS,
        Stroke::new(1.0, theme::LINE),
        StrokeKind::Inside,
    );
    p.galley(rect.min + vec2(14.0, 10.0), v.clone(), value_color);
    p.galley(rect.min + vec2(14.0, 14.0 + v.size().y), l, theme::MUTED);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{label}: {value}"))
    });
    resp
}
