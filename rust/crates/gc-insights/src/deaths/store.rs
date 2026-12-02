//! Death report store (port of `functions/deathReportStore.js`): durable,
//! idempotent, local only. Kept in its own file under `data_dir/insights`
//! (never merged into history, never sent to peers).
//!
//! Persistence differs from the JS (inferred design, not a port): the JS
//! rewrote `death-reports.json` after a debounce; here every change is one
//! appended line of `death-reports.jsonl` (`{"op":"put",...}` or
//! `{"op":"remove","id":...}`), compacted on load and after a rescan.

use super::report::{list_row, ListRow, Report};
use crate::journal::Journal;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Newest reports kept; older ones roll off.
pub const MAX_REPORTS: usize = 2000;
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
        let (entries, lines) = journal.read::<Entry>();
        let mut s = DeathStore {
            reports: Vec::new(),
            journal: None,
        };
        for e in entries {
            match e {
                Entry::Put { report } => {
                    s.upsert(*report);
                }
                Entry::Remove { id } => {
                    s.remove(&id);
                }
            }
        }
        s.journal = Some(journal);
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
            if let (Some(j), Some(r)) = (&self.journal, self.get(&id)) {
                let _ = j.append(&Entry::Put {
                    report: Box::new(r.clone()),
                });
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
            }
        }
        out
    }

    /// Rewrite the file with one line per kept report.
    pub fn compact(&self) {
        let Some(j) = &self.journal else { return };
        let entries: Vec<Entry> = self
            .reports
            .iter()
            .map(|r| Entry::Put {
                report: Box::new(r.clone()),
            })
            .collect();
        let _ = j.rewrite(&entries);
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
