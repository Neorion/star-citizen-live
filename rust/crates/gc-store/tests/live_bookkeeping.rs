//! Review finding 5: the live-log bookkeeping (live identity and covered
//! moved logs) lives in the database, from schema version 2, and is written
//! in the same transaction as a batch.

mod common;
use common::*;
use gc_model::ParsedLine;
use gc_store::{CoveredLog, Error, IngestBatch, LiveLog, LiveNote, Store, SCHEMA_VERSION};

const LIVE: &str = "/placeholder/LIVE/Game.log";
const MOVED: &str = "/placeholder/LIVE/logbackups/Game Build(1) 01.log";

fn lines() -> Vec<ParsedLine> {
    goldens().into_iter().next().unwrap().2
}

fn live_log() -> LiveLog {
    LiveLog {
        path: LIVE.into(),
        // Larger than an SQLite integer: kept exactly.
        file_id: Some((u64::MAX, 42)),
        header: Some("<2026-06-17T07:00:00.000Z> Log started".into()),
    }
}

fn moved() -> CoveredLog {
    CoveredLog {
        path: MOVED.into(),
        size: 1234,
        mtime_ms: 1_750_000_000_000.5,
    }
}

#[test]
fn bookkeeping_is_written_with_its_batch_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("history.db");
    let mut store = Store::open(&db).unwrap();
    assert_eq!(store.live_log().unwrap(), None);
    assert!(store.covered().unwrap().is_empty());

    let lines = lines();
    let (live, cov) = (live_log(), moved());
    let chan = LiveLog {
        path: "/placeholder/PTU/Game.log".into(),
        file_id: Some((7, u64::MAX)),
        header: None,
    };
    let note = LiveNote {
        live: Some(&live),
        covered: Some(&cov),
        channel: Some(&chan),
    };
    // A batch that is refused (wrong start offset) writes no bookkeeping.
    let c = cursor(LIVE, 2, 1.0);
    let bad = IngestBatch {
        cursor: &c,
        from_offset: 1,
        lines: &lines[1..2],
        at_eof: false,
        utc_offset_minutes: 0,
    };
    assert!(matches!(
        store.ingest_with(&bad, &note),
        Err(Error::CursorMismatch { .. })
    ));
    assert_eq!(store.live_log().unwrap(), None);
    assert!(store.covered().unwrap().is_empty());
    assert!(store.channel_logs().unwrap().is_empty());

    // An accepted batch stores both, and they survive a reopen.
    let c = cursor(LIVE, lines.len(), 1.0);
    let good = IngestBatch {
        cursor: &c,
        from_offset: 0,
        lines: &lines,
        at_eof: true,
        utc_offset_minutes: 0,
    };
    store.ingest_with(&good, &note).unwrap();
    drop(store);
    let store = Store::open(&db).unwrap();
    assert_eq!(store.live_log().unwrap(), Some(live));
    let covered = store.covered().unwrap();
    assert_eq!(covered.get(MOVED), Some(&(cov.size, cov.mtime_ms)));
    assert_eq!(store.channel_logs().unwrap().get(&chan.path), Some(&chan));
    assert_counters_consistent(&store);
}

#[test]
fn a_version_1_database_is_upgraded_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("history.db");
    let lines = lines();
    let before = {
        let mut store = Store::open(&db).unwrap();
        ingest_all(&mut store, LIVE, &lines);
        store.export_history().unwrap()
    };
    // Turn it back into what version 1 wrote: no bookkeeping tables.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("DROP TABLE live_log; DROP TABLE covered; DROP TABLE channel_logs; PRAGMA user_version = 1;")
            .unwrap();
    }
    let mut store = Store::open(&db).unwrap();
    let version: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 3);
    assert_eq!(store.export_history().unwrap(), before, "rows kept");
    assert_eq!(store.live_log().unwrap(), None);
    store.set_live_log(&live_log()).unwrap();
    assert_eq!(store.live_log().unwrap(), Some(live_log()));
}

#[test]
fn the_old_bookkeeping_file_is_imported_only_into_an_empty_store() {
    let mut store = Store::open_in_memory().unwrap();
    assert!(store
        .import_live_bookkeeping(Some(&live_log()), &[moved()])
        .unwrap());
    assert_eq!(store.live_log().unwrap(), Some(live_log()));
    assert_eq!(store.covered().unwrap().len(), 1);

    // A second import (a file left behind) changes nothing.
    let other = LiveLog {
        path: LIVE.into(),
        file_id: None,
        header: None,
    };
    assert!(!store.import_live_bookkeeping(Some(&other), &[]).unwrap());
    assert_eq!(store.live_log().unwrap(), Some(live_log()));
    assert_eq!(store.covered().unwrap().len(), 1);
}
