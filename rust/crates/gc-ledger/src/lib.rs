//! Spend and income ledger and the mining calculator (ports the fork's feat/ledger and feature/mining-calculator).
//!
//! Built in Wave 2c. Contracts: `gc-screen` (screens) and
//! `gc_core::observe` (every parsed line, once).

use gc_core::Observers;
use gc_screen::Registry;
use std::path::Path;

/// Adds this crate's line observers (if any) and screens. `data_dir` is the
/// app's data folder; keep this crate's files in its own subfolder.
pub fn install(_data_dir: &Path, _observers: &mut Observers, _r: &mut Registry) {}
