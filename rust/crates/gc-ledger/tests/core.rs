//! The ledger on a real gc-core: archive backfill, the live tail and a
//! replay, over placeholder logs in a temp folder.

mod common;

use common::*;
use gc_core::{Core, CoreConfig, Observers, Tuning};
use gc_ledger::{LedgerHandle, OBSERVER};
use gc_screen::Registry;
use std::io::Write;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn install_adds_the_observer_and_two_tabs() {
    let d = tempfile::tempdir().unwrap();
    let mut obs = Observers::default();
    let mut r = Registry::default();
    gc_ledger::install(d.path(), &mut obs, &mut r);
    assert_eq!(obs.len(), 1);
    assert_eq!(obs.shared()[0].lock().unwrap().name(), OBSERVER);
    let ids: Vec<&str> = r.tabs.iter().map(|(_, s)| s.id()).collect();
    assert_eq!(ids, ["ledger", "mining"]);
    assert!(
        !d.path().join("ledger").exists(),
        "install writes nothing by itself"
    );
}

#[test]
fn backfill_live_and_replay_build_the_ledger() {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    std::fs::create_dir_all(&backups).unwrap();
    let old = [
        "<2026-09-05T07:00:00.000Z> [Notice] <Something> before".to_string(),
        LOC.replace(DEPOT, "Stanton2_Orison"),
        at(BUY, "07:00:00.000").replace("2026-09-06", "2026-09-05"),
        OK.to_string(),
        // Left open: becomes Unknown when the file is done.
        at(BUY, "07:30:00.000"),
    ];
    std::fs::write(backups.join("Game Build(0) 00.log"), old.join("\n") + "\n").unwrap();
    let live = live_dir.join("Game.log");
    std::fs::write(&live, [LOC, BUY, OK].join("\n") + "\n").unwrap();

    let data = tmp.path().join("data");
    let h = LedgerHandle::open(&data.join("ledger"));
    let mut observers = Observers::default();
    observers.add(h.observer());
    let cfg = CoreConfig {
        data_dir: data.clone(),
        log_path: Some(live.clone()),
        utc_offset_minutes: Some(0),
        backfill: true,
        observers,
        ..Default::default()
    };
    let tuning = Tuning {
        poll_interval: Duration::from_millis(50),
        flush_interval: Duration::from_millis(50),
        scan_install_roots: false,
        ..Tuning::default()
    };
    let core = Core::start_with(cfg, tuning).unwrap();
    let api = core.api();
    wait_for("archive sync", || {
        api.monitor(Some(10)).unwrap()["historySync"]["status"] == "done"
    });
    wait_for("live and archive rows", || {
        let st = h.lock();
        st.ledger.all().filter(|r| r.is_success()).count() == 2
    });
    {
        let st = h.lock();
        assert!(st.backfill_seen);
        let live_row = st.ledger.all().find(|r| r.session_file == "live").unwrap();
        assert_eq!(live_row.location_id.as_deref(), Some(DEPOT));
        let old_row = st
            .ledger
            .all()
            .find(|r| r.session_file == "Game Build(0) 00.log" && r.is_success())
            .unwrap();
        assert_eq!(old_row.location_id.as_deref(), Some("Stanton2_Orison"));
    }

    // New live lines.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&live)
        .unwrap();
    writeln!(f, "{}", sell()).unwrap();
    writeln!(f, "{}", OK.replace("08:03:32.100", "08:04:11.000")).unwrap();
    drop(f);
    wait_for("the live sale", || {
        h.lock().ledger.all().any(|r| r.direction == "income")
    });

    // The archive file's open request was closed as Unknown when the core
    // reported the end of that file (review finding 11).
    assert!(h.lock().ledger.all().any(|r| r.result == "Unknown"));

    // A replay re-reads every file: nothing duplicates.
    let before = h.lock().ledger.all().filter(|r| r.is_success()).count();
    let replayer = core.replayer();
    assert_eq!(replayer.start(OBSERVER), gc_core::ReplayStart::Started);
    assert!(replayer.wait(OBSERVER, Duration::from_secs(20)));
    wait_for("the replay to end", || {
        let st = h.lock();
        !st.replaying && st.ledger.all().any(|r| r.result == "Unknown")
    });
    let st = h.lock();
    assert_eq!(
        st.ledger.all().filter(|r| r.is_success()).count(),
        before,
        "a replay adds no duplicates"
    );
    assert_eq!(st.stats().pending_unpaired, 0);
    assert!(
        st.replay_files >= 2,
        "archive and live file: {}",
        st.replay_files
    );
    drop(st);
    h.flush();
    let saved = std::fs::read_to_string(data.join("ledger").join("ledger.json")).unwrap();
    assert!(!saved.contains("TestPilot"));
    assert!(
        !saved.contains(tmp.path().to_str().unwrap()),
        "no paths stored"
    );
    core.shutdown();
}
