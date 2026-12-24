//! The widget set. Each widget is a small free function or struct, documented where it is defined.

pub mod badge;
pub mod button;
pub mod empty;
pub mod fx;
pub mod icons;
pub mod log_view;
pub mod panel;
pub mod stat;
pub mod table;
pub mod tabs;
pub mod text;
pub mod toast;

pub use badge::{badge, pill};
pub use button::{button, focus_ring, ghost_button, primary_button, secondary_button, ButtonKind};
pub use empty::empty_state;
pub use log_view::{LogLevel, LogLine, LogView, LogViewState};
pub use panel::{panel, panel_frame};
pub use stat::stat_tile;
pub use table::{mono_column_width, Column, ColumnWidth, DataTable, SortDir, TableState};
pub use tabs::tab_bar;
pub use text::{caps, hud, section_label};
pub use toast::{ToastKind, Toasts};
