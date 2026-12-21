//! Passport, identity, wallet, peers and notification screens (through the Fabric sidecar).
//!
//! Built in Wave 2b. Contract: the `gc-screen` crate. Spec:
//! `rust/docs/port-specs/screens.md` section 2.2.
//!
//! Identity keys: the sidecar makes them (`POST P/identity/derive`, the
//! app's own Fabric-backed helpers); this crate encrypts them in the Electron
//! app's file format (scrypt + AES-256-GCM, see [`keyfile`]) in the Rust
//! app's own folder, and hands the unlocked key to the shell with
//! `Action::Unlock`. Nothing here derives Fabric keys.

mod common;
pub mod identity;
pub mod keyfile;
mod keys;
pub mod messages;
pub mod network;
pub mod notifications;
pub mod onboarding;
mod presence;
pub mod settings;
pub mod signers;
pub mod wallet;

#[cfg(test)]
mod account_tests;
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod ui_tests;

use gc_screen::{Registry, Slot};
use std::path::PathBuf;

/// Where the identity lives. The shell should pass its data folder.
#[derive(Debug, Clone)]
pub struct IdentityConfig {
    /// Folder for `identity.json` (the encrypted key). Never the Electron
    /// app's folder.
    pub identity_dir: PathBuf,
    /// Electron `identity.json` files offered for import (read only).
    pub electron_files: Vec<PathBuf>,
}

impl IdentityConfig {
    /// `<data_dir>/identity`, and the Electron files found on this machine.
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        IdentityConfig {
            identity_dir: data_dir.into().join("identity"),
            electron_files: keyfile::electron_identity_files(),
        }
    }
    /// From `GC_DATA_DIR`, else the platform default (see
    /// [`keyfile::default_identity_dir`]).
    pub fn from_env() -> Self {
        IdentityConfig {
            identity_dir: keyfile::default_identity_dir(),
            electron_files: keyfile::electron_identity_files(),
        }
    }
}

/// Adds this crate's tabs, settings sections, header widgets and pages,
/// keeping the identity under [`IdentityConfig::from_env`].
pub fn register(r: &mut Registry) {
    register_with(r, IdentityConfig::from_env());
}

/// Same as [`register`] with an explicit identity folder.
pub fn register_with(r: &mut Registry, cfg: IdentityConfig) {
    let keys = keys::Keys::new(cfg.identity_dir, cfg.electron_files);
    r.chrome(Slot::Gate, onboarding::Onboarding::new(keys.clone()));
    r.chrome(Slot::HeaderRight, identity::IdentityChip::new(keys.clone()));
    r.chrome(Slot::HeaderRight, identity::SyncPill::new());
    r.page(identity::AccountPages::new(keys.clone()));
    r.tab(70, wallet::WalletTab::new(keys.clone()));
    r.network(10, network::PeersView::new());
    r.network(20, messages::MessagesView::new());
    r.chrome(Slot::HeaderRight, notifications::Bell::new());
    r.chrome(Slot::Banner, notifications::BroadcastBanner::new());
    r.page(notifications::NotificationPages);
    for kind in settings::Kind::ALL {
        r.settings(kind.order(), settings::SettingsSection::new(kind));
    }
}
