//! `KeyboardEvent.code` to OS key numbers, and the poll spec built from a
//! bind. Windows and macOS follow Electron's `functions/voicePttOsKeys.js`;
//! macOS adds F1 to F12 (Electron fell back to a tap shortcut for those).
//! X11 uses fixed evdev keycodes + 8, which is what Xorg and XWayland use
//! with the evdev or libinput drivers (physical positions, like
//! `KeyboardEvent.code`).

use crate::PttBind;

/// Every code the global watcher can poll on all three systems.
pub const SUPPORTED: &[&str] = &[
    "Tab",
    "Escape",
    "Space",
    "Backquote",
    "Minus",
    "Equal",
    "BracketLeft",
    "BracketRight",
    "Backslash",
    "Semicolon",
    "Quote",
    "Comma",
    "Period",
    "Slash",
    "KeyA",
    "KeyB",
    "KeyC",
    "KeyD",
    "KeyE",
    "KeyF",
    "KeyG",
    "KeyH",
    "KeyI",
    "KeyJ",
    "KeyK",
    "KeyL",
    "KeyM",
    "KeyN",
    "KeyO",
    "KeyP",
    "KeyQ",
    "KeyR",
    "KeyS",
    "KeyT",
    "KeyU",
    "KeyV",
    "KeyW",
    "KeyX",
    "KeyY",
    "KeyZ",
    "Digit0",
    "Digit1",
    "Digit2",
    "Digit3",
    "Digit4",
    "Digit5",
    "Digit6",
    "Digit7",
    "Digit8",
    "Digit9",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
];

/// Which key table to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    X11,
}

/// What the watcher polls: the main key must be down, and for each required
/// modifier at least one key of its group (left or right).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollSpec {
    pub main: u32,
    pub groups: Vec<Vec<u32>>,
}

impl PollSpec {
    /// Held = main key down and every group has a key down. Other modifiers
    /// do not matter, as in Electron's pollers.
    pub fn held(&self, is_down: impl Fn(u32) -> bool) -> bool {
        is_down(self.main) && self.groups.iter().all(|g| g.iter().any(|&k| is_down(k)))
    }
}

fn letter(code: &str) -> Option<u8> {
    let r = code.strip_prefix("Key")?.as_bytes();
    (r.len() == 1 && r[0].is_ascii_uppercase()).then(|| r[0] - b'A')
}

fn digit(code: &str) -> Option<u8> {
    let r = code.strip_prefix("Digit")?.as_bytes();
    (r.len() == 1 && r[0].is_ascii_digit()).then(|| r[0] - b'0')
}

/// 1..=12 for F1..F12.
fn function(code: &str) -> Option<u8> {
    let n: u8 = code.strip_prefix('F')?.parse().ok()?;
    (1..=12).contains(&n).then_some(n)
}

/// Windows virtual-key code (`GetAsyncKeyState`).
pub fn win32_vk(code: &str) -> Option<u16> {
    let fixed = match code {
        "Tab" => 0x09,
        "Escape" => 0x1B,
        "Space" => 0x20,
        "Backquote" => 0xC0,
        "Minus" => 0xBD,
        "Equal" => 0xBB,
        "BracketLeft" => 0xDB,
        "BracketRight" => 0xDD,
        "Backslash" => 0xDC,
        "Semicolon" => 0xBA,
        "Quote" => 0xDE,
        "Comma" => 0xBC,
        "Period" => 0xBE,
        "Slash" => 0xBF,
        _ => 0,
    };
    if fixed != 0 {
        return Some(fixed);
    }
    letter(code)
        .map(|l| 0x41 + l as u16)
        .or_else(|| digit(code).map(|d| 0x30 + d as u16))
        .or_else(|| function(code).map(|f| 0x70 + f as u16 - 1))
}

/// macOS virtual keycode (HIToolbox `kVK_*`, ANSI layout) for
/// `CGEventSourceKeyState`.
pub fn darwin_keycode(code: &str) -> Option<u16> {
    const LETTERS: [u16; 26] = [
        0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16,
        6,
    ];
    const DIGITS: [u16; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
    const FKEYS: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
    let fixed = match code {
        "Tab" => Some(48),
        "Space" => Some(49),
        "Backquote" => Some(50),
        "Escape" => Some(53),
        "Minus" => Some(27),
        "Equal" => Some(24),
        "BracketLeft" => Some(33),
        "BracketRight" => Some(30),
        "Backslash" => Some(42),
        "Semicolon" => Some(41),
        "Quote" => Some(39),
        "Comma" => Some(43),
        "Period" => Some(47),
        "Slash" => Some(44),
        _ => None,
    };
    fixed
        .or_else(|| letter(code).map(|l| LETTERS[l as usize]))
        .or_else(|| digit(code).map(|d| DIGITS[d as usize]))
        .or_else(|| function(code).map(|f| FKEYS[f as usize - 1]))
}

/// X11 keycode (evdev + 8) for `XQueryKeymap`.
pub fn x11_keycode(code: &str) -> Option<u8> {
    const LETTERS: [u8; 26] = [
        38, 56, 54, 40, 26, 41, 42, 43, 31, 44, 45, 46, 58, 57, 32, 33, 24, 27, 39, 28, 30, 55, 25,
        53, 29, 52,
    ];
    let fixed = match code {
        "Escape" => Some(9),
        "Minus" => Some(20),
        "Equal" => Some(21),
        "Tab" => Some(23),
        "BracketLeft" => Some(34),
        "BracketRight" => Some(35),
        "Semicolon" => Some(47),
        "Quote" => Some(48),
        "Backquote" => Some(49),
        "Backslash" => Some(51),
        "Comma" => Some(59),
        "Period" => Some(60),
        "Slash" => Some(61),
        "Space" => Some(65),
        _ => None,
    };
    fixed
        .or_else(|| letter(code).map(|l| LETTERS[l as usize]))
        // Digit1..Digit9 = 10..18, Digit0 = 19.
        .or_else(|| digit(code).map(|d| if d == 0 { 19 } else { 9 + d }))
        .or_else(|| function(code).map(|f| if f <= 10 { 66 + f } else { 84 + f }))
}

/// The poll spec for `bind` on `os`, or `None` when its key has no number
/// there (the app then keeps the in-window keys only).
pub fn poll_spec(bind: &PttBind, os: Os) -> Option<PollSpec> {
    let main = match os {
        Os::Windows => win32_vk(&bind.code).map(u32::from),
        Os::MacOs => darwin_keycode(&bind.code).map(u32::from),
        Os::X11 => x11_keycode(&bind.code).map(u32::from),
    }?;
    // (shift, alt, ctrl, meta) groups, in Electron's order.
    let (shift, alt, ctrl, meta): (&[u32], &[u32], &[u32], &[u32]) = match os {
        Os::Windows => (&[0x10], &[0x12], &[0x11], &[0x5B, 0x5C]),
        Os::MacOs => (&[56, 60], &[58, 61], &[59, 62], &[55, 54]),
        Os::X11 => (&[50, 62], &[64, 108], &[37, 105], &[133, 134]),
    };
    let groups = [
        (bind.shift, shift),
        (bind.alt, alt),
        (bind.ctrl, ctrl),
        (bind.meta, meta),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, g)| g.to_vec())
    .collect();
    Some(PollSpec { main, groups })
}
