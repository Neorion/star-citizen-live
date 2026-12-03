//! The real key-state sources, one per system.

use crate::codes::{poll_spec, Os, PollSpec};
use crate::{KeySource, PttBind, PttError};

fn spec_for(bind: &PttBind, os: Os) -> Result<PollSpec, PttError> {
    poll_spec(bind, os).ok_or_else(|| PttError::UnmappedKey(bind.code.clone()))
}

#[cfg(windows)]
pub(crate) fn platform_source(bind: &PttBind) -> Result<(PollSpec, Box<dyn KeySource>), PttError> {
    Ok((spec_for(bind, Os::Windows)?, Box::new(win::WinSource)))
}

#[cfg(target_os = "macos")]
pub(crate) fn platform_source(bind: &PttBind) -> Result<(PollSpec, Box<dyn KeySource>), PttError> {
    let spec = spec_for(bind, Os::MacOs)?;
    mac::ask_for_input_monitoring();
    Ok((spec, Box::new(mac::MacSource)))
}

#[cfg(target_os = "linux")]
pub(crate) fn platform_source(bind: &PttBind) -> Result<(PollSpec, Box<dyn KeySource>), PttError> {
    let spec = spec_for(bind, Os::X11)?;
    let display = std::env::var_os("DISPLAY");
    Ok((spec, x11_source_for(display.as_deref())?))
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub(crate) fn platform_source(bind: &PttBind) -> Result<(PollSpec, Box<dyn KeySource>), PttError> {
    let _ = spec_for(bind, Os::Windows)?;
    Err(PttError::Unsupported(
        "no global key state on this system".into(),
    ))
}

/// macOS only: whether this app may read keys while another app has focus
/// (Input Monitoring, macOS 10.15 and later). `None` on other systems.
pub fn input_monitoring_allowed() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        Some(mac::preflight())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(windows)]
mod win {
    use crate::KeySource;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    /// `GetAsyncKeyState`: reads the key state without hooking input, so the
    /// focused game still receives the key.
    pub struct WinSource;

    impl KeySource for WinSource {
        fn is_down(&self, key: u32) -> bool {
            // SAFETY: plain Win32 call with a virtual-key code; no pointers.
            let state = unsafe { GetAsyncKeyState(key as i32) };
            (state as u16) & 0x8000 != 0
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use crate::KeySource;

    /// `kCGEventSourceStateHIDSystemState`, as Electron's Python poller.
    const HID_SYSTEM_STATE: i32 = 1;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
        fn CGPreflightListenEventAccess() -> bool;
        fn CGRequestListenEventAccess() -> bool;
    }

    pub fn preflight() -> bool {
        // SAFETY: no arguments; available since macOS 10.15.
        unsafe { CGPreflightListenEventAccess() }
    }

    /// Without Input Monitoring, macOS may report keys as up while another
    /// app has focus. Ask once (the system shows its prompt the first time
    /// and lists the app under Privacy & Security > Input Monitoring).
    pub fn ask_for_input_monitoring() {
        if !preflight() {
            // SAFETY: no arguments; available since macOS 10.15.
            unsafe {
                CGRequestListenEventAccess();
            }
        }
    }

    /// `CGEventSourceKeyState` with macOS virtual keycodes.
    pub struct MacSource;

    impl KeySource for MacSource {
        fn is_down(&self, key: u32) -> bool {
            // SAFETY: plain CoreGraphics call with a keycode; no pointers.
            unsafe { CGEventSourceKeyState(HID_SYSTEM_STATE, key as u16) }
        }
    }
}

/// Linux: an X11 key source on `display`, loading libX11 at run time.
/// `None` or empty (Wayland without XWayland, or a console) is
/// [`PttError::Unsupported`].
#[cfg(target_os = "linux")]
pub fn x11_source_for(display: Option<&std::ffi::OsStr>) -> Result<Box<dyn KeySource>, PttError> {
    use std::os::unix::ffi::OsStrExt;
    let name = match display {
        Some(d) if !d.is_empty() => d,
        _ => {
            return Err(PttError::Unsupported(
                "no X display (DISPLAY is not set)".into(),
            ))
        }
    };
    let xlib = x11_dl::xlib::Xlib::open()
        .map_err(|e| PttError::Unsupported(format!("libX11 is not available: {e}")))?;
    let cname = std::ffi::CString::new(name.as_bytes())
        .map_err(|_| PttError::Os("bad DISPLAY value".into()))?;
    // SAFETY: valid C string; a null result is handled below.
    let display = unsafe { (xlib.XOpenDisplay)(cname.as_ptr()) };
    if display.is_null() {
        return Err(PttError::Os("cannot open the X display".into()));
    }
    Ok(Box::new(x11::X11Source {
        xlib,
        display,
        keys: [0; 32],
    }))
}

#[cfg(target_os = "linux")]
mod x11 {
    use crate::KeySource;
    use std::os::raw::c_char;
    use x11_dl::xlib::{Display, Xlib};

    /// `XQueryKeymap`: one round trip per poll for the whole keyboard.
    pub struct X11Source {
        pub xlib: Xlib,
        pub display: *mut Display,
        pub keys: [c_char; 32],
    }

    // SAFETY: the display connection is opened by `start` and then used only
    // by the polling thread that owns this source, never by two threads.
    unsafe impl Send for X11Source {}

    impl KeySource for X11Source {
        fn refresh(&mut self) {
            // SAFETY: open display; `keys` is the 32 bytes XQueryKeymap fills.
            unsafe {
                (self.xlib.XQueryKeymap)(self.display, self.keys.as_mut_ptr());
            }
        }

        fn is_down(&self, key: u32) -> bool {
            let (byte, bit) = ((key / 8) as usize, key % 8);
            byte < 32 && (self.keys[byte] as u8) & (1 << bit) != 0
        }
    }

    impl Drop for X11Source {
        fn drop(&mut self) {
            // SAFETY: opened in `x11_source_for` and closed once here.
            unsafe {
                (self.xlib.XCloseDisplay)(self.display);
            }
        }
    }
}
