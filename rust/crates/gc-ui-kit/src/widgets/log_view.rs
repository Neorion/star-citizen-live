//! Live log view: virtualized monospace lines that stay pinned to the newest entry.

use egui::{
    pos2, vec2, Align, Color32, FontId, Id, Label, Layout, Rect, RichText, ScrollArea, Sense, Ui,
    UiBuilder,
};

use crate::theme;
use crate::widgets::button::ghost_button;

/// Severity of a log line, which sets its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn color(self) -> Color32 {
        match self {
            LogLevel::Debug => theme::dim(),
            LogLevel::Info => theme::ink(),
            LogLevel::Warn => theme::warning(),
            LogLevel::Error => theme::hostile(),
        }
    }
}

/// An owned log line.
#[derive(Clone, Debug)]
pub struct LogLine {
    pub text: String,
    pub level: LogLevel,
}

impl LogLine {
    /// A line at `level`.
    pub fn new(level: LogLevel, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            level,
        }
    }
}

/// State kept between frames.
#[derive(Default, Debug)]
pub struct LogViewState {
    /// True when the view shows the newest line (it will follow new lines).
    pub at_bottom: bool,
    jump: bool,
}

/// The log view widget.
pub struct LogView {
    id: Id,
    height: Option<f32>,
}

impl LogView {
    /// A log view identified by `id_salt`.
    pub fn new(id_salt: impl std::hash::Hash + std::fmt::Debug) -> Self {
        Self {
            id: Id::unique(id_salt),
            height: None,
        }
    }

    /// Fixes the view's height; by default it fills the available space.
    pub fn height(mut self, h: f32) -> Self {
        self.height = Some(h);
        self
    }

    /// Shows a slice of lines.
    pub fn show(self, ui: &mut Ui, state: &mut LogViewState, lines: &[LogLine]) {
        self.show_with(ui, state, lines.len(), |i| {
            (lines[i].text.as_str(), lines[i].level)
        });
    }

    /// Shows `len` lines fetched through `get(index) -> (text, level)`; suits ring buffers.
    ///
    /// The view follows new lines until the user scrolls up, and follows again once they scroll
    /// back to the bottom or press "Jump to latest".
    pub fn show_with<'a>(
        self,
        ui: &mut Ui,
        state: &mut LogViewState,
        len: usize,
        get: impl Fn(usize) -> (&'a str, LogLevel),
    ) {
        let h = self.height.unwrap_or_else(|| ui.available_height());
        let width = ui.available_width();
        let (outer, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
        let mut inner = ui.new_child(UiBuilder::new().max_rect(outer));
        inner.painter().rect(
            outer,
            theme::radius(),
            theme::sunken(),
            theme::hairline(),
            egui::StrokeKind::Inside,
        );
        inner.spacing_mut().item_spacing.y = 0.0;
        let row_h = theme::ROW_H - 4.0;
        let mut area = ScrollArea::vertical()
            .id_salt(self.id)
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        if state.jump {
            area = area.vertical_scroll_offset(len as f32 * row_h);
            state.jump = false;
        }
        let out = area.show_rows(&mut inner, row_h, len, |ui, range| {
            for i in range {
                let (text, level) = get(i);
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
                if level != LogLevel::Info && level != LogLevel::Debug {
                    ui.painter().rect_filled(
                        Rect::from_min_size(rect.min, vec2(2.0, row_h)),
                        0.0,
                        level.color(),
                    );
                }
                let cell = Rect::from_min_max(pos2(rect.left() + 8.0, rect.top()), rect.max);
                ui.scope_builder(
                    UiBuilder::new()
                        .max_rect(cell)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(text)
                                    .font(FontId::monospace(12.0))
                                    .color(level.color()),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    },
                );
            }
        });
        state.at_bottom = out.content_size.y <= out.inner_rect.height() + 1.0
            || out.state.clamped_offset().y + out.inner_rect.height() >= out.content_size.y - 2.0;
        if !state.at_bottom {
            let btn = Rect::from_min_size(
                pos2(outer.right() - 140.0, outer.bottom() - 40.0),
                vec2(128.0, 30.0),
            );
            let mut overlay = ui.new_child(
                UiBuilder::new()
                    .max_rect(btn)
                    .layout(Layout::top_down(Align::Center)),
            );
            if ghost_button(&mut overlay, "Jump to latest").clicked() {
                state.jump = true;
                ui.ctx().request_repaint();
            }
        }
    }
}
