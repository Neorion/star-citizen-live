//! The bind format, as Electron stores it (`functions/groupVoiceSettings.js`):
//! `{shift, alt, ctrl, meta, code}` with `KeyboardEvent.code` strings.
//!
//! The one push-to-talk bind type of the app: the voice settings store it
//! (`gc_voice::settings` re-exports it), the global watcher polls it and
//! the widgets show and capture it.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A push-to-talk bind: one main key plus the modifiers that must be held.
/// Deserializing runs Electron's `sanitizePttBind`, so any stored shape
/// (object or `"Ctrl+V"` string) reads the same as in Electron.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Value")]
pub struct PttBind {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    /// `KeyboardEvent.code`, e.g. `Tab`, `KeyV`, `Digit3`, `F5`.
    pub code: String,
}

/// Electron's `DEFAULT_PTT_BIND`: Shift+Tab.
impl Default for PttBind {
    fn default() -> Self {
        PttBind {
            shift: true,
            alt: false,
            ctrl: false,
            meta: false,
            code: "Tab".into(),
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

/// A key event in browser terms (`code`, `key` and the modifier flags), as
/// the push-to-talk matcher and the bind capture take it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyEvent {
    pub code: String,
    pub key: String,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
}

/// JavaScript truthiness for a JSON value.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// JavaScript `String(x)` for the scalar values a bind carries.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

impl PttBind {
    /// Electron `sanitizePttBind`: an object (`{shift, alt, ctrl|control,
    /// meta, code|key}`) or a string like `"ctrl+alt+v"`; anything else is
    /// the default.
    pub fn sanitize(raw: &Value) -> PttBind {
        if let Value::Object(o) = raw {
            let code_src = if truthy(o.get("code")) {
                o.get("code")
            } else if truthy(o.get("key")) {
                o.get("key")
            } else {
                None
            };
            let is_true = |k: &str| o.get(k) == Some(&Value::Bool(true));
            return PttBind {
                shift: is_true("shift"),
                alt: is_true("alt"),
                ctrl: is_true("ctrl") || is_true("control"),
                meta: is_true("meta"),
                code: normalize_code(&code_src.map(js_string).unwrap_or_default()),
            };
        }
        let s = if truthy(Some(raw)) {
            js_string(raw)
        } else {
            String::new()
        };
        let s = s.trim();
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

    /// Same as [`PttBind::sanitize`] (the name the voice settings use).
    pub fn from_value(raw: &Value) -> PttBind {
        PttBind::sanitize(raw)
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

    /// Electron `bindFromKeyboardEvent`: the bind a capture key press sets,
    /// or `None` for a bare modifier.
    pub fn from_key_event(ev: &KeyEvent) -> Option<PttBind> {
        if ev.code.is_empty() || MODIFIER_CODES.contains(&ev.code.as_str()) {
            return None;
        }
        Some(PttBind::sanitize(&json!({
            "shift": ev.shift, "alt": ev.alt, "ctrl": ev.ctrl, "meta": ev.meta, "code": ev.code
        })))
    }

    /// Electron `matchesPttKey`: the event is this combination (modifiers
    /// exact).
    pub fn matches(&self, ev: &KeyEvent) -> bool {
        if ev.shift != self.shift
            || ev.alt != self.alt
            || ev.ctrl != self.ctrl
            || ev.meta != self.meta
        {
            return false;
        }
        let (code, key) = (ev.code.as_str(), ev.key.as_str());
        match self.code.as_str() {
            "Backquote" => code == "Backquote" || key == "`" || key == "~",
            "Tab" => code == "Tab" || key == "Tab",
            "Space" => code == "Space" || key == " " || key == "Spacebar",
            "Escape" => code == "Escape" || key == "Escape" || key == "Esc",
            c => code == c || key == c || key == key_label(c),
        }
    }

    /// Electron `pttComboReleased`: a key-up that means the combination is
    /// no longer fully held.
    pub fn released_by(&self, ev: &KeyEvent) -> bool {
        let (code, key) = (ev.code.as_str(), ev.key.as_str());
        let forced = KeyEvent {
            shift: self.shift,
            alt: self.alt,
            ctrl: self.ctrl,
            meta: self.meta,
            ..ev.clone()
        };
        if self.matches(&forced)
            && (code == self.code
                || key == key_label(&self.code)
                || (key == "Tab" && self.code == "Tab"))
        {
            return true;
        }
        if self.shift && (key == "Shift" || code == "ShiftLeft" || code == "ShiftRight") {
            return true;
        }
        if self.alt && (key == "Alt" || key == "Option" || code == "AltLeft" || code == "AltRight")
        {
            return true;
        }
        if self.ctrl && (key == "Control" || code == "ControlLeft" || code == "ControlRight") {
            return true;
        }
        self.meta
            && (key == "Meta"
                || key == "OS"
                || matches!(code, "MetaLeft" | "MetaRight" | "OSLeft" | "OSRight"))
    }
}

/// Electron `normalizeCode`: a key name or code to a `KeyboardEvent.code`.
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

/// Electron `keyLabel`: the human key name without modifiers (`Key[A-Z]`
/// and `Digit[0-9]` lose their prefix).
pub fn key_label(code: &str) -> String {
    let c = normalize_code(code);
    match c.as_str() {
        "Backquote" => return "Backtick".into(),
        "Escape" => return "Esc".into(),
        _ => {}
    }
    for prefix in ["Key", "Digit"] {
        if let Some(rest) = c.strip_prefix(prefix) {
            let mut it = rest.chars();
            if let (Some(ch), None) = (it.next(), it.next()) {
                let ok = if prefix == "Key" {
                    ch.is_ascii_uppercase()
                } else {
                    ch.is_ascii_digit()
                };
                if ok {
                    return ch.to_string();
                }
            }
        }
    }
    c
}
