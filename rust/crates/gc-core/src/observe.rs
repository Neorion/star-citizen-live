//! Line observers: feature modules (death reports, ledger, shard capture,
//! ...) see every parsed line exactly once, from the same read the store
//! does, so no feature re-reads the archive on its own.
//!
//! - Live and backfill batches arrive through [`LineObserver::on_lines`]
//!   right after the store commits them (on the store worker thread: keep it
//!   cheap; hand heavy work to your own thread).
//! - A feature whose own store is new (first run, or after "Rebuild") asks
//!   [`crate::Core::replay`]: the core re-reads every known log file on a
//!   background thread and feeds only that observer, between
//!   `on_replay_start` and `on_replay_end`. The core's own store is not
//!   touched by a replay.

use gc_model::{LogRole, ParsedLine};
use std::sync::{Arc, Mutex};

/// One batch of parsed lines from one file.
pub struct ObservedBatch<'a> {
    /// The file's cursor key (canonical path; for a rotated live log, the
    /// live key).
    pub source: &'a str,
    pub role: LogRole,
    /// True for lines from the live `Game.log` tail.
    pub live: bool,
    pub lines: &'a [ParsedLine],
    /// True during [`crate::Core::replay`].
    pub replay: bool,
}

pub trait LineObserver: Send {
    /// Stable name, used by [`crate::Core::replay`].
    fn name(&self) -> &str;
    fn on_lines(&mut self, batch: &ObservedBatch<'_>);
    fn on_replay_start(&mut self) {}
    fn on_replay_end(&mut self) {}
}

pub type SharedObserver = Arc<Mutex<dyn LineObserver>>;

/// The observers a core feeds. Cheap to clone.
#[derive(Clone, Default)]
pub struct Observers(pub Vec<SharedObserver>);

impl std::fmt::Debug for Observers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Observers({})", self.0.len())
    }
}

impl Observers {
    pub fn add(&mut self, o: impl LineObserver + 'static) -> SharedObserver {
        let o: SharedObserver = Arc::new(Mutex::new(o));
        self.0.push(Arc::clone(&o));
        o
    }

    pub(crate) fn feed(&self, b: &ObservedBatch<'_>) {
        if b.lines.is_empty() {
            return;
        }
        for o in &self.0 {
            if let Ok(mut g) = o.lock() {
                g.on_lines(b);
            }
        }
    }

    pub(crate) fn find(&self, name: &str) -> Option<SharedObserver> {
        self.0
            .iter()
            .find(|o| o.lock().map(|g| g.name() == name).unwrap_or(false))
            .cloned()
    }
}
