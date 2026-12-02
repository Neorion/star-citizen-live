//! The Deaths and Shards screens (class Local: game-log data only).

pub mod deaths;
pub mod shards;

use egui::{Response, RichText, Ui};
use gc_ui_kit::theme;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_PICK: AtomicU64 = AtomicU64::new(0x1a5_0000_0000);

/// A fresh request id for `Action::Pick`.
pub fn pick_id() -> u64 {
    NEXT_PICK.fetch_add(1, Ordering::Relaxed)
}

/// Muted secondary text.
pub fn sub(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text.into()).size(12.0).color(theme::MUTED))
}

/// A toggle chip.
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> Response {
    let text =
        RichText::new(label)
            .size(12.0)
            .color(if on { theme::INK_STRONG } else { theme::MUTED });
    ui.add(egui::Button::selectable(on, text).corner_radius(9.0))
}

/// `2026-09-28 00:52:47 UTC` from an ISO stamp (`-` when missing).
pub fn utc(ts: Option<&str>) -> String {
    match ts {
        Some(t) if t.len() >= 19 => format!("{} UTC", t[..19].replace('T', " ")),
        Some(t) if !t.is_empty() => t.to_string(),
        _ => "-".into(),
    }
}

/// Write `body` to `dir/name` (the folder the user picked). The returned
/// text is a note for the user (file name only, never the full path).
pub fn write_export(dir: &str, name: &str, body: &[u8]) -> Result<String, String> {
    let path = std::path::Path::new(dir).join(name);
    std::fs::write(&path, body).map_err(|e| format!("Could not save {name}: {e}"))?;
    Ok(format!("Saved {name}"))
}
