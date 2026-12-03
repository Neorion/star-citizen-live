//! OS key tables. Windows and macOS match Electron's `functions/voicePttOsKeys.js`
//! (macOS adds F1 to F12, which Electron lacks). X11 uses evdev keycodes + 8.

use gc_ptt::codes::{darwin_keycode, poll_spec, win32_vk, x11_keycode, Os};
use gc_ptt::PttBind;

const ELECTRON_WIN: &[(&str, u16)] = &[
    ("Tab", 0x09),
    ("Escape", 0x1B),
    ("Space", 0x20),
    ("Backquote", 0xC0),
    ("Minus", 0xBD),
    ("Equal", 0xBB),
    ("BracketLeft", 0xDB),
    ("BracketRight", 0xDD),
    ("Backslash", 0xDC),
    ("Semicolon", 0xBA),
    ("Quote", 0xDE),
    ("Comma", 0xBC),
    ("Period", 0xBE),
    ("Slash", 0xBF),
    ("KeyA", 0x41),
    ("KeyZ", 0x5A),
    ("Digit0", 0x30),
    ("Digit9", 0x39),
    ("F1", 0x70),
    ("F12", 0x7B),
];

const ELECTRON_DARWIN: &[(&str, u16)] = &[
    ("Tab", 48),
    ("Space", 49),
    ("Backquote", 50),
    ("Escape", 53),
    ("Minus", 27),
    ("Equal", 24),
    ("BracketLeft", 33),
    ("BracketRight", 30),
    ("Backslash", 42),
    ("Semicolon", 41),
    ("Quote", 39),
    ("Comma", 43),
    ("Period", 47),
    ("Slash", 44),
    ("KeyA", 0),
    ("KeyS", 1),
    ("KeyD", 2),
    ("KeyF", 3),
    ("KeyH", 4),
    ("KeyG", 5),
    ("KeyZ", 6),
    ("KeyX", 7),
    ("KeyC", 8),
    ("KeyV", 9),
    ("KeyB", 11),
    ("KeyQ", 12),
    ("KeyW", 13),
    ("KeyE", 14),
    ("KeyR", 15),
    ("KeyY", 16),
    ("KeyT", 17),
    ("Digit1", 18),
    ("Digit2", 19),
    ("Digit3", 20),
    ("Digit4", 21),
    ("Digit6", 22),
    ("Digit5", 23),
    ("Digit9", 25),
    ("Digit7", 26),
    ("Digit8", 28),
    ("Digit0", 29),
    ("KeyO", 31),
    ("KeyU", 32),
    ("KeyI", 34),
    ("KeyP", 35),
    ("KeyL", 37),
    ("KeyJ", 38),
    ("KeyK", 40),
    ("KeyN", 45),
    ("KeyM", 46),
];

#[test]
fn windows_table_matches_electron() {
    for (code, vk) in ELECTRON_WIN {
        assert_eq!(win32_vk(code), Some(*vk), "{code}");
    }
    assert_eq!(win32_vk("F13"), None);
    assert_eq!(win32_vk("ArrowUp"), None);
}

#[test]
fn darwin_table_matches_electron_plus_function_keys() {
    for (code, kc) in ELECTRON_DARWIN {
        assert_eq!(darwin_keycode(code), Some(*kc), "{code}");
    }
    assert_eq!(darwin_keycode("F1"), Some(122));
    assert_eq!(darwin_keycode("F5"), Some(96));
    assert_eq!(darwin_keycode("F12"), Some(111));
    assert_eq!(darwin_keycode("F13"), None);
}

#[test]
fn x11_table_is_evdev_plus_eight() {
    for (code, kc) in [
        ("Escape", 9u8),
        ("Digit1", 10),
        ("Digit0", 19),
        ("Minus", 20),
        ("Equal", 21),
        ("Tab", 23),
        ("KeyQ", 24),
        ("KeyP", 33),
        ("BracketLeft", 34),
        ("BracketRight", 35),
        ("KeyA", 38),
        ("KeyL", 46),
        ("Semicolon", 47),
        ("Quote", 48),
        ("Backquote", 49),
        ("Backslash", 51),
        ("KeyZ", 52),
        ("KeyM", 58),
        ("Comma", 59),
        ("Period", 60),
        ("Slash", 61),
        ("Space", 65),
        ("F1", 67),
        ("F10", 76),
        ("F11", 95),
        ("F12", 96),
    ] {
        assert_eq!(x11_keycode(code), Some(kc), "{code}");
    }
}

#[test]
fn every_supported_code_maps_on_every_os() {
    for code in gc_ptt::codes::SUPPORTED {
        assert!(win32_vk(code).is_some(), "win {code}");
        assert!(darwin_keycode(code).is_some(), "mac {code}");
        assert!(x11_keycode(code).is_some(), "x11 {code}");
    }
    assert_eq!(gc_ptt::codes::SUPPORTED.len(), 14 + 26 + 10 + 12);
}

#[test]
fn poll_spec_modifier_groups() {
    let b = PttBind {
        code: "KeyV".into(),
        shift: true,
        alt: false,
        ctrl: true,
        meta: true,
    };
    let w = poll_spec(&b, Os::Windows).unwrap();
    assert_eq!(w.main, 0x56);
    assert_eq!(w.groups, vec![vec![0x10], vec![0x11], vec![0x5B, 0x5C]]);
    let m = poll_spec(&b, Os::MacOs).unwrap();
    assert_eq!(m.main, 9);
    assert_eq!(m.groups, vec![vec![56, 60], vec![59, 62], vec![55, 54]]);
    let x = poll_spec(&PttBind::default(), Os::X11).unwrap();
    assert_eq!(x.main, 23);
    assert_eq!(x.groups, vec![vec![50, 62]]);
    let alt = PttBind {
        code: "Tab".into(),
        shift: false,
        alt: true,
        ctrl: false,
        meta: false,
    };
    assert_eq!(
        poll_spec(&alt, Os::MacOs).unwrap().groups,
        vec![vec![58, 61]]
    );
    assert_eq!(
        poll_spec(&alt, Os::X11).unwrap().groups,
        vec![vec![64, 108]]
    );
    let unmapped = PttBind {
        code: "ArrowUp".into(),
        ..PttBind::default()
    };
    assert!(poll_spec(&unmapped, Os::Windows).is_none());
}
