//! The game's own telemetry, read on this PC through CIG's Star Citizen SDK.
//!
//! Star Citizen 5.0 can stream telemetry to programs on the same computer
//! (Options > Comms, FOIP, VR & Head Tracking > Game Telemetry). This crate
//! connects to that stream with the player's passphrase and keeps one
//! latest-frame cell: a small [`Snapshot`] of where the player is, what they
//! fly and how the server runs. A few derived moments ([`moments`]: a ship
//! was left, the place or tracked contract changed, a minute of server
//! health) are handed to the app; raw frames never are.
//!
//! Rules this crate keeps, and tests check (tests/boundaries.rs):
//!
//! - **Actions only when the player presses.** [`actions`] is the one file
//!   that can ask the game to do something. It is off by default, sends one
//!   action per press, and no reading, alert or timer leads to it.
//! - **Local only.** It dials `127.0.0.1` only. Only `gc-app` depends on it;
//!   no server route, Fabric message, overlay group view, voice payload or
//!   dashboard field carries telemetry.
//! - **The player's own data only.** The snapshot leaves out the player
//!   handle and the aUEC (alpha United Earth Credits) balance.
//! - **Passphrase.** Kept in the OS keychain ([`secret`]), never logged,
//!   never written to SQLite, settings or a crash report.
//! - **Off by default** and idle-cheap: no thread work while off, a few
//!   snapshot builds a second while connected.
//! - **Alerts only show or sound** ([`alerts`]): the reader checks each
//!   snapshot and hands the app the alerts that just started; nothing is
//!   ever sent to the game.

mod actions;
pub mod alerts;
pub mod events;
pub mod moments;
mod reader;
pub mod secret;
mod snapshot;
mod status;

pub use actions::ActionOutcome;
pub use alerts::{Alert, AlertKind, AlertsOff, Severity};
pub use events::Event;
pub use moments::{HealthMinute, LeftShip, Moment, MomentSink};
pub use reader::{Reader, ReaderConfig, Waker};
pub use sc_telemetry_client::{Passphrase, PassphraseError, PASSPHRASE_HINT};
pub use snapshot::{
    ContractInfo, Light, QuantumInfo, ShipPanel, Snapshot, VehicleInfo, Vitals, WeaponInfo,
    WeaponsPanel, LIGHT_NAMES, POWER_NAMES,
};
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
         CIG's official SDK. The Cockpit tab shows where you are, your ship's shields, hull, \
         fuel, flight numbers, warning lights, power and weapons, quantum travel and, on foot, \
         your vitals, and where you left your ships. Alerts (incoming missile, low fuel, pull up and more) show at the top of \
         the window and play a short sound; each one can be turned off. Your tracked \
         contract shows on the overlay, the Cargo tab marks the stop you are at and, if the \
         game's Debug Info option is on, the Stability tab shows server frame rate and ping. \
         If you turn them on, buttons in the Cockpit do one thing in the game per press, such \
         as landing gear or lights: through the game's own action service or, if you allow it, \
         by pressing your key for it.",
    ),
    (
        "What it never does",
        "It never acts in the game by itself: only your press on an action button does, once \
         per press, and those buttons are off until you turn them on. Alerts only show and \
         sound. It never changes the game's files. It never connects to another computer: only 127.0.0.1 on this PC. It never reads other players' data.",
    ),
    (
        "How it uses your data",
        "What it reads is shown to you only, on this PC. Live numbers stay in \
         memory and are dropped when the game stops or you turn this off. Two things are saved, \
         in the app's data folder on this PC: where you last left each ship (name, place, time, \
         server), and one line a minute of server health, kept 30 days. Nothing is sent to a \
         server, shared with your group or Fabric, or used to track you. Desktop \
         notifications for alerts stay off unless you turn them on. Your player handle and \
         aUEC balance are ignored.",
    ),
    (
        "Your passphrase",
        "Kept in your system keychain (Windows Credential Manager on Windows), never in a file \
         or log. Forget removes it.",
    ),
    (
        "Limits",
        "Off by default. Works only while the game runs with Game Telemetry turned on in \
         Options > Comms, FOIP, VR & Head Tracking. Turn on Game Telemetry Actions \
         only if you want the action buttons. Leave Local Services Access on Local Only. CIG may change or end the \
         stream with any game update.",
    ),
];

/// The support and privacy contact the licence asks for. Not named yet:
/// it must be set before any release that includes the reader.
pub const CONTACT: Option<&str> = None;
