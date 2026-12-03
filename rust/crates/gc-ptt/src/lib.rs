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

pub use bind::{key_label, normalize_code, PttBind, MODIFIER_CODES};
