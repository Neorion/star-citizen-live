//! Wave 2a gates for gc-core: live tail, archive backfill, restart, monitor
//! shape, rotation and shutdown. Everything runs on temp dirs with the
//! golden fixtures; install-root discovery is off so no real game install
//! is touched.

use gc_core::{Core, CoreConfig, LiveProbe, Tuning};
use gc_model::{BusMessage, Counts, FileCursor, LocalApi, ParsedLine};
use gc_store::{IngestBatch, Store};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const WAIT: Duration = Duration::from_secs(20);

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../golden/fixtures/{name}.log"))
}

fn tuning(batch_lines: usize) -> Tuning {
    Tuning {
        poll_interval: Duration::from_millis(50),
        flush_interval: Duration::from_millis(50),
        batch_lines,
        scan_install_roots: false,
        corpus_cache: Duration::ZERO,
        analytics_cache: Duration::ZERO,
        ..Tuning::default()
    }
}

struct Layout {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    live: PathBuf,
    backups: PathBuf,
    data: PathBuf,
}

fn layout() -> Layout {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("StarCitizen");
    let live_dir = root.join("LIVE");
    let backups = live_dir.join("logbackups");
    fs::create_dir_all(&backups).unwrap();
    Layout {
        root,
        live: live_dir.join("Game.log"),
        backups,
        data: tmp.path().join("data"),
        _tmp: tmp,
    }
}

fn config(l: &Layout, backfill: bool) -> CoreConfig {
    CoreConfig {
        data_dir: l.data.clone(),
        log_path: Some(l.live.clone()),
        utc_offset_minutes: Some(0),
        backfill,
        ..Default::default()
    }
}

fn set_mtime(p: &Path, secs: u64) {
    let f = OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn monitor(api: &Arc<dyn LocalApi>) -> Value {
    api.monitor(Some(300)).unwrap()
}

fn sync_done(api: &Arc<dyn LocalApi>) -> bool {
    monitor(api)["historySync"]["status"] == "done"
}

fn counts(api: &Arc<dyn LocalApi>) -> Counts {
    serde_json::from_value(api.analytics().unwrap()["counts"].clone()).unwrap()
}

/// What a fresh store holds after ingesting the fixtures `files`, one log
/// file each, in order (UTC).
fn reference_counts(files: &[&str]) -> Counts {
    let texts: Vec<String> = files
        .iter()
        .map(|n| fs::read_to_string(fixture(n)).unwrap())
        .collect();
    reference_counts_of(&texts)
}

/// Same, for log files given by content.
fn reference_counts_of(texts: &[String]) -> Counts {
    reference_store(texts, false).counts().unwrap()
}

/// What the store holds while the last of `files` is the live log: its
/// session row waits until it is finished (review finding 6).
fn live_reference_counts(files: &[&str]) -> Counts {
    let texts: Vec<String> = files
        .iter()
        .map(|n| fs::read_to_string(fixture(n)).unwrap())
        .collect();
    live_reference_counts_of(&texts)
}

fn live_reference_counts_of(texts: &[String]) -> Counts {
    reference_store(texts, true).counts().unwrap()
}

/// A fresh store after ingesting `texts`, one log file each, in order (UTC).
/// With `last_live`, the last file's session row is not written yet.
fn reference_store(texts: &[String], last_live: bool) -> Store {
    let mut store = Store::open_in_memory().unwrap();
    for (i, text) in texts.iter().enumerate() {
        let lines: Vec<ParsedLine> = text.lines().filter_map(gc_parse::parse_line).collect();
        let c = FileCursor {
            path: format!("/placeholder/{i}.log"),
            offset: text.len() as u64,
            size: text.len() as u64,
            mtime_ms: 1.0,
        };
        store
            .ingest(&IngestBatch {
                cursor: &c,
                from_offset: 0,
                lines: &lines,
                at_eof: !(last_live && i + 1 == texts.len()),
                utc_offset_minutes: 0,
            })
            .unwrap();
    }
    store
}

fn drain(rx: &Receiver<BusMessage>) -> Vec<BusMessage> {
    rx.try_iter().collect()
}

#[test]
fn live_append_reaches_subscribers_monitor_and_store() {
    let l = layout();
    fs::copy(fixture("sample-missions"), &l.live).unwrap();
    let core = Core::start_with(config(&l, false), tuning(4000)).unwrap();
    let api = core.api();
    let rx = api.subscribe();

    // Seeded from the existing log, then caught up into the store.
    wait_for("seed", || {
        let m = monitor(&api);
        m["status"] == "STARTED" && !m["recent"].as_array().unwrap().is_empty()
    });
    let seeded = live_reference_counts(&["sample-missions"]);
    wait_for("store catch-up", || counts(&api) == seeded);
    let before = monitor(&api)["recent"].as_array().unwrap().len();
    drain(&rx);

    let extra = fs::read_to_string(fixture("sample-combat")).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&l.live)
        .unwrap()
        .write_all(extra.as_bytes())
        .unwrap();

    let mut live = 0;
    let mut history_updated = false;
    let start = Instant::now();
    while (live < extra.lines().count() || !history_updated) && start.elapsed() < WAIT {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(BusMessage::LiveEvent(ev)) => {
                assert!(ev.raw.starts_with('<'));
                live += 1;
            }
            Ok(BusMessage::HistoryUpdated(_)) => history_updated = true,
            _ => {}
        }
    }
    assert_eq!(
        live,
        extra.lines().count(),
        "one LiveEvent per appended line"
    );
    assert!(history_updated, "store batch announced");
    let m = monitor(&api);
    assert!(m["recent"].as_array().unwrap().len() > before);
    assert!(m["counts"]["session"]["kills"].as_u64().unwrap() > 0);
    // One file now holds both fixtures.
    let both = live_reference_counts_of(&[
        fs::read_to_string(fixture("sample-missions")).unwrap() + &extra
    ]);
    wait_for("appended lines stored", || counts(&api) == both);

    // Session collections and the feed see the appended lines too.
    let kills = api.collection("kills").unwrap().unwrap();
    assert!(!kills["data"].as_array().unwrap().is_empty());
    assert!(api.collection("nope").is_none());
    let feed = api.feed(None).unwrap();
    assert_eq!(feed["type"], "LiveFeed");
    assert!(!feed["items"].as_array().unwrap().is_empty());
    core.shutdown();
}

/// DECISIONS.md open item 13: a live catch-up that ends early is retried
/// on a timer (no new lines needed), stops once caught up, gives up after
/// its bounded attempts, and new lines start a new round.
#[test]
fn early_ended_live_catch_up_is_retried() {
    let l = layout();
    fs::copy(fixture("sample-missions"), &l.live).unwrap();
    let probe = Arc::new(LiveProbe::default());
    probe.fail_next.store(3, SeqCst);
    let t = Tuning {
        live_retry_first: Duration::from_millis(20),
        live_retry_cap: Duration::from_millis(80),
        live_retry_attempts: 4,
        live_probe: Some(Arc::clone(&probe)),
        ..tuning(4000)
    };
    let core = Core::start_with(config(&l, false), t).unwrap();
    let api = core.api();

    // The first three catch-ups fail; nothing is appended, yet the store
    // catches up through the retries.
    let seeded = live_reference_counts(&["sample-missions"]);
    wait_for("store catch-up by retry", || counts(&api) == seeded);
    assert_eq!(probe.fail_next.load(SeqCst), 0);
    assert!(probe.runs.load(SeqCst) >= 4, "three failures and a success");

    // Caught up: no timer keeps running.
    let settled = |what: &str| {
        let mut last = probe.runs.load(SeqCst);
        wait_for(what, || {
            std::thread::sleep(Duration::from_millis(400));
            let now = probe.runs.load(SeqCst);
            let quiet = now == last;
            last = now;
            quiet
        });
        last
    };
    let idle = settled("idle worker");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(probe.runs.load(SeqCst), idle, "no retries once caught up");

    // A failure that outlasts the attempts: the worker gives up (bounded)
    // and says so; history stays behind.
    probe.fail_next.store(1000, SeqCst);
    let extra = fs::read_to_string(fixture("sample-combat")).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&l.live)
        .unwrap()
        .write_all(extra.as_bytes())
        .unwrap();
    wait_for("retries to start", || probe.runs.load(SeqCst) > idle);
    let gave_up = settled("the worker to give up");
    assert!(
        gave_up - idle >= 5,
        "one try plus four retries: {}",
        gave_up - idle
    );
    assert_eq!(counts(&api), seeded, "still behind");
    let err = monitor(&api)["historySync"]["error"].clone();
    assert!(
        err.as_str().unwrap_or("").contains("waiting for new lines"),
        "{err}"
    );

    // New lines start a new round, which now succeeds.
    probe.fail_next.store(0, SeqCst);
    let more = fs::read_to_string(fixture("sample-quantum-crime")).unwrap();
    OpenOptions::new()
        .append(true)
        .open(&l.live)
        .unwrap()
        .write_all(more.as_bytes())
        .unwrap();
    let all = live_reference_counts_of(&[fs::read_to_string(fixture("sample-missions")).unwrap()
        + &extra
        + &more]);
    wait_for("catch-up after new lines", || counts(&api) == all);
    core.shutdown();
}

/// Four archived logs beside an empty live log, read oldest first in small
/// batches; then a restart resumes from the cursors.
#[test]
fn backfill_matches_golden_counts_and_restart_resumes() {
    let l = layout();
    File::create(&l.live).unwrap();
    let names = [
        "sample-audit",
        "sample-missions",
        "sample-quantum-crime",
        "death-fatal-collision-pilot",
    ];
    for (i, n) in names.iter().enumerate() {
        let dst = l.backups.join(format!("Game Build(0) 0{i}.log"));
        fs::copy(fixture(n), &dst).unwrap();
        set_mtime(&dst, 1_700_000_000 + i as u64 * 60);
    }
    // The reference store reproduces each golden history on its own.
    for n in names {
        let doc: Value = serde_json::from_str(
            &fs::read_to_string(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../golden/expected/{n}.history.json")),
            )
            .unwrap(),
        )
        .unwrap();
        let golden: Counts = serde_json::from_value(doc["counts"].clone()).unwrap();
        assert_eq!(reference_counts(&[n]), golden, "{n}");
    }
    let expected = reference_counts(&names);
    assert!(expected.sessions >= 2 && expected.missions > 0);

    let core = Core::start_with(config(&l, true), tuning(7)).unwrap();
    let api = core.api();
    let rx = api.subscribe();
    wait_for("backfill", || sync_done(&api));
    assert_eq!(counts(&api), expected);
    let progress: Vec<(u32, u32)> = drain(&rx)
        .into_iter()
        .filter_map(|m| match m {
            BusMessage::ArchiveProgress { done, total } => Some((done, total)),
            _ => None,
        })
        .collect();
    assert_eq!(progress.last(), Some(&(4, 4)), "progress ends at total");
    let corpus = api.corpus().unwrap();
    assert_eq!(corpus["type"], "LogCorpus");
    assert_eq!(corpus["fileCount"], 5, "live log + 4 backups");
    assert_eq!(corpus["pendingFiles"], 0);
    let lines = corpus["historyCounts"]["lines"].clone();
    core.shutdown();

    // Restart: nothing new to read, so no rows and no extra lines.
    let t = Instant::now();
    let core = Core::start_with(config(&l, true), tuning(7)).unwrap();
    let api = core.api();
    wait_for("resume", || sync_done(&api));
    assert!(t.elapsed() < Duration::from_secs(5), "resume is fast");
    assert_eq!(counts(&api), expected);
    assert_eq!(api.corpus().unwrap()["historyCounts"]["lines"], lines);
    core.shutdown();
}

/// The live log rotates into logbackups while running and again between
/// runs; neither copy is counted twice.
#[test]
fn rotated_live_log_is_not_counted_twice() {
    let l = layout();
    fs::copy(fixture("sample-audit"), &l.live).unwrap();
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("first log", || {
        sync_done(&api) && counts(&api) == live_reference_counts(&["sample-audit"])
    });

    // Rotate while running: the game moves Game.log aside and starts anew.
    fs::rename(&l.live, l.backups.join("Game Build(1) 01.log")).unwrap();
    fs::copy(fixture("sample-missions"), &l.live).unwrap();
    let two = live_reference_counts(&["sample-audit", "sample-missions"]);
    wait_for("rotation while running", || counts(&api) == two);
    core.shutdown();

    // Rotate while stopped.
    fs::rename(&l.live, l.backups.join("Game Build(2) 02.log")).unwrap();
    fs::copy(fixture("sample-quantum-crime"), &l.live).unwrap();
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    let three = live_reference_counts(&["sample-audit", "sample-missions", "sample-quantum-crime"]);
    wait_for("rotation between runs", || {
        sync_done(&api) && counts(&api) == three
    });
    // A full re-scan finds nothing new either.
    let r = api.corpus_sync().unwrap();
    assert_eq!(r["type"], "LogCorpusSync");
    assert_eq!(r["result"]["changed"], false);
    assert_eq!(counts(&api), three);
    // Every line was read exactly once (record ids would hide a double read
    // from the counts, the line total does not).
    let total: usize = ["sample-audit", "sample-missions", "sample-quantum-crime"]
        .iter()
        .map(|n| fs::read_to_string(fixture(n)).unwrap().lines().count())
        .sum();
    let corpus = r["corpus"].clone();
    assert_eq!(corpus["historyCounts"]["lines"], total as u64);
    assert_eq!(corpus["pendingFiles"], 0);
    core.shutdown();
}

fn assert_kind(v: &Value, key: &str, kind: &str) {
    let x = v.get(key).unwrap_or_else(|| panic!("missing key {key}"));
    let ok = match kind {
        "string" => x.is_string(),
        "string|null" => x.is_string() || x.is_null(),
        "object" => x.is_object(),
        "array" => x.is_array(),
        "number" => x.is_u64(),
        "bool" => x.is_boolean(),
        _ => unreachable!(),
    };
    assert!(ok, "{key}: expected {kind}, got {x}");
}

#[test]
fn monitor_has_every_documented_key() {
    let l = layout();
    fs::copy(fixture("sample-missions"), &l.live).unwrap();
    let core = Core::start_with(config(&l, false), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("seed", || monitor(&api)["status"] == "STARTED");
    let m = monitor(&api);
    for (k, t) in [
        ("status", "string"),
        ("startedAt", "string|null"),
        ("now", "string"),
        ("loginfo", "object"),
        ("reparse", "object"),
        ("corpus", "object"),
        ("historySync", "object"),
        ("channel", "string|null"),
        ("session", "object"),
        ("sessions", "array"),
        ("missions", "array"),
        ("missionStats", "object"),
        ("kills", "array"),
        ("deaths", "array"),
        ("feed", "object"),
        ("sharing", "object"),
        ("counts", "object"),
        ("recent", "array"),
        ("flagged", "array"),
    ] {
        assert_kind(&m, k, t);
    }
    assert_eq!(m["channel"], "LIVE");
    for (k, t) in [
        ("path", "string|null"),
        ("channel", "string|null"),
        ("exists", "bool"),
        ("size", "number"),
        ("mtime", "string|null"),
    ] {
        assert_kind(&m["loginfo"], k, t);
    }
    assert_eq!(m["reparse"], serde_json::json!({ "status": "idle" }));
    for k in ["files", "fileIndex", "lines"] {
        assert_kind(&m["historySync"], k, "number");
    }
    for k in [
        "accepted",
        "completed",
        "abandoned",
        "failed",
        "deactivated",
        "active",
    ] {
        assert_kind(&m["missionStats"], k, "number");
    }
    for k in ["items", "categories", "sources"] {
        assert_kind(&m["feed"], k, "array");
    }
    assert_eq!(m["feed"]["categories"].as_array().unwrap().len(), 9);
    for k in ["logs", "logsActive", "offline"] {
        assert_kind(&m["sharing"], k, "bool");
    }
    assert!(m["sharing"]["logsTargets"].is_null());
    for k in [
        "missions",
        "deaths",
        "players",
        "sessions",
        "completed",
        "abandoned",
        "failed",
        "activities",
        "kills",
        "incaps",
        "vehicles",
        "logins",
        "missionlog",
        "notifications",
        "combat",
        "logs",
        "flagged",
    ] {
        assert_kind(&m["counts"], k, "number");
    }
    for k in [
        "activities",
        "players",
        "logins",
        "vehicles",
        "kills",
        "incaps",
        "deaths",
        "missionlog",
        "missions",
        "notifications",
        "combat",
        "logs",
        "flagged",
    ] {
        assert_kind(&m["counts"]["session"], k, "number");
    }
    let row = &m["recent"][0];
    for (k, t) in [
        ("seq", "number"),
        ("kind", "string"),
        ("verified", "bool"),
        ("recognized", "bool"),
        ("raw", "string"),
    ] {
        assert_kind(row, k, t);
    }
    let g = &m["missions"][0];
    for k in ["id", "type", "objectives", "notifications", "status"] {
        assert!(g.get(k).is_some(), "mission group key {k}");
    }
    for k in [
        "type",
        "fileCount",
        "files",
        "historyCounts",
        "importedDirs",
    ] {
        assert!(m["corpus"].get(k).is_some(), "corpus key {k}");
    }

    // Other routes answer in their JS shapes.
    let s = api.status().unwrap();
    assert_eq!(s["type"], "StarCitizen");
    assert_kind(&s["data"], "missionStats", "object");
    let rules = api.rules().unwrap();
    assert_eq!(rules["data"][0]["id"], "rule-0");
    assert_kind(&rules["data"][0], "pattern", "string");
    assert_eq!(api.mission_groups().unwrap()["type"], "Collection");
    assert_eq!(api.combat().unwrap()["type"], "Collection");
    let a = api.analytics().unwrap();
    assert_eq!(a["type"], "Analytics");
    assert_kind(&a, "missions", "array");
    let tree = api.activity_tree().unwrap();
    assert_eq!(tree["type"], "GroupActivityTree");
    assert_eq!(
        tree["leafCount"].as_u64().unwrap() as usize,
        tree["digests"].as_array().unwrap().len()
    );
    let info = api.log_info().unwrap();
    assert_eq!(info["data"]["exists"], true);
    let size = info["data"]["size"].as_u64().unwrap();
    let slice = api.log_slice(None, Some(10)).unwrap();
    assert_eq!(slice["data"]["end"], size);
    assert_eq!(slice["data"]["start"], size.saturating_sub(1024));
    let head = api.log_slice(Some(0), Some(2048)).unwrap();
    assert!(head["data"]["text"].as_str().unwrap().starts_with('<'));

    let started = api.reparse_start().unwrap();
    assert_eq!(started["type"], "Reparse");
    wait_for("reparse", || {
        api.reparse_status().unwrap()["data"]["status"] == "done"
    });
    let job = api.reparse_status().unwrap()["data"].clone();
    assert_eq!(job["files"], 1);
    assert!(job["entries"].as_u64().unwrap() > 0);
    assert_eq!(job["digest"].as_str().unwrap().len(), 64);

    let bad = api.corpus_import(&serde_json::json!({})).unwrap_err();
    assert_eq!(bad.status, 400);
    core.shutdown();
}

#[test]
fn fs_list_stays_inside_allowed_roots() {
    let l = layout();
    fs::copy(fixture("sample-audit"), &l.live).unwrap();
    let core = Core::start_with(config(&l, false), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("start", || monitor(&api)["status"] == "STARTED");

    // The install base above the channel folder is allowed.
    let ok = api.fs_list(&l.root.to_string_lossy()).unwrap();
    assert!(ok["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["name"] == "LIVE"));

    // The file-system root is not (unless home is the root, never in CI).
    let fs_root = l.root.ancestors().last().unwrap().to_path_buf();
    // Same rule as gc-core: HOME, else USERPROFILE (Windows).
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
        .map(PathBuf::from);
    if home.as_deref() != Some(fs_root.as_path()) {
        let err = api.fs_list(&fs_root.to_string_lossy()).unwrap_err();
        assert_eq!(err.status, 403);
    }
    // `..` cannot climb out of an allowed folder.
    // Compare real paths: Windows runners give temp folders as 8.3 short
    // names (`RUNNER~1`) while home is the long name.
    let real = |p: &std::path::Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let tmp_root = real(l.root.parent().unwrap());
    let inside_home = home.as_ref().is_some_and(|h| tmp_root.starts_with(real(h)));
    if !inside_home {
        let sneaky = l.root.join("..");
        let err = api.fs_list(&sneaky.to_string_lossy()).unwrap_err();
        assert_eq!(err.status, 403);
    }
    core.shutdown();
}

#[test]
fn shutdown_is_clean_and_quick() {
    let l = layout();
    fs::copy(fixture("death-fatal-collision-pilot"), &l.live).unwrap();
    let core = Core::start_with(config(&l, true), tuning(50)).unwrap();
    let api = core.api();
    // Stop mid-flight, while the store is still being caught up.
    std::thread::sleep(Duration::from_millis(30));
    let t = Instant::now();
    core.shutdown();
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "took {:?}",
        t.elapsed()
    );
    assert_eq!(api.monitor(None).unwrap_err().status, 503);

    // The database is consistent and the next run finishes the job.
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    // The first run may have stored the live session on its way out
    // (review finding 6), if it had read the login by then.
    let want = live_reference_counts(&["death-fatal-collision-pilot"]);
    let caught_up =
        |c: Counts| c == want || c == reference_counts(&["death-fatal-collision-pilot"]);
    let start = Instant::now();
    while !caught_up(counts(&api)) {
        if start.elapsed() >= WAIT {
            // DECISIONS.md open item 13: this timed out once on macOS CI
            // and has not been reproduced. Say which part fell behind.
            panic!("{}", restart_report(&api, &l, &want));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    core.shutdown();
    // Closing stored the live session, once.
    let stored = Store::open(l.data.join(gc_core::DB_FILE))
        .unwrap()
        .counts()
        .unwrap();
    assert_eq!(stored, reference_counts(&["death-fatal-collision-pilot"]));
}

/// Why the restarted engine has not reached `want`: the published counts,
/// what the database itself holds (stale publish vs. store behind), the
/// archive pass and its last error, and the live file's cursor. No paths.
fn restart_report(api: &Arc<dyn LocalApi>, l: &Layout, want: &Counts) -> String {
    let stored = Store::open(l.data.join(gc_core::DB_FILE))
        .and_then(|s| s.counts())
        .map(|c| format!("{c:?}"))
        .unwrap_or_else(|e| format!("unreadable: {e}"));
    let sync = monitor(api)["historySync"].clone();
    let files: Vec<Value> = api.corpus().unwrap()["files"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|f| {
            serde_json::json!({
                "role": f["role"], "size": f["size"], "cursorSize": f["cursorSize"],
                "synced": f["synced"], "pending": f["pending"],
            })
        })
        .collect();
    format!(
        "timed out waiting for finish after restart\n published: {:?}\n stored:    {stored}\n want:      {want:?}\n historySync: {sync}\n files: {}",
        counts(api),
        Value::Array(files)
    )
}

// ---------------------------------------------------------------------------
// Review 2026-12-03: rotated-log settling, bookkeeping and live sessions.

/// One log line at second `i` of 2026-06-18 (UTC) that every parser pass
/// counts as a line and a heat cell, and that adds no record.
fn filler_line(i: u64) -> String {
    let (h, m, s) = ((i / 3600) % 24, (i / 60) % 60, i % 60);
    format!("<2026-06-18T{h:02}:{m:02}:{s:02}.000Z> [Notice] <SomeUnrecognizedThing> filler {i} [Team_X][Y]\n")
}

fn fillers(from: u64, n: u64) -> String {
    (from..from + n).map(filler_line).collect()
}

/// The login line of the placeholder pilot, at second `i` of 2026-06-18.
fn login_line(i: u64, handle: &str) -> String {
    let (h, m, s) = ((i / 3600) % 24, (i / 60) % 60, i % 60);
    format!("<2026-06-18T{h:02}:{m:02}:{s:02}.000Z> [Notice] <Legacy login response> [CIG-net] User Login Success - Handle[{handle}] - Time[182954069] [Team_GameServices][Login]\n")
}

fn append(p: &Path, text: &str) {
    OpenOptions::new()
        .append(true)
        .open(p)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn lines_stored(api: &Arc<dyn LocalApi>) -> u64 {
    api.corpus().unwrap()["historyCounts"]["lines"]
        .as_u64()
        .unwrap_or(0)
}

/// Heat total and session rows straight from the database (core stopped).
fn stored_heat_and_sessions(l: &Layout) -> (u64, Vec<(String, Option<String>)>) {
    let h = Store::open(l.data.join(gc_core::DB_FILE))
        .unwrap()
        .export_history()
        .unwrap();
    (
        h.heat.values().sum(),
        h.sessions.into_iter().map(|s| (s.player, s.ts)).collect(),
    )
}

/// The review's scenario for finding 1: a 2-line log is stored, 2,350
/// lines are written while the app is closed, then the game starts and
/// moves the log into logbackups. Returns the total line count.
fn rotated_while_closed(l: &Layout) -> u64 {
    fs::write(&l.live, login_line(0, "TestPilot") + &filler_line(1)).unwrap();
    let core = Core::start_with(config(l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("first two lines", || {
        sync_done(&api) && lines_stored(&api) == 2
    });
    core.shutdown();
    append(&l.live, &fillers(2, 2350));
    fs::rename(&l.live, l.backups.join("Game Build(1) 01.log")).unwrap();
    // The new log starts with a different first (header) line.
    fs::write(&l.live, fillers(40_000, 2)).unwrap();
    2 + 2350 + 2
}

/// Review finding 1: the app is closed while it settles a log the game
/// just moved into logbackups. The next start must finish that log; before
/// the fix it was marked fully read and the rest was never stored.
#[test]
fn closing_while_settling_a_rotated_log_loses_nothing() {
    let l = layout();
    let total = rotated_while_closed(&l);

    // Close the app after 5 batches of 50 lines of the moved log.
    let probe = Arc::new(LiveProbe::default());
    probe.stop_after_batches.store(5, SeqCst);
    let t = Tuning {
        live_probe: Some(Arc::clone(&probe)),
        ..tuning(50)
    };
    let core = Core::start_with(config(&l, true), t).unwrap();
    wait_for("the app to close mid-settle", || probe.halted.load(SeqCst));
    core.shutdown();

    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("archive pass", || sync_done(&api));
    assert_eq!(lines_stored(&api), total, "every line stored once");
    core.shutdown();
    let (heat, _) = stored_heat_and_sessions(&l);
    assert_eq!(heat, total, "heat counts every line once");
}

/// Review finding 1 and DECISIONS.md open item 13: a database write fails
/// while the moved log is settled. The live catch-up retry finishes it
/// without a restart or new lines.
#[test]
fn failed_write_while_settling_a_rotated_log_is_retried() {
    let l = layout();
    let total = rotated_while_closed(&l);

    let probe = Arc::new(LiveProbe::default());
    probe.fail_settle_batch.store(3, SeqCst);
    let t = Tuning {
        live_retry_first: Duration::from_millis(20),
        live_retry_cap: Duration::from_millis(80),
        live_probe: Some(Arc::clone(&probe)),
        ..tuning(50)
    };
    let core = Core::start_with(config(&l, true), t).unwrap();
    let api = core.api();
    wait_for("archive pass", || sync_done(&api));
    let start = Instant::now();
    while lines_stored(&api) != total && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(probe.fail_settle_batch.load(SeqCst), 0, "failure injected");
    assert_eq!(lines_stored(&api), total, "every line stored once");
    core.shutdown();
    let (heat, _) = stored_heat_and_sessions(&l);
    assert_eq!(heat, total, "heat counts every line once");
}

/// Found with review finding 1: a stop between two batches of an archive
/// file resumes at the last stored line. The reader splits 64 KiB at a
/// time, and the stored cursor used to include lines it still held.
#[test]
fn closing_mid_archive_file_loses_nothing() {
    let l = layout();
    File::create(&l.live).unwrap();
    fs::write(l.backups.join("Game Build(0) 00.log"), fillers(0, 2350)).unwrap();
    let probe = Arc::new(LiveProbe::default());
    probe.stop_after_batches.store(5, SeqCst);
    let t = Tuning {
        live_probe: Some(Arc::clone(&probe)),
        ..tuning(50)
    };
    let core = Core::start_with(config(&l, true), t).unwrap();
    wait_for("the app to close mid-file", || probe.halted.load(SeqCst));
    core.shutdown();

    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("archive pass", || sync_done(&api));
    assert_eq!(lines_stored(&api), 2350, "every line stored once");
    core.shutdown();
}

/// Lines and heat total a fresh store holds after ingesting `texts`, one log
/// file each (UTC).
fn reference_lines_and_heat(texts: &[String]) -> (u64, u64) {
    let mut store = Store::open_in_memory().unwrap();
    for (i, text) in texts.iter().enumerate() {
        let lines: Vec<ParsedLine> = text.lines().filter_map(gc_parse::parse_line).collect();
        let c = FileCursor {
            path: format!("/placeholder/{i}.log"),
            offset: text.len() as u64,
            size: text.len() as u64,
            mtime_ms: 1.0,
        };
        store
            .ingest(&IngestBatch {
                cursor: &c,
                from_offset: 0,
                lines: &lines,
                at_eof: true,
                utc_offset_minutes: 0,
            })
            .unwrap();
    }
    let heat = store.export_history().unwrap().heat.values().sum();
    (store.meta().unwrap().lines, heat)
}

/// Replace the live log the way the game does: move it into logbackups,
/// then put the new file in place in one step.
fn rotate(l: &Layout, backup_name: &str, new_text: &str) {
    fs::rename(&l.live, l.backups.join(backup_name)).unwrap();
    let tmp = l.live.with_extension("new");
    fs::write(&tmp, new_text).unwrap();
    fs::rename(&tmp, &l.live).unwrap();
}

fn text(name: &str) -> String {
    fs::read_to_string(fixture(name)).unwrap()
}

/// Review finding 5 (i): the list of moved logs already read lived in
/// `live-log.json`; losing that file re-read them and counted heat, lines
/// and sessions twice. It is now kept in the database.
#[test]
fn losing_the_live_log_file_does_not_double_count() {
    let l = layout();
    fs::write(&l.live, text("sample-audit")).unwrap();
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("first log", || sync_done(&api) && lines_stored(&api) > 0);
    rotate(&l, "Game Build(1) 01.log", &text("sample-missions"));
    let (lines, heat) = reference_lines_and_heat(&[text("sample-audit"), text("sample-missions")]);
    wait_for("rotation", || lines_stored(&api) == lines);
    core.shutdown();
    let before = stored_heat_and_sessions(&l);
    assert_eq!(before.0, heat);

    let _ = fs::remove_file(l.data.join("live-log.json"));
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("archive pass", || sync_done(&api));
    assert_eq!(lines_stored(&api), lines, "no log read twice");
    core.shutdown();
    assert_eq!(stored_heat_and_sessions(&l), before, "heat and sessions");
}

/// Review finding 5 (ii): the app is killed after the new log's first
/// batch is stored but before anything else is written. The new log's
/// identity is saved with that batch, so the next start does not take it
/// for another replacement and read it again.
#[test]
fn a_kill_after_the_new_logs_first_batch_does_not_double_count() {
    let l = layout();
    fs::write(&l.live, text("sample-audit")).unwrap();
    let probe = Arc::new(LiveProbe::default());
    let t = Tuning {
        live_probe: Some(Arc::clone(&probe)),
        ..tuning(4000)
    };
    let core = Core::start_with(config(&l, false), t).unwrap();
    let api = core.api();
    let (a, _) = reference_lines_and_heat(&[text("sample-audit")]);
    wait_for("first log", || lines_stored(&api) == a);
    // Batch 1 settles the moved log, batch 2 is the new log's first.
    probe.kill_after_batches.store(2, SeqCst);
    rotate(&l, "Game Build(1) 01.log", &text("sample-missions"));
    wait_for("the kill", || probe.halted.load(SeqCst));
    core.shutdown();

    append(&l.live, &text("sample-quantum-crime"));
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("archive pass", || sync_done(&api));
    let (lines, heat) = reference_lines_and_heat(&[
        text("sample-audit"),
        text("sample-missions") + &text("sample-quantum-crime"),
    ]);
    assert_eq!(lines_stored(&api), lines, "no line read twice");
    core.shutdown();
    assert_eq!(stored_heat_and_sessions(&l).0, heat, "heat counted once");
}

/// Review finding 5: an install that kept its bookkeeping in
/// `live-log.json` is moved into the database once. The file says the
/// moved log was already read through the live cursor; the archive pass
/// must not read it again.
#[test]
fn an_old_live_log_file_is_imported_once() {
    let l = layout();
    let (a, b) = (text("sample-audit"), text("sample-missions"));
    let moved = l.backups.join("Game Build(1) 01.log");
    fs::write(&moved, &a).unwrap();
    fs::write(&l.live, &b).unwrap();
    let live_key = gc_tail::canonical_key(&l.live);
    let moved_key = gc_tail::canonical_key(&moved);
    let (ms, ls) = (
        gc_tail::stat(&moved).unwrap(),
        gc_tail::stat(&l.live).unwrap(),
    );

    // What an earlier version left: both logs stored under the live cursor,
    // and its bookkeeping in live-log.json.
    fs::create_dir_all(&l.data).unwrap();
    {
        let mut store = Store::open(l.data.join(gc_core::DB_FILE)).unwrap();
        for (t, st) in [(&a, ms), (&b, ls)] {
            let lines: Vec<ParsedLine> = t.lines().filter_map(gc_parse::parse_line).collect();
            let c = FileCursor {
                path: live_key.clone(),
                offset: t.len() as u64,
                size: st.size,
                mtime_ms: st.mtime_ms,
            };
            store
                .ingest(&IngestBatch {
                    cursor: &c,
                    from_offset: 0,
                    lines: &lines,
                    at_eof: true,
                    utc_offset_minutes: 0,
                })
                .unwrap();
        }
    }
    let id = ls
        .id
        .map(|gc_tail::FileId(x, y)| serde_json::json!([x.to_string(), y.to_string()]));
    let ledger = serde_json::json!({
        "live": { "path": live_key, "id": id, "header": b.lines().next() },
        "covered": { moved_key: { "size": ms.size, "mtimeMs": ms.mtime_ms } },
    });
    let file = l.data.join("live-log.json");
    fs::write(&file, ledger.to_string()).unwrap();

    let (lines, heat) = reference_lines_and_heat(&[a.clone(), b.clone()]);
    for run in 0..2 {
        let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
        let api = core.api();
        wait_for("archive pass", || sync_done(&api));
        assert_eq!(lines_stored(&api), lines, "run {run}: no log read twice");
        core.shutdown();
        assert_eq!(stored_heat_and_sessions(&l).0, heat, "run {run}: heat");
        assert!(!file.exists(), "run {run}: the old file is retired");
        assert!(l.data.join("live-log.json.imported").exists());
    }
}

/// The `Log started on` header line at second `i` of 2026-06-18.
fn log_started(i: u64) -> String {
    let (h, m, s) = ((i / 3600) % 24, (i / 60) % 60, i % 60);
    format!("<2026-06-18T{h:02}:{m:02}:{s:02}.000Z> Log started on Thu Jun 18 {h:02}:{m:02}:{s:02} 2026\n")
}

fn ts(i: u64) -> Option<String> {
    let (h, m, s) = ((i / 3600) % 24, (i / 60) % 60, i % 60);
    Some(format!("2026-06-18T{h:02}:{m:02}:{s:02}.000Z"))
}

/// Review finding 6: with the app already running when the game starts,
/// the new log's session row was stored at the first catch-up, before the
/// login line, under pilot "unknown". It is now stored when the log is
/// finished (moved into logbackups and settled), under its pilot.
#[test]
fn a_session_started_while_running_is_stored_under_its_pilot() {
    let l = layout();
    fs::write(
        &l.live,
        log_started(0) + &login_line(1, "TestPilot") + &fillers(2, 3),
    )
    .unwrap();
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("first log", || sync_done(&api) && lines_stored(&api) == 5);

    // The game starts: the new log holds only its first lines, and the
    // store catches up with them before the login arrives.
    rotate(
        &l,
        "Game Build(1) 01.log",
        &(log_started(100) + &filler_line(101)),
    );
    wait_for("header lines stored", || lines_stored(&api) == 7);
    append(
        &l.live,
        &(login_line(102, "TestPilotTwo") + &fillers(103, 3)),
    );
    wait_for("login stored", || lines_stored(&api) == 11);

    // The game starts again: that log is moved and finished.
    rotate(
        &l,
        "Game Build(2) 02.log",
        &(log_started(200) + &filler_line(201)),
    );
    wait_for("second rotation", || lines_stored(&api) == 13);
    core.shutdown();

    let (_, sessions) = stored_heat_and_sessions(&l);
    assert_eq!(
        sessions,
        [
            ("TestPilot".to_string(), ts(0)),
            ("TestPilotTwo".to_string(), ts(100)),
        ],
        "no session under \"unknown\"; the live log without a login has none yet"
    );
}

/// Review finding 6: closing the app stores the live log's session row
/// when its pilot is known, so it does not wait for the next game start,
/// and the restarted app does not store it again.
#[test]
fn closing_the_app_stores_the_live_session_once_its_pilot_is_known() {
    let l = layout();
    fs::write(&l.live, log_started(0) + &filler_line(1)).unwrap();
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("header lines", || {
        sync_done(&api) && lines_stored(&api) == 2
    });
    append(&l.live, &(login_line(2, "Outlaw-Joe") + &fillers(3, 2)));
    wait_for("login stored", || lines_stored(&api) == 5);
    core.shutdown();
    let (_, sessions) = stored_heat_and_sessions(&l);
    assert_eq!(sessions, [("Outlaw-Joe".to_string(), ts(0))]);

    // The game keeps writing; the next run and a later move change nothing.
    append(&l.live, &fillers(5, 2));
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("more lines", || sync_done(&api) && lines_stored(&api) == 7);
    rotate(&l, "Game Build(1) 01.log", &log_started(100));
    wait_for("rotation", || lines_stored(&api) == 8);
    core.shutdown();
    let (_, sessions) = stored_heat_and_sessions(&l);
    assert_eq!(sessions, [("Outlaw-Joe".to_string(), ts(0))]);
}

/// Review finding 10: another channel's Game.log (here PTU), which the
/// archive pass reads but the app does not follow, moves into its own
/// logbackups between runs. The moved copy is not read again in full: only
/// the lines written after the last scan are added, then the new file.
#[test]
fn another_channels_rotated_log_is_not_counted_twice() {
    let l = layout();
    File::create(&l.live).unwrap();
    let ptu = l.root.join("PTU");
    let ptu_backups = ptu.join("logbackups");
    fs::create_dir_all(&ptu_backups).unwrap();
    let ptu_log = ptu.join("Game.log");
    fs::write(&ptu_log, fillers(0, 100)).unwrap();
    let cfg = || CoreConfig {
        corpus_dirs: vec![ptu.clone()],
        ..config(&l, true)
    };
    let core = Core::start_with(cfg(), tuning(40)).unwrap();
    let api = core.api();
    wait_for("the PTU log", || {
        sync_done(&api) && lines_stored(&api) == 100
    });
    core.shutdown();

    // The PTU game writes more, then its next launch moves the log aside
    // and starts a new one (with a different first line).
    append(&ptu_log, &fillers(100, 50));
    set_mtime(&ptu_log, 1_000_000);
    fs::rename(&ptu_log, ptu_backups.join("Game Build(1) 01.log")).unwrap();
    fs::write(&ptu_log, fillers(10_000, 30)).unwrap();
    set_mtime(&ptu_log, 2_000_000);

    let core = Core::start_with(cfg(), tuning(40)).unwrap();
    let api = core.api();
    wait_for("archive pass", || sync_done(&api));
    assert_eq!(lines_stored(&api), 180, "every PTU line stored once");
    let r = api.corpus_sync().unwrap();
    assert_eq!(r["result"]["changed"], false, "a re-scan adds nothing");
    assert_eq!(lines_stored(&api), 180);
    core.shutdown();
    assert_eq!(stored_heat_and_sessions(&l).0, 180, "heat counted once");

    // A restart does not read the moved copy either.
    let core = Core::start_with(cfg(), tuning(40)).unwrap();
    let api = core.api();
    wait_for("archive pass", || sync_done(&api));
    assert_eq!(lines_stored(&api), 180);
    core.shutdown();
}

/// Review finding 12: the Electron app's `history.json` (in its own data
/// folder) is imported only when the core is told to, which the app does
/// only after the player's yes; once; and its files are left as they are.
#[test]
fn an_electron_history_is_imported_once_and_only_when_asked() {
    let l = layout();
    fs::write(&l.live, fillers(0, 20)).unwrap();
    // The Electron app's history: the missions fixture, read there.
    let mut electron = Store::open_in_memory().unwrap();
    let lines: Vec<ParsedLine> = text("sample-missions")
        .lines()
        .filter_map(gc_parse::parse_line)
        .collect();
    let c = FileCursor {
        path: "/placeholder/electron/Game.log".into(),
        offset: 1,
        size: 1,
        mtime_ms: 1.0,
    };
    electron
        .ingest(&IngestBatch {
            cursor: &c,
            from_offset: 0,
            lines: &lines,
            at_eof: true,
            utc_offset_minutes: 0,
        })
        .unwrap();
    let want = electron.counts().unwrap();
    assert!(want.missions > 0);
    let edir = l
        .root
        .join("electron-userdata")
        .join("stores")
        .join("gooncitizen");
    fs::create_dir_all(&edir).unwrap();
    let history = serde_json::to_string(&electron.export_history().unwrap()).unwrap();
    fs::write(edir.join("history.json"), &history).unwrap();

    // Not asked: nothing imported.
    let core = Core::start_with(config(&l, true), tuning(4000)).unwrap();
    let api = core.api();
    wait_for("archive pass", || {
        sync_done(&api) && lines_stored(&api) == 20
    });
    assert_eq!(counts(&api).missions, 0);
    assert!(core.electron_import().is_none());
    core.shutdown();

    // Asked: imported in place of what the logs gave; the logs are read
    // again on top (fillers add no records).
    let asked = || CoreConfig {
        electron_history: Some(edir.clone()),
        ..config(&l, true)
    };
    let core = Core::start_with(asked(), tuning(4000)).unwrap();
    let api = core.api();
    assert!(
        matches!(core.electron_import(), Some(gc_core::ElectronImport::Imported { rows }) if *rows > 0),
        "{:?}",
        core.electron_import()
    );
    wait_for("archive pass", || sync_done(&api));
    assert_eq!(counts(&api).missions, want.missions);
    core.shutdown();
    assert_eq!(
        fs::read_to_string(edir.join("history.json")).unwrap(),
        history,
        "the Electron app's file is left as it is"
    );

    // Once: a later start with the same request changes nothing.
    let core = Core::start_with(asked(), tuning(4000)).unwrap();
    let api = core.api();
    assert_eq!(
        core.electron_import(),
        Some(&gc_core::ElectronImport::AlreadyDone)
    );
    wait_for("archive pass", || sync_done(&api));
    assert_eq!(counts(&api).missions, want.missions);
    core.shutdown();
}

#[test]
fn session_context_is_the_newest_who_ship_and_place_of_this_launch() {
    let l = layout();
    let started =
        |d: &str| format!("<2026-06-{d}T08:00:00.000Z> Log started on Mon Jun {d} 2026\n");
    let select = |t: &str, to: &str| {
        format!(
            "<2026-06-17T{t}.000Z> [Notice] <Player Selected Quantum Target - Local> \
             AEGS_Avenger_1[123]|CSCItemNavigation::OnPlayerSelectedQuantumTarget|\
             Player has selected point {to} as their destination\n"
        )
    };
    let text = [
        started("16"),
        login_line(1, "OldPilot"),
        select("08:00:01", "PlaceOld"),
        started("17"),
        login_line(2, "TestPilot"),
        select("08:10:00", "PlaceA"),
        filler_line(3),
        select("08:20:00", "PlaceB"),
    ]
    .concat();
    fs::write(&l.live, text).unwrap();
    let core = Core::start_with(config(&l, false), tuning(100)).unwrap();
    wait_for("the log", || !core.replayer().session_context().is_empty());
    let got = core.replayer().session_context();
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(got[0].contains("Log started on Mon Jun 17"));
    assert!(got[1].contains("TestPilot"));
    assert!(got[2].contains("PlaceB"));
    let r = core.replayer();
    core.shutdown();
    assert!(r.session_context().is_empty());
}

#[test]
fn the_history_file_for_the_sidecar_holds_the_whole_store() {
    let l = layout();
    fs::copy(fixture("sample-missions"), &l.live).unwrap();
    fs::copy(fixture("sample-combat"), l.backups.join("a.log")).unwrap();
    let core = Core::start_with(config(&l, true), tuning(100)).unwrap();
    let api = core.api();
    wait_for("the sync", || sync_done(&api));
    let want = counts(&api);
    let file = l.data.join("sidecar").join("history.json");
    assert!(core.replayer().write_history(&file).unwrap());
    let h: gc_model::History = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert!(!h.missions.is_empty());
    assert_eq!(h.missions.len() as u64, want.missions);
    assert_eq!(h.deaths.len() as u64, want.deaths);
    assert_eq!(h.sessions.len() as u64, want.sessions);
    // Written again over the old file at the next start.
    assert!(core.replayer().write_history(&file).unwrap());
    let r = core.replayer();
    core.shutdown();
    assert!(!r.write_history(&file).unwrap());
}
