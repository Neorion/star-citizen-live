//! Dense data table: sortable header, striped fixed-height rows, row virtualization.
//!
//! Only the rows in view are laid out, so tens of thousands of rows cost the same per frame as
//! thirty. Sorting keeps a cached index permutation in [`TableState`]; it is rebuilt only when the
//! sort, the row count or the state's revision changes. Call [`TableState::invalidate`] after
//! mutating rows in place without changing their count.

use std::cmp::Ordering;

use egui::{
    pos2, vec2, Align, Color32, FontId, Id, Label, Layout, Rect, RichText, ScrollArea, Sense, Ui,
    UiBuilder,
};

use crate::theme;
use crate::widgets::icons;
use crate::widgets::text::caps;

const HEADER_H: f32 = 30.0;
const PAD_X: f32 = 10.0;

/// Sort direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDir {
    Ascending,
    Descending,
}

/// How wide a column is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColumnWidth {
    /// Exactly this many points.
    Fixed(f32),
    /// A share of the space left after the fixed columns, by relative weight (minimum 60 points).
    Fill(f32),
}

/// Width of a fixed column whose cells show `sample` in the table's
/// monospace face (a [`Column::mono`] column), padding included, so values
/// that long are never truncated. Use the widest value, e.g. `"00:00:00"`.
pub fn mono_column_width(ui: &Ui, sample: &str) -> f32 {
    let w = ui
        .painter()
        .layout_no_wrap(sample.to_string(), FontId::monospace(12.5), theme::INK)
        .size()
        .x;
    (w + 2.0 * PAD_X + 2.0).ceil()
}

type TextFn<R> = Box<dyn Fn(&R) -> String>;
type ColorFn<R> = Box<dyn Fn(&R) -> Option<Color32>>;
type CmpFn<R> = Box<dyn Fn(&R, &R) -> Ordering>;

/// One column: header title, width, how to render a row's cell and, optionally, how to sort.
pub struct Column<R> {
    title: String,
    width: ColumnWidth,
    right: bool,
    mono: bool,
    text: TextFn<R>,
    color: Option<ColorFn<R>>,
    cmp: Option<CmpFn<R>>,
}

impl<R> Column<R> {
    /// A column showing `text(row)`.
    pub fn new(title: &str, width: ColumnWidth, text: impl Fn(&R) -> String + 'static) -> Self {
        Self {
            title: title.to_owned(),
            width,
            right: false,
            mono: false,
            text: Box::new(text),
            color: None,
            cmp: None,
        }
    }

    /// Makes the header sortable with `cmp`.
    pub fn sortable(mut self, cmp: impl Fn(&R, &R) -> Ordering + 'static) -> Self {
        self.cmp = Some(Box::new(cmp));
        self
    }

    /// Colours cells with `color(row)` (`None` keeps the normal ink).
    pub fn colored(mut self, color: impl Fn(&R) -> Option<Color32> + 'static) -> Self {
        self.color = Some(Box::new(color));
        self
    }

    /// Right-aligns the column (numbers).
    pub fn right(mut self) -> Self {
        self.right = true;
        self
    }

    /// Uses the monospace face (ids, numbers).
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
}

type OrderKey = (Option<(usize, SortDir)>, usize, u64);

/// Table state the caller keeps between frames.
#[derive(Default)]
pub struct TableState {
    /// Active sort: column index and direction. `None` shows rows in their given order.
    pub sort: Option<(usize, SortDir)>,
    /// Selected row, as an index into the caller's rows (not the sorted order).
    pub selected: Option<usize>,
    order: Vec<usize>,
    order_key: Option<OrderKey>,
    revision: u64,
}

impl TableState {
    /// Forces the sort order to be recomputed on the next frame.
    pub fn invalidate(&mut self) {
        self.revision += 1;
    }

    /// The row index shown at display position `pos` (after sorting). Valid after a frame ran.
    pub fn row_at(&self, pos: usize) -> usize {
        self.order.get(pos).copied().unwrap_or(pos)
    }
}

/// What happened in a frame.
#[derive(Default, Debug)]
pub struct TableOutput {
    /// A row was clicked: its index into the caller's rows.
    pub clicked: Option<usize>,
    /// The sort changed this frame.
    pub sort_changed: bool,
}

/// A table over `rows`. Build once, then call [`DataTable::show`] each frame.
pub struct DataTable<'a, R> {
    id: Id,
    columns: &'a [Column<R>],
    rows: &'a [R],
    row_height: f32,
}

impl<'a, R> DataTable<'a, R> {
    /// A table identified by `id_salt`.
    pub fn new(
        id_salt: impl std::hash::Hash + std::fmt::Debug,
        columns: &'a [Column<R>],
        rows: &'a [R],
    ) -> Self {
        Self {
            id: Id::new(id_salt),
            columns,
            rows,
            row_height: theme::ROW_H,
        }
    }

    /// Overrides the fixed row height.
    pub fn row_height(mut self, h: f32) -> Self {
        self.row_height = h;
        self
    }

    fn widths(&self, total: f32) -> Vec<f32> {
        let fixed: f32 = self
            .columns
            .iter()
            .map(|c| {
                if let ColumnWidth::Fixed(w) = c.width {
                    w
                } else {
                    0.0
                }
            })
            .sum();
        let weights: f32 = self
            .columns
            .iter()
            .map(|c| {
                if let ColumnWidth::Fill(w) = c.width {
                    w
                } else {
                    0.0
                }
            })
            .sum();
        let left = (total - fixed).max(0.0);
        self.columns
            .iter()
            .map(|c| match c.width {
                ColumnWidth::Fixed(w) => w,
                ColumnWidth::Fill(w) => (left * w / weights.max(f32::EPSILON)).max(60.0),
            })
            .collect()
    }

    fn refresh_order(&self, state: &mut TableState) {
        let key = (state.sort, self.rows.len(), state.revision);
        if state.order_key == Some(key) {
            return;
        }
        state.order.clear();
        if let Some((col, dir)) = state.sort {
            if let Some(cmp) = self.columns.get(col).and_then(|c| c.cmp.as_ref()) {
                state.order.extend(0..self.rows.len());
                let rows = self.rows;
                state.order.sort_by(|&a, &b| {
                    let o = cmp(&rows[a], &rows[b]);
                    if dir == SortDir::Descending {
                        o.reverse()
                    } else {
                        o
                    }
                });
            }
        }
        state.order_key = Some(key);
    }

    /// Draws the table into the available space.
    pub fn show(self, ui: &mut Ui, state: &mut TableState) -> TableOutput {
        let mut out = TableOutput::default();
        self.refresh_order(state);
        let widths = self.widths(ui.available_width());
        let total_w: f32 = widths.iter().sum::<f32>().max(ui.available_width());

        // Header.
        let (hrect, _) = ui.allocate_exact_size(vec2(total_w, HEADER_H), Sense::hover());
        ui.painter().rect_filled(hrect, 0.0, theme::PANEL);
        ui.painter()
            .hline(hrect.x_range(), hrect.bottom() - 0.5, theme::hairline());
        let mut x = hrect.left();
        for (i, col) in self.columns.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(x, hrect.top()), vec2(widths[i], HEADER_H));
            x += widths[i];
            let sortable = col.cmp.is_some();
            let resp = ui.interact(
                cell,
                self.id.with(("hdr", i)),
                if sortable {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let active = state.sort.filter(|(c, _)| *c == i);
            let color = if active.is_some() || resp.hovered() {
                theme::INK_STRONG
            } else {
                theme::MUTED
            };
            let galley = caps(
                ui,
                &col.title,
                theme::HUD_SIZE,
                theme::mono_bold(),
                theme::LABEL_SPACING,
                color,
            );
            let gw = galley.size().x;
            let tx = if col.right {
                cell.right() - PAD_X - gw - if active.is_some() { 12.0 } else { 0.0 }
            } else {
                cell.left() + PAD_X
            };
            let p = ui.painter();
            p.galley_with_override_text_color(
                pos2(tx, cell.center().y - galley.size().y / 2.0),
                galley,
                color,
            );
            if let Some((_, dir)) = active {
                icons::caret(
                    p,
                    pos2(tx + gw + 9.0, cell.center().y),
                    7.0,
                    dir == SortDir::Ascending,
                    theme::INK_STRONG,
                );
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, sortable, col.title.as_str())
            });
            if sortable
                && resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                state.sort = match active {
                    None => Some((i, SortDir::Ascending)),
                    Some((_, SortDir::Ascending)) => Some((i, SortDir::Descending)),
                    Some((_, SortDir::Descending)) => None,
                };
                out.sort_changed = true;
            }
        }
        if out.sort_changed {
            self.refresh_order(state);
        }

        // Body.
        let n = self.rows.len();
        let h = self.row_height;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical()
                .id_salt(self.id)
                .auto_shrink([false, false])
                .show_rows(ui, h, n, |ui, range| {
                    for pos in range {
                        let data_idx = state.order.get(pos).copied().unwrap_or(pos);
                        let row = &self.rows[data_idx];
                        let (rect, resp) = ui.allocate_exact_size(vec2(total_w, h), Sense::click());
                        let selected = state.selected == Some(data_idx);
                        let p = ui.painter();
                        if selected {
                            p.rect_filled(rect, 0.0, theme::WASH_SELECTED);
                        } else if resp.hovered() {
                            p.rect_filled(rect, 0.0, theme::WASH_HOVER);
                        } else if pos % 2 == 1 {
                            p.rect_filled(rect, 0.0, theme::WASH);
                        }
                        let mut x = rect.left();
                        for (i, col) in self.columns.iter().enumerate() {
                            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(widths[i], h))
                                .shrink2(vec2(PAD_X, 0.0));
                            x += widths[i];
                            let mut text = RichText::new((col.text)(row));
                            text = if col.mono {
                                text.font(FontId::monospace(12.5))
                            } else {
                                text.size(13.0)
                            };
                            text = text.color(
                                col.color
                                    .as_ref()
                                    .and_then(|f| f(row))
                                    .unwrap_or(theme::INK),
                            );
                            let layout = if col.right {
                                Layout::right_to_left(Align::Center)
                            } else {
                                Layout::left_to_right(Align::Center)
                            };
                            ui.scope_builder(
                                UiBuilder::new().max_rect(cell).layout(layout),
                                |ui| {
                                    ui.add(Label::new(text).truncate().selectable(false));
                                },
                            );
                        }
                        // Screen readers announce the row by its cells;
                        // Tab reaches it and Enter or Space selects it.
                        // Built only when a screen reader is listening.
                        resp.widget_info(|| {
                            let name = self
                                .columns
                                .iter()
                                .map(|c| (c.text)(row))
                                .filter(|t| !t.trim().is_empty())
                                .collect::<Vec<_>>()
                                .join(", ");
                            egui::WidgetInfo::selected(
                                egui::WidgetType::Button,
                                true,
                                selected,
                                &name,
                            )
                        });
                        if resp.has_focus() {
                            crate::widgets::focus_ring(ui.painter(), rect.shrink(2.0));
                        }
                        if resp.clicked() {
                            state.selected = Some(data_idx);
                            out.clicked = Some(data_idx);
                        }
                    }
                });
        });
        out
    }
}
