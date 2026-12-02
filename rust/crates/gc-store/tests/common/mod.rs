//! Shared helpers for the gc-store integration tests.
#![allow(dead_code)]

use gc_model::{FileCursor, HistoryDoc, ParsedLine};
use gc_store::{IngestBatch, IngestOutcome, Store};
use std::fs;
use std::path::PathBuf;

pub fn expected_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/expected")
}

/// `(name, doc, parsed lines)` for every golden history file.
pub fn goldens() -> Vec<(String, HistoryDoc, Vec<ParsedLine>)> {
    let mut names: Vec<String> = fs::read_dir(expected_dir())
        .unwrap()
        .filter_map(|e| {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            n.strip_suffix(".history.json").map(str::to_string)
        })
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no golden history files");
    names
        .into_iter()
        .map(|name| {
            let dir = expected_dir();
            let doc: HistoryDoc = serde_json::from_str(
                &fs::read_to_string(dir.join(format!("{name}.history.json"))).unwrap(),
            )
            .unwrap();
            let lines = fs::read_to_string(dir.join(format!("{name}.parse.jsonl")))
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            (name, doc, lines)
        })
        .collect()
}

/// Cursor after `n` lines; tests pretend every line is one byte long.
pub fn cursor(path: &str, n: usize, mtime_ms: f64) -> FileCursor {
    FileCursor {
        path: path.to_string(),
        offset: n as u64,
        size: n as u64,
        mtime_ms,
    }
}

/// Ingest `lines[from..to]` of a file as one batch, in UTC.
pub fn ingest_range(
    store: &mut Store,
    path: &str,
    lines: &[ParsedLine],
    from: usize,
    to: usize,
    mtime_ms: f64,
) -> IngestOutcome {
    let c = cursor(path, to, mtime_ms);
    store
        .ingest(&IngestBatch {
            cursor: &c,
            from_offset: from as u64,
            lines: &lines[from..to],
            at_eof: to == lines.len(),
            utc_offset_minutes: 0,
        })
        .unwrap()
}

/// Ingest a whole file as one batch from offset 0.
pub fn ingest_all(store: &mut Store, path: &str, lines: &[ParsedLine]) -> IngestOutcome {
    ingest_range(store, path, lines, 0, lines.len(), 1.0)
}

/// Counters == COUNT(*) == Counts::from_history(export).
pub fn assert_counters_consistent(store: &Store) {
    let counts = store.counts().unwrap();
    assert_eq!(counts, store.recount().unwrap(), "counters vs COUNT(*)");
    let export = store.export_history().unwrap();
    assert_eq!(
        counts,
        gc_model::Counts::from_history(&export),
        "counters vs export"
    );
}
