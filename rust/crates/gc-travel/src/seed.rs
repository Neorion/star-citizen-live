//! Rough travel times used only where the player has no trips of their
//! own. Every value shown from here is labelled "estimate".
//!
//! **The built-in table is empty on purpose** (2026-12-18, see
//! `rust/DECISIONS.md`). The plan was UEX `terminals_distances` (distances
//! in gigametres; its API page says it may be used in any project) turned
//! into seconds with the Star Citizen Wiki's quantum travel formula
//! (CC BY-SA 4.0). Checked online on 2026-12-18: the wiki's Quantum drive
//! page no longer gives a formula, drive speeds or spool times, so there is
//! no sourced way to turn a distance into seconds, and the UEX endpoint
//! needs UEX's own terminal numbers for both ends (a mapping to the log's
//! ids that does not exist yet). Rather than ship made-up numbers, nothing
//! is built in.
//!
//! The lookup is ready for values: a `seed.json` beside the learned trips
//! (`[{"origin", "dest", "secs", "source"}]`), for example written by a
//! later online fetch, is read on start and used the same way.

use crate::store::dest_matches;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Optional file of estimates beside the learned trips.
pub const FILE_NAME: &str = "seed.json";

/// One rough time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeedEntry {
    /// Start, as the game names it in the route line.
    pub origin: String,
    /// Destination id or readable name.
    pub dest: String,
    pub secs: f64,
    /// Where the number came from (shown on hover; for credit).
    pub source: String,
}

/// The estimates in use.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seed {
    entries: Vec<SeedEntry>,
}

/// Built-in rough times: none yet (see the module note).
const BUILT_IN: &[(&str, &str, f64, &str)] = &[];

impl Seed {
    pub fn built_in() -> Self {
        Seed {
            entries: BUILT_IN
                .iter()
                .map(|&(o, d, s, src)| SeedEntry {
                    origin: o.into(),
                    dest: d.into(),
                    secs: s,
                    source: src.into(),
                })
                .collect(),
        }
    }

    /// Built-in values, then `dir/seed.json` if present and readable (its
    /// values win for the same pair).
    pub fn load(dir: &Path) -> Self {
        let mut s = Self::built_in();
        if let Some(extra) = std::fs::read(dir.join(FILE_NAME))
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<SeedEntry>>(&b).ok())
        {
            for e in extra
                .into_iter()
                .filter(|e| e.secs.is_finite() && e.secs > 0.0)
            {
                s.entries
                    .retain(|x| !(x.origin.eq_ignore_ascii_case(&e.origin) && x.dest == e.dest));
                s.entries.push(e);
            }
        }
        s
    }

    pub fn from_entries(entries: Vec<SeedEntry>) -> Self {
        Seed { entries }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[SeedEntry] {
        &self.entries
    }

    pub fn lookup(&self, origin: &str, destination: &str) -> Option<f64> {
        self.entries
            .iter()
            .find(|e| {
                e.origin.eq_ignore_ascii_case(origin.trim())
                    && (dest_matches(&e.dest, destination)
                        || e.dest.eq_ignore_ascii_case(destination.trim()))
            })
            .map(|e| e.secs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_is_empty_until_sourced() {
        assert!(Seed::built_in().is_empty());
    }

    #[test]
    fn reads_a_seed_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE_NAME),
            br#"[{"origin":"Checkmate","dest":"rs_ext_pyro3_leo","secs":150,"source":"test"},
                 {"origin":"X","dest":"Y","secs":-1,"source":"bad"}]"#,
        )
        .unwrap();
        let s = Seed::load(dir.path());
        assert_eq!(s.len(), 1);
        assert_eq!(s.lookup("checkmate", "Orbituary"), Some(150.0));
        assert_eq!(s.lookup("Levski", "Orbituary"), None);
    }

    #[test]
    fn a_broken_seed_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), b"nope").unwrap();
        assert!(Seed::load(dir.path()).is_empty());
    }
}
