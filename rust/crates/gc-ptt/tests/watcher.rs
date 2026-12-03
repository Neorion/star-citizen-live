//! The watcher thread with a fake key-state source: combo logic, change
//! callbacks, and that stopping leaves no thread behind.

use gc_ptt::codes::{poll_spec, Os, PollSpec};
use gc_ptt::{KeySource, PttBind, PttError, PttWatcher};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct Fake {
    down: Arc<Mutex<HashSet<u32>>>,
    dropped: Arc<AtomicBool>,
    refreshes: Arc<AtomicUsize>,
}

impl Fake {
    fn set(&self, keys: &[u32]) {
        *self.down.lock().unwrap() = keys.iter().copied().collect();
    }
}

struct FakeSource(Fake);

impl KeySource for FakeSource {
    fn refresh(&mut self) {
        self.0.refreshes.fetch_add(1, Ordering::SeqCst);
    }
    fn is_down(&self, key: u32) -> bool {
        self.0.down.lock().unwrap().contains(&key)
    }
}

impl Drop for FakeSource {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::SeqCst);
    }
}

fn wait_for(f: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    f()
}

fn win_spec(bind: &PttBind) -> PollSpec {
    poll_spec(bind, Os::Windows).unwrap()
}

const SHIFT: u32 = 0x10;
const CTRL: u32 = 0x11;
const TAB: u32 = 0x09;

#[test]
fn combo_needs_main_key_and_every_required_modifier() {
    let spec = win_spec(&PttBind::default());
    let down = |keys: &'static [u32]| move |k| keys.contains(&k);
    assert!(!spec.held(down(&[TAB])));
    assert!(!spec.held(down(&[SHIFT])));
    assert!(spec.held(down(&[SHIFT, TAB])));
    // Extra modifiers do not matter (Electron's pollers ignore them).
    assert!(spec.held(down(&[SHIFT, CTRL, TAB])));
    // Either Windows key satisfies meta.
    let meta = win_spec(&PttBind {
        code: "KeyV".into(),
        shift: false,
        alt: false,
        ctrl: false,
        meta: true,
    });
    assert!(meta.held(down(&[0x5C, 0x56])));
    assert!(!meta.held(down(&[0x56])));
    // No modifiers: the key alone.
    let plain = win_spec(&PttBind {
        code: "KeyV".into(),
        shift: false,
        alt: false,
        ctrl: false,
        meta: false,
    });
    assert!(plain.held(down(&[0x56])));
}

#[test]
fn watcher_follows_the_fake_keys_and_reports_changes() {
    let fake = Fake::default();
    let changes = Arc::new(Mutex::new(Vec::new()));
    let c = changes.clone();
    let mut w = PttWatcher::with_source(
        win_spec(&PttBind::default()),
        Box::new(FakeSource(fake.clone())),
        Duration::from_millis(2),
        move |h| c.lock().unwrap().push(h),
    );
    assert!(w.is_running());
    assert!(!w.held());
    fake.set(&[TAB]);
    assert!(wait_for(|| fake.refreshes.load(Ordering::SeqCst) > 3));
    assert!(!w.held());
    fake.set(&[SHIFT, TAB]);
    assert!(wait_for(|| w.held()));
    // Releasing Shift releases the combo (Electron's keyup rule).
    fake.set(&[TAB]);
    assert!(wait_for(|| !w.held()));
    fake.set(&[SHIFT, TAB]);
    assert!(wait_for(|| w.held()));
    // Stopping while held reports the release.
    w.stop();
    assert!(!w.held());
    assert_eq!(*changes.lock().unwrap(), vec![true, false, true, false]);
}

#[test]
fn stop_joins_the_thread_and_drops_the_source() {
    let fake = Fake::default();
    let mut w = PttWatcher::with_source(
        win_spec(&PttBind::default()),
        Box::new(FakeSource(fake.clone())),
        Duration::from_millis(20),
        |_| {},
    );
    assert!(wait_for(|| fake.refreshes.load(Ordering::SeqCst) > 0));
    w.stop();
    assert!(!w.is_running());
    assert!(
        fake.dropped.load(Ordering::SeqCst),
        "thread still owns the source"
    );
    let n = fake.refreshes.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        fake.refreshes.load(Ordering::SeqCst),
        n,
        "still polling after stop"
    );
    w.stop(); // twice is fine
}

#[test]
fn drop_stops_the_thread() {
    let fake = Fake::default();
    let w = PttWatcher::with_source(
        win_spec(&PttBind::default()),
        Box::new(FakeSource(fake.clone())),
        Duration::from_millis(20),
        |_| {},
    );
    drop(w);
    assert!(fake.dropped.load(Ordering::SeqCst));
}

#[test]
fn stop_does_not_wait_for_the_poll_interval() {
    let fake = Fake::default();
    let mut w = PttWatcher::with_source(
        win_spec(&PttBind::default()),
        Box::new(FakeSource(fake.clone())),
        Duration::from_secs(30),
        |_| {},
    );
    assert!(wait_for(|| fake.refreshes.load(Ordering::SeqCst) > 0));
    let t = Instant::now();
    w.stop();
    assert!(t.elapsed() < Duration::from_secs(1));
}

#[test]
fn default_interval_is_about_20_ms() {
    assert_eq!(gc_ptt::POLL_INTERVAL, Duration::from_millis(20));
}

#[test]
fn unmapped_key_is_an_error() {
    let bind = PttBind {
        code: "ArrowUp".into(),
        ..PttBind::default()
    };
    match PttWatcher::start(&bind) {
        Err(PttError::UnmappedKey(code)) => assert_eq!(code, "ArrowUp"),
        Err(e) => panic!("wrong error {e}"),
        Ok(_) => panic!("started for an unmapped key"),
    }
}

/// Linux without an X display: Unsupported, so the app keeps in-window keys.
#[cfg(target_os = "linux")]
#[test]
fn linux_without_display_is_unsupported() {
    match gc_ptt::x11_source_for(None) {
        Err(PttError::Unsupported(_)) => {}
        Err(e) => panic!("wrong error {e}"),
        Ok(_) => panic!("opened without a display"),
    }
}

/// Windows smoke test: the real key state reports not held on a CI runner
/// (nobody is pressing Shift+Tab).
#[cfg(windows)]
#[test]
fn windows_real_source_reports_not_held() {
    let mut w = PttWatcher::start(&PttBind::default()).expect("windows watcher");
    std::thread::sleep(Duration::from_millis(100));
    assert!(w.is_running());
    assert!(!w.held());
    w.stop();
    assert!(!w.is_running());
}

/// Real X11 keys: needs an X server and `xdotool`, so it is ignored by
/// default. Run with
/// `xvfb-run cargo test -p gc-ptt --test watcher -- --ignored x11_real`.
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn x11_real_keys_follow_xdotool() {
    let xdo = |args: &[&str]| {
        assert!(std::process::Command::new("xdotool")
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    let mut w = PttWatcher::start(&PttBind::default()).expect("x11 watcher");
    std::thread::sleep(Duration::from_millis(60));
    assert!(!w.held());
    xdo(&["keydown", "Tab"]);
    std::thread::sleep(Duration::from_millis(60));
    assert!(!w.held(), "Tab alone is not Shift+Tab");
    xdo(&["keydown", "Shift_L"]);
    assert!(wait_for(|| w.held()));
    xdo(&["keyup", "Shift_L"]);
    assert!(wait_for(|| !w.held()));
    xdo(&["keyup", "Tab"]);
    w.stop();
}
