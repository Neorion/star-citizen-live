//! Starts, watches and stops the Node sidecar that keeps the Fabric and Passport features.
//!
//! The sidecar is the app's own JS relay run as `SC_MODE=sidecar node
//! scripts/node.js` (see `rust/docs/sidecar.md` and
//! `rust/docs/port-specs/bridge.md`). Fabric itself stays in FabricLabs'
//! `@fabric/*` packages; nothing here reimplements it.
//!
//! - [`Sidecar::start`] finds Node and the app tree, makes a per-launch
//!   token, spawns the relay at low priority (no console window on
//!   Windows), waits for health, and supervises it: restart with backoff
//!   after a crash or hang, re-sending the identity given to
//!   [`Sidecar::unlock`].
//! - [`SidecarClient`] is the typed loopback client (health, identity
//!   unlock/lock, ingest, shutdown); [`Sidecar::live_port`] and
//!   [`Sidecar::token`] are what gc-server's proxy needs. The bridge sends
//!   the token (and the key) only to the port the spawned process printed
//!   on its own stdout, and to none once that process is gone.
//! - [`IngestHandle`] batches raw `Game.log` lines to `POST …/ingest/lines`.
//! - Status goes out as [`gc_model::BusMessage::SidecarStatus`] through the
//!   callback given to [`Sidecar::start`].
//!
//! Everything is blocking `std` code on background threads; call
//! [`Sidecar::start`] and [`Sidecar::stop`] off the UI thread.

mod client;
mod config;
mod error;
mod http;
mod ingest;
mod process;
mod secret;
mod sidecar;

pub use client::{
    Health, IngestReport, SidecarClient, API_BASE, INGEST_MAX_LINES, MAX_REQUEST_TIMEOUT,
    REQUEST_TIMEOUT, UPLOAD_THRESHOLD_BYTES, UPLOAD_TIME_PER_MIB,
};
pub use config::{SidecarConfig, ENV_APP_DIR, ENV_NODE};
pub use error::{BridgeError, Result};
pub use ingest::IngestHandle;
pub use process::{
    bundled_node, locate_app_dir, locate_node, BUNDLED_APP_DIR, BUNDLED_NODE_DIR, ENTRY_SCRIPT,
};
pub use secret::{IdentityKey, SidecarToken};
pub use sidecar::{Sidecar, StatusFn};

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/bridge.md";

/// Header carrying the per-launch token on every sidecar request.
pub const TOKEN_HEADER: &str = "X-Sidecar-Token";
