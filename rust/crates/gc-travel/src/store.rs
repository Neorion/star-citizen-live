//! Learned trips, kept in `data_dir/travel/trips.json` on the player's PC
//! (never in the repo), the per-pair summary, and [`TripStore::estimate`],
//! the lookup the route strip and stop-order suggestions call.

use crate::learn::Trip;
use crate::names::{self, Name};
use crate::seed::{self, Seed};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// The saved file.
pub const FILE_NAME: &str = "trips.json";
/// File format version.
pub const VERSION: u32 = 1;
/// Most trips kept; the oldest go first. Neo's 650 saved logs hold about
/// 2,000 arrivals in all, so this is far off.
pub const MAX_TRIPS: usize = 20_000;

/// Where a time came from. Shown with every time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// The middle of your own timed trips.
    Yours,
    /// A rough built-in or downloaded value, used only with no trips of
    /// your own.
    Estimate,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Yours => "yours",
            Source::Estimate => "estimate",
        }
    }
}

/// A travel time for one start and destination.
#[derive(Debug, Clone, PartialEq)]
pub struct Estimate {
    /// Seconds from picking the target to arriving.
    pub secs: f64,
    pub source: Source,
    /// Your trips behind it (0 for an estimate).
    pub trips: usize,
}

/// One start-and-destination pair in the summary.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub origin: String,
    /// Destination id.
    pub dest: String,
    pub name: Name,
    pub trips: usize,
    /// The middle value (median) of the trips, seconds.
    pub median: f64,
    pub fastest: f64,
    /// Arrival time of the newest trip, as the log wrote it.
    pub last_at: String,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    trips: Vec<Trip>,
}

/// The learned trips.
#[derive(Debug, Default)]
pub struct TripStore {
    trips: Vec<Trip>,
    keys: HashSet<String>,
    path: Option<PathBuf>,
    dirty: bool,
    /// No saved file was found: nothing learned from saved logs yet.
    pub is_new: bool,
    pub seed: Seed,
    /// Last load or save error, for the screen.
    pub error: Option<String>,
}

fn key(t: &Trip) -> String {
    format!("{}|{}", t.at, t.dest)
}

impl TripStore {
    /// In memory only (tests).
    pub fn memory() -> Self {
        TripStore {
            is_new: true,
            seed: Seed::built_in(),
            ..Default::default()
        }
    }

    /// Open `dir/trips.json`. A file that cannot be read is kept as
    /// `trips.json.bad` and learning starts again.
    pub fn open(dir: &Path) -> Self {
        let path = dir.join(FILE_NAME);
        let mut s = TripStore {
            path: Some(path.clone()),
            seed: Seed::load(dir),
            ..Default::default()
        };
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<File>(&bytes) {
                Ok(f) => {
                    for t in f.trips {
                        s.insert(t);
                    }
                }
                Err(e) => {
                    let _ = std::fs::rename(&path, dir.join(format!("{FILE_NAME}.bad")));
                    s.error = Some(format!(
                        "The saved travel times could not be read ({e}); starting again."
                    ));
                    s.is_new = true;
                }
            },
            Err(_) => s.is_new = true,
        }
        s.dirty = false;
        s
    }

    fn insert(&mut self, t: Trip) -> bool {
        if !self.keys.insert(key(&t)) {
            return false;
        }
        self.trips.push(t);
        if self.trips.len() > MAX_TRIPS {
            self.trips.sort_by(|a, b| a.at.cmp(&b.at));
            let cut = self.trips.len() - MAX_TRIPS;
            for old in self.trips.drain(..cut) {
                self.keys.remove(&key(&old));
            }
        }
        self.dirty = true;
        true
    }

    /// Add a trip; false when it is already known (a re-read of the same
    /// log adds nothing).
    pub fn add(&mut self, t: Trip) -> bool {
        self.insert(t)
    }

    pub fn len(&self) -> usize {
        self.trips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.trips.is_empty()
    }

    pub fn trips(&self) -> &[Trip] {
        &self.trips
    }

    /// Write the file if anything changed (write a temporary file, then
    /// rename, so a crash never leaves half a file).
    pub fn save(&mut self) -> std::io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let Some(path) = &self.path else {
            self.dirty = false;
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut trips = self.trips.clone();
        trips.sort_by(|a, b| a.at.cmp(&b.at));
        let body = serde_json::to_vec_pretty(&File {
            version: VERSION,
            trips,
        })
        .map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, path)?;
        self.dirty = false;
        self.is_new = false;
        Ok(())
    }

    /// Mark the store as learned from saved logs, even with no trips found.
    pub fn mark_scanned(&mut self) {
        self.dirty = true;
    }

    /// Every start-and-destination pair, most trips first.
    pub fn pairs(&self) -> Vec<Pair> {
        let mut by: BTreeMap<(String, String), Vec<&Trip>> = BTreeMap::new();
        for t in &self.trips {
            by.entry((t.origin.clone(), t.dest.clone()))
                .or_default()
                .push(t);
        }
        let mut out: Vec<Pair> = by
            .into_iter()
            .map(|((origin, dest), ts)| {
                let secs: Vec<f64> = ts.iter().map(|t| t.secs).collect();
                Pair {
                    name: names::name(&dest),
                    origin,
                    dest,
                    trips: ts.len(),
                    median: median(&secs),
                    fastest: secs.iter().copied().fold(f64::INFINITY, f64::min),
                    last_at: ts.iter().map(|t| t.at.clone()).max().unwrap_or_default(),
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.trips
                .cmp(&a.trips)
                .then_with(|| a.origin.cmp(&b.origin))
                .then_with(|| a.name.text.cmp(&b.name.text))
        });
        out
    }

    /// The travel time from `origin` to `destination`.
    ///
    /// - `origin`: a start as the game names it in the route line
    ///   (`Checkmate`, `Seraphim Station`, `Stanton System`), or the game's
    ///   long form of that name (`Checkmate at the L4 Lagrange of Pyro II`,
    ///   see [`start_matches`]), any case.
    /// - `destination`: the game's id (`rs_ext_pyro3_leo`) or its readable
    ///   name (`Orbituary`, `Monox`), any case.
    ///
    /// Your own trips first (the middle value, [`Source::Yours`]); only with
    /// none, a rough value ([`Source::Estimate`]); else `None`. Times run
    /// from picking the target to arriving, so they include spool and
    /// aligning.
    pub fn estimate(&self, origin: &str, destination: &str) -> Option<Estimate> {
        let o = origin.trim();
        let secs: Vec<f64> = self
            .trips
            .iter()
            .filter(|t| start_matches(&t.origin, o) && dest_matches(&t.dest, destination))
            .map(|t| t.secs)
            .collect();
        if !secs.is_empty() {
            return Some(Estimate {
                secs: median(&secs),
                source: Source::Yours,
                trips: secs.len(),
            });
        }
        self.seed.lookup(o, destination).map(|secs| Estimate {
            secs,
            source: Source::Estimate,
            trips: 0,
        })
    }
}

/// True when a trip's start name `start` (as the route line gives it) is what
/// `query` means: the same name, or a long form the game uses for it
/// ([`names::aliases`]: `Endgame at the L3 Lagrange of Pyro VI` is the
/// start `Endgame`). Whole names only, ignoring case.
pub fn start_matches(start: &str, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    start.eq_ignore_ascii_case(q)
        || names::short_of(q).is_some_and(|s| start.eq_ignore_ascii_case(s))
}

/// True when the destination id `id` is what `query` means: the id itself,
/// its readable name, that name without the part in brackets (`Monox
/// (Pyro II)` answers to `Monox`), or one of the game's long forms of it
/// ([`names::aliases`], e.g. `Endgame at the L3 Lagrange of Pyro VI`). Whole
/// names only, ignoring case.
pub fn dest_matches(id: &str, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    if id.eq_ignore_ascii_case(q) {
        return true;
    }
    let n = names::name(id).text;
    n.eq_ignore_ascii_case(q)
        || n.split(" (")
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case(q))
        || names::aliases(id).any(|a| a.eq_ignore_ascii_case(q))
}

/// The middle value; the mean of the two middle values for an even count.
pub fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let m = s.len() / 2;
    if s.len() % 2 == 1 {
        s[m]
    } else {
        (s[m - 1] + s[m]) / 2.0
    }
}

/// `75` -> `1 min 15 s`, `42.3` -> `42 s`.
pub fn fmt_secs(secs: f64) -> String {
    let s = secs.round() as i64;
    if s < 60 {
        format!("{s} s")
    } else {
        format!("{} min {:02} s", s / 60, s % 60)
    }
}

// Keep the seed module's public items reachable from here for callers that
// only import the store.
pub use seed::SeedEntry;

#[cfg(test)]
mod tests {
    use super::*;

    fn trip(at: &str, origin: &str, dest: &str, secs: f64) -> Trip {
        Trip {
            at: at.into(),
            origin: origin.into(),
            dest: dest.into(),
            secs,
            model: "DRAK_Ironclad".into(),
        }
    }

    #[test]
    fn game_long_forms_match_whole_only() {
        assert!(dest_matches("rs_ext_pyro6_l3", "Endgame"));
        assert!(dest_matches(
            "rs_ext_pyro6_l3",
            "endgame at the L3 Lagrange of Pyro VI"
        ));
        assert!(dest_matches(
            "rs_ext_pyro6_leo",
            "Ruin Station above Pyro VI"
        ));
        assert!(dest_matches(
            "rs_ext_nyx-castra_jp1",
            "Nyx - Castra Jump Point"
        ));
        // No partial words, and a long form only for its own id.
        assert!(!dest_matches("rs_ext_pyro6_l3", "Endgame at the L3"));
        assert!(!dest_matches(
            "rs_ext_pyro6_l5",
            "Endgame at the L3 Lagrange of Pyro VI"
        ));
    }

    #[test]
    fn a_long_form_finds_trips_from_the_short_start() {
        let mut s = TripStore::memory();
        s.add(trip(
            "2030-01-01T10:00:00.000Z",
            "Ruin Station",
            "pyro2",
            80.0,
        ));
        let e = s.estimate("Ruin Station above Pyro VI", "Monox").unwrap();
        assert_eq!(e.secs, 80.0);
        assert!(start_matches("Ruin Station", "ruin station"));
        assert!(!start_matches("Ruin Station", "Ruin"));
        assert!(!start_matches("Checkmate", "Ruin Station above Pyro VI"));
    }

    #[test]
    fn median_odd_even() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(median(&[]), 0.0);
    }

    #[test]
    fn duplicates_are_not_counted_twice() {
        let mut s = TripStore::memory();
        assert!(s.add(trip("2030-01-01T10:00:00.000Z", "Checkmate", "pyro2", 60.0)));
        assert!(!s.add(trip("2030-01-01T10:00:00.000Z", "Checkmate", "pyro2", 60.0)));
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn pairs_and_estimate() {
        let mut s = TripStore::memory();
        s.add(trip(
            "2030-01-01T10:00:00.000Z",
            "Checkmate",
            "rs_ext_pyro3_leo",
            100.0,
        ));
        s.add(trip(
            "2030-01-01T11:00:00.000Z",
            "Checkmate",
            "rs_ext_pyro3_leo",
            500.0,
        ));
        s.add(trip(
            "2030-01-01T12:00:00.000Z",
            "Checkmate",
            "rs_ext_pyro3_leo",
            120.0,
        ));
        s.add(trip("2030-01-01T13:00:00.000Z", "Levski", "pyro2", 47.0));
        let p = s.pairs();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].trips, 3);
        assert_eq!(p[0].median, 120.0);
        assert_eq!(p[0].fastest, 100.0);
        assert_eq!(p[0].name.text, "Orbituary");
        assert_eq!(p[0].last_at, "2030-01-01T12:00:00.000Z");

        let e = s.estimate("checkmate", "Orbituary").unwrap();
        assert_eq!((e.secs, e.source, e.trips), (120.0, Source::Yours, 3));
        assert_eq!(
            s.estimate("Checkmate", "rs_ext_pyro3_leo").unwrap().secs,
            120.0
        );
        assert_eq!(s.estimate("Levski", "Monox").unwrap().secs, 47.0);
        assert_eq!(s.estimate("Levski", "Orbituary"), None);
    }

    #[test]
    fn estimate_used_only_without_own_trips() {
        let mut s = TripStore::memory();
        s.seed = Seed::from_entries(vec![SeedEntry {
            origin: "Checkmate".into(),
            dest: "rs_ext_pyro3_leo".into(),
            secs: 200.0,
            source: "test".into(),
        }]);
        let e = s.estimate("Checkmate", "Orbituary").unwrap();
        assert_eq!((e.secs, e.source), (200.0, Source::Estimate));
        s.add(trip(
            "2030-01-01T10:00:00.000Z",
            "Checkmate",
            "rs_ext_pyro3_leo",
            90.0,
        ));
        let e = s.estimate("Checkmate", "Orbituary").unwrap();
        assert_eq!((e.secs, e.source), (90.0, Source::Yours));
    }

    #[test]
    fn saves_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = TripStore::open(dir.path());
        assert!(s.is_new);
        s.add(trip("2030-01-01T10:00:00.000Z", "Checkmate", "pyro2", 60.0));
        s.save().unwrap();
        let s = TripStore::open(dir.path());
        assert!(!s.is_new);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn a_broken_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), b"{ not json").unwrap();
        let s = TripStore::open(dir.path());
        assert!(s.is_new && s.is_empty() && s.error.is_some());
        assert!(dir.path().join("trips.json.bad").exists());
    }

    #[test]
    fn times_read_plainly() {
        assert_eq!(fmt_secs(42.3), "42 s");
        assert_eq!(fmt_secs(75.0), "1 min 15 s");
        assert_eq!(fmt_secs(538.0), "8 min 58 s");
    }
}
