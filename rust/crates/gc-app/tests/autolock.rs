//! Identity auto-lock after idle (port of Electron's `armIdentityAutoLock`,
//! `main.js`): the countdown starts at unlock, activity restarts it, 0
//! turns it off, and the lock is sent once.

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_app::autolock::{self, AutoLock, AutoLockTimer};
use gc_app::settings::AppSettings;
use gc_app::{AppEvent, HostCmd, Shell, ShellParts, SidecarPhase};
use gc_screen::testing::{FakeLocal, FakeTransport};
use gc_screen::{Cx, Prefs, Registry, Screen, ScreenClass};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MIN: Duration = Duration::from_secs(60);

// ----- the countdown, with a fake clock -----

#[test]
fn fires_after_the_idle_time_with_a_fake_clock() {
    let t0 = Instant::now();
    let mut a = AutoLock::new(autolock::idle_for(30));
    assert_eq!(a.deadline(), None, "nothing to lock yet");
    a.unlocked(t0);
    assert_eq!(a.deadline(), Some(t0 + 30 * MIN));
    assert!(!a.poll(t0 + 29 * MIN));
    assert!(a.poll(t0 + 30 * MIN), "locks at 30 minutes");
}

#[test]
fn activity_restarts_the_countdown() {
    let t0 = Instant::now();
    let mut a = AutoLock::new(autolock::idle_for(30));
    a.unlocked(t0);
    a.activity(t0 + 20 * MIN);
    assert!(!a.poll(t0 + 30 * MIN), "input at 20 minutes moved it");
    assert!(!a.poll(t0 + 49 * MIN));
    assert!(a.poll(t0 + 50 * MIN));
}

#[test]
fn zero_minutes_never_locks() {
    assert_eq!(autolock::idle_for(0), None);
    let t0 = Instant::now();
    let mut a = AutoLock::new(autolock::idle_for(0));
    a.unlocked(t0);
    assert_eq!(a.deadline(), None);
    assert!(!a.poll(t0 + 10_000 * MIN));
    // Turned on later: counts from then, as Electron re-arms on a change.
    a.set_idle(autolock::idle_for(5), t0 + MIN);
    assert!(a.poll(t0 + 6 * MIN));
}

#[test]
fn the_lock_is_sent_once() {
    let t0 = Instant::now();
    let mut a = AutoLock::new(autolock::idle_for(1));
    a.unlocked(t0);
    assert!(a.poll(t0 + 2 * MIN));
    assert!(!a.poll(t0 + 3 * MIN), "only once");
    a.activity(t0 + 4 * MIN);
    assert!(!a.poll(t0 + 9 * MIN), "activity while locked arms nothing");
    assert_eq!(a.deadline(), None);
}

#[test]
fn a_manual_lock_stops_the_countdown() {
    let t0 = Instant::now();
    let mut a = AutoLock::new(autolock::idle_for(30));
    a.unlocked(t0);
    a.locked();
    assert_eq!(a.deadline(), None);
    assert!(!a.poll(t0 + 60 * MIN));
}

#[test]
fn minutes_follow_electron_limits() {
    assert_eq!(AppSettings::default().identity_auto_lock_minutes, 30);
    assert_eq!(autolock::idle_for(30), Some(30 * MIN));
    assert_eq!(autolock::idle_for(100_000), Some(24 * 60 * MIN), "capped");
}

// ----- the timer thread (real clock, short times) -----

#[test]
fn timer_thread_fires_once_and_activity_holds_it_off() {
    let fired = Arc::new(AtomicUsize::new(0));
    let f = Arc::clone(&fired);
    let idle = Duration::from_millis(300);
    let t = AutoLockTimer::spawn(Some(idle), move || {
        f.fetch_add(1, Ordering::SeqCst);
    })
    .unwrap();
    std::thread::sleep(2 * idle);
    assert_eq!(fired.load(Ordering::SeqCst), 0, "not unlocked: nothing");

    t.unlocked();
    for _ in 0..4 {
        std::thread::sleep(idle / 3);
        t.activity();
    }
    assert_eq!(fired.load(Ordering::SeqCst), 0, "kept busy: still unlocked");
    let deadline = Instant::now() + Duration::from_secs(10);
    while fired.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        fired.load(Ordering::SeqCst),
        1,
        "locked after the idle time"
    );
    std::thread::sleep(3 * idle);
    assert_eq!(fired.load(Ordering::SeqCst), 1, "and only once");
}

// ----- the shell: input reports activity, the setting -----

struct IdentitySettings;

impl Screen for IdentitySettings {
    fn id(&self) -> &str {
        "settings/identity"
    }
    fn title(&self) -> &str {
        "Identity & presence"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Cx<'_>) {
        ui.label("identity section");
    }
}

struct Home;

impl Screen for Home {
    fn id(&self) -> &str {
        "home"
    }
    fn title(&self) -> &str {
        "Home"
    }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Cx<'_>) {
        let _ = ui.button("Press me");
    }
}

struct Env {
    h: Harness<'static, Shell>,
    events: Sender<AppEvent>,
    host: Receiver<HostCmd>,
}

impl Env {
    fn new() -> Env {
        let mut r = Registry::default();
        r.tab(0, Home);
        r.settings(20, IdentitySettings);
        let (ev_tx, ev_rx) = mpsc::channel();
        let (host_tx, host_rx) = mpsc::channel();
        let shell = Shell::new(ShellParts {
            registry: r,
            local: FakeLocal::new(),
            remote: FakeTransport::new().remote(),
            prefs: Prefs::default(),
            settings: AppSettings::default(),
            data_dir: std::env::temp_dir().join("gc-app-autolock-test"),
            events: ev_rx,
            host: host_tx,
            sidecar: SidecarPhase::Disabled("test".into()),
            overlay: None,
        });
        let mut h = Harness::builder()
            .with_size(vec2(1000.0, 700.0))
            .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
        h.run();
        Env {
            h,
            events: ev_tx,
            host: host_rx,
        }
    }
    fn send(&mut self, ev: AppEvent) {
        self.events.send(ev).unwrap();
        self.h.run();
    }
    fn host_cmds(&self) -> Vec<&'static str> {
        self.host.try_iter().map(|c| c.name()).collect()
    }
    fn click(&mut self) {
        self.h.get_by_label("Press me").click();
        self.h.run();
    }
}

#[test]
fn input_reports_activity_only_while_unlocked() {
    let mut e = Env::new();
    e.click();
    assert!(
        !e.host_cmds().contains(&"activity"),
        "locked: nothing to keep"
    );

    e.send(AppEvent::Unlocked {
        pubkey: "02aa00000000000000000000000000000000000000000000000000000000000001".into(),
        nickname: Some("TestPilot".into()),
    });
    let _ = e.host_cmds();
    e.click();
    assert_eq!(e.host_cmds(), ["activity"]);
    // At most one report per `ACTIVITY_PING`, however busy the player is.
    e.click();
    e.h.key_press(egui::Key::A);
    e.h.run();
    assert!(!e.host_cmds().contains(&"activity"));
    assert!(autolock::ACTIVITY_PING <= Duration::from_secs(30));

    // Moving the mouse over the window is not activity.
    e.send(AppEvent::Locked);
    e.send(AppEvent::Unlocked {
        pubkey: "02aa00000000000000000000000000000000000000000000000000000000000001".into(),
        nickname: None,
    });
    let _ = e.host_cmds();
    e.h.hover_at(egui::pos2(500.0, 400.0));
    e.h.run();
    assert!(!e.host_cmds().contains(&"activity"));
    e.click();
    assert_eq!(e.host_cmds(), ["activity"], "a new unlock starts afresh");
}

#[test]
fn identity_settings_offer_the_auto_lock_time() {
    let mut e = Env::new();
    e.h.get_by_label("Settings").click();
    e.h.run();
    e.h.get_by_label("Identity & presence").click();
    e.h.run();
    assert!(e.h.query_by_label("identity section").is_some());
    let combo = e.h.get_by_role(egui::accesskit::Role::ComboBox);
    assert_eq!(
        combo.value().as_deref(),
        Some("30 minutes"),
        "Electron's default"
    );
    combo.click();
    e.h.run();
    e.h.get_by_label("Off (lock manually only)").click();
    e.h.run();
    assert_eq!(e.h.state().settings().identity_auto_lock_minutes, 0);
    assert!(e.host_cmds().contains(&"save-settings"));
}
