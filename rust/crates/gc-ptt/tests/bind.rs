//! The bind format and its rules match Electron's `functions/groupVoiceSettings.js`.

use gc_ptt::{key_label, normalize_code, PttBind};
use serde_json::json;

#[test]
fn default_is_shift_tab() {
    let b = PttBind::default();
    assert_eq!(b.code, "Tab");
    assert!(b.shift && !b.alt && !b.ctrl && !b.meta);
    assert_eq!(b.label(), "Shift+Tab");
}

#[test]
fn normalize_matches_electron() {
    assert_eq!(normalize_code(""), "Tab");
    assert_eq!(normalize_code("`"), "Backquote");
    assert_eq!(normalize_code("grave"), "Backquote");
    assert_eq!(normalize_code("TAB"), "Tab");
    assert_eq!(normalize_code("esc"), "Escape");
    assert_eq!(normalize_code("spacebar"), "Space");
    assert_eq!(normalize_code("v"), "KeyV");
    assert_eq!(normalize_code("7"), "Digit7");
    assert_eq!(normalize_code("F12"), "F12");
    assert_eq!(normalize_code("Semicolon"), "Semicolon");
}

#[test]
fn key_labels() {
    assert_eq!(key_label("Backquote"), "Backtick");
    assert_eq!(key_label("Escape"), "Esc");
    assert_eq!(key_label("KeyV"), "V");
    assert_eq!(key_label("Digit3"), "3");
    assert_eq!(key_label("F4"), "F4");
}

#[test]
fn sanitize_object_and_string_forms() {
    let b = PttBind::sanitize(&json!({"code": "v", "ctrl": true, "control": false}));
    assert_eq!(
        b,
        PttBind {
            code: "KeyV".into(),
            shift: false,
            alt: false,
            ctrl: true,
            meta: false
        }
    );
    // `control` is accepted for ctrl, `key` for code.
    let b = PttBind::sanitize(&json!({"key": "Tab", "control": true}));
    assert!(b.ctrl);
    assert_eq!(b.code, "Tab");
    let b = PttBind::sanitize(&json!("Ctrl+Alt+V"));
    assert_eq!(b.label(), "Ctrl+Alt+V");
    let b = PttBind::sanitize(&json!("cmd+option+F5"));
    assert!(b.meta && b.alt);
    assert_eq!(b.code, "F5");
    // Modifiers only: the key falls back to Tab.
    assert_eq!(PttBind::sanitize(&json!("Shift")).code, "Tab");
    // A bare backtick gets Shift (Electron rule).
    assert!(PttBind::sanitize(&json!("`")).shift);
    // Nothing usable: the default.
    assert_eq!(PttBind::sanitize(&json!(null)), PttBind::default());
    assert_eq!(PttBind::sanitize(&json!([1, 2])), PttBind::default());
}

#[test]
fn label_orders_modifiers_like_electron() {
    let b = PttBind {
        code: "KeyQ".into(),
        shift: true,
        alt: true,
        ctrl: true,
        meta: true,
    };
    assert_eq!(b.label(), "Ctrl+Alt+Shift+Meta+Q");
}

#[test]
fn serde_round_trip_uses_electron_shape() {
    let v = serde_json::to_value(PttBind::default()).unwrap();
    assert_eq!(
        v,
        json!({"code": "Tab", "shift": true, "alt": false, "ctrl": false, "meta": false})
    );
    let b: PttBind = serde_json::from_value(json!({"code": "x", "alt": true})).unwrap();
    assert_eq!(
        b,
        PttBind {
            code: "KeyX".into(),
            shift: false,
            alt: true,
            ctrl: false,
            meta: false
        }
    );
}
