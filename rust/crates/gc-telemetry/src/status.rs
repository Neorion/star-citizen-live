//! What the Settings line says about the connection.

use sc_telemetry_client::ConnectionStatus;

/// The reader's state, in the words the Settings line shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The switch is off (the default). Nothing is dialled.
    Off,
    /// Dialling the game.
    Connecting,
    /// Nothing answers on the port: the game isn't running, or Game
    /// Telemetry is off in its options. The reader keeps trying, slowly.
    GameNotRunning,
    /// The game wants a passphrase and none is saved.
    NeedsPassphrase,
    /// The game refused the saved passphrase. The reader stops until a new
    /// one is saved (retrying would only trip the game's throttle).
    WrongPassphrase,
    /// Frames are arriving.
    Connected {
        /// Frames in the last second.
        frames_per_second: u32,
    },
    /// Any other failure, with the SDK's message (never the passphrase:
    /// the SDK's errors don't carry it).
    Error(String),
}

impl Status {
    /// The one-line status for Settings.
    pub fn line(&self) -> String {
        match self {
            Status::Off => "Off".into(),
            Status::Connecting => "Connecting to the game…".into(),
            Status::GameNotRunning => {
                "Game not running, or Game Telemetry is off in the game's options".into()
            }
            Status::NeedsPassphrase => "No passphrase: paste the game's passphrase below".into(),
            Status::WrongPassphrase => {
                "Wrong passphrase: copy it again from the game's options and save it".into()
            }
            Status::Connected { frames_per_second } => {
                format!("Connected, {frames_per_second} frames a second")
            }
            Status::Error(msg) => format!("Error: {msg}"),
        }
    }

    /// Whether frames are arriving.
    pub fn is_connected(&self) -> bool {
        matches!(self, Status::Connected { .. })
    }

    /// Whether the status changed in a way the Settings line shows by kind
    /// (frame-rate changes alone don't count).
    pub fn same_kind(&self, other: &Status) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Map the SDK's connection state. `had_passphrase` tells a refusal
    /// with no passphrase from a wrong one.
    pub(crate) fn from_sdk(status: &ConnectionStatus, had_passphrase: bool) -> Status {
        match status {
            ConnectionStatus::Connecting => Status::Connecting,
            ConnectionStatus::Connected => Status::Connected {
                frames_per_second: 0,
            },
            ConnectionStatus::Unauthenticated if had_passphrase => Status::WrongPassphrase,
            ConnectionStatus::Unauthenticated => Status::NeedsPassphrase,
            ConnectionStatus::Disconnected { last_error: None } => Status::Connecting,
            ConnectionStatus::Disconnected {
                last_error: Some(e),
            } => {
                // `ClientError::Connect`: "could not reach the game at …".
                if e.starts_with("could not reach the game") {
                    Status::GameNotRunning
                } else {
                    Status::Error(short(e))
                }
            }
            // Reserved by the SDK; never set.
            ConnectionStatus::Stale => Status::Connecting,
        }
    }
}

fn short(msg: &str) -> String {
    const MAX: usize = 160;
    if msg.chars().count() <= MAX {
        msg.to_string()
    } else {
        let mut s: String = msg.chars().take(MAX).collect();
        s.push('…');
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_sdk_states() {
        assert_eq!(
            Status::from_sdk(&ConnectionStatus::Unauthenticated, true),
            Status::WrongPassphrase
        );
        assert_eq!(
            Status::from_sdk(&ConnectionStatus::Unauthenticated, false),
            Status::NeedsPassphrase
        );
        let unreachable = ConnectionStatus::Disconnected {
            last_error: Some("could not reach the game at `127.0.0.1:2942` within 5s: x".into()),
        };
        assert_eq!(Status::from_sdk(&unreachable, true), Status::GameNotRunning);
        let other = ConnectionStatus::Disconnected {
            last_error: Some("telemetry RPC failed: boom".into()),
        };
        assert!(matches!(Status::from_sdk(&other, true), Status::Error(_)));
    }

    #[test]
    fn long_errors_are_cut() {
        let s = short(&"x".repeat(500));
        assert_eq!(s.chars().count(), 161);
    }
}
