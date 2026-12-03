//! The `deaths` line observer: one [`DeathDetector`] per log file, fed
//! from gc-core's single read of every line. Confirmed and closed reports
//! go into the shared [`DeathStore`] (one appended line per change).
//!
//! - Live and archive batches: the live log keeps its detector across
//!   batches; an archive file's detector is flushed when the core reports
//!   the end of that file, or when another archive file starts. Line
//!   numbers count from where gc-core started reading.
//! - Replay ("Rescan logs", `Action::Replay("deaths")`): fresh detectors,
//!   whole files from the top, closed reports only (like the JS rescan),
//!   marked `lineBasis: "file"`; the store file is compacted at the end.

use super::detector::{DeathDetector, DeathEvent, DetectorOpts, EventKind};
use super::store::{DeathStore, Upsert};
use crate::notify::{basename, Repaint};
use gc_core::{LineObserver, ObservedBatch};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const NAME: &str = "deaths";

/// Counts from one rescan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanStats {
    pub files: usize,
    pub lines: u64,
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
}

/// What the observer and the Deaths screen share.
#[derive(Debug, Default)]
pub struct DeathsShared {
    pub store: DeathStore,
    /// Bumped on every change the screen should redraw for.
    pub version: u64,
    pub replaying: bool,
    pub last_scan: Option<ScanStats>,
    /// Live progress of the running rescan.
    pub scan: ScanStats,
    /// True when no store file existed at start (the screen then asks for
    /// one replay so older logs are covered).
    pub fresh: bool,
    pub repaint: Repaint,
}

impl DeathsShared {
    pub(crate) fn changed(&mut self) {
        self.version += 1;
        self.repaint.poke();
    }
}

pub type SharedDeaths = Arc<Mutex<DeathsShared>>;

struct Fed {
    det: DeathDetector,
    lines: u64,
}

impl Fed {
    fn new(source: &str) -> Self {
        Fed {
            det: DeathDetector::new(DetectorOpts {
                handle: None,
                log_file: basename(source),
            }),
            lines: 0,
        }
    }
}

pub struct DeathsObserver {
    shared: SharedDeaths,
    files: HashMap<String, Fed>,
    archive: Option<String>,
    replay: Option<(String, Fed)>,
}

impl DeathsObserver {
    pub fn new(shared: SharedDeaths) -> Self {
        DeathsObserver {
            shared,
            files: HashMap::new(),
            archive: None,
            replay: None,
        }
    }

    fn take(&self, events: Vec<DeathEvent>, replay: bool) {
        let wanted: Vec<DeathEvent> = events
            .into_iter()
            .filter(|e| {
                if replay {
                    e.kind == EventKind::Closed
                } else {
                    e.kind != EventKind::Opened
                }
            })
            .collect();
        if wanted.is_empty() {
            return;
        }
        let Ok(mut sh) = self.shared.lock() else {
            return;
        };
        let mut changed = false;
        for e in wanted {
            let mut r = e.report;
            if replay {
                r.line_basis = Some("file".into());
            }
            let out = sh.store.upsert_saved(r);
            if replay {
                match out {
                    Upsert::Created => sh.scan.created += 1,
                    Upsert::Updated => sh.scan.updated += 1,
                    Upsert::Skipped => sh.scan.skipped += 1,
                }
            }
            changed |= out != Upsert::Skipped;
        }
        if changed {
            sh.changed();
        }
    }

    fn end_replay_file(&mut self) {
        if let Some((_, mut fed)) = self.replay.take() {
            let ev = fed.det.flush();
            self.take(ev, true);
        }
    }
}

impl LineObserver for DeathsObserver {
    fn name(&self) -> &str {
        NAME
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        if b.replay {
            if self.replay.as_ref().is_none_or(|(s, _)| s != b.source) {
                self.end_replay_file();
                self.replay = Some((b.source.to_string(), Fed::new(b.source)));
                if let Ok(mut sh) = self.shared.lock() {
                    sh.scan.files += 1;
                }
            }
            let mut events = Vec::new();
            if let Some((_, fed)) = self.replay.as_mut() {
                for l in b.lines {
                    fed.lines += 1;
                    events.extend(fed.det.feed_parsed(fed.lines, l));
                }
            }
            if let Ok(mut sh) = self.shared.lock() {
                sh.scan.lines += b.lines.len() as u64;
            }
            self.take(events, true);
            return;
        }
        if !b.live && self.archive.as_deref() != Some(b.source) {
            // Another archive file started: the previous one has ended.
            if let Some(prev) = self.archive.take() {
                if let Some(mut fed) = self.files.remove(&prev) {
                    let ev = fed.det.flush();
                    self.take(ev, false);
                }
            }
            self.archive = Some(b.source.to_string());
        }
        let fed = self
            .files
            .entry(b.source.to_string())
            .or_insert_with(|| Fed::new(b.source));
        let mut events = Vec::new();
        for l in b.lines {
            fed.lines += 1;
            events.extend(fed.det.feed_parsed(fed.lines, l));
        }
        if b.end_of_file {
            // A closed file ended: finish its reports and save them now,
            // not when (if ever) another archive file starts (review
            // finding 11).
            if let Some(mut fed) = self.files.remove(b.source) {
                events.extend(fed.det.flush());
            }
            if self.archive.as_deref() == Some(b.source) {
                self.archive = None;
            }
        }
        self.take(events, false);
    }

    fn on_replay_start(&mut self) {
        self.replay = None;
        if let Ok(mut sh) = self.shared.lock() {
            sh.replaying = true;
            sh.scan = ScanStats::default();
            sh.changed();
        }
    }

    fn on_replay_end(&mut self) {
        self.end_replay_file();
        if let Ok(mut sh) = self.shared.lock() {
            sh.replaying = false;
            sh.last_scan = Some(sh.scan.clone());
            sh.store.compact();
            sh.changed();
        }
    }
}
