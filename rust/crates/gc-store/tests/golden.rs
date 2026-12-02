//! Gate 1: every golden history file is reproduced from its parsed lines.

mod common;
use common::*;
use gc_store::Store;

#[test]
fn golden_histories_match_js() {
    for (name, doc, lines) in goldens() {
        assert_eq!(doc.tz, "UTC", "{name}: golden files pin UTC");
        let mut store = Store::open_in_memory().unwrap();
        let out = ingest_all(&mut store, &doc.ingest_path, &lines);
        assert!(out.changed, "{name}");
        let got = store.export_doc(&doc.ingest_path, &doc.tz).unwrap();
        assert_eq!(got.history, doc.history, "{name}: history");
        assert_eq!(got.counts, doc.counts, "{name}: counts");
        assert_eq!(out.counts, doc.counts, "{name}: outcome counts");
        assert_counters_consistent(&store);
        let meta = store.meta().unwrap();
        assert_eq!(meta.files, 1, "{name}");
        assert_eq!(meta.lines, lines.len() as u64, "{name}");
    }
}

/// The same file in many small batches gives the same history: per-file
/// state (handle, first session ts, generators) survives between batches.
#[test]
fn golden_histories_match_in_small_batches() {
    for chunk in [1, 3, 7, 50] {
        for (name, doc, lines) in goldens() {
            let mut store = Store::open_in_memory().unwrap();
            let mut from = 0;
            while from < lines.len() {
                let to = (from + chunk).min(lines.len());
                ingest_range(&mut store, &doc.ingest_path, &lines, from, to, 1.0);
                assert_counters_consistent(&store);
                from = to;
            }
            let got = store.export_doc(&doc.ingest_path, &doc.tz).unwrap();
            assert_eq!(got.history, doc.history, "{name} chunk {chunk}");
            assert_eq!(got.counts, doc.counts, "{name} chunk {chunk}");
        }
    }
}

/// The store on disk (WAL) survives a reopen with identical content.
#[test]
fn golden_history_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("history.sqlite");
    let (_, doc, lines) = goldens().into_iter().next().unwrap();
    {
        let mut store = Store::open(&db).unwrap();
        ingest_all(&mut store, &doc.ingest_path, &lines);
    }
    let store = Store::open(&db).unwrap();
    assert_eq!(store.export_history().unwrap(), doc.history);
    assert_eq!(store.counts().unwrap(), doc.counts);
    let c = store.cursor(&doc.ingest_path).unwrap().unwrap();
    assert_eq!(c.offset, lines.len() as u64);
}
