//! The game's own telemetry, read on this PC through CIG's Star Citizen SDK.
//!
//! Star Citizen 5.0 can stream telemetry to programs on the same computer
//! (Options > Comms, FOIP, VR & Head Tracking > Game Telemetry). This crate
//! connects to that stream with the player's passphrase and keeps one
//! latest-frame cell: a small [`Snapshot`] of where the player is, what they
//! fly and how the server runs. Nothing else is kept.
//!
//! Rules this crate keeps, and tests check (tests/boundaries.rs):
//!
//! - **Read-only.** It never calls `TriggerGameAction` or
//!   `ListTriggerableActions` and never reads the SDK's actions or channel
//!   receivers, so nothing it shows can press anything in the game.
//! - **Local only.** It dials `127.0.0.1` only. Only `gc-app` depends on it;
//!   no server route, Fabric message, overlay group view, voice payload or
//!   dashboard field carries telemetry.
//! - **The player's own data only.** The snapshot leaves out the player
//!   handle and the aUEC (alpha United Earth Credits) balance.
//! - **Passphrase.** Kept in the OS keychain ([`secret`]), never logged,
//!   never written to SQLite, settings or a crash report.
//! - **Off by default** and idle-cheap: no thread work while off, a few
//!   snapshot builds a second while connected.

mod reader;
pub mod secret;
mod snapshot;
mod status;

pub use reader::{Reader, ReaderConfig, Waker};
pub use sc_telemetry_client::{Passphrase, PassphraseError, PASSPHRASE_HINT};
pub use snapshot::{ContractInfo, QuantumInfo, Snapshot, VehicleInfo};
pub use status::Status;

/// The game's default telemetry port.
pub const DEFAULT_PORT: u16 = 2942;

/// The SDK commit this crate is built against (Cargo.toml pins the same).
pub const SDK_PIN: &str = "6142464dc436238ea2b69ba714de5605272742ea";
/// The SDK release at [`SDK_PIN`].
pub const SDK_RELEASE: &str = "sc-5.0.4";
/// The game build the SDK release was published for.
pub const SDK_GAME: &str = "Star Citizen Alpha 5.0.0";

/// The SDK's licence (the Star Citizen Developer Terms), shown in the app
/// and installed with it.
pub const SDK_LICENSE: &str = include_str!("../../../third_party/starcitizen-sdk/LICENSE");
/// The SDK's NOTICE file, shown in the app and installed with it.
pub const SDK_NOTICE: &str = include_str!("../../../third_party/starcitizen-sdk/NOTICE");

/// The line every copy of the app carries while it includes the reader.
pub const INDEPENDENCE: &str = "GoonCitizen is an independent, free fan project. It is not \
     endorsed by, sponsored by or affiliated with Roberts Space Industries or Cloud Imperium \
     Games.";

/// What the reader does, its limits and how it uses data. The licence asks
/// for this before installation: the release page and the Settings section
/// both carry it (and `rust/docs/game-telemetry.md` holds the same words).
pub const EXPLANATION: &[(&str, &str)] = &[
    (
        "What it does",
        "Reads the telemetry stream Star Citizen 5.0 offers to programs on this PC, using \
         CIG's official SDK, and shows you where you are, your ship, quantum travel, your \
         tracked contract and, if the game's Debug Info option is on, server frame rate, ping \
         and shard.",
    ),
    (
        "What it never does",
        "It never presses, triggers or changes anything in the game. It never connects to \
         another computer: only 127.0.0.1 on this PC. It never reads other players' data.",
    ),
    (
        "How it uses your data",
        "What it reads is shown to you only, on this PC. Only the latest frame is kept, in \
         memory, and dropped when the game stops or you turn this off. Nothing is written to \
         disk, sent to a server, shared with your group or Fabric, or used to track you. Your \
         player handle and aUEC balance are ignored.",
    ),
    (
        "Your passphrase",
        "Kept in your system keychain (Windows Credential Manager on Windows), never in a file \
         or log. Forget removes it.",
    ),
    (
        "Limits",
        "Off by default. Works only while the game runs with Game Telemetry turned on in \
         Options > Comms, FOIP, VR & Head Tracking. Leave Game Telemetry Actions off and Local \
         Services Access on Local Only: this app needs neither. CIG may change or end the \
         stream with any game update.",
    ),
];

/// The support and privacy contact the licence asks for. Not named yet:
/// it must be set before any release that includes the reader.
pub const CONTACT: Option<&str> = None;
