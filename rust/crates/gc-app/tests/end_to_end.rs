//! Wave 1 integration gate: the three ported pieces chained together must
//! give the same history as the JavaScript app.
//!
//! fixture log -> gc-tail ArchiveReader -> gc-parse -> gc-store -> export,
//! compared with `rust/golden/expected/<name>.history.json`. Session ids hash
//! the absolute file path, which differs per machine, so sessions are compared
//! by player and timestamp; every other record is compared exactly, ids included.

use gc_model::{HistoryDoc, LogRole, ParsedLine};
use gc_store::{IngestBatch, Store};
use gc_tail::ArchiveReader;
use std::fs;
use std::path::PathBuf;

const BATCH: usize = 4000;

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden")
}

#[test]
fn fixtures_through_tail_parse_and_store_match_the_js_history() {
    let mut fixtures: Vec<_> = fs::read_dir(golden().join("fixtures"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .collect();
    fixtures.sort();
    assert!(!fixtures.is_empty());

    for fx in fixtures {
        let stem = fx.file_stem().unwrap().to_string_lossy().to_string();
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("Game.log");
        fs::copy(&fx, &log).unwrap();

        let mut store = Store::open(dir.path().join("history.db")).unwrap();
        let mut reader = ArchiveReader::open(&log, LogRole::Corpus, 0)
            .unwrap()
            .include_unterminated_tail(true);

        let mut from = 0u64;
        let mut pending: Vec<ParsedLine> = Vec::new();
        loop {
            let next = reader.next();
            let eof = next.is_none();
            if let Some(line) = next {
                let line = line.unwrap();
                if let Some(ev) = gc_parse::parse_line(&line.text) {
                    pending.push(ev);
                }
            }
            if pending.len() >= BATCH || eof {
                let cursor = reader.cursor();
                store
                    .ingest(&IngestBatch {
                        cursor: &cursor,
                        from_offset: from,
                        lines: &pending,
                        at_eof: eof,
                        utc_offset_minutes: 0,
                    })
                    .unwrap_or_else(|e| panic!("{stem}: ingest failed: {e:?}"));
                from = cursor.offset;
                pending.clear();
            }
            if eof {
                break;
            }
        }

        let want: HistoryDoc = serde_json::from_str(
            &fs::read_to_string(golden().join(format!("expected/{stem}.history.json"))).unwrap(),
        )
        .unwrap();
        let mut got = store.export_history().unwrap();
        assert_eq!(store.counts().unwrap(), want.counts, "{stem}: counts");
        assert_eq!(store.recount().unwrap(), want.counts, "{stem}: recount");

        let sessions = |h: &gc_model::History| {
            h.sessions
                .iter()
                .map(|s| (s.player.clone(), s.ts.clone(), s.source.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(sessions(&got), sessions(&want.history), "{stem}: sessions");
        got.sessions = want.history.sessions.clone();
        assert_eq!(got, want.history, "{stem}: history");
    }
}
