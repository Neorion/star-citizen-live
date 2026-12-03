//! Voice settings, ported from Electron `functions/groupVoiceSettings.js`.
//!
//! Electron keeps them as the sidecar settings key `voice` (Fabric Store
//! `settings/voice`, written by `PUT /settings/voice {value}` from the
//! Settings screen; the sidecar sanitizes them with the same rules and
//! applies them live). `GET /services/star-citizen/voice` also returns them
//! as `settings`. The JSON keys here are the sidecar's.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Default VAD (voice activity detection) threshold, on the
/// `rmsFromTimeDomain` scale.
pub const DEFAULT_VAD_SENSITIVITY: f64 = 0.12;
/// Lowest and highest VAD threshold the sanitizer keeps.
pub const VAD_MIN: f64 = 0.02;
pub const VAD_MAX: f64 = 1.0;
/// Longest device id kept (Electron slices to 128).
const DEVICE_ID_MAX: usize = 128;
/// Sidecar route that stores the settings (Electron `Settings.put`).
pub const SETTINGS_PATH: &str = "/settings/voice";

/// Browser `KeyboardEvent.code` values that are modifiers alone.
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

/// Push-to-talk or voice activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TalkMode {
    #[default]
    Ptt,
    Vad,
}

/// The push-to-talk key combination. `code` is a browser
/// `KeyboardEvent.code` (`Tab`, `KeyV`, `Backquote`, `F5`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Value")]
pub struct PttBind {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub code: String,
}

impl Default for PttBind {
    /// Shift+Tab.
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

/// The operator's voice settings (sidecar key `voice`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "Value", rename_all = "camelCase")]
pub struct VoiceSettings {
    pub mode: TalkMode,
    pub ptt_key: PttBind,
    pub vad_sensitivity: f64,
    pub muted: bool,
    pub deafened: bool,
    pub input_device_id: Option<String>,
    pub output_device_id: Option<String>,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoiceSettings {
            mode: TalkMode::Ptt,
            ptt_key: PttBind::default(),
            vad_sensitivity: DEFAULT_VAD_SENSITIVITY,
            muted: false,
            deafened: false,
            input_device_id: None,
            output_device_id: None,
        }
    }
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

/// JavaScript `String(x)` for the scalar values the settings carry.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// `normalizeCode`: a key name or code to a `KeyboardEvent.code`.
pub fn normalize_code(raw: &str) -> String {
    let s = raw.trim();
    let lower = s.to_ascii_lowercase();
    if s.is_empty() {
        return "Tab".into();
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

/// `keyLabel`: the human name of a key, without modifiers.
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

impl PttBind {
    /// `sanitizePttBind`: an object (`{shift, alt, ctrl|control, meta,
    /// code|key}`) or a string like `"ctrl+alt+v"`.
    pub fn from_value(raw: &Value) -> PttBind {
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
        let mut bind = PttBind {
            shift: false,
            alt: false,
            ctrl: false,
            meta: false,
            code: "Tab".into(),
        };
        let mut saw_key = false;
        for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part.to_ascii_lowercase().as_str() {
                "shift" => bind.shift = true,
                "alt" | "option" => bind.alt = true,
                "ctrl" | "control" => bind.ctrl = true,
                "meta" | "cmd" | "super" | "win" => bind.meta = true,
                _ => {
                    bind.code = normalize_code(part);
                    saw_key = true;
                }
            }
        }
        if !saw_key {
            bind.code = "Tab".into();
        }
        if !bind.shift && !bind.alt && !bind.ctrl && !bind.meta && bind.code == "Backquote" {
            bind.shift = true;
        }
        bind
    }

    /// `pttBindLabel`, e.g. "Shift+Tab", "Ctrl+Alt+V".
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

    /// `bindFromKeyboardEvent`: the bind a capture key press sets, or
    /// `None` for a bare modifier.
    pub fn from_key_event(ev: &KeyEvent) -> Option<PttBind> {
        if ev.code.is_empty() || MODIFIER_CODES.contains(&ev.code.as_str()) {
            return None;
        }
        Some(PttBind::from_value(&json!({
            "shift": ev.shift, "alt": ev.alt, "ctrl": ev.ctrl, "meta": ev.meta, "code": ev.code
        })))
    }

    /// `matchesPttKey`: the event is this combination (modifiers exact).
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

    /// `pttComboReleased`: a key-up that means the combination is no
    /// longer fully held.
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

impl From<Value> for PttBind {
    fn from(v: Value) -> Self {
        PttBind::from_value(&v)
    }
}

/// JavaScript `Number(x)` for the sensitivity: `None` stands for NaN.
fn js_number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                Some(0.0)
            } else {
                t.parse::<f64>().ok()
            }
        }
        _ => None,
    }
}

fn device_id(v: Option<&Value>) -> Option<String> {
    let s = match v {
        None | Some(Value::Null) => return None,
        Some(v) => js_string(v),
    };
    if s.is_empty() {
        return None;
    }
    Some(s.chars().take(DEVICE_ID_MAX).collect())
}

impl VoiceSettings {
    /// `sanitizeVoiceSettings`: anything to valid settings.
    pub fn from_value(raw: &Value) -> VoiceSettings {
        let empty = serde_json::Map::new();
        let src = match raw {
            Value::Object(o) => o,
            _ => &empty,
        };
        let mode = match src.get("mode") {
            Some(Value::String(s)) if s.eq_ignore_ascii_case("vad") => TalkMode::Vad,
            _ => TalkMode::Ptt,
        };
        let vad = js_number(src.get("vadSensitivity"))
            .filter(|f| f.is_finite())
            .unwrap_or(DEFAULT_VAD_SENSITIVITY)
            .clamp(VAD_MIN, VAD_MAX);
        let bind_src = if truthy(src.get("pttKey")) {
            src.get("pttKey")
        } else {
            src.get("pttBind")
        };
        VoiceSettings {
            mode,
            ptt_key: PttBind::from_value(bind_src.unwrap_or(&Value::Null)),
            vad_sensitivity: vad,
            muted: src.get("muted") == Some(&Value::Bool(true)),
            deafened: src.get("deafened") == Some(&Value::Bool(true)),
            input_device_id: device_id(src.get("inputDeviceId")),
            output_device_id: device_id(src.get("outputDeviceId")),
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The request that saves these settings: `PUT /settings/voice` with
    /// `{ "value": settings }` (Electron `Settings.putVoice`).
    pub fn persist_request(&self) -> (&'static str, Value) {
        (SETTINGS_PATH, json!({ "value": self.to_value() }))
    }

    /// Label of the push-to-talk combination, e.g. "Shift+Tab".
    pub fn ptt_label(&self) -> String {
        self.ptt_key.label()
    }
}

impl From<Value> for VoiceSettings {
    fn from(v: Value) -> Self {
        VoiceSettings::from_value(&v)
    }
}
