//! Group voice for GoonCitizen-rs.
//!
//! The Electron app does group voice in its renderer: a WebRTC
//! (Web Real-Time Communication) mesh of up to 8 peers carrying Opus audio,
//! with SDP (Session Description Protocol) offers/answers and ICE
//! (Interactive Connectivity Establishment) candidates relayed through the
//! Node sidecar's `/services/star-citizen/.../voice/*` routes, which forward
//! them to the Fabric Hub coordinator. This crate is the Rust side's shared
//! contract ([`api`]) that the mesh (`gc-voice-rtc`), audio (`gc-audio`),
//! push-to-talk (`gc-ptt`) and the screens build against.

pub mod api;
pub mod client;
pub mod gate;
pub mod roster;
pub mod session;
pub mod settings;

pub use api::*;

#[cfg(any(test, feature = "testing"))]
pub mod testing;
