//! Windows: find the game's window, bring it forward, press the keys.
//!
//! The game is found by its window class and title. Its process is never
//! opened, read or hooked.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_SCANCODE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetForegroundWindow, GetWindowTextW, IsIconic, IsWindowVisible,
    SetForegroundWindow,
};

use crate::{KeyCombo, PressError, Scan};

/// The game's window class and the start of its title.
const CLASS: &str = "CryENGINE";
const TITLE: &str = "Star Citizen";

/// How long to wait for the game to come to the front.
const FRONT_WAIT: Duration = Duration::from_millis(600);
/// A moment for the game to notice it has the keyboard.
const SETTLE: Duration = Duration::from_millis(120);
/// How long the key stays down: a few of the game's frames.
const HOLD: Duration = Duration::from_millis(70);

pub fn press(combo: &KeyCombo) -> Result<(), PressError> {
    let game = game_window().ok_or(PressError::GameNotRunning)?;
    bring_to_front(game)?;
    let scans = combo.scans();
    let ups: Vec<Scan> = scans.iter().rev().copied().collect();
    if foreground() != game {
        return Err(PressError::GameNotInFront);
    }
    let sent = send(scans, false);
    std::thread::sleep(HOLD);
    // Always let go of the keys, even if some never went down.
    let released = send(&ups, true);
    if sent && released {
        Ok(())
    } else {
        Err(PressError::Refused)
    }
}

fn foreground() -> HWND {
    // SAFETY: no arguments; returns a handle or null.
    unsafe { GetForegroundWindow() }
}

fn game_window() -> Option<HWND> {
    let class: Vec<u16> = CLASS.encode_utf16().chain([0]).collect();
    let mut after: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: `class` is a null-terminated string that outlives the call;
        // the other pointers may be null.
        after = unsafe {
            FindWindowExW(
                std::ptr::null_mut(),
                after,
                class.as_ptr(),
                std::ptr::null(),
            )
        };
        if after.is_null() {
            return None;
        }
        let mut buf = [0u16; 128];
        // SAFETY: `buf` is writable for the length given.
        let n = unsafe { GetWindowTextW(after, buf.as_mut_ptr(), buf.len() as i32) };
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        // SAFETY: plain query on a window handle.
        if title.trim_start().starts_with(TITLE) && unsafe { IsWindowVisible(after) } != 0 {
            return Some(after);
        }
    }
}

fn bring_to_front(game: HWND) -> Result<(), PressError> {
    if foreground() == game {
        return Ok(());
    }
    // SAFETY: plain query on a window handle.
    if unsafe { IsIconic(game) } != 0 {
        return Err(PressError::GameNotInFront);
    }
    // SAFETY: plain call on a window handle. Windows allows it because the
    // player just clicked in this app.
    unsafe { SetForegroundWindow(game) };
    let end = Instant::now() + FRONT_WAIT;
    while foreground() != game {
        if Instant::now() >= end {
            return Err(PressError::GameNotInFront);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(SETTLE);
    Ok(())
}

fn send(scans: &[Scan], up: bool) -> bool {
    let inputs: Vec<INPUT> = scans.iter().map(|s| key_input(*s, up)).collect();
    // SAFETY: `inputs` is a valid array of the length given, and the size is
    // that of one element.
    let n = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    n as usize == inputs.len()
}

fn key_input(s: Scan, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_SCANCODE;
    if s.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: s.code,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_alt_goes_out_as_an_extended_scan_code() {
        let k = KeyCombo::parse("ralt+n").unwrap();
        let down = key_input(k.scans()[0], false);
        let up = key_input(k.scans()[1], true);
        // SAFETY: `key_input` always fills the keyboard part.
        let (down, up) = unsafe { (down.Anonymous.ki, up.Anonymous.ki) };
        assert_eq!((down.wVk, down.wScan), (0, 0x38));
        assert_eq!(down.dwFlags, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY);
        assert_eq!(up.wScan, 0x31);
        assert_eq!(up.dwFlags, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP);
    }
}
