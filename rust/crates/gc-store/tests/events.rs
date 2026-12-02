//! Event cases the golden fixtures do not cover yet.

mod common;
use common::*;
use gc_model::{id_for, FileCursor, ParsedLine};
use gc_store::{IngestBatch, Store};
use serde_json::{json, Value};

fn line(kind: &str, ts: Option<&str>, extra: Value) -> ParsedLine {
    let mut v = json!({
        "kind": kind, "channel": "Notice", "tag": null, "timestamp": ts,
        "raw": "", "rest": "", "verified": true
    });
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(v).unwrap()
}

const P: &str = "/placeholder/Game.log";
const TS: &str = "2026-06-17T07:30:40.457Z";

/// A `mission:marker` generator seen in one batch types the `mission:end`
/// of a later batch of the same pass.
#[test]
fn generators_carry_across_batches() {
    let lines = vec![
        line(
            "mission:marker",
            Some(TS),
            json!({"missionId": "m-1", "generator": "Covalex_Hauling"}),
        ),
        line(
            "mission:end",
            Some(TS),
            json!({"missionId": "m-1", "completionType": "Complete", "player": "PilotA"}),
        ),
    ];
    let mut store = Store::open_in_memory().unwrap();
    ingest_range(&mut store, P, &lines, 0, 1, 1.0);
    ingest_range(&mut store, P, &lines, 1, 2, 1.0);
    let h = store.export_history().unwrap();
    let m = &h.missions[0];
    assert_eq!(
        (m.kind.as_str(), m.faction.as_str()),
        ("Hauling", "Covalex")
    );
    assert_eq!(
        m.id,
        id_for(&[
            Some("mission"),
            Some("PilotA"),
            Some(TS),
            Some("Complete"),
            Some("m-1"),
            Some("Hauling")
        ])
    );
    assert_eq!(store.counts().unwrap().completed, 1);
    assert_counters_consistent(&store);
}

/// Heat uses the batch's UTC offset (JS local-time getters).
#[test]
fn heat_uses_the_given_utc_offset() {
    let lines = vec![line("log:notice", Some(TS), json!({}))];
    let mut store = Store::open_in_memory().unwrap();
    let c = FileCursor {
        path: P.into(),
        offset: 1,
        size: 1,
        mtime_ms: 1.0,
    };
    let out = store
        .ingest(&IngestBatch {
            cursor: &c,
            from_offset: 0,
            lines: &lines,
            at_eof: true,
            utc_offset_minutes: -480,
        })
        .unwrap();
    assert!(out.heat_changed);
    let heat = store.export_history().unwrap().heat;
    assert_eq!(
        heat.into_iter().collect::<Vec<_>>(),
        vec![("2026-06|1|23".to_string(), 1)]
    );
}

/// Without a login, records and the session fall back to `unknown`, which
/// is never added to `players`; untimestamped rows are not stored.
#[test]
fn unknown_player_and_missing_timestamps() {
    let lines = vec![
        line("player:death", Some(TS), json!({"bodyId": "1"})),
        line("player:death", None, json!({"bodyId": "2"})),
        line("quantum:arrive", Some(TS), json!({"vehicle": "Ship_1"})),
    ];
    let mut store = Store::open_in_memory().unwrap();
    let out = ingest_all(&mut store, P, &lines);
    let h = store.export_history().unwrap();
    assert_eq!(h.deaths.len(), 1);
    assert_eq!(h.deaths[0].player, "unknown");
    assert_eq!(h.sessions[0].player, "unknown");
    assert_eq!(h.sessions[0].ts, None);
    assert!(h.players.is_empty());
    assert_eq!(out.counts.quantum_arrive, 1);
    assert_counters_consistent(&store);
}
