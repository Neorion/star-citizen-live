//! Messages on the in-process bus between tail, store, UI, overlay and server.
//!
//! One producer (gc-tail) feeds parsed lines in; gc-store answers with
//! history changes; the UI, overlay and gc-server only subscribe. Nothing on
//! the bus is persisted.

use crate::{Counts, ParsedLine};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum BusMessage {
    /// A new line from the live `Game.log` tail.
    LiveEvent(ParsedLine),
    /// Startup archive sync progress (files done / total). Runs in the
    /// background; the live feed never waits for it.
    ArchiveProgress { done: u32, total: u32 },
    /// History changed; carries the new running counts.
    HistoryUpdated(Counts),
    /// The game log appeared, rotated or went away.
    LogStatus { path: Option<String>, open: bool },
    /// The Fabric sidecar's state (gc-bridge).
    SidecarStatus {
        running: bool,
        detail: Option<String>,
    },
}
