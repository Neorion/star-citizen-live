//! The two line observers, fed directly and through a running gc-core.
//! Data: the scrubbed golden death fixture and the shard test's
//! placeholder lines (TEST-NET addresses, placeholder ids).

use gc_core::{Core, CoreConfig, LineObserver, ObservedBatch, Observers, Tuning};
use gc_insights::deaths::store::Query;
use gc_insights::deaths::DeathsObserver;
use gc_insights::shards::ShardsObserver;
use gc_model::{LogRole, ParsedLine};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../golden/fixtures/death-fatal-collision-pilot.log")
}

fn parsed(text: &str) -> Vec<ParsedLine> {
    text.lines().filter_map(gc_parse::parse_line).collect()
}

fn batch<'a>(
    source: &'a str,
    lines: &'a [ParsedLine],
    live: bool,
    replay: bool,
) -> ObservedBatch<'a> {
    ObservedBatch {
        source,
        role: if live { LogRole::Live } else { LogRole::Backup },
        live,
        lines,
        replay,
        end_of_file: false,
    }
}

const SHARD_LINES: &str = "\
<2026-09-28T06:35:10.000Z> BackupNameAttachment=\" Build(12660092) 27 Sep 26 (16 21 45)\"  -- used by backup system
<2026-09-28T06:35:38.985Z> [Notice] <Join PU> address[203.0.113.10] port[64348] shard[pub_use1b_12660092_010] locationId[-5551234] [Team_GameServices][GIM][Matchmaking]
<2026-09-28T06:35:39.008Z> [Notice] <ContextEstablisher Model Change State> The Model is changing state. ViewName=\"Replicant 203.0.113.10:64348\" connection={3, 0} [Team_Network][Network][Replication]
<2026-09-28T07:03:29.500Z> [Notice] <RequestLocationInventory> Player[TestPilot] requested inventory for Location[RR_P5_L2] [Inventory]
<2026-09-28T08:43:26.144Z> [Notice] <Recv Bind Batch End Player> Bind Batch End enabled player in batch 7806 ViewName=\"Replicant 203.0.113.20:64295\" connection={3, 0} [Team_Network][Network][Replication]
";

fn env_forces_capture() -> bool {
    std::env::var("SC_SHARD_CAPTURE").is_ok_and(|v| v == "1" || v == "true")
}

#[test]
fn deaths_observer_stores_live_reports_and_a_replay_marks_file_basis() {
    let tmp = tempfile::tempdir().unwrap();
    let i = gc_insights::open(tmp.path());
    assert!(i.deaths.lock().unwrap().fresh, "no store file yet");
    let mut obs = DeathsObserver::new(Arc::clone(&i.deaths));
    let lines = parsed(&std::fs::read_to_string(fixture()).unwrap());
    let src = "/logs/Game.log";
    // Live, in small batches, as the core sends them.
    for chunk in lines.chunks(7) {
        obs.on_lines(&batch(src, chunk, true, false));
    }
    {
        let sh = i.deaths.lock().unwrap();
        let (total, rows) = sh.store.list(&Query::default());
        assert_eq!(total, 1, "one death in the fixture");
        assert!(sh.version > 0);
        assert!(rows[0].status == "closed" || rows[0].status == "confirmed");
    }

    obs.on_replay_start();
    assert!(i.deaths.lock().unwrap().replaying);
    obs.on_lines(&batch(src, &lines, true, true));
    obs.on_replay_end();
    let sh = i.deaths.lock().unwrap();
    assert!(!sh.replaying);
    let scan = sh.last_scan.clone().unwrap();
    assert_eq!(scan.files, 1);
    assert_eq!(scan.lines, lines.len() as u64);
    assert_eq!(scan.created + scan.updated + scan.skipped, 1);
    assert_eq!(sh.store.list(&Query::default()).0, 1, "same death, same id");
    drop(sh);

    // Persisted: a fresh open sees the report and is no longer fresh.
    let again = gc_insights::open(tmp.path());
    let sh = again.deaths.lock().unwrap();
    assert!(!sh.fresh);
    assert_eq!(sh.store.list(&Query::default()).0, 1);
}

#[test]
fn shard_capture_is_off_by_default_and_stores_nothing() {
    if env_forces_capture() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let i = gc_insights::open(tmp.path());
    let mut obs = ShardsObserver::new(Arc::clone(&i.shards));
    let lines = parsed(SHARD_LINES);
    obs.on_lines(&batch("/logs/Game.log", &lines, true, false));
    let sh = i.shards.lock().unwrap();
    assert!(!sh.enabled);
    assert!(sh.store.is_empty());
    assert!(sh.current.is_none());
    assert!(!tmp
        .path()
        .join("insights")
        .join("shard-capture.jsonl")
        .exists());
}

#[test]
fn shard_capture_once_enabled_records_and_remembers_the_switch() {
    if env_forces_capture() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let i = gc_insights::open(tmp.path());
    i.shards.lock().unwrap().set_enabled(true).unwrap();
    let mut obs = ShardsObserver::new(Arc::clone(&i.shards));
    let lines = parsed(SHARD_LINES);
    obs.on_lines(&batch("/logs/Game.log", &lines, true, false));
    {
        let sh = i.shards.lock().unwrap();
        let sum = sh.store.summary();
        assert_eq!((sum.joins, sum.handoffs, sum.authority), (1, 1, 0));
        let cur = sh.current.as_ref().and_then(|c| c.shard.as_ref()).unwrap();
        assert_eq!(cur.id, "pub_use1b_12660092_010");
    }
    // Replay re-reads the same lines: nothing new.
    obs.on_replay_start();
    obs.on_lines(&batch("/logs/Game.log", &lines, true, true));
    obs.on_replay_end();
    let scan = i.shards.lock().unwrap().last_scan.clone().unwrap();
    assert_eq!((scan.files, scan.added, scan.skipped), (1, 0, 2));

    let again = gc_insights::open(tmp.path());
    let sh = again.shards.lock().unwrap();
    assert!(sh.enabled, "the switch is remembered");
    assert_eq!(sh.store.len(), 2);
    drop(sh);
    again.shards.lock().unwrap().set_enabled(false).unwrap();
    assert!(!gc_insights::open(tmp.path()).shards.lock().unwrap().enabled);
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn start_core(tmp: &Path, observers: Observers) -> Core {
    start_core_with(tmp, observers, &std::fs::read_to_string(fixture()).unwrap())
}

/// A core whose one archive file holds `archive`.
fn start_core_with(tmp: &Path, observers: Observers, archive: &str) -> Core {
    let live_dir = tmp.join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(backups.join("Game Build(0) 00.log"), archive).unwrap();
    std::fs::write(live_dir.join("Game.log"), "").unwrap();
    let cfg = CoreConfig {
        data_dir: tmp.join("data"),
        log_path: Some(live_dir.join("Game.log")),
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
    Core::start_with(cfg, tuning).unwrap()
}

#[test]
fn through_gc_core_an_archived_death_is_stored_and_rescan_replays_it() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("app");
    let i = gc_insights::open(&data);
    let mut observers = Observers::default();
    observers.add(DeathsObserver::new(Arc::clone(&i.deaths)));
    observers.add(ShardsObserver::new(Arc::clone(&i.shards)));
    let core = start_core(tmp.path(), observers);
    let _ = core.api().corpus_sync();
    let deaths = Arc::clone(&i.deaths);
    wait_for("the archived death", || {
        deaths.lock().unwrap().store.list(&Query::default()).0 == 1
    });

    assert!(core.replay("deaths"));
    wait_for("the rescan", || deaths.lock().unwrap().last_scan.is_some());
    let sh = deaths.lock().unwrap();
    let scan = sh.last_scan.clone().unwrap();
    assert!(scan.files >= 1 && scan.lines > 0, "{scan:?}");
    assert_eq!(sh.store.list(&Query::default()).0, 1);
    drop(sh);
    // The shard observer is registered under its own name.
    assert!(core.replay("shards"));
    let shards: Arc<Mutex<_>> = Arc::clone(&i.shards);
    wait_for("the shard rescan", || {
        shards.lock().unwrap().last_scan.is_some()
    });
    core.shutdown();
}

/// Review finding 11: a death still open when the last archive file of a
/// pass ends is finished and saved at that end, not only when another
/// archive file starts (which never happens for the last one), so it is
/// on disk before a crash.
#[test]
fn a_death_open_at_the_end_of_the_last_archive_file_is_saved_there() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("app");
    let i = gc_insights::open(&data);
    let mut observers = Observers::default();
    observers.add(DeathsObserver::new(Arc::clone(&i.deaths)));
    // The log ends while the death is still being gathered (its items
    // being listed): the detector holds it open.
    let text = std::fs::read_to_string(fixture()).unwrap();
    let cut: String = text.lines().take(230).map(|l| format!("{l}\n")).collect();
    let core = start_core_with(tmp.path(), observers, &cut);
    let api = core.api();
    wait_for("the archive pass", || {
        api.monitor(Some(1)).unwrap()["historySync"]["status"] == "done"
    });
    let deaths = Arc::clone(&i.deaths);
    let start = Instant::now();
    while deaths.lock().unwrap().store.reports.is_empty()
        && start.elapsed() < Duration::from_secs(5)
    {
        std::thread::sleep(Duration::from_millis(25));
    }
    // Saved: what a crash now would leave on disk.
    let on_disk = gc_insights::open(&data);
    let sh = on_disk.deaths.lock().unwrap();
    assert_eq!(sh.store.reports.len(), 1, "saved at the end of its file");
    assert_eq!(sh.store.reports[0].status, "confirmed");
    assert_eq!(sh.store.reports[0].closed_by.as_deref(), Some("end-of-log"));
    drop(sh);
    core.shutdown();
}
