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

/// Push-to-talk or voice activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TalkMode {
    #[default]
    Ptt,
    Vad,
}

/// The push-to-talk bind is `gc_ptt`'s (one type for the stored bind, the
/// global watcher and the widgets); re-exported here with its helpers.
pub use gc_ptt::{key_label, normalize_code, KeyEvent, PttBind, MODIFIER_CODES};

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
