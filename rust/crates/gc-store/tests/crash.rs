//! Gate 4: a batch that fails or is abandoned mid-way leaves rows, heat,
//! counters and the cursor consistent.
//!
//! - `failed_batch_rolls_back`: a real SQLite error in the middle of a batch
//!   (a trigger aborts the 3rd insert) leaves the store exactly as it was.
//! - `killed_writer_leaves_consistent_store`: a child process (this same test
//!   binary) ingests batches in a loop and is killed at arbitrary points,
//!   three times; after each kill the store must satisfy
//!   rows == heat == cursor offset, and counters == COUNT(*).
//!   `Child::kill` is TerminateProcess on Windows and SIGKILL on Unix.

mod common;
use common::*;
use gc_model::{FileCursor, ParsedLine};
use gc_store::{Error, IngestBatch, Store};
use serde_json::json;
use std::time::{Duration, Instant};

const CHILD_ENV: &str = "GC_STORE_CRASH_CHILD_DB";
const PATH: &str = "/placeholder/Game.log";
const PER_BATCH: u64 = 25;

/// Line `i` of the synthetic log: a death with a unique timestamp, so every
/// line adds exactly one death row and one heat count.
fn death(i: u64) -> ParsedLine {
    let secs = i % 60;
    let mins = (i / 60) % 60;
    let hours = (i / 3600) % 24;
    let day = 1 + (i / 86_400) % 28;
    serde_json::from_value(json!({
        "kind": "player:death",
        "channel": "Notice",
        "tag": "Actor Death",
        "timestamp": format!("2026-06-{day:02}T{hours:02}:{mins:02}:{secs:02}.000Z"),
        "raw": "",
        "rest": "",
        "verified": true,
        "bodyId": format!("{}", 100_000 + i),
    }))
    .unwrap()
}

fn batch_lines(from: u64) -> Vec<ParsedLine> {
    (from..from + PER_BATCH).map(death).collect()
}

fn ingest_next(store: &mut Store) -> Result<(), Error> {
    let from = store.cursor(PATH)?.map_or(0, |c| c.offset);
    let lines = batch_lines(from);
    let to = from + PER_BATCH;
    let c = FileCursor {
        path: PATH.into(),
        offset: to,
        size: to,
        mtime_ms: to as f64,
    };
    store.ingest(&IngestBatch {
        cursor: &c,
        from_offset: from,
        lines: &lines,
        at_eof: false,
        utc_offset_minutes: 0,
    })?;
    Ok(())
}

fn assert_consistent(store: &Store) -> u64 {
    assert_counters_consistent(store);
    let offset = store.cursor(PATH).unwrap().map_or(0, |c| c.offset);
    let h = store.export_history().unwrap();
    assert_eq!(h.deaths.len() as u64, offset, "rows vs cursor");
    assert_eq!(h.heat.values().sum::<u64>(), offset, "heat vs cursor");
    assert_eq!(store.meta().unwrap().lines, offset, "meta.lines vs cursor");
    offset
}

#[test]
fn failed_batch_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("h.sqlite");
    let mut store = Store::open(&db).unwrap();
    ingest_next(&mut store).unwrap();
    let before = store.export_history().unwrap();
    let meta_before = store.meta().unwrap();
    {
        let raw = rusqlite::Connection::open(&db).unwrap();
        // Abort the 3rd insert of the next batch (line 27).
        raw.execute_batch(
            "CREATE TRIGGER boom BEFORE INSERT ON deaths WHEN NEW.body_id = '100027'
             BEGIN SELECT RAISE(ABORT, 'injected failure'); END;",
        )
        .unwrap();
    }
    let err = ingest_next(&mut store).unwrap_err();
    assert!(matches!(err, Error::Sqlite(_)), "{err}");
    assert_eq!(store.export_history().unwrap(), before);
    assert_eq!(store.meta().unwrap(), meta_before);
    assert_eq!(assert_consistent(&store), PER_BATCH);
    // Once the fault is gone the same batch applies cleanly.
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TRIGGER boom")
        .unwrap();
    ingest_next(&mut store).unwrap();
    assert_eq!(assert_consistent(&store), 2 * PER_BATCH);
}

/// Child side of `killed_writer_leaves_consistent_store`. A no-op unless the
/// parent set the environment variable.
#[test]
fn crash_child_writer() {
    let Ok(db) = std::env::var(CHILD_ENV) else {
        return;
    };
    let mut store = Store::open(db).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        ingest_next(&mut store).unwrap();
    }
}

#[test]
fn killed_writer_leaves_consistent_store() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("h.sqlite");
    drop(Store::open(&db).unwrap());
    let exe = std::env::current_exe().unwrap();
    let mut last = 0;
    for round in 0..3u64 {
        let mut child = std::process::Command::new(&exe)
            .args(["crash_child_writer", "--exact", "--test-threads=1"])
            .env(CHILD_ENV, &db)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Let it commit some batches, then kill it at an arbitrary moment.
        let reader = Store::open(&db).unwrap();
        let start = Instant::now();
        let target = last + PER_BATCH * (4 + 3 * round);
        while reader.cursor(PATH).unwrap().map_or(0, |c| c.offset) < target {
            assert!(start.elapsed() < Duration::from_secs(20), "child too slow");
            assert!(child.try_wait().unwrap().is_none(), "child exited early");
            std::thread::sleep(Duration::from_millis(2));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        drop(reader);
        let store = Store::open(&db).unwrap();
        let offset = assert_consistent(&store);
        assert!(
            offset >= target && offset.is_multiple_of(PER_BATCH),
            "{offset}"
        );
        last = offset;
    }
}
