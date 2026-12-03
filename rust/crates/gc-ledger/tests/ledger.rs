//! The JS `tests/unit/transactionLedger.test.js` cases (feat/ledger
//! cc242ee), through the observer. Lines are shaped like the brief's real
//! captured lines with every identifier replaced by a placeholder.

mod common;

use common::*;
use gc_core::LineObserver;
use gc_ledger::ledger::{to_csv, Ctx, Ledger, Query, Row};
use gc_ledger::parse::{parse_ledger_line, Kind};
use gc_ledger::store::FILE_NAME;
use gc_ledger::LedgerHandle;
use std::time::{Duration, Instant};

#[test]
fn commodity_buy_line_parses() {
    let ev = parse_ledger_line(BUY).unwrap();
    assert_eq!(ev.kind, Kind::BuyCommodity);
    assert!(ev.verified);
    assert_eq!(ev.amount, Some(2523136.0));
    assert_eq!(ev.unit_price, Some(98.559998));
    assert_eq!(ev.resource_guid.as_deref(), Some(GUID));
    assert_eq!(ev.quantity, Some(25600.0));
    assert_eq!(ev.quantity_unit.as_deref(), Some("cSCU"));
}

#[test]
fn location_and_response_lines_parse() {
    let ev = parse_ledger_line(LOC).unwrap();
    assert_eq!(ev.kind, Kind::LocationRequest);
    assert_eq!(ev.location_id.as_deref(), Some(DEPOT));
    let ev = parse_ledger_line(OK).unwrap();
    assert_eq!(ev.kind, Kind::ShopFlowResponse);
    assert_eq!(ev.result.as_deref(), Some("Success"));
    let ev = parse_ledger_line(&refinery()).unwrap();
    assert_eq!(ev.kind, Kind::RefineryOrder);
    assert!(!ev.verified, "the refinery shape is unverified");
}

#[test]
fn location_buy_and_success_make_one_resolved_row() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(&mut o, &[LOC, BUY, OK]);
    let st = h.lock();
    let rows: Vec<&Row> = st.ledger.all().collect();
    assert_eq!(rows.len(), 1);
    let r = rows[0];
    assert_eq!(r.direction, "spend");
    assert_eq!(r.amount_auec, Some(2523136.0));
    assert_eq!(r.result, "Success");
    assert_eq!(r.location_id.as_deref(), Some(DEPOT));
    assert_eq!(
        r.location_display.as_deref(),
        Some("FEO Canyon Depot, Fairo (Pyro V d)")
    );
    assert_eq!(r.location_confidence.as_deref(), Some("exact"));
    assert_eq!(r.location_source.as_deref(), Some("seed"));
    assert_eq!(r.system.as_deref(), Some("Pyro"));
    assert_eq!(r.session_file, "live");
}

#[test]
fn failed_response_is_kept_but_not_counted() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(
        &mut o,
        &[LOC, BUY, &OK.replace("result[Success]", "result[Failed]")],
    );
    let st = h.lock();
    assert_eq!(st.ledger.all().count(), 1);
    assert!(st.ledger.query(&Query::default()).is_empty());
    let all = Query {
        include_non_success: true,
        ..Query::default()
    };
    assert_eq!(st.ledger.query(&all).len(), 1);
    assert_eq!(st.ledger.summary(&Query::default()).count, 0);
}

#[test]
fn unanswered_request_becomes_unknown() {
    let mut l = Ledger::default();
    let mut c = Ctx::new("live");
    l.observe(BUY, &mut c);
    l.flush_pending(&mut c);
    let rows: Vec<&Row> = l.all().collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].result, "Unknown");
}

#[test]
fn a_later_answer_upgrades_an_unknown_row() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    // The archive read stopped between request and answer.
    batch(&mut o, "/logs/a.log", false, false, &[LOC, BUY]);
    batch(&mut o, "/logs/b.log", false, false, &[LOC]);
    assert_eq!(h.lock().ledger.all().next().unwrap().result, "Unknown");
    // A replay of the whole file finds the answer.
    o.on_replay_start();
    batch(&mut o, "/logs/a.log", false, true, &[LOC, BUY, OK]);
    o.on_replay_end();
    let st = h.lock();
    assert_eq!(st.ledger.all().count(), 1);
    assert_eq!(st.ledger.all().next().unwrap().result, "Success");
}

#[test]
fn same_sequence_twice_is_one_row() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(&mut o, &[LOC, BUY, OK, LOC, BUY, OK]);
    assert_eq!(h.lock().ledger.all().count(), 1);
}

#[test]
fn learn_location_renames_existing_rows() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(&mut o, &[LOC, BUY, OK]);
    h.learn_location(DEPOT, "Corrected Name");
    let st = h.lock();
    let r = st.ledger.all().next().unwrap();
    assert_eq!(r.location_display.as_deref(), Some("Corrected Name"));
    assert_eq!(r.location_confidence.as_deref(), Some("exact"));
    assert_eq!(r.location_source.as_deref(), Some("operator"));
}

#[test]
fn csv_has_every_column_and_the_row() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(&mut o, &[LOC, BUY, OK]);
    let st = h.lock();
    let csv = to_csv(st.ledger.all());
    let lines: Vec<&str> = csv.trim().split('\n').collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("id,utcTs,sessionFile"));
    assert!(lines[1].contains("2523136"));
    assert!(lines[1].contains("FEO Canyon Depot"));
}

#[test]
fn csv_neutralises_formulas_but_not_numbers() {
    let rows = [
        Row {
            id: "=1+1".into(),
            build_id: Some("+cmd".into()),
            kind: "-x".into(),
            direction: "@sum".into(),
            item_class: Some("\tTab".into()),
            item_display: Some("a\rb".into()),
            amount_auec: Some(-5.0),
            quantity: Some(3.0),
            ..Row::default()
        },
        Row {
            id: "plain".into(),
            amount_auec: Some(10.0),
            ..Row::default()
        },
    ];
    let csv = to_csv(rows.iter());
    let body = csv.split('\n').skip(1).collect::<Vec<_>>().join("\n");
    for s in ["'=1+1", "'+cmd", "'-x", "'@sum", "'\tTab"] {
        assert!(body.contains(s), "{s}");
    }
    assert!(body.contains("\"a\rb\""), "a cell with CR is quoted");
    assert!(body.contains(",-5,"), "a negative number is not prefixed");
    assert!(!body.contains("'-5"));
}

#[test]
fn saved_ledger_reloads_and_save_is_atomic() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("ledger");
    {
        let h = LedgerHandle::open(&dir);
        assert!(h.lock().new_store);
        assert!(!dir.exists(), "nothing is written before there is data");
        let mut o = h.observer();
        live(&mut o, &[LOC, BUY, OK]);
        h.flush();
        assert!(dir.join(FILE_NAME).exists());
        assert!(!dir.join("ledger.json.tmp").exists(), "tmp renamed away");
        h.learn_location(DEPOT, "Renamed");
        h.flush();
    }
    let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(!text.contains("TestPilot"), "no handle is stored");
    let h = LedgerHandle::open(&dir);
    let st = h.lock();
    assert!(!st.new_store);
    assert_eq!(st.ledger.all().count(), 1);
    assert_eq!(
        st.ledger.overrides.locations.get(DEPOT).map(String::as_str),
        Some("Renamed")
    );
    assert_eq!(
        st.ledger.all().next().unwrap().location_display.as_deref(),
        Some("Renamed")
    );
}

#[test]
fn unsaved_changes_are_written_at_shutdown() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("ledger");
    {
        let h = LedgerHandle::open(&dir);
        let mut o = h.observer();
        live(&mut o, &[LOC, BUY, OK]); // first save goes out at once
        live(&mut o, &[&at(BUY, "09:00:00.000"), OK]); // throttled
        assert!(h.lock().dirty());
    }
    let h = LedgerHandle::open(&dir);
    assert_eq!(h.lock().ledger.all().count(), 2);
}

/// Rows in the ledger file on disk right now (what a crash would leave).
fn rows_on_disk(dir: &std::path::Path) -> usize {
    std::fs::read(dir.join(FILE_NAME))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["transactions"].as_object().map(|t| t.len()))
        .unwrap_or(0)
}

/// Poll the file for `want` rows for at most `limit`; the time it took.
fn saved_within(dir: &std::path::Path, want: usize, limit: Duration) -> Option<Duration> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if rows_on_disk(dir) == want {
            return Some(start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// Review finding 11: a live change made while saves are throttled is
/// saved within a short delay on its own, without more lines or a clean
/// close (a crash used to lose it).
#[test]
fn a_live_change_is_saved_soon_without_more_lines() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("ledger");
    let h = LedgerHandle::open(&dir);
    let mut o = h.observer();
    live(&mut o, &[LOC, BUY, OK]); // first save goes out at once
    assert!(saved_within(&dir, 1, Duration::from_secs(2)).is_some());
    live(&mut o, &[&at(BUY, "09:00:00.000"), OK]); // throttled
    assert!(
        saved_within(&dir, 2, Duration::from_secs(3)).is_some(),
        "the second row reaches the disk with no more lines"
    );
    assert!(!h.lock().dirty());
}

/// Review finding 11: the rows of an archive file are saved when the core
/// reports its end, not up to SAVE_EVERY later (or at a clean close).
#[test]
fn an_archive_files_rows_are_saved_when_it_ends() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("ledger");
    let h = LedgerHandle::open(&dir);
    let mut o = h.observer();
    live(&mut o, &[LOC, BUY, OK]); // first save goes out at once
    assert!(saved_within(&dir, 1, Duration::from_secs(2)).is_some());
    let buy = at(BUY, "09:00:00.000");
    archive_end(&mut o, "/logs/logbackups/a.log", &[LOC, &buy, OK]);
    let took = saved_within(&dir, 2, Duration::from_secs(3));
    assert!(
        took.is_some_and(|t| t < Duration::from_millis(400)),
        "saved at the end of the file, took {took:?}"
    );
    // A request left open at the end of the file is settled then too.
    let late = at(BUY, "09:30:00.000");
    archive_end(&mut o, "/logs/logbackups/b.log", &[LOC, &late]);
    let took = saved_within(&dir, 3, Duration::from_secs(3));
    assert!(
        took.is_some_and(|t| t < Duration::from_millis(400)),
        "an unanswered request is saved at the end of its file, took {took:?}"
    );
}

#[test]
fn a_corrupt_file_is_moved_aside() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("ledger");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(FILE_NAME), "{not json").unwrap();
    let h = LedgerHandle::open(&dir);
    let st = h.lock();
    assert!(st.last_error.is_some());
    assert!(dir.join("ledger.json.bad").exists());
    assert_eq!(st.ledger.all().count(), 0);
}

#[test]
fn archive_and_replay_never_disturb_the_live_pairing() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    let other = LOC.replace(DEPOT, "Stanton2_Orison");
    // Live: location + request, response still to come.
    live(&mut o, &[LOC, BUY]);
    assert_eq!(h.lock().stats().pending_unpaired, 1);
    // An archive file and a replay arrive in between.
    batch(
        &mut o,
        "/logs/logbackups/Game Build(0) 01.log",
        false,
        false,
        &[&other, &at(BUY, "07:00:00.000"), OK],
    );
    o.on_replay_start();
    batch(
        &mut o,
        "/logs/logbackups/Game Build(0) 02.log",
        false,
        true,
        &[&other, &at(BUY, "06:00:00.000"), OK],
    );
    o.on_replay_end();
    assert_eq!(
        h.lock().stats().pending_unpaired,
        1,
        "live pending untouched"
    );
    live(&mut o, &[OK]);
    let st = h.lock();
    assert_eq!(st.stats().pending_unpaired, 0);
    let rows: Vec<&Row> = st.ledger.all().collect();
    assert_eq!(rows.len(), 3);
    let by = |f: &str| rows.iter().find(|r| r.session_file == f).unwrap();
    assert_eq!(by("live").location_id.as_deref(), Some(DEPOT));
    assert_eq!(by("live").result, "Success");
    assert_eq!(
        by("Game Build(0) 01.log").location_id.as_deref(),
        Some("Stanton2_Orison")
    );
    assert_eq!(by("Game Build(0) 02.log").result, "Success");
}

#[test]
fn location_does_not_carry_over_between_files() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    batch(&mut o, "/logs/a.log", false, false, &[LOC, BUY, OK]);
    batch(
        &mut o,
        "/logs/b.log",
        false,
        false,
        &[&at(BUY, "09:00:00.000"), OK],
    );
    let st = h.lock();
    let b = st.ledger.all().find(|r| r.session_file == "b.log").unwrap();
    assert_eq!(b.location_id, None);
    assert_eq!(b.location_confidence.as_deref(), Some("unresolved"));
}

#[test]
fn an_archive_file_left_open_is_flushed_when_the_next_starts() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    batch(&mut o, "/logs/a.log", false, false, &[LOC, BUY]);
    assert_eq!(h.lock().ledger.all().count(), 0);
    batch(&mut o, "/logs/b.log", false, false, &[LOC]);
    let st = h.lock();
    let r = st.ledger.all().next().unwrap();
    assert_eq!(r.result, "Unknown");
    assert_eq!(r.session_file, "a.log");
}

#[test]
fn live_pending_is_capped_at_200() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    let lines: Vec<String> = (0..205)
        .map(|i| {
            at(BUY, &format!("08:{:02}:{:02}.000", i % 60, i / 60)).replace(
                "price[2523136.000000]",
                &format!("price[{}.000000]", 1000 + i),
            )
        })
        .collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    live(&mut o, &refs);
    let st = h.lock();
    assert_eq!(st.stats().pending_unpaired, 200);
    let all = Query {
        include_non_success: true,
        ..Query::default()
    };
    let unknown = st
        .ledger
        .query(&all)
        .into_iter()
        .filter(|r| r.result == "Unknown")
        .count();
    assert_eq!(unknown, 5);
}

#[test]
fn odd_ids_never_resolve_to_something_else() {
    let l = Ledger::default();
    let mut row = Row {
        location_id: Some("constructor".into()),
        item_class: Some("toString".into()),
        resource_guid: Some("hasOwnProperty".into()),
        ..Row::default()
    };
    l.resolve_row(&mut row);
    assert_eq!(row.location_display, None);
    assert_eq!(row.item_display.as_deref(), Some("toString"));
    assert_eq!(row.resource_display, None);
    assert!(l.summary(&Query::default()).by_system.is_empty());
}

#[test]
fn summary_splits_spend_income_and_systems() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(&mut o, &[LOC, BUY, OK, &sell(), OK, &kiosk_buy(), OK]);
    let st = h.lock();
    let s = st.ledger.summary(&Query::default());
    assert_eq!(s.count, 3);
    assert_eq!(s.spend, 2523136.0 + 2500.0);
    assert_eq!(s.income, 400000.0);
    assert_eq!(s.net, 400000.0 - 2523136.0 - 2500.0);
    assert_eq!(s.by_system.get("Pyro"), Some(&s.net));
    let income = Query {
        direction: Some("income".into()),
        ..Query::default()
    };
    assert_eq!(st.ledger.query(&income).len(), 1);
    let pyro = Query {
        system: Some("Pyro".into()),
        ..Query::default()
    };
    assert_eq!(st.ledger.query(&pyro).len(), 3);
    let late = Query {
        from: Some("2026-09-06T08:03:40Z".into()),
        ..Query::default()
    };
    assert_eq!(st.ledger.query(&late).len(), 2);
    let kiosk = st
        .ledger
        .all()
        .find(|r| r.kind == "buy_item_kiosk")
        .unwrap();
    assert_eq!(kiosk.item_display.as_deref(), Some("Hemozal"));
    assert_eq!(kiosk.quantity_unit.as_deref(), Some("each"));
}

#[test]
fn harvested_commodity_names_are_used() {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(&mut o, &[&name_hint(), LOC, BUY, OK]);
    let st = h.lock();
    assert_eq!(
        st.ledger.all().next().unwrap().resource_display.as_deref(),
        Some("Placeholdium")
    );
    assert_eq!(st.stats().commodity_names_learned, 1);
}
