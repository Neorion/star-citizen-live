//! Small helpers shared by the social screens.

use egui::{RichText, Ui};
use gc_model::{ApiError, ApiResult};
use gc_screen::{Cx, Pending, Poller, Remote, P};
use gc_ui_kit::theme;
use serde_json::Value;
use std::time::{Duration, Instant};

/// `encodeURIComponent` (keeps `A-Z a-z 0-9 - _ . ! ~ * ' ( )`).
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `P` + `rest` (rest starts with `/`).
pub fn p(rest: &str) -> String {
    format!("{P}{rest}")
}

/// First 8 chars of a key plus an ellipsis (JS `shortKey`).
pub fn short_key(k: &str) -> String {
    if k.chars().count() <= 12 {
        k.to_string()
    } else {
        let head: String = k.chars().take(8).collect();
        format!("{head}…")
    }
}

/// `HH:MM` from an ISO 8601 timestamp (UTC as sent); the raw value otherwise.
pub fn short_time(ts: &Value) -> String {
    match ts {
        Value::String(s) if s.len() >= 16 && s.as_bytes().get(10) == Some(&b'T') => {
            s[11..16].to_string()
        }
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// `1,234 sats`.
pub fn sats(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} sats")
}

/// Compressed secp256k1 public key in hex (`0[23]` + 64 hex).
pub fn is_pubkey(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 66
        && b[0] == b'0'
        && (b[1] == b'2' || b[1] == b'3')
        && b[2..]
            .iter()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

/// The `error` string of a failed answer, else `HTTP <status>`.
pub fn err_text(e: &ApiError) -> String {
    e.body
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", e.status))
}

/// String field or "".
pub fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Optional non-empty string field.
pub fn opt<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|x| !x.is_empty())
}

/// Number field as u64 (accepts numeric strings).
pub fn num(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        Some(Value::String(t)) => t.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// Array field or an empty slice.
pub fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The `data` list of a `{type:'Collection', data:[...]}` answer.
pub fn list(v: Option<&Value>) -> &[Value] {
    v.map(gc_screen::data)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The unlocked identity's public key.
pub fn me(cx: &Cx<'_>) -> Option<String> {
    cx.gates.identity.as_ref().map(|i| i.pubkey.clone())
}

/// Inline notice / error line under a screen header.
#[derive(Default)]
pub struct Flash {
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Flash {
    pub fn ok(&mut self, t: impl Into<String>) {
        self.notice = Some(t.into());
        self.error = None;
    }
    pub fn err(&mut self, t: impl Into<String>) {
        self.error = Some(t.into());
        self.notice = None;
    }
    pub fn clear(&mut self) {
        self.notice = None;
        self.error = None;
    }
    pub fn show(&mut self, ui: &mut Ui) {
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(theme::HOSTILE));
        }
        if let Some(n) = &self.notice {
            ui.label(RichText::new(n).color(theme::SUCCESS));
        }
    }
}

/// One write in flight, tagged with what to do when it answers.
pub struct Busy<T> {
    op: Option<(T, Pending)>,
}

impl<T> Default for Busy<T> {
    fn default() -> Self {
        Busy { op: None }
    }
}

impl<T> Busy<T> {
    pub fn is_busy(&self) -> bool {
        self.op.is_some()
    }
    /// Start a request unless one is already in flight. Returns false when
    /// busy (the request is not sent).
    pub fn start(&mut self, tag: T, pending: Pending) -> bool {
        if self.op.is_some() {
            return false;
        }
        self.op = Some((tag, pending));
        true
    }
    /// The finished request, once.
    pub fn poll(&mut self) -> Option<(T, ApiResult)> {
        let done = self.op.as_mut().and_then(|(_, p)| p.take());
        match done {
            Some(r) => self.op.take().map(|(t, _)| (t, r)),
            None => None,
        }
    }
}

/// Detects a screen being shown again after it was hidden, so it can fetch
/// at once ("on open") instead of waiting for its interval. Uses egui's pass
/// counter: any pass that did not draw the screen means it was hidden.
#[derive(Default)]
pub struct Reopen {
    last: Option<u64>,
}

impl Reopen {
    /// True on the first `show` and on the first `show` after at least one
    /// egui pass without it.
    pub fn check(&mut self, ctx: &egui::Context) -> bool {
        let pass = ctx.cumulative_pass_nr();
        let gap = self.last.is_none_or(|l| pass > l + 1);
        self.last = Some(pass);
        gap
    }
}

/// Tick a poller and keep one repaint scheduled at its interval.
pub fn tick(ui: &Ui, poller: &mut Poller, remote: &Remote, now: Instant, every: Duration) -> bool {
    let changed = poller.tick(remote, now);
    ui.ctx().request_repaint_after(every);
    changed
}

/// A muted line of text.
pub fn muted(ui: &mut Ui, t: impl Into<String>) {
    ui.label(RichText::new(t.into()).color(theme::MUTED));
}

/// A large heading.
pub fn heading(ui: &mut Ui, t: &str) {
    ui.label(
        RichText::new(t)
            .font(egui::FontId::new(18.0, theme::display()))
            .color(theme::INK),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enc_matches_encode_uri_component() {
        assert_eq!(enc("group:abc"), "group%3Aabc");
        assert_eq!(enc("a b/c?d"), "a%20b%2Fc%3Fd");
        assert_eq!(enc("Az09-_.!~*'()"), "Az09-_.!~*'()");
    }

    #[test]
    fn sats_groups_thousands() {
        assert_eq!(sats(0), "0 sats");
        assert_eq!(sats(1234567), "1,234,567 sats");
        assert_eq!(sats(100), "100 sats");
    }

    #[test]
    fn pubkey_shape() {
        assert!(is_pubkey(&format!("02{}", "ab".repeat(32))));
        assert!(!is_pubkey(&format!("04{}", "ab".repeat(32))));
        assert!(!is_pubkey("02ab"));
    }

    #[test]
    fn short_time_reads_iso() {
        assert_eq!(
            short_time(&Value::String("2026-12-02T10:11:12.000Z".into())),
            "10:11"
        );
    }
}
