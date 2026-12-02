//! The engine. Built in Wave 2 against `docs/port-specs/store.md` section 5,
//! `tail.md` and `server.md` section 2.2 and 3.
//!
//! Contract (fixed by the orchestrator; implement, do not reshape):
//! - [`Core::start`] runs everything off the UI thread: live tail first, so
//!   the feed shows within seconds, archive backfill after it in the
//!   background, oldest first, one store transaction per batch.
//! - [`Core::api`] returns the [`gc_model::LocalApi`] implementation that
//!   gc-server and gc-app share.
//! - [`Core::shutdown`] stops threads and leaves the store consistent.

use std::path::PathBuf;
use std::sync::Arc;

/// Engine settings.
#[derive(Debug, Clone, Default)]
pub struct CoreConfig {
    /// Folder for the database and engine files.
    pub data_dir: PathBuf,
    /// The live `Game.log`; `None` = locate it (gc-tail rules).
    pub log_path: Option<PathBuf>,
    /// Extra archive folders and files (the JS `corpusDirs` / `corpusFiles`).
    pub corpus_dirs: Vec<PathBuf>,
    pub corpus_files: Vec<PathBuf>,
    /// Heat bucket offset from UTC in minutes; `None` = this machine's offset.
    pub utc_offset_minutes: Option<i32>,
    /// Read the archive in the background after start.
    pub backfill: bool,
}

/// The running engine.
pub struct Core {
    _private: (),
}

impl Core {
    /// Start the engine. Wave 2 replaces this body.
    pub fn start(_config: CoreConfig) -> std::io::Result<Core> {
        Err(std::io::Error::other("gc-core is built in Wave 2"))
    }

    /// The local API shared by gc-server and gc-app.
    pub fn api(&self) -> Arc<dyn gc_model::LocalApi> {
        unimplemented!("Wave 2")
    }

    /// Stop all threads; returns once the store is closed.
    pub fn shutdown(self) {}
}
