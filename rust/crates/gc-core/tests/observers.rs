//! Line observers see every stored line once, and a replay feeds the same
//! lines again without touching the store.

use gc_core::{Core, CoreConfig, LineObserver, ObservedBatch, Observers, ReplayStart, Tuning};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../golden/fixtures/{name}.log"))
}

#[derive(Default)]
struct Tally {
    stored: usize,
    replayed: usize,
    replay_runs: usize,
    replay_done: usize,
    live_lines: usize,
    /// Whether each replayed batch was live, without repeats.
    replay_order: Vec<bool>,
    progress: Vec<(usize, usize)>,
    live_first: bool,
    since_ms: Option<f64>,
}

struct Counter(Arc<Mutex<Tally>>);

impl LineObserver for Counter {
    fn name(&self) -> &str {
        "counter"
    }
    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        let mut t = self.0.lock().unwrap();
        if b.replay {
            if t.replay_order.last() != Some(&b.live) {
                t.replay_order.push(b.live);
            }
            t.replayed += b.lines.len();
        } else {
            t.stored += b.lines.len();
            if b.live {
                t.live_lines += b.lines.len();
            }
        }
    }
    fn on_replay_start(&mut self) {
        let mut t = self.0.lock().unwrap();
        t.replay_runs += 1;
        t.replayed = 0;
        t.replay_order.clear();
        t.progress.clear();
    }
    fn replay_live_first(&self) -> bool {
        self.0.lock().unwrap().live_first
    }
    fn replay_since_ms(&self) -> Option<f64> {
        self.0.lock().unwrap().since_ms
    }
    fn on_replay_progress(&mut self, done: usize, total: usize) {
        self.0.lock().unwrap().progress.push((done, total));
    }
    fn on_replay_end(&mut self) {
        self.0.lock().unwrap().replay_done += 1;
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn observers_get_each_line_once_and_replay_feeds_them_again() {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    fs::create_dir_all(&backups).unwrap();
    fs::copy(
        fixture("sample-missions"),
        backups.join("Game Build(0) 00.log"),
    )
    .unwrap();
    fs::copy(fixture("sample-audit"), live_dir.join("Game.log")).unwrap();

    let tally = Arc::new(Mutex::new(Tally::default()));
    let mut observers = Observers::default();
    observers.add(Counter(Arc::clone(&tally)));
    let cfg = CoreConfig {
        data_dir: tmp.path().join("data"),
        log_path: Some(live_dir.join("Game.log")),
        utc_offset_minutes: Some(0),
        backfill: true,
        observers,
        ..Default::default()
    };
    let tuning = Tuning {
        poll_interval: Duration::from_millis(50),
        flush_interval: Duration::from_millis(50),
        batch_lines: 7,
        scan_install_roots: false,
        ..Tuning::default()
    };
    let core = Core::start_with(cfg.clone(), tuning.clone()).unwrap();
    let api = core.api();
    // Wait for the archive pass, then for the counts to settle.
    let _ = api.corpus_sync();
    let mut last = 0;
    wait_for("stored lines to settle", || {
        std::thread::sleep(Duration::from_millis(200));
        let now = tally.lock().unwrap().stored;
        let settled = now > 0 && now == last;
        last = now;
        settled
    });
    let stored = tally.lock().unwrap().stored;
    assert!(
        tally.lock().unwrap().live_lines > 0,
        "live lines are marked live"
    );

    assert!(core.replay("counter"));
    assert!(!core.replay("nobody"));
    wait_for("replay to finish", || {
        tally.lock().unwrap().replay_done == 1
    });
    let t = tally.lock().unwrap();
    assert_eq!(t.replay_runs, 1);
    assert_eq!(
        t.replayed, stored,
        "a replay sees the same lines as the store"
    );
    assert_eq!(t.stored, stored, "a replay does not go through the store");
    assert_eq!(t.replay_order, [false, true], "archive, then live");
    assert_eq!(t.progress, [(0, 2), (1, 2), (2, 2)]);
    drop(t);

    // An observer that asks gets the live log first, and the same lines.
    tally.lock().unwrap().live_first = true;
    assert!(core.replay("counter"));
    wait_for("live-first replay to finish", || {
        tally.lock().unwrap().replay_done == 2
    });
    let mut t = tally.lock().unwrap();
    assert_eq!(t.replay_order, [true, false], "live, then archive");
    assert_eq!(t.replayed, stored);
    assert_eq!(t.progress, [(0, 2), (1, 2), (2, 2)]);
    t.live_first = false;
    t.replay_done = 1;
    let both = t.replayed;
    // A time after every archive file: only the live log is read.
    t.since_ms = Some(f64::MAX);
    drop(t);
    assert!(core.replay("counter"));
    wait_for("live-only replay to finish", || {
        tally.lock().unwrap().replay_done == 2
    });
    let mut t = tally.lock().unwrap();
    assert_eq!(t.replay_order, [true], "live only");
    assert!(t.replayed > 0 && t.replayed < both);
    assert_eq!(t.progress, [(0, 1), (1, 1)]);
    // A time before every file: all of them again.
    t.since_ms = Some(0.0);
    t.replay_done = 1;
    drop(t);
    assert!(core.replay("counter"));
    wait_for("since-zero replay to finish", || {
        tally.lock().unwrap().replay_done == 2
    });
    let mut t = tally.lock().unwrap();
    assert_eq!(t.replayed, both);
    t.since_ms = None;
    t.replay_done = 1;
    drop(t);

    // The replayer handle: start, refuse a second start, wait for the end.
    let r = core.replayer();
    assert_eq!(r.start("nobody"), ReplayStart::Unknown);
    let hold = tally.lock().unwrap(); // keeps the replay inside on_replay_start
    assert_eq!(r.start("counter"), ReplayStart::Started);
    assert_eq!(r.start("counter"), ReplayStart::Running);
    assert!(r.running("counter"));
    assert!(!r.wait("counter", Duration::from_millis(50)), "still held");
    drop(hold);
    assert!(r.wait("counter", Duration::from_secs(20)));
    assert!(!r.running("counter"));
    assert_eq!(tally.lock().unwrap().replay_done, 2);
    core.shutdown();
    assert_eq!(r.start("counter"), ReplayStart::Stopped, "core gone");

    // A restart does not feed lines the store already has.
    let tally2 = Arc::new(Mutex::new(Tally::default()));
    let mut observers = Observers::default();
    observers.add(Counter(Arc::clone(&tally2)));
    let core = Core::start_with(CoreConfig { observers, ..cfg }, tuning).unwrap();
    let _ = core.api().corpus_sync();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(tally2.lock().unwrap().stored, 0);
    core.shutdown();
}

/// Panics on its second batch, like a module bug on an odd log line.
struct Boom(Arc<Mutex<usize>>);

impl LineObserver for Boom {
    fn name(&self) -> &str {
        "boom"
    }
    fn on_lines(&mut self, _b: &ObservedBatch<'_>) {
        let mut calls = self.0.lock().unwrap();
        *calls += 1;
        if *calls == 2 {
            drop(calls);
            panic!("boom: unexpected line");
        }
    }
}

/// Start a core over the two fixtures with these observers, wait for the
/// archive pass and the stored lines to settle, and return it.
fn run_settled(dir: &std::path::Path, observers: Observers, tally: &Arc<Mutex<Tally>>) -> Core {
    let live_dir = dir.join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    fs::create_dir_all(&backups).unwrap();
    fs::copy(
        fixture("sample-missions"),
        backups.join("Game Build(0) 00.log"),
    )
    .unwrap();
    fs::copy(fixture("sample-audit"), live_dir.join("Game.log")).unwrap();
    let cfg = CoreConfig {
        data_dir: dir.join("data"),
        log_path: Some(live_dir.join("Game.log")),
        utc_offset_minutes: Some(0),
        backfill: true,
        observers,
        ..Default::default()
    };
    let tuning = Tuning {
        poll_interval: Duration::from_millis(50),
        flush_interval: Duration::from_millis(50),
        batch_lines: 7,
        scan_install_roots: false,
        ..Tuning::default()
    };
    let core = Core::start_with(cfg, tuning).unwrap();
    let _ = core.api().corpus_sync();
    let mut last = 0;
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let now = tally.lock().unwrap().stored;
        if now > 0 && now == last {
            break;
        }
        last = now;
        if start.elapsed() > Duration::from_secs(10) {
            break;
        }
    }
    core
}

#[test]
fn a_panicking_observer_is_switched_off_and_history_keeps_saving() {
    // Reference: the same logs with a healthy observer only.
    let tmp = tempfile::tempdir().unwrap();
    let want = Arc::new(Mutex::new(Tally::default()));
    let mut observers = Observers::default();
    observers.add(Counter(Arc::clone(&want)));
    let reference = run_settled(&tmp.path().join("a"), observers, &want);
    let want_lines = reference
        .api()
        .monitor(Some(1))
        .unwrap()
        .get("counts")
        .cloned();
    reference.shutdown();
    let want_stored = want.lock().unwrap().stored;
    assert!(want_stored > 14, "more than two batches of lines");

    // The same logs with a module that panics on its second batch.
    let calls = Arc::new(Mutex::new(0));
    let tally = Arc::new(Mutex::new(Tally::default()));
    let mut observers = Observers::default();
    observers.add(Boom(Arc::clone(&calls)));
    observers.add(Counter(Arc::clone(&tally)));
    let core = run_settled(&tmp.path().join("b"), observers.clone(), &tally);

    assert_eq!(
        tally.lock().unwrap().stored,
        want_stored,
        "the other modules still see every stored line"
    );
    let mon = core.api().monitor(Some(1)).unwrap();
    assert_eq!(
        mon.get("counts").cloned(),
        want_lines,
        "history keeps saving"
    );
    assert_eq!(*calls.lock().unwrap(), 2, "switched off after its panic");
    let sync = &mon["historySync"];
    assert_eq!(sync["status"], "done", "{sync}");
    assert!(
        sync["error"].as_str().is_some_and(|e| e.contains("boom")),
        "{sync}"
    );
    let off = sync["modulesOff"].as_array().expect("modulesOff listed");
    assert_eq!(off.len(), 1, "{sync}");
    assert_eq!(off[0]["name"], "boom");
    assert!(off[0]["error"]
        .as_str()
        .is_some_and(|e| e.contains("unexpected line")));
    let faults = observers.faults();
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].name, "boom");
    assert!(
        !core.replay("boom"),
        "a switched-off module is not replayed"
    );
    assert!(core.replay("counter"), "the others still are");
    core.shutdown();
}
