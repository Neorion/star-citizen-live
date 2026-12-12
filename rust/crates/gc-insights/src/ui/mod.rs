//! The Deaths, Shards and Quiet servers screens (class Local: game-log
//! data, or no data at all for Quiet servers).

pub mod deaths;
pub mod quiet;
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

/// `2026-09-28 10:52:47` in this machine's local time from a stored UTC
/// stamp (`-` when missing). Stored values stay UTC; the offset is read
/// now, as gc-core does for heat (one offset, so a stamp from the other
/// side of a daylight-saving change is off by that hour, open item 8).
pub fn local(ts: Option<&str>) -> String {
    crate::time::local_text(ts, gc_core::local_utc_offset_minutes())
}

/// `10:52:47.679` in local time.
pub fn local_clock(ts: &str) -> String {
    crate::time::local_clock(ts, gc_core::local_utc_offset_minutes())
}

/// Write `body` to `dir/name` (the folder the user picked). The returned
/// text is a note for the user (file name only, never the full path).
pub fn write_export(dir: &str, name: &str, body: &[u8]) -> Result<String, String> {
    let path = std::path::Path::new(dir).join(name);
    std::fs::write(&path, body).map_err(|e| format!("Could not save {name}: {e}"))?;
    Ok(format!("Saved {name}"))
}
