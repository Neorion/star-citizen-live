//! Buttons: primary (brand blue, the one call to action), secondary (outlined) and ghost (flat).

use egui::{vec2, Color32, Rect, Response, Sense, Stroke, StrokeKind, Ui};

use crate::theme;
use crate::widgets::text::caps;

/// Visual weight of a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Brand blue fill. Use for the single main action of a view.
    Primary,
    /// Hairline outline, inverts on hover.
    Secondary,
    /// No chrome until hovered.
    Ghost,
}

/// A mono upper-case block button, at least `theme::CONTROL_H` tall. Returns its [`Response`];
/// disabled when the `ui` is disabled.
pub fn button(ui: &mut Ui, text: &str, kind: ButtonKind) -> Response {
    let enabled = ui.is_enabled();
    let galley = caps(
        ui,
        text,
        theme::HUD_SIZE,
        theme::mono_bold(),
        theme::LABEL_SPACING,
        theme::ink(),
    );
    let size = vec2(
        galley.size().x + 32.0,
        ui.spacing().interact_size.y.max(26.0),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered() && enabled;
    let (fill, stroke, ink) = match kind {
        ButtonKind::Primary => (
            if hovered {
                theme::accent_hover()
            } else {
                theme::accent()
            },
            Stroke::NONE,
            theme::on_accent(),
        ),
        ButtonKind::Secondary if hovered => (theme::ink(), Stroke::NONE, theme::bg()),
        ButtonKind::Secondary => (
            Color32::TRANSPARENT,
            Stroke::new(1.0, theme::line_strong()),
            theme::ink(),
        ),
        ButtonKind::Ghost if hovered => (theme::wash(), Stroke::NONE, theme::ink()),
        ButtonKind::Ghost => (Color32::TRANSPARENT, Stroke::NONE, theme::dim()),
    };
    let dim = |c: Color32| if enabled { c } else { theme::fade(c, 0.4) };
    // A dark label on a faded light accent would vanish: disabled primaries use muted ink.
    let ink =
        if !enabled && kind == ButtonKind::Primary && theme::profile() != theme::Profile::Clean {
            theme::muted()
        } else {
            ink
        };
    let p = ui.painter();
    p.rect(
        rect,
        theme::radius(),
        dim(fill),
        Stroke::new(stroke.width, dim(stroke.color)),
        StrokeKind::Inside,
    );
    if resp.has_focus() {
        focus_ring(p, rect);
    }
    let pos = Rect::from_center_size(rect.center(), galley.size()).min;
    p.galley_with_override_text_color(pos, galley, dim(ink));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// The keyboard focus ring every kit control draws around `rect` while it
/// has focus, so a keyboard user can see where Tab took them.
pub fn focus_ring(p: &egui::Painter, rect: Rect) {
    p.rect_stroke(
        rect.expand(2.0),
        theme::radius(),
        Stroke::new(1.5, theme::accent_ink()),
        StrokeKind::Outside,
    );
}

/// A [`ButtonKind::Primary`] button.
pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    button(ui, text, ButtonKind::Primary)
}

/// A [`ButtonKind::Secondary`] button.
pub fn secondary_button(ui: &mut Ui, text: &str) -> Response {
    button(ui, text, ButtonKind::Secondary)
}

/// A [`ButtonKind::Ghost`] button.
pub fn ghost_button(ui: &mut Ui, text: &str) -> Response {
    button(ui, text, ButtonKind::Ghost)
}
