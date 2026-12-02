//! Gates 2 and 3: re-applying events changes nothing, and the running
//! counters always equal `COUNT(*)` and `Counts::from_history(export)`.

mod common;
use common::*;
use gc_model::FileCursor;
use gc_store::{Error, IngestBatch, Store};

/// Replaying a whole file whose cursor shows no change is skipped, exactly
/// like the JS size+mtime skip: nothing at all changes, heat included.
#[test]
fn replay_of_unchanged_file_changes_nothing() {
    for (name, doc, lines) in goldens() {
        let mut store = Store::open_in_memory().unwrap();
        ingest_all(&mut store, &doc.ingest_path, &lines);
        let before = store.export_history().unwrap();
        let meta_before = store.meta().unwrap();
        let out = ingest_all(&mut store, &doc.ingest_path, &lines);
        assert!(out.skipped && !out.changed && !out.heat_changed, "{name}");
        assert_eq!(out.counts, doc.counts, "{name}");
        assert_eq!(store.export_history().unwrap(), before, "{name}");
        assert_eq!(store.meta().unwrap().lines, meta_before.lines, "{name}");
        assert_counters_consistent(&store);
    }
}

/// A rescan from 0 (the file looks rotated: other mtime) re-applies every
/// event: no record row, player, session or counter changes. Heat is not
/// content-addressed, so like the JS it counts the re-read lines again.
#[test]
fn rescan_from_zero_is_idempotent_for_rows() {
    for (name, doc, lines) in goldens() {
        let mut store = Store::open_in_memory().unwrap();
        ingest_all(&mut store, &doc.ingest_path, &lines);
        let before = store.export_history().unwrap();
        let out = ingest_range(&mut store, &doc.ingest_path, &lines, 0, lines.len(), 2.0);
        assert!(!out.skipped, "{name}");
        assert!(!out.changed && out.inserted == 0, "{name}");
        assert_eq!(out.counts, doc.counts, "{name}");
        let after = store.export_history().unwrap();
        assert_eq!(after.missions, before.missions, "{name}");
        assert_eq!(after.deaths, before.deaths, "{name}");
        assert_eq!(after.sessions, before.sessions, "{name}");
        assert_eq!(after.quantum, before.quantum, "{name}");
        assert_eq!(after.incap, before.incap, "{name}");
        assert_eq!(after.crimestat, before.crimestat, "{name}");
        assert_eq!(after.players, before.players, "{name}");
        for (k, n) in &before.heat {
            assert_eq!(after.heat[k], 2 * n, "{name} heat {k}");
        }
        assert_counters_consistent(&store);
    }
}

/// The same events read through another path (archive copy of a live log)
/// add no record rows; only the per-path session is new, as in the JS.
#[test]
fn same_events_under_another_path_add_only_a_session() {
    for (name, doc, lines) in goldens() {
        let mut store = Store::open_in_memory().unwrap();
        ingest_all(&mut store, &doc.ingest_path, &lines);
        let before = store.export_history().unwrap();
        ingest_all(
            &mut store,
            "/placeholder/logbackups/Game Build(1).log",
            &lines,
        );
        let after = store.export_history().unwrap();
        assert_eq!(after.missions, before.missions, "{name}");
        assert_eq!(after.deaths, before.deaths, "{name}");
        assert_eq!(after.quantum, before.quantum, "{name}");
        assert_eq!(after.incap, before.incap, "{name}");
        assert_eq!(after.crimestat, before.crimestat, "{name}");
        assert_eq!(after.players, before.players, "{name}");
        assert_eq!(after.sessions.len(), before.sessions.len() + 1, "{name}");
        assert_eq!(store.meta().unwrap().files, 2, "{name}");
        assert_counters_consistent(&store);
    }
}

/// An empty batch at the stored offset is a no-op.
#[test]
fn empty_continuation_changes_nothing() {
    let (_, doc, lines) = goldens().remove(0);
    let mut store = Store::open_in_memory().unwrap();
    ingest_all(&mut store, &doc.ingest_path, &lines);
    let before = store.export_history().unwrap();
    let n = lines.len();
    let out = ingest_range(&mut store, &doc.ingest_path, &lines, n, n, 1.0);
    assert!(!out.changed && !out.heat_changed && !out.skipped);
    assert_eq!(store.export_history().unwrap(), before);
}

/// A batch that does not start at the stored cursor is refused, so heat can
/// never be double counted by overlapping batches; nothing is written.
#[test]
fn batch_not_at_cursor_is_refused() {
    let (_, doc, lines) = goldens().remove(0);
    let path = doc.ingest_path.as_str();
    let mut store = Store::open_in_memory().unwrap();
    // First batch of an unknown file must start at 0.
    let c = cursor(path, 4, 1.0);
    let err = store
        .ingest(&IngestBatch {
            cursor: &c,
            from_offset: 2,
            lines: &lines[2..4],
            at_eof: false,
            utc_offset_minutes: 0,
        })
        .unwrap_err();
    assert!(matches!(err, Error::CursorMismatch { stored: None, .. }));
    ingest_range(&mut store, path, &lines, 0, 4, 1.0);
    let before = store.export_history().unwrap();
    let c = cursor(path, 6, 1.0);
    let err = store
        .ingest(&IngestBatch {
            cursor: &c,
            from_offset: 3,
            lines: &lines[3..6],
            at_eof: false,
            utc_offset_minutes: 0,
        })
        .unwrap_err();
    assert!(matches!(
        err,
        Error::CursorMismatch {
            stored: Some(4),
            from: 3,
            ..
        }
    ));
    assert_eq!(store.export_history().unwrap(), before);
    assert_eq!(store.cursor(path).unwrap().unwrap().offset, 4);
}

/// Counters stay equal to COUNT(*) and to the export over a long mixed
/// sequence: every golden file, several paths, chunked, with rescans.
#[test]
fn counters_track_counts_over_mixed_sequences() {
    let goldens = goldens();
    let mut store = Store::open_in_memory().unwrap();
    for round in 0..3 {
        for (i, (_, _, lines)) in goldens.iter().enumerate() {
            let path = format!("/placeholder/logs/{}.log", (i + round) % 4);
            // A path already used for another file restarts from 0 with a
            // new mtime (a rotation), otherwise continues from its cursor.
            let mtime = (round * 10 + i) as f64;
            let stored = store.cursor(&path).unwrap();
            let mut from = 0;
            if let Some(FileCursor { offset, .. }) = stored {
                if (offset as usize) < lines.len() && round % 2 == 1 {
                    from = offset as usize;
                }
            }
            while from < lines.len() {
                let to = (from + 5 + round).min(lines.len());
                ingest_range(&mut store, &path, lines, from, to, mtime);
                assert_counters_consistent(&store);
                from = to;
            }
        }
    }
    assert!(store.counts().unwrap().sessions > 0);
}
