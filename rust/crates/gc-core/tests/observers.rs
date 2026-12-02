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
}

struct Counter(Arc<Mutex<Tally>>);

impl LineObserver for Counter {
    fn name(&self) -> &str {
        "counter"
    }
    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        let mut t = self.0.lock().unwrap();
        if b.replay {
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
