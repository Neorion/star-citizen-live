//! Key presses for Star Citizen, one at a time, when the player asks.
//!
//! - [`KeyCombo`] is one key with its modifiers, written the way the game
//!   writes it (`lalt+n`).
//! - [`Bindings`] reads the keyboard keys the player bound in the game. The
//!   file is only ever read.
//! - [`press`] brings the game's window to the front and presses one
//!   combination there. It never types into any other window: the game must be
//!   in front, checked right before the keys go out.
//!
//! Nothing here decides *when* to press. Only `gc-app`'s `cockpit_actions.rs`
//! calls [`press`], from a click (`gc-telemetry/tests/boundaries.rs` checks
//! it). There are no sequences, no repeats and no timers.

mod bindings;
mod combo;
#[cfg(windows)]
mod win;

pub use bindings::{newest_bindings_file, Bindings};
pub use combo::{KeyCombo, Scan};

/// Why a key was not pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressError {
    /// No Star Citizen window was found.
    GameNotRunning,
    /// The game's window could not be brought to the front.
    GameNotInFront,
    /// Windows did not take the key press.
    Refused,
    /// Key presses are built for Windows only.
    Unsupported,
}

impl PressError {
    /// What to tell the player.
    pub fn text(self) -> &'static str {
        match self {
            PressError::GameNotRunning => "the game isn't running",
            PressError::GameNotInFront => "the game's window didn't come to the front",
            PressError::Refused => "Windows blocked the key press",
            PressError::Unsupported => "key presses work on Windows only",
        }
    }
}

/// Bring the game to the front and press `combo` once. Blocks for up to about
/// a second, so call it off the UI thread. `Ok` means the key was sent; the
/// game never says whether it acted on it.
pub fn press(combo: &KeyCombo) -> Result<(), PressError> {
    #[cfg(windows)]
    {
        win::press(combo)
    }
    #[cfg(not(windows))]
    {
        let _ = combo;
        Err(PressError::Unsupported)
    }
}
