//! Passport, identity, wallet, peers and notification screens (through the Fabric sidecar).
//!
//! Built in Wave 2b. Contract: the `gc-screen` crate. Spec:
//! `rust/docs/port-specs/screens.md`.

use gc_screen::Registry;

/// Adds this crate's tabs, settings sections, header widgets and pages.
pub fn register(_r: &mut Registry) {}
