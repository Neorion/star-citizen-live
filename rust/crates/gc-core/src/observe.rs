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
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// This batch reached the end of a closed file (an archive file, a
    /// moved log, also the followed log's moved copy): nothing more comes
    /// from it, so a module can finish and save what it holds for it
    /// (review finding 11). Never set for a `Game.log`, which its game may
    /// still be writing. Such a batch may hold no lines. Replays set it on
    /// a file's last non-empty batch.
    pub end_of_file: bool,
}

pub trait LineObserver: Send {
    /// Stable name, used by [`crate::Core::replay`].
    fn name(&self) -> &str;
    fn on_lines(&mut self, batch: &ObservedBatch<'_>);
    fn on_replay_start(&mut self) {}
    fn on_replay_end(&mut self) {}
    /// True to have a replay read the live `Game.log` before the archive
    /// files instead of after them. Only for a module whose result does not
    /// depend on the order lines arrive in: it is then right for the
    /// current game launch within seconds, not after the whole archive.
    fn replay_live_first(&self) -> bool {
        false
    }
    /// Asked once at the start of a replay. `Some(ms)`: skip archive files
    /// last written before that time (milliseconds since 1970, UTC); the
    /// live log is always read. For a module that only needs lines from a
    /// known time on. `None` (the default): every file.
    fn replay_since_ms(&self) -> Option<f64> {
        None
    }
    /// During a replay: `done` of `total` log files are read. Called once
    /// with `done` 0 right after `on_replay_start`, then after each file.
    fn on_replay_progress(&mut self, _done: usize, _total: usize) {}
}

pub type SharedObserver = Arc<Mutex<dyn LineObserver>>;

/// A module that panicked and was switched off (review finding 9). The
/// others, and the history store, carry on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserverFault {
    /// The module's [`LineObserver::name`].
    pub name: String,
    /// The panic message.
    pub error: String,
    /// When it happened (ISO 8601, UTC).
    pub at: String,
}

type FaultHook = Arc<dyn Fn(&ObserverFault) + Send + Sync>;

struct Entry {
    obs: SharedObserver,
    /// Set once the module panicked: it is fed nothing more until restart.
    off: Arc<AtomicBool>,
}

#[derive(Default)]
struct Faults {
    list: Vec<ObserverFault>,
    hooks: Vec<FaultHook>,
}

/// The observers a core feeds. Cheap to clone; clones share the
/// switched-off state and the fault list.
#[derive(Clone, Default)]
pub struct Observers {
    list: Vec<Arc<Entry>>,
    faults: Arc<Mutex<Faults>>,
}

impl std::fmt::Debug for Observers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Observers({})", self.list.len())
    }
}

/// One observer as [`Observers::find`] hands it to a replay.
#[derive(Clone)]
pub(crate) struct Found {
    entry: Arc<Entry>,
    faults: Arc<Mutex<Faults>>,
}

impl Found {
    /// Run `f` on the observer unless it is switched off. A panic inside
    /// switches it off and reports it.
    pub(crate) fn call(&self, f: impl FnOnce(&mut dyn LineObserver)) -> Outcome {
        call(&self.entry, &self.faults, f)
    }
}

fn lock_faults(m: &Mutex<Faults>) -> std::sync::MutexGuard<'_, Faults> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".to_string())
}

/// What [`call`] did.
pub(crate) enum Outcome {
    Ran,
    /// Switched off earlier, or its lock is poisoned.
    Skipped,
    /// It panicked just now and is switched off.
    Fault(ObserverFault),
}

fn call(entry: &Entry, faults: &Mutex<Faults>, f: impl FnOnce(&mut dyn LineObserver)) -> Outcome {
    if entry.off.load(Ordering::Acquire) {
        return Outcome::Skipped;
    }
    // A lock poisoned elsewhere (another thread panicked while holding
    // it) is skipped, as before.
    let Ok(mut g) = entry.obs.lock() else {
        return Outcome::Skipped;
    };
    // Caught inside the guard, so the guard drops normally and the lock
    // is not poisoned for the screens that read the module.
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| f(&mut *g)));
    let Err(p) = result else {
        return Outcome::Ran;
    };
    // Its state may be half-updated: feed it nothing more.
    entry.off.store(true, Ordering::Release);
    let fault = ObserverFault {
        name: g.name().to_string(),
        error: panic_text(p.as_ref()),
        at: crate::time::iso_now(),
    };
    drop(g);
    eprintln!(
        "gc-core: module {} switched off after an internal error: {}",
        fault.name, fault.error
    );
    let hooks = {
        let mut fs = lock_faults(faults);
        fs.list.push(fault.clone());
        fs.hooks.clone()
    };
    for h in hooks {
        h(&fault);
    }
    Outcome::Fault(fault)
}

impl Observers {
    pub fn add(&mut self, o: impl LineObserver + 'static) -> SharedObserver {
        let o: SharedObserver = Arc::new(Mutex::new(o));
        self.list.push(Arc::new(Entry {
            obs: Arc::clone(&o),
            off: Arc::new(AtomicBool::new(false)),
        }));
        o
    }

    /// How many observers there are.
    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The observers, in the order they were added.
    pub fn shared(&self) -> Vec<SharedObserver> {
        self.list.iter().map(|e| Arc::clone(&e.obs)).collect()
    }

    /// Modules switched off after a panic, oldest first.
    pub fn faults(&self) -> Vec<ObserverFault> {
        lock_faults(&self.faults).list.clone()
    }

    /// Call `hook` (on the thread that fed the module) each time a module
    /// is switched off from now on. Shared by every clone.
    pub fn on_fault(&self, hook: impl Fn(&ObserverFault) + Send + Sync + 'static) {
        lock_faults(&self.faults).hooks.push(Arc::new(hook));
    }

    /// Feed every module that is on. Returns the faults this batch caused.
    pub(crate) fn feed(&self, b: &ObservedBatch<'_>) -> Vec<ObserverFault> {
        let mut out = Vec::new();
        if b.lines.is_empty() && !b.end_of_file {
            return out;
        }
        for e in &self.list {
            if let Outcome::Fault(f) = call(e, &self.faults, |o| o.on_lines(b)) {
                out.push(f);
            }
        }
        out
    }

    /// The module named `name`, unless it was switched off.
    pub(crate) fn find(&self, name: &str) -> Option<Found> {
        self.list
            .iter()
            .filter(|e| !e.off.load(Ordering::Acquire))
            .find(|e| e.obs.lock().map(|g| g.name() == name).unwrap_or(false))
            .map(|e| Found {
                entry: Arc::clone(e),
                faults: Arc::clone(&self.faults),
            })
    }
}
