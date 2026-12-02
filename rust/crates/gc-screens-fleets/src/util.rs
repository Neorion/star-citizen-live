//! Small helpers: route building, one-shot requests, text.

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

/// String field, trimmed; `None` when missing, empty or not a string.
pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// `"1 ship"` / `"2 ships"`.
pub fn plural(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("{n} {one}")
    } else {
        format!("{n} {many}")
    }
}

/// One GET that is sent when its path changes (or after [`Load::reset`])
/// and never again on its own.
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
        true
    }

    /// Send `path` again now, keeping the last answer until the new one
    /// arrives.
    pub fn reload(&mut self, remote: &Remote, path: &str) {
        self.path = Some(path.to_string());
        self.pending = Some(remote.get(path));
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

    /// Forget everything so the next [`Load::ensure`] sends again.
    pub fn reset(&mut self) {
        self.path = None;
        self.pending = None;
        self.result = None;
    }

    /// The whole answer body (envelope included).
    pub fn raw(&self) -> Option<&Value> {
        match &self.result {
            Some(Ok(v)) => Some(v),
            _ => None,
        }
    }

    /// The answer body with the `{type, data}` envelope removed.
    pub fn value(&self) -> Option<&Value> {
        self.raw().map(gc_screen::data)
    }

    pub fn error(&self) -> Option<&ApiError> {
        match &self.result {
            Some(Err(e)) => Some(e),
            _ => None,
        }
    }

    /// True while a request is in flight.
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    /// True before the first answer arrived.
    pub fn waiting(&self) -> bool {
        self.result.is_none()
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }
}
