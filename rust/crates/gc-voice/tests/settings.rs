//! Ports of the `groupVoiceSettings` cases in `tests/unit/groupVoice.test.js`
//! plus the normalize rules of `functions/groupVoiceSettings.js`.

use gc_voice::settings::{
    key_label, normalize_code, KeyEvent, PttBind, TalkMode, VoiceSettings, DEFAULT_VAD_SENSITIVITY,
};
use serde_json::json;

fn ev(code: &str, key: &str, shift: bool) -> KeyEvent {
    KeyEvent {
        code: code.into(),
        key: key.into(),
        shift,
        ..KeyEvent::default()
    }
}

#[test]
fn defaults_to_push_to_talk_on_shift_tab() {
    let v = VoiceSettings::default();
    assert_eq!(v.mode, TalkMode::Ptt);
    assert_eq!(v.ptt_key.code, "Tab");
    assert!(v.ptt_key.shift);
    assert_eq!(v.ptt_key.label(), "Shift+Tab");
    assert_eq!(v.vad_sensitivity, DEFAULT_VAD_SENSITIVITY);
    assert_eq!(DEFAULT_VAD_SENSITIVITY, 0.12);
    assert!(!v.muted && !v.deafened);
    assert_eq!(v.input_device_id, None);
    assert_eq!(v.output_device_id, None);
}

#[test]
fn matches_a_shift_tab_keyboard_event() {
    let b = PttBind::default();
    assert!(b.matches(&ev("Tab", "Tab", true)));
    assert!(!b.matches(&ev("Tab", "Tab", false)));
}

#[test]
fn still_matches_a_stored_shift_backquote_bind() {
    let b = PttBind {
        shift: true,
        code: "Backquote".into(),
        ..PttBind::default()
    };
    assert!(b.matches(&ev("Backquote", "~", true)));
}

#[test]
fn builds_a_bind_from_a_capture_event() {
    let b = PttBind::from_key_event(&ev("KeyV", "V", true)).unwrap();
    assert_eq!(b.code, "KeyV");
    assert!(b.shift);
    assert_eq!(b.label(), "Shift+V");
    // A bare modifier is not a bind.
    assert_eq!(
        PttBind::from_key_event(&ev("ShiftLeft", "Shift", true)),
        None
    );
}

#[test]
fn normalize_code_rules() {
    assert_eq!(normalize_code(""), "Tab");
    assert_eq!(normalize_code(" ` "), "Backquote");
    assert_eq!(normalize_code("grave"), "Backquote");
    assert_eq!(normalize_code("TAB"), "Tab");
    assert_eq!(normalize_code("esc"), "Escape");
    assert_eq!(normalize_code("Spacebar"), "Space");
    assert_eq!(normalize_code("v"), "KeyV");
    assert_eq!(normalize_code("7"), "Digit7");
    assert_eq!(normalize_code("F12"), "F12");
    assert_eq!(normalize_code("CapsLock"), "CapsLock");
    assert_eq!(key_label("Backquote"), "Backtick");
    assert_eq!(key_label("Escape"), "Esc");
    assert_eq!(key_label("Digit3"), "3");
}

#[test]
fn string_binds_parse_like_electron() {
    let b = PttBind::from_value(&json!("ctrl+alt+v"));
    assert!(b.ctrl && b.alt && !b.shift && !b.meta);
    assert_eq!(b.code, "KeyV");
    assert_eq!(b.label(), "Ctrl+Alt+V");
    // A bare backtick gains Shift (Electron rule).
    let b = PttBind::from_value(&json!("`"));
    assert!(b.shift);
    assert_eq!(b.label(), "Shift+Backtick");
    // Modifiers only: key falls back to Tab.
    let b = PttBind::from_value(&json!("cmd"));
    assert!(b.meta);
    assert_eq!(b.code, "Tab");
    // Empty: the default bind.
    assert_eq!(PttBind::from_value(&json!("")), PttBind::default());
    // Object form: `control` and `key` aliases, only `true` counts.
    let b = PttBind::from_value(&json!({"control": true, "shift": "yes", "key": "b"}));
    assert!(b.ctrl && !b.shift);
    assert_eq!(b.code, "KeyB");
}

#[test]
fn sanitize_clamps_and_defaults() {
    let v = VoiceSettings::from_value(&json!({
        "mode": "VAD",
        "vadSensitivity": 5,
        "muted": true,
        "deafened": "true",
        "inputDeviceId": "",
        "outputDeviceId": "x".repeat(200),
        "pttBind": "alt+f"
    }));
    assert_eq!(v.mode, TalkMode::Vad);
    assert_eq!(v.vad_sensitivity, 1.0);
    assert!(v.muted);
    assert!(!v.deafened);
    assert_eq!(v.input_device_id, None);
    assert_eq!(v.output_device_id.as_deref().map(str::len), Some(128));
    assert_eq!(v.ptt_key.label(), "Alt+F");

    let low = VoiceSettings::from_value(&json!({"vadSensitivity": 0.001, "mode": "loud"}));
    assert_eq!(low.vad_sensitivity, 0.02);
    assert_eq!(low.mode, TalkMode::Ptt);
    // Missing or not a number: the default.
    let none = VoiceSettings::from_value(&json!({"vadSensitivity": "abc"}));
    assert_eq!(none.vad_sensitivity, 0.12);
    // Not an object: all defaults.
    assert_eq!(
        VoiceSettings::from_value(&json!([1, 2])),
        VoiceSettings::default()
    );
}

#[test]
fn json_round_trip_uses_the_sidecar_keys() {
    let v = VoiceSettings::default();
    let j = serde_json::to_value(&v).unwrap();
    assert_eq!(
        j,
        json!({
            "mode": "ptt",
            "pttKey": {"shift": true, "alt": false, "ctrl": false, "meta": false, "code": "Tab"},
            "vadSensitivity": 0.12,
            "muted": false,
            "deafened": false,
            "inputDeviceId": null,
            "outputDeviceId": null
        })
    );
    // Deserialize is lenient (sanitizes) like the sidecar.
    let back: VoiceSettings =
        serde_json::from_value(json!({"mode": "vad", "pttKey": "shift+v"})).unwrap();
    assert_eq!(back.mode, TalkMode::Vad);
    assert_eq!(back.ptt_key.label(), "Shift+V");
    let same: VoiceSettings = serde_json::from_value(j).unwrap();
    assert_eq!(same, v);
}

#[test]
fn combo_release_detection() {
    let b = PttBind::default();
    // Releasing Tab (Shift still down or not) ends the combo.
    assert!(b.released_by(&ev("Tab", "Tab", false)));
    // Releasing Shift ends it too.
    assert!(b.released_by(&ev("ShiftLeft", "Shift", false)));
    // An unrelated key does not.
    assert!(!b.released_by(&ev("KeyA", "a", true)));
}

#[test]
fn persist_request_matches_the_settings_screen() {
    // Electron Settings.js `put('voice', next)`: PUT /settings/voice {value}.
    let (path, body) = VoiceSettings::default().persist_request();
    assert_eq!(path, "/settings/voice");
    assert_eq!(body["value"]["mode"], "ptt");
}

/// One bind type: what the settings store is what the global watcher and
/// the widgets take, with no conversion through JSON.
#[test]
fn the_stored_bind_is_the_push_to_talk_crates_bind() {
    let stored = VoiceSettings::default().ptt_key;
    let watcher_bind: gc_ptt::PttBind = stored.clone();
    assert_eq!(watcher_bind, gc_ptt::PttBind::default());
    // Same rules both ways: a string bind, a modifier release.
    let b: gc_ptt::PttBind = PttBind::from_value(&json!("ctrl+alt+v"));
    assert_eq!(b.label(), "Ctrl+Alt+V");
    assert!(gc_ptt::PttBind::default().released_by(&ev("ShiftLeft", "Shift", false)));
}
