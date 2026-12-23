//! Quantum travel times learned from the player's own `Game.log` (step 5 of
//! `rust/docs/cargo-load-planner.md`, section 3).
//!
//! - [`parse`]: the selection, route and arrival lines, read from the raw
//!   line (gc-parse is not changed).
//! - [`learn`]: pairs a selection with the same ship's arrival into a
//!   [`Trip`]; the plausibility rule lives there.
//! - [`names`]: readable names for the game's destination ids.
//! - [`here`]: "where you are", inferred from the live log (in memory
//!   only), shown on the Home and Map tabs.
//! - [`ships`]: where you left each ship, from the log or the game's
//!   telemetry (`data_dir/travel/ships.json`), on the Cockpit tab.
//! - [`store`]: the trips on the player's PC (`data_dir/travel/trips.json`),
//!   the per-pair middle value and [`TravelHandle::estimate`], the lookup
//!   for the route strip and stop-order suggestions.
//! - [`seed`]: rough times for pairs with no trips (none built in yet).
//! - [`TravelPage`]: the read-only "Travel times" page, opened from the
//!   Cargo tab's More menu (route [`ROUTE`]).
//!
//! The live log adds trips as they happen; "Re-read saved logs"
//! (`Action::Replay("travel")`) reads every saved log once, and runs by
//! itself the first time the page is opened. Re-reading never counts a
//! trip twice (trips are keyed by arrival time and destination). Local
//! only: nothing is shared or sent anywhere; no ship id, player or path is
//! kept.

pub mod here;
pub mod learn;
pub mod names;
pub mod parse;
pub mod seed;
pub mod ships;
pub mod store;
mod ui;

pub use learn::Trip;
pub use store::{Estimate, Pair, Source, TripStore};
pub use ui::{TravelPage, TravelPages};

use gc_core::{LineObserver, ObservedBatch, Observers};
use gc_screen::Registry;
use learn::{Dropped, Learner, Outcome};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// The observer's name (for `Action::Replay`).
pub const NAME: &str = "travel";
/// Folder under the app's data folder.
pub const FOLDER: &str = "travel";
/// The page's route.
pub const ROUTE: &str = "/travel-times";

/// What a read of the logs found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanStats {
    pub files: usize,
    /// Trips that passed the rule.
    pub found: usize,
    /// Of those, new to the store.
    pub added: usize,
    pub not_a_place: usize,
    pub no_start: usize,
    pub implausible: usize,
    pub same_place: usize,
}

impl ScanStats {
    fn count(&mut self, o: &Outcome, added: bool) {
        match o {
            Outcome::Trip(_) => {
                self.found += 1;
                if added {
                    self.added += 1;
                }
            }
            Outcome::Dropped(Dropped::NotAPlace) => self.not_a_place += 1,
            Outcome::Dropped(Dropped::NoStart) => self.no_start += 1,
            Outcome::Dropped(Dropped::Implausible) => self.implausible += 1,
            Outcome::Dropped(Dropped::SamePlace) => self.same_place += 1,
        }
    }

    pub fn dropped(&self) -> usize {
        self.not_a_place + self.no_start + self.implausible + self.same_place
    }
}

/// What the observer and the page share.
#[derive(Debug, Default)]
pub struct TravelShared {
    pub store: TripStore,
    pub replaying: bool,
    pub progress: Option<(usize, usize)>,
    pub scan: ScanStats,
    pub last_scan: Option<ScanStats>,
    /// Goes up on every change.
    pub version: u64,
}

/// Cheap to clone; every clone sees the same trips.
#[derive(Clone, Default)]
pub struct TravelHandle(Arc<Mutex<TravelShared>>);

impl TravelHandle {
    /// Open the trips under `dir` (the app's `data_dir/travel`).
    pub fn open(dir: &Path) -> Self {
        Self::with_store(TripStore::open(dir))
    }

    /// In memory only (tests).
    pub fn memory() -> Self {
        Self::with_store(TripStore::memory())
    }

    pub fn with_store(store: TripStore) -> Self {
        TravelHandle(Arc::new(Mutex::new(TravelShared {
            store,
            ..Default::default()
        })))
    }

    pub fn lock(&self) -> MutexGuard<'_, TravelShared> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn observer(&self) -> TravelObserver {
        TravelObserver {
            h: self.clone(),
            files: HashMap::new(),
            replay: None,
        }
    }

    /// The travel time from `origin` (a start as the game names it, e.g.
    /// `Checkmate`) to `destination` (a destination id such as
    /// `rs_ext_pyro3_leo`, or its readable name such as `Orbituary`):
    /// your own trips' middle value, else an estimate, else `None`. See
    /// [`TripStore::estimate`].
    pub fn estimate(&self, origin: &str, destination: &str) -> Option<Estimate> {
        self.lock().store.estimate(origin, destination)
    }

    /// Every learned pair, most trips first.
    pub fn pairs(&self) -> Vec<Pair> {
        self.lock().store.pairs()
    }
}

/// The `travel` line observer: one [`Learner`] per log file.
pub struct TravelObserver {
    h: TravelHandle,
    files: HashMap<String, Learner>,
    replay: Option<(String, Learner)>,
}

impl LineObserver for TravelObserver {
    fn name(&self) -> &str {
        NAME
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        let mut new_file = false;
        let learner = if b.replay {
            if self.replay.as_ref().is_none_or(|(s, _)| s != b.source) {
                self.replay = Some((b.source.to_string(), Learner::new()));
                new_file = true;
            }
            match self.replay.as_mut() {
                Some((_, l)) => l,
                None => return,
            }
        } else {
            self.files.entry(b.source.to_string()).or_default()
        };
        let outcomes: Vec<Outcome> = b
            .lines
            .iter()
            .filter_map(|l| learner.feed(&l.raw))
            .collect();
        if b.end_of_file && !b.replay {
            self.files.remove(b.source);
        }
        if outcomes.is_empty() && !new_file {
            return;
        }
        let mut sh = self.h.lock();
        if new_file {
            sh.scan.files += 1;
        }
        let mut changed = false;
        for o in outcomes {
            let added = match &o {
                Outcome::Trip(t) => sh.store.add(t.clone()),
                Outcome::Dropped(_) => false,
            };
            changed |= added;
            if b.replay {
                sh.scan.count(&o, added);
            }
        }
        if changed {
            if !b.replay {
                if let Err(e) = sh.store.save() {
                    sh.store.error = Some(format!("Could not save travel times: {e}"));
                }
            }
            sh.version += 1;
        }
    }

    fn on_replay_start(&mut self) {
        self.replay = None;
        let mut sh = self.h.lock();
        sh.replaying = true;
        sh.progress = None;
        sh.scan = ScanStats::default();
        sh.version += 1;
    }

    fn on_replay_end(&mut self) {
        self.replay = None;
        let mut sh = self.h.lock();
        sh.replaying = false;
        sh.progress = None;
        sh.last_scan = Some(sh.scan.clone());
        sh.store.mark_scanned();
        match sh.store.save() {
            Ok(()) => sh.store.error = None,
            Err(e) => sh.store.error = Some(format!("Could not save travel times: {e}")),
        }
        sh.version += 1;
    }

    /// Trips do not depend on the order files come in.
    fn replay_live_first(&self) -> bool {
        true
    }

    fn on_replay_progress(&mut self, done: usize, total: usize) {
        let mut sh = self.h.lock();
        sh.progress = Some((done, total));
        sh.version += 1;
    }
}

/// Opens the trips under `data_dir/travel`, adds the `travel` observer and
/// the Travel times page.
pub fn install(data_dir: &Path, observers: &mut Observers, r: &mut Registry) -> TravelHandle {
    let h = TravelHandle::open(&data_dir.join(FOLDER));
    observers.add(h.observer());
    r.page(TravelPages::new(h.clone()));
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learn::tests::{arr, route, sel, SHIP};
    use gc_model::{LogRole, ParsedLine};

    fn lines(raw: &[String]) -> Vec<ParsedLine> {
        raw.iter()
            .map(|r| ParsedLine {
                line: None,
                kind: "line".into(),
                channel: None,
                tag: None,
                timestamp: None,
                raw: r.clone(),
                rest: String::new(),
                verified: true,
                fields: Default::default(),
            })
            .collect()
    }

    fn batch<'a>(source: &'a str, lines: &'a [ParsedLine], replay: bool) -> ObservedBatch<'a> {
        ObservedBatch {
            source,
            role: LogRole::Live,
            live: !replay,
            lines,
            replay,
            end_of_file: replay,
        }
    }

    fn one_trip(day: &str) -> Vec<String> {
        vec![
            sel(
                &format!("2030-01-{day}T10:00:00.000Z"),
                SHIP,
                "rs_ext_pyro3_leo",
            ),
            route(
                &format!("2030-01-{day}T10:00:00.000Z"),
                SHIP,
                "Checkmate",
                "rs_ext_pyro3_leo",
            ),
            arr(&format!("2030-01-{day}T10:02:00.000Z"), SHIP),
            sel(
                &format!("2030-01-{day}T11:00:00.000Z"),
                SHIP,
                "PartyMemberMarker_123456789012",
            ),
            arr(&format!("2030-01-{day}T11:01:00.000Z"), SHIP),
        ]
    }

    #[test]
    fn live_lines_learn_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let h = TravelHandle::open(dir.path());
        let mut o = h.observer();
        let l = lines(&one_trip("01"));
        o.on_lines(&batch("/logs/Game.log", &l, false));
        assert_eq!(h.pairs().len(), 1);
        assert!(dir.path().join(store::FILE_NAME).exists());
        let e = h.estimate("Checkmate", "Orbituary").unwrap();
        assert_eq!((e.secs, e.source), (120.0, Source::Yours));
    }

    #[test]
    fn a_line_split_across_batches_still_pairs() {
        let h = TravelHandle::memory();
        let mut o = h.observer();
        let raw = one_trip("01");
        let (a, b) = raw.split_at(2);
        o.on_lines(&batch("/logs/Game.log", &lines(a), false));
        o.on_lines(&batch("/logs/Game.log", &lines(b), false));
        assert_eq!(h.lock().store.len(), 1);
    }

    #[test]
    fn replay_counts_and_never_doubles() {
        let h = TravelHandle::memory();
        let mut o = h.observer();
        let a = lines(&one_trip("01"));
        let b = lines(&one_trip("02"));
        for _ in 0..2 {
            o.on_replay_start();
            o.on_lines(&batch("/logs/a.log", &a, true));
            o.on_lines(&batch("/logs/b.log", &b, true));
            o.on_replay_end();
        }
        let sh = h.lock();
        assert_eq!(sh.store.len(), 2);
        let s = sh.last_scan.clone().unwrap();
        assert_eq!((s.files, s.found, s.added, s.not_a_place), (2, 2, 0, 2));
        assert!(!sh.replaying);
    }

    #[test]
    fn nothing_carries_across_files() {
        let h = TravelHandle::memory();
        let mut o = h.observer();
        let raw = one_trip("01");
        o.on_replay_start();
        o.on_lines(&batch("/logs/a.log", &lines(&raw[..2]), true));
        o.on_lines(&batch("/logs/b.log", &lines(&raw[2..]), true));
        o.on_replay_end();
        assert_eq!(h.lock().store.len(), 0);
    }
}
