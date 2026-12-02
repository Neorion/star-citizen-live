//! The contract test: every golden file produced by the current JS app must
//! load into the gc-model types and serialize back to the same JSON, and the
//! ids and counts must be reproducible in Rust. If this fails, the types are
//! wrong, not the golden files (those are regenerated only by gen.js).

use gc_model::{id_for, kinds, Counts, HistoryDoc, ParsedLine};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

fn expected_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/expected")
}

fn files(suffix: &str) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(expected_dir())
        .expect("golden/expected exists")
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(suffix))
        .collect();
    v.sort();
    assert!(!v.is_empty(), "no {suffix} golden files");
    v
}

#[test]
fn parsed_lines_round_trip_and_use_known_kinds() {
    let mut n = 0;
    for path in files(".parse.jsonl") {
        for (i, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            let original: Value = serde_json::from_str(line).unwrap();
            let parsed: ParsedLine = serde_json::from_value(original.clone())
                .unwrap_or_else(|e| panic!("{}:{}: {e}", path.display(), i + 1));
            assert!(
                kinds::ALL.contains(&parsed.kind.as_str()),
                "{}:{}: unknown kind {}",
                path.display(),
                i + 1,
                parsed.kind
            );
            let back = serde_json::to_value(&parsed).unwrap();
            assert_eq!(
                back,
                original,
                "{}:{} does not round-trip",
                path.display(),
                i + 1
            );
            n += 1;
        }
    }
    assert!(n > 600, "expected the full golden corpus, got {n} lines");
}

#[test]
fn history_docs_round_trip_counts_and_ids() {
    for path in files(".history.json") {
        let text = fs::read_to_string(&path).unwrap();
        let original: Value = serde_json::from_str(&text).unwrap();
        let doc: HistoryDoc = serde_json::from_value(original.clone())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(
            serde_json::to_value(&doc).unwrap(),
            original,
            "{} round-trip",
            path.display()
        );

        let h = &doc.history;
        assert_eq!(
            Counts::from_history(h),
            doc.counts,
            "{} counts",
            path.display()
        );

        for d in &h.deaths {
            let id = id_for(&[
                Some("death"),
                Some(&d.player),
                Some(&d.ts),
                d.body_id.as_deref(),
            ]);
            assert_eq!(id, d.id, "{} death id", path.display());
        }
        for m in &h.missions {
            let id = id_for(&[
                Some("mission"),
                Some(&m.player),
                Some(&m.ts),
                Some(&m.outcome),
                m.mission_id.as_deref(),
                Some(&m.kind),
            ]);
            assert_eq!(id, m.id, "{} mission id", path.display());
        }
        for q in &h.quantum {
            let id = id_for(&[
                Some("quantum"),
                Some(&q.phase),
                Some(&q.player),
                Some(&q.ts),
                q.destination.as_deref(),
                q.vehicle.as_deref(),
            ]);
            assert_eq!(id, q.id, "{} quantum id", path.display());
        }
        for x in &h.incap {
            let id = id_for(&[
                Some("incap"),
                Some(&x.player),
                Some(&x.ts),
                x.text.as_deref(),
            ]);
            assert_eq!(id, x.id, "{} incap id", path.display());
        }
        for c in &h.crimestat {
            let r = c.rating.as_ref().map(|n| n.to_string());
            let d = c.delta.as_ref().map(|n| n.to_string());
            let id = id_for(&[
                Some("crimestat"),
                Some(&c.player),
                Some(&c.ts),
                r.as_deref(),
                d.as_deref(),
            ]);
            assert_eq!(id, c.id, "{} crimestat id", path.display());
        }
        for s in &h.sessions {
            let id = id_for(&[
                Some("session"),
                Some(&doc.ingest_path),
                s.ts.as_deref(),
                Some(&s.player),
            ]);
            assert_eq!(id, s.id, "{} session id", path.display());
        }
    }
}
