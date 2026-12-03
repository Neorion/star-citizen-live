//! egui keys to the bind format: press-a-key-to-bind and the in-window
//! fallback, with Electron's keydown and keyup rules.
#![cfg(feature = "egui")]

use egui::{Event, Key, Modifiers};
use gc_ptt::egui_keys::{capture_from_events, code_for_key, Capture, InWindowPtt};
use gc_ptt::PttBind;

fn key(k: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key: k,
        physical_key: Some(k),
        pressed,
        repeat: false,
        modifiers,
    }
}

#[test]
fn every_supported_code_has_an_egui_key() {
    let all = [
        Key::Tab,
        Key::Escape,
        Key::Space,
        Key::Backtick,
        Key::Minus,
        Key::Equals,
        Key::OpenBracket,
        Key::CloseBracket,
        Key::Backslash,
        Key::Semicolon,
        Key::Quote,
        Key::Comma,
        Key::Period,
        Key::Slash,
    ];
    for (k, code) in all.iter().zip(&gc_ptt::codes::SUPPORTED[..14]) {
        assert_eq!(code_for_key(*k), Some(*code));
    }
    assert_eq!(code_for_key(Key::A), Some("KeyA"));
    assert_eq!(code_for_key(Key::Z), Some("KeyZ"));
    assert_eq!(code_for_key(Key::Num0), Some("Digit0"));
    assert_eq!(code_for_key(Key::Num7), Some("Digit7"));
    assert_eq!(code_for_key(Key::F1), Some("F1"));
    assert_eq!(code_for_key(Key::F12), Some("F12"));
    assert_eq!(code_for_key(Key::F13), None);
    assert_eq!(code_for_key(Key::ArrowUp), None);
}

#[test]
fn capture_takes_the_physical_key_and_modifiers() {
    let ctrl_alt = Modifiers {
        ctrl: true,
        alt: true,
        command: true,
        ..Default::default()
    };
    // Logical key differs (another layout); the physical key wins, like
    // KeyboardEvent.code.
    let ev = Event::Key {
        key: Key::Z,
        physical_key: Some(Key::Y),
        pressed: true,
        repeat: false,
        modifiers: ctrl_alt,
    };
    assert_eq!(
        capture_from_events(&[ev]),
        Some(Capture::Bind(PttBind {
            code: "KeyY".into(),
            shift: false,
            alt: true,
            ctrl: true,
            meta: false
        }))
    );
    let mac = Modifiers {
        mac_cmd: true,
        command: true,
        ..Default::default()
    };
    match capture_from_events(&[key(Key::V, true, mac)]) {
        Some(Capture::Bind(b)) => assert!(b.meta && !b.ctrl),
        other => panic!("{other:?}"),
    }
}

#[test]
fn capture_escape_cancels_and_ignores_releases_repeats_and_unmapped() {
    assert_eq!(
        capture_from_events(&[key(Key::Escape, true, Modifiers::NONE)]),
        Some(Capture::Cancel)
    );
    assert_eq!(
        capture_from_events(&[key(Key::Tab, false, Modifiers::NONE)]),
        None
    );
    let rep = Event::Key {
        key: Key::Tab,
        physical_key: Some(Key::Tab),
        pressed: true,
        repeat: true,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(capture_from_events(&[rep]), None);
    assert_eq!(
        capture_from_events(&[key(Key::ArrowUp, true, Modifiers::NONE)]),
        None
    );
    // Shift+Tab, the default, can be captured.
    assert_eq!(
        capture_from_events(&[key(Key::Tab, true, Modifiers::SHIFT)]),
        Some(Capture::Bind(PttBind::default()))
    );
}

#[test]
fn in_window_follows_electron_keydown_and_keyup_rules() {
    let bind = PttBind::default();
    let mut p = InWindowPtt::default();
    // Tab without Shift does not start (exact modifiers on keydown).
    assert!(!p.update(
        &bind,
        &[key(Key::Tab, true, Modifiers::NONE)],
        Modifiers::NONE
    ));
    // Shift+Ctrl+Tab does not start either.
    let sc = Modifiers {
        shift: true,
        ctrl: true,
        command: true,
        ..Default::default()
    };
    assert!(!p.update(&bind, &[key(Key::Tab, true, sc)], sc));
    assert!(p.update(
        &bind,
        &[key(Key::Tab, true, Modifiers::SHIFT)],
        Modifiers::SHIFT
    ));
    // Still held on a frame with no events.
    assert!(p.update(&bind, &[], Modifiers::SHIFT));
    // Releasing Shift releases.
    assert!(!p.update(&bind, &[], Modifiers::NONE));
    // Releasing Tab releases.
    assert!(p.update(
        &bind,
        &[key(Key::Tab, true, Modifiers::SHIFT)],
        Modifiers::SHIFT
    ));
    assert!(!p.update(
        &bind,
        &[key(Key::Tab, false, Modifiers::SHIFT)],
        Modifiers::SHIFT
    ));
    // Losing window focus releases.
    assert!(p.update(
        &bind,
        &[key(Key::Tab, true, Modifiers::SHIFT)],
        Modifiers::SHIFT
    ));
    assert!(!p.update(&bind, &[Event::WindowFocused(false)], Modifiers::SHIFT));
}
