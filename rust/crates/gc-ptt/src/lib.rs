//! Global push-to-talk (PTT) for GoonCitizen-rs.
//!
//! [`PttWatcher`] polls the OS key state on its own thread about every
//! 20 ms while started (the app starts it only while joined to voice in
//! push-to-talk mode). Polling reads the key state; it never hooks or
//! swallows the key, so the focused game still gets it. Electron did the
//! same in child processes (PowerShell on Windows, Python on macOS); here it
//! runs in-process, so it is ready at once.

mod bind;
pub mod codes;

pub use bind::{key_label, normalize_code, KeyEvent, PttBind, MODIFIER_CODES};
#[cfg(feature = "egui")]
pub mod egui_keys;
mod os;
mod watcher;

pub use os::input_monitoring_allowed;
#[cfg(target_os = "linux")]
pub use os::x11_source_for;
pub use watcher::{KeySource, PttWatcher, POLL_INTERVAL};

/// Why the global watcher could not start. The app then keeps push-to-talk
/// on the in-window keys only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PttError {
    /// No way to read global key state here (Linux without an X display,
    /// or another system).
    Unsupported(String),
    /// The bind's key has no number in this system's table.
    UnmappedKey(String),
    /// The system call to set up polling failed.
    Os(String),
}

impl std::fmt::Display for PttError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PttError::Unsupported(why) => {
                write!(f, "global push-to-talk is not supported here: {why}")
            }
            PttError::UnmappedKey(code) => write!(f, "the key {code} cannot be watched globally"),
            PttError::Os(why) => write!(f, "global push-to-talk failed to start: {why}"),
        }
    }
}

impl std::error::Error for PttError {}
