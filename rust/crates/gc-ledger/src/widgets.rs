//! Small shared pieces: chips, KPI tiles, fixed-width cells, number
//! formatting.

use egui::{Align, Color32, Layout, Response, RichText, Sense, Ui, UiBuilder};
use gc_ui_kit::theme;

/// A toggle chip (the SPA's `.chip` / `.chip.on`).
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> Response {
    let text =
        RichText::new(label)
            .size(12.0)
            .color(if on { theme::INK_STRONG } else { theme::MUTED });
    ui.add(egui::Button::selectable(on, text).corner_radius(9.0))
}

/// A small outlined badge (confidence, result, "unverified shape").
pub fn badge(ui: &mut Ui, text: &str, color: Color32) -> Response {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, color))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(6, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).color(color));
        })
        .response
}

/// A KPI tile: small caps label over a big value.
pub fn kpi(ui: &mut Ui, label: &str, value: &str, color: Color32, note: Option<&str>) {
    egui::Frame::new()
        .fill(theme::WASH)
        .stroke(theme::hairline())
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(150.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(label.to_uppercase())
                        .size(theme::HUD_SIZE)
                        .color(theme::MUTED),
                );
                ui.label(
                    RichText::new(value)
                        .size(17.0)
                        .family(theme::medium())
                        .color(color),
                );
                if let Some(n) = note {
                    ui.label(RichText::new(n).size(11.0).color(theme::FAINT));
                }
            });
        });
}

/// A section heading with an optional muted subtitle.
pub fn heading(ui: &mut Ui, title: &str, sub: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(title)
                .size(15.0)
                .family(theme::display())
                .color(theme::INK_STRONG),
        );
        if !sub.is_empty() {
            ui.label(RichText::new(sub).size(12.0).color(theme::MUTED));
        }
    });
}

/// Muted helper text that wraps.
pub fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text.into()).size(11.5).color(theme::MUTED)).wrap());
}

/// Draw `f` in a cell of exactly `width` (clipped), left to right.
pub fn cell<R>(ui: &mut Ui, width: f32, height: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    f(&mut child)
}

/// `1,234,567` with `decimals` places at most (trailing zeros dropped, as
/// `toLocaleString`); `∞` for infinities.
pub fn fmt_num(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return "\u{221e}".into();
    }
    let s = format!("{:.*}", decimals, v.abs());
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i.to_string(), f.trim_end_matches('0').to_string()),
        None => (s, String::new()),
    };
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let neg = v < 0.0 && (grouped.chars().any(|c| c != '0' && c != ',') || !frac.is_empty());
    let mut out = if neg { format!("-{grouped}") } else { grouped };
    if !frac.is_empty() {
        out.push('.');
        out.push_str(&frac);
    }
    out
}

/// `1,234 aUEC` or a dash.
pub fn fmt_auec(v: Option<f64>) -> String {
    match v {
        Some(n) if n.is_finite() => format!("{} aUEC", fmt_num(n.round(), 0)),
        _ => "\u{2014}".into(),
    }
}

/// `YYYY-MM-DD HH:MM` of an ISO timestamp (UTC as logged).
pub fn short_date_time(ts: &str) -> String {
    match (ts.get(0..10), ts.get(11..16)) {
        (Some(d), Some(t)) => format!("{d} {t}"),
        _ => ts.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers() {
        assert_eq!(fmt_num(2523136.0, 0), "2,523,136");
        assert_eq!(fmt_num(-2523136.0, 0), "-2,523,136");
        assert_eq!(fmt_num(51.3, 1), "51.3");
        assert_eq!(fmt_num(51.0, 1), "51");
        assert_eq!(fmt_num(999.0, 0), "999");
        assert_eq!(fmt_num(-0.2, 0), "0");
        assert_eq!(fmt_num(f64::INFINITY, 0), "\u{221e}");
        assert_eq!(fmt_auec(Some(1000.4)), "1,000 aUEC");
        assert_eq!(fmt_auec(None), "\u{2014}");
        assert_eq!(
            short_date_time("2026-09-06T08:03:31.495Z"),
            "2026-09-06 08:03"
        );
    }
}
