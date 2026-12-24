//! Tab bar.

use egui::{vec2, Sense, Stroke, Ui};

use crate::theme;
use crate::widgets::text::caps;

/// A row of text tabs with an underline on the selected one. `tabs` pairs each value with its
/// label. Returns true when the selection changed.
pub fn tab_bar<T: PartialEq + Copy>(ui: &mut Ui, selected: &mut T, tabs: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (value, label) in tabs {
            let is_selected = *selected == *value;
            let color = if is_selected {
                theme::ink_strong()
            } else {
                theme::dim()
            };
            let galley = caps(
                ui,
                label,
                12.0,
                theme::mono_bold(),
                theme::LABEL_SPACING,
                color,
            );
            let (rect, resp) =
                ui.allocate_exact_size(vec2(galley.size().x + 24.0, 32.0), Sense::click());
            let hovered = resp.hovered();
            let p = ui.painter();
            if hovered && !is_selected {
                p.rect_filled(rect, theme::radius(), theme::wash());
            }
            let ink = if hovered && !is_selected {
                theme::ink()
            } else {
                color
            };
            p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, ink);
            if is_selected {
                p.hline(
                    rect.x_range(),
                    rect.bottom() - 1.0,
                    Stroke::new(2.0, theme::ink_strong()),
                );
            }
            if resp.has_focus() {
                crate::widgets::focus_ring(p, rect);
            }
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, is_selected, *label)
            });
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
                && !is_selected
            {
                *selected = *value;
                changed = true;
            }
        }
    });
    let y = ui.cursor().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), y, theme::hairline());
    changed
}
