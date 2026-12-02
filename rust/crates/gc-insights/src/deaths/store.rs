//! Death report store (port of `functions/deathReportStore.js`): durable,
//! idempotent, local only. Kept in its own file under `data_dir/insights`
//! (never merged into history, never sent to peers).
//!
//! Persistence differs from the JS (inferred design, not a port): the JS
//! rewrote `death-reports.json` after a debounce; here every change is one
//! appended line of `death-reports.jsonl` (`{"op":"put",...}` or
//! `{"op":"remove","id":...}`), compacted on load, after a rescan, and
//! whenever the file has grown past [`COMPACT_LINES`] lines, so a long
//! first scan of a large archive cannot leave a journal that is slow to load
//! (the performance harness found one of about 110 MB after a 4 GiB scan).
//! Loading streams the file and sorts once.

use super::report::{list_row, ListRow, Report};
use crate::journal::Journal;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Newest reports kept; older ones roll off.
pub const MAX_REPORTS: usize = 2000;
/// The journal is rewritten (one line per kept report) once it holds more
/// lines than this.
pub const COMPACT_LINES: usize = 2 * MAX_REPORTS;
pub const FILE_NAME: &str = "death-reports.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upsert {
    Created,
    Updated,
    Skipped,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Entry {
    Put { report: Box<Report> },
    Remove { id: String },
}

/// List filters (`GET /deathreports` query).
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub cause: Option<String>,
    pub status: Option<String>,
    pub player: Option<String>,
}

/// How much evidence a report carries: the richer copy of one death wins.
pub fn richness(r: &Report) -> usize {
    (if r.status == "confirmed" { 1000 } else { 0 })
        + (if r.respawned_at.is_some() { 100 } else { 0 })
        + r.evidence.len()
        + r.items.len()
}

#[derive(Debug, Default)]
pub struct DeathStore {
    /// Oldest first.
    pub reports: Vec<Report>,
    journal: Option<Journal>,
    /// Lines in the journal file (as far as this store knows).
    journal_lines: usize,
}

impl DeathStore {
    /// Memory only.
    pub fn memory() -> Self {
        DeathStore::default()
    }

    /// Load `dir/death-reports.jsonl` (missing or broken: empty store) and
    /// compact it when it holds stale lines.
    pub fn open(dir: &Path) -> Self {
        let journal = Journal::new(dir.join(FILE_NAME));
        // Replay the journal into a map (no per-line sort), then sort once
        // and keep the newest MAX_REPORTS. Ties on time keep the order in
        // which ids first appeared, as sequential upserts would.
        let mut seq = 0u64;
        let mut by_id: HashMap<String, (u64, Report)> = HashMap::new();
        let lines = journal.read_each::<Entry>(|e| match e {
            Entry::Put { report } => {
                if report.id.is_empty() {
                    return;
                }
                match by_id.get_mut(&report.id) {
                    Some((_, cur)) => {
                        if richness(&report) > richness(cur) {
                            *cur = *report;
                        }
                    }
                    None => {
                        seq += 1;
                        by_id.insert(report.id.clone(), (seq, *report));
                    }
                }
            }
            Entry::Remove { id } => {
                by_id.remove(&id);
            }
        });
        let mut loaded: Vec<(u64, Report)> = by_id.into_values().collect();
        loaded.sort_by(|a, b| a.1.when().cmp(b.1.when()).then(a.0.cmp(&b.0)));
        if loaded.len() > MAX_REPORTS {
            let extra = loaded.len() - MAX_REPORTS;
            loaded.drain(..extra);
        }
        let mut s = DeathStore {
            reports: loaded.into_iter().map(|(_, r)| r).collect(),
            journal: Some(journal),
            journal_lines: lines,
        };
        if lines > s.reports.len() {
            s.compact();
        }
        s
    }

    /// True when a store file exists on disk.
    pub fn on_disk(&self) -> bool {
        self.journal.as_ref().is_some_and(Journal::exists)
    }

    /// Insert a report, or replace the stored copy when the new one is richer.
    pub fn upsert(&mut self, report: Report) -> Upsert {
        if report.id.is_empty() {
            return Upsert::Skipped;
        }
        match self.reports.iter().position(|r| r.id == report.id) {
            None => {
                self.reports.push(report);
                self.reports.sort_by(|a, b| a.when().cmp(b.when()));
                if self.reports.len() > MAX_REPORTS {
                    let extra = self.reports.len() - MAX_REPORTS;
                    self.reports.drain(..extra);
                }
                Upsert::Created
            }
            Some(i) => {
                if richness(&report) > richness(&self.reports[i]) {
                    self.reports[i] = report;
                    Upsert::Updated
                } else {
                    Upsert::Skipped
                }
            }
        }
    }

    /// Upsert and append the change to disk when something changed.
    pub fn upsert_saved(&mut self, report: Report) -> Upsert {
        let id = report.id.clone();
        let out = self.upsert(report);
        if out != Upsert::Skipped {
            let appended = match (&self.journal, self.get(&id)) {
                (Some(j), Some(r)) => {
                    let _ = j.append(&Entry::Put {
                        report: Box::new(r.clone()),
                    });
                    true
                }
                _ => false,
            };
            if appended {
                self.journal_lines += 1;
                self.compact_if_long();
            }
        }
        out
    }

    pub fn get(&self, id: &str) -> Option<&Report> {
        self.reports.iter().find(|r| r.id == id)
    }

    /// True when a report was removed.
    pub fn remove(&mut self, id: &str) -> bool {
        match self.reports.iter().position(|r| r.id == id) {
            Some(i) => {
                self.reports.remove(i);
                true
            }
            None => false,
        }
    }

    /// Remove and record the removal on disk.
    pub fn remove_saved(&mut self, id: &str) -> bool {
        let out = self.remove(id);
        if out {
            if let Some(j) = &self.journal {
                let _ = j.append(&Entry::Remove { id: id.to_string() });
                self.journal_lines += 1;
            }
            self.compact_if_long();
        }
        out
    }

    fn compact_if_long(&mut self) {
        if self.journal_lines > COMPACT_LINES {
            self.compact();
        }
    }

    /// Rewrite the file with one line per kept report.
    pub fn compact(&mut self) {
        let Some(j) = &self.journal else { return };
        let entries: Vec<Entry> = self
            .reports
            .iter()
            .map(|r| Entry::Put {
                report: Box::new(r.clone()),
            })
            .collect();
        if j.rewrite(&entries).is_ok() {
            self.journal_lines = entries.len();
        }
    }

    /// Filtered rows, newest first (all of them, unpaged).
    pub fn filtered(&self, q: &Query) -> Vec<&Report> {
        let mut rows: Vec<&Report> = self
            .reports
            .iter()
            .filter(|r| {
                q.cause.as_ref().is_none_or(|c| &r.cause == c)
                    && q.status.as_ref().is_none_or(|s| &r.status == s)
                    && q.player.as_ref().is_none_or(|p| &r.player == p)
            })
            .collect();
        rows.sort_by(|a, b| b.when().cmp(a.when()));
        rows
    }

    /// Paged list, newest first: `(total, rows)`. `limit` 1..=500 (default 50).
    pub fn list(&self, q: &Query) -> (usize, Vec<ListRow>) {
        let limit = q.limit.filter(|l| *l > 0).unwrap_or(50).clamp(1, 500);
        let offset = q.offset.unwrap_or(0);
        let rows = self.filtered(q);
        let total = rows.len();
        (
            total,
            rows.into_iter()
                .skip(offset)
                .take(limit)
                .map(list_row)
                .collect(),
        )
    }
}
