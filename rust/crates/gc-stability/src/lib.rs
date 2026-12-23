//! Stability and crash tracking per game build, and ship usage, from
//! Game.log. Ports two of the fork's branches:
//!
//! - the crash signal and cause map of `feature/stability-session-health`
//!   (fork `master`, commit 7b8aee0): every `<Channel Process
//!   Disconnection>` line on the real (`Replicant`) channel, its cause
//!   mapped to a category, `30013` being a real client crash
//!   ([`gc_parse::stability`]);
//! - the per-build session-health rollup and the per-ship usage rollup of
//!   `feat/stability-ship-usage` (commit c893406): sessions per build, a
//!   session with no disconnect line before its file ended counted as a
//!   crash (inferred), and ship use as hour-bucket presence (inferred).
//!
//! How it reads: a gc-core [`gc_core::LineObserver`] named [`NAME`], fed
//! from the core's single read of every line (archive backfill, live tail,
//! replays), so it never reads a log on its own. Everything it keeps is in
//! its own SQLite file, `data_dir/stability/stability.db`, written in small
//! transactions as rows appear. Rows are keyed by content (the session's
//! "Log started" time, the disconnect line's time and cause, the ship and
//! hour), so a replay or a read resumed after a restart adds nothing twice.
//!
//! Every number is labelled [`Basis::Verified`] (counted from an explicit
//! log line) or [`Basis::Inferred`] (a heuristic); see [`LABELS`].
//!
//! Privacy: no nickname, GEID, player or session id, address or file path
//! is stored. Data stays on this machine; nothing is sent anywhere.

mod db;
mod health;
mod observer;
mod rollup;
mod time;

pub use health::{HealthSample, ServerHealth, ServerRow};
pub use observer::StabilityObserver;
pub use rollup::{BuildRow, CrashRow, Label, ShipRow, Snapshot, Totals, LABELS};

use gc_core::Observers;
use serde::Serialize;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// The observer's name, for `Action::Replay` and `Core::replay`.
pub const NAME: &str = "stability";
/// This module's folder under the app's data folder.
pub const FOLDER: &str = "stability";
/// The SQLite file inside [`FOLDER`].
pub const DB_FILE: &str = "stability.db";
/// The build name for sessions whose log had no build header.
pub const UNKNOWN_BUILD: &str = "unknown";

/// Where a number comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// Counted from explicit log lines.
    Verified,
    /// A heuristic: the shape can have another cause.
    Inferred,
}

impl Basis {
    pub fn as_str(self) -> &'static str {
        match self {
            Basis::Verified => "verified",
            Basis::Inferred => "inferred",
        }
    }
}

type Repaint = Box<dyn Fn() + Send + Sync>;

pub(crate) struct State {
    pub(crate) db: db::Db,
    pub(crate) version: u64,
    pub(crate) replaying: bool,
    pub(crate) repaint: Option<Repaint>,
}

impl State {
    pub(crate) fn changed(&mut self) {
        self.version += 1;
        if let Some(f) = &self.repaint {
            f();
        }
    }
}

/// The shared store behind the observer and the screen. Cheap to clone.
#[derive(Clone)]
pub struct StabilityHandle {
    inner: Arc<Mutex<State>>,
}

impl StabilityHandle {
    /// Opens (or creates) `data_dir/stability/stability.db`. `core_dir` is
    /// gc-core's data folder (the app's `engine` folder). When the store is
    /// new and the core already has a history there, one replay is owed so
    /// older logs are covered ([`Self::needs_replay`]); on a first run the
    /// core's own backfill feeds this module instead.
    pub fn open(data_dir: &Path, core_dir: &Path) -> StabilityHandle {
        let core_known = core_dir.join(gc_core::DB_FILE).exists();
        let db = db::Db::open(&data_dir.join(FOLDER).join(DB_FILE), core_known);
        StabilityHandle {
            inner: Arc::new(Mutex::new(State {
                db,
                version: 0,
                replaying: false,
                repaint: None,
            })),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new line observer feeding this store.
    pub fn observer(&self) -> StabilityObserver {
        StabilityObserver::new(self.clone())
    }

    /// Bumped on every change worth a redraw.
    pub fn version(&self) -> u64 {
        self.lock().version
    }

    /// Called (from the store thread) after each change, e.g. to ask the
    /// window for one repaint. Set once by the screen.
    pub fn set_repaint(&self, f: impl Fn() + Send + Sync + 'static) {
        self.lock().repaint = Some(Box::new(f));
    }

    /// True once per install that already had a history: the screen then
    /// starts one replay. False while a replay runs and after one ended.
    pub fn needs_replay(&self) -> bool {
        let st = self.lock();
        !st.replaying && !st.db.covered()
    }

    /// Write any pending session times now (they are otherwise written
    /// with the next row, a new file, or every few seconds).
    pub fn flush(&self) {
        self.lock().db.flush();
    }

    /// The last storage problem, if any.
    pub fn last_error(&self) -> Option<String> {
        self.lock().db.last_error.clone()
    }

    /// Every rollup the screen shows.
    pub fn snapshot(&self) -> Snapshot {
        let mut st = self.lock();
        st.db.flush();
        let mut s = rollup::build(&st.db.load());
        s.replaying = st.replaying;
        s.needs_replay = !st.replaying && !st.db.covered();
        s.error = st.db.last_error.clone();
        s
    }
}

impl std::fmt::Debug for StabilityHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StabilityHandle")
    }
}

/// Opens the store under `data_dir` and adds the `stability` observer
/// (`core_dir`: see [`StabilityHandle::open`]). The app registers the
/// screen (gc-screens-local) with the handle.
pub fn install(data_dir: &Path, core_dir: &Path, observers: &mut Observers) -> StabilityHandle {
    let h = StabilityHandle::open(data_dir, core_dir);
    observers.add(h.observer());
    h
}
