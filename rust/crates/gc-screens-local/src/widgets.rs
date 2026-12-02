//! Small shared pieces: filter chips, byte and time formatting.

use egui::{Response, RichText, Ui};
use gc_ui_kit::theme;
use std::collections::BTreeSet;

/// A toggle chip (the SPA's `.chip` / `.chip.on`).
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> Response {
    let text =
        RichText::new(label)
            .size(12.0)
            .color(if on { theme::INK_STRONG } else { theme::MUTED });
    ui.add(egui::Button::selectable(on, text).corner_radius(9.0))
}

/// A labelled row of chips over `options` (`(value, label)`), with an "All"
/// chip first (`renderChips`). Returns the toggled value, or `Some("")` when
/// "All" was pressed.
pub fn chip_row(
    ui: &mut Ui,
    label: &str,
    options: &[(String, String)],
    sel: &Option<BTreeSet<String>>,
) -> Option<String> {
    let all = sel.as_ref().is_none_or(|s| s.is_empty());
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(
            [64.0, 20.0],
            egui::Label::new(RichText::new(label).size(11.0).color(theme::FAINT)),
        );
        if chip(ui, "All", all).clicked() {
            out = Some(String::new());
        }
        for (v, t) in options {
            let on = !all && sel.as_ref().is_some_and(|s| s.contains(v));
            if chip(ui, t, on).clicked() {
                out = Some(v.clone());
            }
        }
    });
    out
}

/// `1.2 MB`, `640 KB`, `12 B`.
pub fn fmt_bytes(b: u64) -> String {
    if b >= 1_048_576 {
        format!("{:.1} MB", b as f64 / 1_048_576.0)
    } else if b >= 1024 {
        format!("{} KB", (b as f64 / 1024.0).round() as u64)
    } else {
        format!("{b} B")
    }
}

/// `HH:MM:SS` of an ISO timestamp (`shortTime`).
pub fn short_time(ts: &str) -> String {
    if ts.is_empty() {
        return "\u{2014}".into();
    }
    if let Some(i) = ts.find('T') {
        if let Some(t) = ts.get(i + 1..i + 9) {
            if t.len() == 8 && t.as_bytes()[2] == b':' {
                return t.to_string();
            }
        }
    }
    ts.chars().take(8).collect()
}

/// `YYYY-MM-DD HH:MM` of an ISO timestamp.
pub fn short_date_time(ts: &str) -> String {
    match (ts.get(0..10), ts.get(11..16)) {
        (Some(d), Some(t)) => format!("{d} {t}"),
        _ => ts.to_string(),
    }
}

/// The last four parts of a path (`shortPath`).
pub fn short_path(p: &str) -> String {
    let parts: Vec<&str> = p.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    if parts.len() <= 4 {
        p.to_string()
    } else {
        format!("\u{2026}/{}", parts[parts.len() - 4..].join("/"))
    }
}

/// Muted helper text.
pub fn sub(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text.into()).size(12.0).color(theme::MUTED))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(fmt_bytes(12), "12 B");
        assert_eq!(fmt_bytes(2048), "2 KB");
        assert_eq!(fmt_bytes(3 * 1_048_576), "3.0 MB");
        assert_eq!(short_time("2026-06-17T07:30:40.457Z"), "07:30:40");
        assert_eq!(short_time(""), "\u{2014}");
        assert_eq!(short_path("/a/b/c/d/e/f.log"), "\u{2026}/c/d/e/f.log");
        assert_eq!(short_path("C:\\x\\y.log"), "C:\\x\\y.log");
        assert_eq!(short_date_time("2026-06-17T07:30:40Z"), "2026-06-17 07:30");
    }
}
