//! The bind format, as Electron stores it (`functions/groupVoiceSettings.js`):
//! `{code, shift, alt, ctrl, meta}` with `KeyboardEvent.code` strings.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A push-to-talk bind: one main key plus the modifiers that must be held.
/// Deserializing runs Electron's `sanitizePttBind`, so any stored shape
/// (object or `"Ctrl+V"` string) reads the same as in Electron.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Value")]
pub struct PttBind {
    /// `KeyboardEvent.code`, e.g. `Tab`, `KeyV`, `Digit3`, `F5`.
    pub code: String,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
}

/// Electron's `DEFAULT_PTT_BIND`: Shift+Tab.
impl Default for PttBind {
    fn default() -> Self {
        PttBind {
            code: "Tab".into(),
            shift: true,
            alt: false,
            ctrl: false,
            meta: false,
        }
    }
}

impl From<Value> for PttBind {
    fn from(v: Value) -> Self {
        PttBind::sanitize(&v)
    }
}

/// Electron `MODIFIER_CODES`: codes that cannot be the main key.
pub const MODIFIER_CODES: &[&str] = &[
    "ShiftLeft",
    "ShiftRight",
    "ControlLeft",
    "ControlRight",
    "AltLeft",
    "AltRight",
    "MetaLeft",
    "MetaRight",
    "OSLeft",
    "OSRight",
];

impl PttBind {
    /// Electron `sanitizePttBind`: an object (`code` or `key`, `ctrl` or
    /// `control`) or a `"Ctrl+Alt+V"` string; anything else is the default.
    pub fn sanitize(raw: &Value) -> PttBind {
        if let Value::Object(o) = raw {
            let t = |k: &str| o.get(k) == Some(&Value::Bool(true));
            let code = [o.get("code"), o.get("key")]
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find(|s| !s.is_empty())
                .unwrap_or("");
            return PttBind {
                code: normalize_code(code),
                shift: t("shift"),
                alt: t("alt"),
                ctrl: t("ctrl") || t("control"),
                meta: t("meta"),
            };
        }
        let s = match raw {
            Value::String(s) => s.trim(),
            _ => "",
        };
        if s.is_empty() {
            return PttBind::default();
        }
        let mut b = PttBind {
            shift: false,
            ..PttBind::default()
        };
        let mut saw_key = false;
        for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "shift" => b.shift = true,
                "alt" | "option" => b.alt = true,
                "ctrl" | "control" => b.ctrl = true,
                "meta" | "cmd" | "super" | "win" => b.meta = true,
                _ => {
                    b.code = normalize_code(part);
                    saw_key = true;
                }
            }
        }
        if !saw_key {
            b.code = PttBind::default().code;
        }
        if !b.any_modifier() && b.code == "Backquote" {
            b.shift = true;
        }
        b
    }

    /// True when any modifier is required.
    pub fn any_modifier(&self) -> bool {
        self.shift || self.alt || self.ctrl || self.meta
    }

    /// Electron `pttBindLabel`: `Ctrl+Alt+Shift+Meta+Key`.
    pub fn label(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.meta, "Meta"),
        ] {
            if on {
                out.push_str(name);
                out.push('+');
            }
        }
        out.push_str(&key_label(&self.code));
        out
    }
}

/// Electron `normalizeCode`.
pub fn normalize_code(raw: &str) -> String {
    let s = raw.trim();
    let lower = s.to_ascii_lowercase();
    if s.is_empty() {
        return PttBind::default().code;
    }
    if s == "`" || matches!(lower.as_str(), "backtick" | "grave" | "backquote") {
        return "Backquote".into();
    }
    match lower.as_str() {
        "tab" => return "Tab".into(),
        "esc" | "escape" => return "Escape".into(),
        "space" | "spacebar" => return "Space".into(),
        _ => {}
    }
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return format!("Key{}", c.to_ascii_uppercase());
        }
        if c.is_ascii_digit() {
            return format!("Digit{c}");
        }
    }
    s.to_string()
}

/// Electron `keyLabel`: the human key name without modifiers.
pub fn key_label(code: &str) -> String {
    let c = normalize_code(code);
    match c.as_str() {
        "Backquote" => return "Backtick".into(),
        "Escape" => return "Esc".into(),
        _ => {}
    }
    for prefix in ["Key", "Digit"] {
        if let Some(rest) = c.strip_prefix(prefix) {
            let mut ch = rest.chars();
            if let (Some(x), None) = (ch.next(), ch.next()) {
                if x.is_ascii_uppercase() || x.is_ascii_digit() {
                    return rest.to_string();
                }
            }
        }
    }
    c
}
