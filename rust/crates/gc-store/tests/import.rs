//! Gate 5: a legacy `history.json` (+ `log-cursors.json`) imports with ids
//! kept as they are and exports back unchanged.

mod common;
use common::*;
use gc_model::id_for;
use gc_store::{Error, Store};
use serde_json::{json, Value};

/// A legacy file as the JS writes it: the history plus `meta`.
fn legacy(doc_history: &gc_model::History, lines: u64) -> Value {
    let mut v = serde_json::to_value(doc_history).unwrap();
    v["meta"] = json!({
        "files": 1,
        "lines": lines,
        "generatedAt": "2026-01-01T00:00:00.000Z",
        "lastFlushAt": "2026-01-02T00:00:00.000Z",
        "ownerPubkey": "placeholder-key"
    });
    v
}

#[test]
fn golden_history_round_trips_through_import() {
    for (name, doc, lines) in goldens() {
        let mut store = Store::open_in_memory().unwrap();
        let cursors =
            json!({ doc.ingest_path.clone(): { "size": 4242, "mtimeMs": 1_750_000_000_123.456 } });
        let rep = store
            .import_legacy(&legacy(&doc.history, lines.len() as u64), Some(&cursors))
            .unwrap();
        assert_eq!(rep.ids_filled, 0, "{name}");
        assert_eq!(
            rep.duplicates + rep.dropped + rep.bad_heat_keys,
            0,
            "{name}"
        );
        assert_eq!(rep.cursors, 1, "{name}");
        let got = store.export_doc(&doc.ingest_path, &doc.tz).unwrap();
        assert_eq!(got.history, doc.history, "{name}");
        assert_eq!(got.counts, doc.counts, "{name}");
        assert_counters_consistent(&store);
        let meta = store.meta().unwrap();
        assert_eq!((meta.files, meta.lines), (1, lines.len() as u64), "{name}");
        assert_eq!(
            meta.generated_at.as_deref(),
            Some("2026-01-01T00:00:00.000Z")
        );
        assert_eq!(meta.extra["ownerPubkey"], json!("placeholder-key"));
        let c = store.cursor(&doc.ingest_path).unwrap().unwrap();
        assert_eq!(
            (c.offset, c.size, c.mtime_ms),
            (4242, 4242, 1_750_000_000_123.456)
        );

        // Re-reading the same log under its imported cursor is skipped, and
        // under a new path adds only that path's session: ids line up.
        let out = ingest_range(
            &mut store,
            &doc.ingest_path,
            &lines,
            0,
            lines.len(),
            1_750_000_000_123.456,
        );
        assert!(out.skipped || !out.changed, "{name}");
        let before = store.export_history().unwrap();
        ingest_all(&mut store, "/placeholder/other/Game.log", &lines);
        let after = store.export_history().unwrap();
        assert_eq!(after.deaths, before.deaths, "{name}");
        assert_eq!(after.missions, before.missions, "{name}");
        assert_eq!(after.quantum, before.quantum, "{name}");
        assert_eq!(after.sessions.len(), before.sessions.len() + 1, "{name}");
        assert_counters_consistent(&store);
    }
}

#[test]
fn import_files_renames_originals() {
    let (_, doc, lines) = goldens().remove(0);
    let dir = tempfile::tempdir().unwrap();
    let hist = dir.path().join("history.json");
    let curs = dir.path().join("log-cursors.json");
    std::fs::write(&hist, legacy(&doc.history, lines.len() as u64).to_string()).unwrap();
    std::fs::write(
        &curs,
        json!({ "/placeholder/Game.log": { "size": 10, "mtimeMs": 5 } }).to_string(),
    )
    .unwrap();
    let mut store = Store::open(dir.path().join("h.sqlite")).unwrap();
    store.import_legacy_files(&hist, Some(&curs)).unwrap();
    assert!(!hist.exists() && !curs.exists());
    assert!(dir.path().join("history.json.imported").exists());
    assert!(dir.path().join("log-cursors.json.imported").exists());
    assert_eq!(store.export_history().unwrap(), doc.history);
    assert_eq!(store.cursors().unwrap().len(), 1);
}

#[test]
fn corrupt_file_is_left_alone_and_reported() {
    let dir = tempfile::tempdir().unwrap();
    let hist = dir.path().join("history.json");
    std::fs::write(&hist, "{ not json").unwrap();
    let mut store = Store::open(dir.path().join("h.sqlite")).unwrap();
    assert!(matches!(
        store.import_legacy_files(&hist, None),
        Err(Error::Json(_))
    ));
    assert!(hist.exists());
    assert!(matches!(
        store.import_legacy(&json!({ "missions": {} }), None),
        Err(Error::BadLegacy(_))
    ));
    assert_eq!(store.recount().unwrap(), Default::default());
}

#[test]
fn import_needs_an_empty_store() {
    let (_, doc, lines) = goldens().remove(0);
    let mut store = Store::open_in_memory().unwrap();
    ingest_all(&mut store, &doc.ingest_path, &lines);
    assert!(matches!(
        store.import_legacy(&legacy(&doc.history, 1), None),
        Err(Error::NotEmpty)
    ));
    let mut fresh = Store::open_in_memory().unwrap();
    fresh.import_legacy(&json!({}), None).unwrap();
    assert!(matches!(
        fresh.import_legacy(&json!({}), None),
        Err(Error::NotEmpty)
    ));
}

/// Pre-id rows get the `normalizeHistory` fallback id; rows without `ts`
/// are dropped (sessions kept); players are de-duplicated; legacy `source`
/// missing means local.
#[test]
fn legacy_rows_without_ids_follow_normalize_history() {
    let raw = json!({
        "deaths": [
            { "player": "PilotA", "ts": "2026-06-01T00:00:00.000Z", "bodyId": "77" },
            { "player": "PilotA", "bodyId": "78" }
        ],
        "sessions": [ { "player": "PilotA", "ts": null } ],
        "crimestat": [ { "player": "PilotA", "ts": "2026-06-01T00:00:01.000Z", "rating": 0, "delta": -1 } ],
        "players": ["PilotA", "PilotA", "", null],
        "heat": { "2026-06|0|0": 3, "bogus": 1 }
    });
    let mut store = Store::open_in_memory().unwrap();
    let rep = store.import_legacy(&raw, None).unwrap();
    assert_eq!((rep.rows, rep.ids_filled, rep.dropped), (3, 3, 1));
    assert_eq!((rep.players, rep.heat_cells, rep.bad_heat_keys), (1, 1, 1));
    let h = store.export_history().unwrap();
    let death_id = id_for(&[
        Some("death"),
        Some("PilotA"),
        Some("2026-06-01T00:00:00.000Z"),
        Some("77"),
    ]);
    assert_eq!(h.deaths[0].id, death_id);
    // Ids below were printed by the JS `normalizeHistory` for this input.
    assert_eq!(death_id, "fd4018192acd5446a464578f66c47e82");
    assert_eq!(h.sessions[0].id, "046942116746b4906971cc63c527c662");
    assert_eq!(h.crimestat[0].id, "9ab37e5840ab78770a6256360d8cde11");
    assert_eq!(h.deaths[0].source, "local");
    assert_eq!(
        h.sessions[0].id,
        id_for(&[Some("session"), Some("PilotA"), Some("")])
    );
    // `c.rating || ''` turns 0 into '' in the fallback id; the value stays 0.
    assert_eq!(
        h.crimestat[0].id,
        id_for(&[
            Some("crimestat"),
            Some("PilotA"),
            Some("2026-06-01T00:00:01.000Z"),
            Some(""),
            Some("-1")
        ])
    );
    assert_eq!(h.crimestat[0].rating, Some(0.into()));
    assert_eq!(h.crimestat[0].delta, Some((-1).into()));
    assert_eq!(h.players, vec!["PilotA".to_string()]);
    assert_counters_consistent(&store);
}

/// Review finding 12: the Electron app's history, imported into a store the
/// Rust app already filled from the logs, replaces what it held (in one
/// transaction, so the logs are not counted on top), and only once.
#[test]
fn replace_with_legacy_swaps_the_history_once() {
    let mut goldens = goldens();
    let (_, doc, lines) = goldens.remove(0);
    let (_, _, other_lines) = goldens.remove(0);
    let mut store = Store::open_in_memory().unwrap();
    // What the Rust app built from a log on its own.
    ingest_all(&mut store, "/placeholder/rust-only/Game.log", &other_lines);
    let cursors = json!({ doc.ingest_path.clone(): { "size": 4242, "mtimeMs": 1.0 } });
    let legacy_doc = legacy(&doc.history, lines.len() as u64);
    assert!(matches!(
        store.import_legacy(&legacy_doc, Some(&cursors)),
        Err(Error::NotEmpty)
    ));

    let rep = store
        .replace_with_legacy(&legacy_doc, Some(&cursors))
        .unwrap();
    assert_eq!(rep.cursors, 1);
    let got = store.export_doc(&doc.ingest_path, &doc.tz).unwrap();
    assert_eq!(
        got.history, doc.history,
        "the store holds the legacy history"
    );
    assert_eq!(got.counts, doc.counts);
    assert_counters_consistent(&store);
    assert!(
        store
            .cursor("/placeholder/rust-only/Game.log")
            .unwrap()
            .is_none(),
        "the replaced cursors are gone, so that log is read again"
    );
    assert!(store.cursor(&doc.ingest_path).unwrap().is_some());

    // Once: a second replace is refused and changes nothing.
    assert!(matches!(
        store.replace_with_legacy(&legacy_doc, Some(&cursors)),
        Err(Error::NotEmpty)
    ));
    assert_eq!(store.export_history().unwrap(), doc.history);
}
