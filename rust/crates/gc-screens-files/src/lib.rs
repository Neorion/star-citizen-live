//! The Files tab (documents), file and collection pages, and the header search.
//!
//! Spec: `rust/docs/port-specs/screens.md` section 2.

use gc_core::Observers;
use gc_screen::Registry;
use std::path::Path;

/// Adds this crate's screens to the registry.
pub fn install(_data_dir: &Path, _observers: &mut Observers, _r: &mut Registry) {}
