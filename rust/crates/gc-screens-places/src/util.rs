//! Small helpers: route building, one-shot loads, colours.

use egui::Color32;
use gc_model::ApiError;
use gc_screen::{Pending, Remote, P};
use serde_json::Value;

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

/// `decodeURIComponent` for route segments; invalid escapes stay as typed.
pub fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// `P` + `rest` (rest starts with `/`).
pub fn p(rest: &str) -> String {
    format!("{P}{rest}")
}

/// The `error` string of a failed answer, else `HTTP <status>`.
pub fn err_text(e: &ApiError) -> String {
    e.body
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", e.status))
}

/// True when the answer means "no sidecar" (the offline remote and the
/// workers both answer 503).
pub fn is_offline(e: &ApiError) -> bool {
    e.status == 503
}

/// One GET that is sent when its path changes and never again on its own
/// (the JS map components fetch on mount and on prop changes; no timers).
#[derive(Default)]
pub struct Load {
    path: Option<String>,
    pending: Option<Pending>,
    result: Option<Result<Value, ApiError>>,
}

impl Load {
    /// Send `path` unless it is the path already loaded or in flight.
    /// Returns true when a request went out.
    pub fn ensure(&mut self, remote: &Remote, path: &str) -> bool {
        if self.path.as_deref() == Some(path) {
            return false;
        }
        self.path = Some(path.to_string());
        self.pending = Some(remote.get(path));
        self.result = None;
        true
    }

    /// Collect the answer once it arrives. Returns true on arrival.
    pub fn poll(&mut self) -> bool {
        if let Some(p) = self.pending.as_mut() {
            if let Some(r) = p.take() {
                self.pending = None;
                self.result = Some(r);
                return true;
            }
        }
        false
    }

    /// Forget the path so the next [`Load::ensure`] sends again.
    pub fn reset(&mut self) {
        self.path = None;
        self.pending = None;
        self.result = None;
    }

    /// The answer body with the `{type, data}` envelope removed.
    pub fn value(&self) -> Option<&Value> {
        match &self.result {
            Some(Ok(v)) => Some(gc_screen::data(v)),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&ApiError> {
        match &self.result {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }
}

/// `#rrggbb` to a colour; `fallback` when it does not parse.
pub fn hex(s: &str, fallback: Color32) -> Color32 {
    let t = s.trim().trim_start_matches('#');
    if t.len() != 6 {
        return fallback;
    }
    match u32::from_str_radix(t, 16) {
        Ok(v) => Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
        Err(_) => fallback,
    }
}

/// A colour at `alpha` (0..1) opacity.
pub fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    c.gamma_multiply(alpha.clamp(0.0, 1.0))
}

/// String field or `None` when missing, empty or not a string.
pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// `YYYY-MM-DD HH:MM` (UTC as sent) from an ISO 8601 timestamp; the raw
/// text otherwise.
pub fn short_when(ts: &str) -> String {
    let b = ts.as_bytes();
    if b.len() >= 16 && b[10] == b'T' {
        format!("{} {}", &ts[..10], &ts[11..16])
    } else {
        ts.to_string()
    }
}
