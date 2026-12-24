//! A gallery that shows every widget with placeholder data (`TestPilot...`). Used by the
//! `gallery` example and by the tests.

use egui::{RichText, Ui};

use crate::theme::{self, Status};
use crate::widgets::{
    self, ButtonKind, Column, ColumnWidth, DataTable, LogLevel, LogLine, LogView, LogViewState,
    TableState, Toasts,
};

/// The gallery's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Table,
    Log,
}

/// A demo table row.
#[derive(Clone, Debug)]
pub struct Contact {
    pub handle: String,
    pub status: Status,
    pub kills: u32,
}

/// Everything the gallery keeps between frames.
pub struct GalleryState {
    /// Set by hosts once they have called [`theme::apply`] (fonts apply from the next frame).
    pub themed: bool,
    pub page: Page,
    pub primary_clicks: u32,
    pub name: String,
    pub notify: bool,
    pub contacts: Vec<Contact>,
    pub columns: Vec<Column<Contact>>,
    pub table: TableState,
    pub last_clicked: Option<String>,
    pub log: Vec<LogLine>,
    pub log_state: LogViewState,
    pub toasts: Toasts,
}

impl GalleryState {
    /// Gallery with `rows` demo contacts and 200 log lines.
    pub fn new(rows: usize) -> Self {
        let contacts = (0..rows)
            .map(|i| Contact {
                handle: format!("TestPilot{:04}", (i * 7919) % rows.max(1)),
                status: Status::ALL[i % Status::ALL.len()],
                kills: ((i * 31) % 97) as u32,
            })
            .collect();
        let columns = vec![
            Column::new("Handle", ColumnWidth::Fill(2.0), |c: &Contact| {
                c.handle.clone()
            })
            .sortable(|a, b| a.handle.cmp(&b.handle)),
            Column::new("Status", ColumnWidth::Fixed(110.0), |c: &Contact| {
                c.status.label().to_owned()
            })
            .colored(|c| Some(c.status.color()))
            .sortable(|a, b| a.status.label().cmp(b.status.label())),
            Column::new("Kills", ColumnWidth::Fixed(80.0), |c: &Contact| {
                c.kills.to_string()
            })
            .right()
            .mono()
            .sortable(|a, b| a.kills.cmp(&b.kills)),
        ];
        let log = (0..200).map(sample_line).collect();
        Self {
            themed: false,
            page: Page::Overview,
            primary_clicks: 0,
            name: "TestPilot".into(),
            notify: true,
            contacts,
            columns,
            table: TableState::default(),
            last_clicked: None,
            log,
            log_state: LogViewState::default(),
            toasts: Toasts::default(),
        }
    }
}

impl Default for GalleryState {
    fn default() -> Self {
        Self::new(5000)
    }
}

/// A deterministic sample log line.
pub fn sample_line(i: usize) -> LogLine {
    let level = match i % 11 {
        0 => LogLevel::Error,
        3 | 7 => LogLevel::Warn,
        5 => LogLevel::Debug,
        _ => LogLevel::Info,
    };
    LogLine::new(
        level,
        format!("[{:06}] TestPilot event {i}: quantum travel spooling", i),
    )
}

/// Draws the whole gallery.
pub fn show(ui: &mut Ui, s: &mut GalleryState) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("GC UI KIT").font(egui::FontId::new(20.0, theme::display())));
        widgets::badge(ui, "Gallery", Status::Neutral);
    });
    ui.add_space(4.0);
    let pages = [
        (Page::Overview, "Overview"),
        (Page::Table, "Table"),
        (Page::Log, "Log"),
    ];
    widgets::tab_bar(ui, &mut s.page, &pages);
    ui.add_space(8.0);
    match s.page {
        Page::Overview => overview(ui, s),
        Page::Table => table(ui, s),
        Page::Log => log(ui, s),
    }
    s.toasts.show(ui.ctx());
}

fn overview(ui: &mut Ui, s: &mut GalleryState) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::panel(ui, "Buttons", |ui| {
                ui.horizontal(|ui| {
                    if widgets::primary_button(ui, "Primary").clicked() {
                        s.primary_clicks += 1;
                    }
                    if widgets::secondary_button(ui, "Secondary").clicked() {
                        s.toasts.info("Secondary pressed");
                    }
                    if widgets::ghost_button(ui, "Ghost").clicked() {
                        s.toasts.success("Saved");
                    }
                    ui.add_enabled_ui(false, |ui| {
                        widgets::button(ui, "Disabled", ButtonKind::Primary)
                    });
                });
                ui.label(format!("Primary clicks: {}", s.primary_clicks));
            });
            ui.add_space(8.0);
            widgets::panel(ui, "Badges", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for st in Status::ALL {
                        widgets::badge(ui, st.label(), st);
                    }
                    widgets::pill(ui, "42 online", theme::accent_ink());
                });
            });
            ui.add_space(8.0);
            widgets::panel(ui, "Stat tiles", |ui| {
                ui.horizontal(|ui| {
                    widgets::stat_tile(ui, "128", "Kills", None);
                    widgets::stat_tile(ui, "7", "Deaths", Some(Status::Hostile.color()));
                    widgets::stat_tile(ui, "93%", "Uptime", Some(Status::Success.color()));
                });
            });
            ui.add_space(8.0);
            widgets::panel(ui, "Settings form", |ui| {
                ui.horizontal(|ui| {
                    let label = widgets::section_label(ui, "Handle");
                    ui.text_edit_singleline(&mut s.name).labelled_by(label.id);
                });
                ui.checkbox(&mut s.notify, "Desktop notifications");
            });
            ui.add_space(8.0);
            widgets::panel(ui, "Empty state", |ui| {
                if widgets::empty_state(
                    ui,
                    "No missions yet",
                    "Missions appear here once the game log is read.",
                    Some("Choose log folder"),
                )
                .is_some_and(|r| r.clicked())
                {
                    s.toasts.warning("No log folder selected");
                }
            });
            ui.add_space(8.0);
            if widgets::secondary_button(ui, "Show error toast").clicked() {
                s.toasts.error("Could not read the log file");
            }
        });
}

fn table(ui: &mut Ui, s: &mut GalleryState) {
    let out = DataTable::new("gallery-table", &s.columns, &s.contacts).show(ui, &mut s.table);
    if let Some(i) = out.clicked {
        s.last_clicked = Some(s.contacts[i].handle.clone());
    }
}

fn log(ui: &mut Ui, s: &mut GalleryState) {
    ui.horizontal(|ui| {
        if widgets::secondary_button(ui, "Add line").clicked() {
            let n = s.log.len();
            s.log.push(sample_line(n));
        }
        if widgets::secondary_button(ui, "Add 100 lines").clicked() {
            let n = s.log.len();
            s.log.extend((n..n + 100).map(sample_line));
        }
        ui.label(RichText::new(format!("{} lines", s.log.len())).color(theme::muted()));
    });
    LogView::new("gallery-log").show(ui, &mut s.log_state, &s.log);
}
