//! Review finding 6: `Store::finish_session` writes a pass's session row
//! early, only when its pilot is known, and only once.

use gc_model::{FileCursor, ParsedLine};
use gc_store::{IngestBatch, Store};

const LIVE: &str = "/placeholder/LIVE/Game.log";

/// Parsed lines given as JSON (no gc-parse dependency here).
fn parse(lines: &[&str]) -> Vec<ParsedLine> {
    lines
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn ingest(store: &mut Store, lines: &[ParsedLine], from: u64, to: u64) {
    let c = FileCursor {
        path: LIVE.into(),
        offset: to,
        size: to,
        mtime_ms: -1.0,
    };
    store
        .ingest(&IngestBatch {
            cursor: &c,
            from_offset: from,
            lines,
            at_eof: false,
            utc_offset_minutes: 0,
        })
        .unwrap();
}

const START: &str = r#"{"kind":"session:start","timestamp":"2026-06-18T00:00:00.000Z","raw":"","rest":"","verified":true,"startedOn":"x"}"#;
const LOGIN: &str = r#"{"kind":"player:login","timestamp":"2026-06-18T00:00:01.000Z","raw":"","rest":"","verified":true,"handle":"TestPilot"}"#;

#[test]
fn finish_session_waits_for_the_pilot_and_writes_once() {
    let mut store = Store::open_in_memory().unwrap();
    ingest(&mut store, &parse(&[START]), 0, 1);
    assert_eq!(store.finish_session(LIVE).unwrap(), None, "pilot unknown");
    assert_eq!(store.counts().unwrap().sessions, 0);

    ingest(&mut store, &parse(&[LOGIN]), 1, 2);
    let counts = store.finish_session(LIVE).unwrap().expect("written");
    assert_eq!(counts.sessions, 1);
    let h = store.export_history().unwrap();
    assert_eq!(h.sessions[0].player, "TestPilot");
    assert_eq!(
        h.sessions[0].ts.as_deref(),
        Some("2026-06-18T00:00:00.000Z")
    );
    assert_eq!(store.meta().unwrap().files, 1);

    assert_eq!(store.finish_session(LIVE).unwrap(), None, "only once");
    assert_eq!(store.finish_session("/placeholder/none.log").unwrap(), None);
    assert_eq!(store.counts().unwrap(), store.recount().unwrap());
}
