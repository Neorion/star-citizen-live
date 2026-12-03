//! egui keys to the bind format, for "press a key to bind" and the
//! in-window fallback (when the global watcher cannot start).
//!
//! egui reports the logical key and, on desktop, the physical key. The
//! physical key is used when present, because Electron binds by
//! `KeyboardEvent.code` (the key's position, not its letter). egui sends no
//! key events for modifier keys alone, so a capture waits for a main key,
//! as Electron's `bindFromKeyboardEvent` does.

use crate::PttBind;
use egui::{Event, Key, Modifiers};

/// The result of a bind capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Capture {
    /// A new bind (always one the global watcher can poll).
    Bind(PttBind),
    /// Escape was pressed: stop capturing, keep the old bind.
    Cancel,
}

/// `KeyboardEvent.code` for an egui key, for the keys in
/// [`crate::codes::SUPPORTED`]; `None` for any other key.
pub fn code_for_key(key: Key) -> Option<&'static str> {
    use Key::*;
    Some(match key {
        Tab => "Tab",
        Escape => "Escape",
        Space => "Space",
        Backtick => "Backquote",
        Minus => "Minus",
        Equals => "Equal",
        OpenBracket => "BracketLeft",
        CloseBracket => "BracketRight",
        Backslash => "Backslash",
        Semicolon => "Semicolon",
        Quote => "Quote",
        Comma => "Comma",
        Period => "Period",
        Slash => "Slash",
        A => "KeyA",
        B => "KeyB",
        C => "KeyC",
        D => "KeyD",
        E => "KeyE",
        F => "KeyF",
        G => "KeyG",
        H => "KeyH",
        I => "KeyI",
        J => "KeyJ",
        K => "KeyK",
        L => "KeyL",
        M => "KeyM",
        N => "KeyN",
        O => "KeyO",
        P => "KeyP",
        Q => "KeyQ",
        R => "KeyR",
        S => "KeyS",
        T => "KeyT",
        U => "KeyU",
        V => "KeyV",
        W => "KeyW",
        X => "KeyX",
        Y => "KeyY",
        Z => "KeyZ",
        Num0 => "Digit0",
        Num1 => "Digit1",
        Num2 => "Digit2",
        Num3 => "Digit3",
        Num4 => "Digit4",
        Num5 => "Digit5",
        Num6 => "Digit6",
        Num7 => "Digit7",
        Num8 => "Digit8",
        Num9 => "Digit9",
        F1 => "F1",
        F2 => "F2",
        F3 => "F3",
        F4 => "F4",
        F5 => "F5",
        F6 => "F6",
        F7 => "F7",
        F8 => "F8",
        F9 => "F9",
        F10 => "F10",
        F11 => "F11",
        F12 => "F12",
        _ => return None,
    })
}

/// A bind from a key and its modifiers (`meta` is the macOS Command key;
/// egui reports no Windows key).
pub fn bind_from_key(key: Key, modifiers: Modifiers) -> Option<PttBind> {
    Some(PttBind {
        code: code_for_key(key)?.to_string(),
        shift: modifiers.shift,
        alt: modifiers.alt,
        ctrl: modifiers.ctrl,
        meta: modifiers.mac_cmd,
    })
}

fn pressed_key(ev: &Event) -> Option<(Key, bool, bool, Modifiers)> {
    match ev {
        Event::Key {
            key,
            physical_key,
            pressed,
            repeat,
            modifiers,
        } => Some((physical_key.unwrap_or(*key), *pressed, *repeat, *modifiers)),
        _ => None,
    }
}

/// Read this frame's events while capturing a bind (Electron
/// `VoiceSettingsPanel` capture): the first new key press with a supported
/// key becomes the bind; Escape cancels; releases and repeats are ignored.
pub fn capture_from_events(events: &[Event]) -> Option<Capture> {
    for ev in events {
        let Some((key, true, false, modifiers)) = pressed_key(ev) else {
            continue;
        };
        if key == Key::Escape {
            return Some(Capture::Cancel);
        }
        if let Some(b) = bind_from_key(key, modifiers) {
            return Some(Capture::Bind(b));
        }
    }
    None
}

fn modifiers_match(bind: &PttBind, m: Modifiers) -> bool {
    m.shift == bind.shift && m.alt == bind.alt && m.ctrl == bind.ctrl && m.mac_cmd == bind.meta
}

fn required_still_down(bind: &PttBind, m: Modifiers) -> bool {
    (!bind.shift || m.shift)
        && (!bind.alt || m.alt)
        && (!bind.ctrl || m.ctrl)
        && (!bind.meta || m.mac_cmd)
}

/// Push-to-talk from keys pressed in the app's own window (the fallback
/// when the global watcher is unsupported), with Electron's rules: a key
/// press starts it only with exactly the bind's modifiers
/// (`matchesPttKey`); releasing the main key or any required modifier
/// stops it (`pttComboReleased`); so does the window losing focus.
#[derive(Debug, Default, Clone)]
pub struct InWindowPtt {
    held: bool,
}

impl InWindowPtt {
    /// Feed one frame's events and the current modifiers; returns whether
    /// push-to-talk is held.
    pub fn update(&mut self, bind: &PttBind, events: &[Event], modifiers: Modifiers) -> bool {
        for ev in events {
            if let Event::WindowFocused(false) = ev {
                self.held = false;
                continue;
            }
            let Some((key, pressed, repeat, m)) = pressed_key(ev) else {
                continue;
            };
            if code_for_key(key) != Some(bind.code.as_str()) {
                continue;
            }
            if pressed && !repeat && modifiers_match(bind, m) {
                self.held = true;
            } else if !pressed {
                self.held = false;
            }
        }
        if self.held && !required_still_down(bind, modifiers) {
            self.held = false;
        }
        self.held
    }

    /// Whether push-to-talk is held (as of the last update).
    pub fn held(&self) -> bool {
        self.held
    }

    /// Forget a held key (for example when leaving voice).
    pub fn reset(&mut self) {
        self.held = false;
    }
}
