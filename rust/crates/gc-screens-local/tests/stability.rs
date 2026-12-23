//! The Stability tab (session health per game build, ship usage) on a
//! `gc_stability` store fed by hand. Placeholder data only.

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_core::{LineObserver, ObservedBatch};
use gc_model::LogRole;
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Action, Remote, Screen, ScreenClass};
use gc_screens_local::StabilityScreen;
use gc_stability::StabilityHandle;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture() -> Vec<String> {
    let p =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/rust-fixtures/stability.log");
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

fn feed(h: &StabilityHandle, source: &str, live: bool, lines: &[String]) {
    let parsed: Vec<_> = lines
        .iter()
        .map(|l| gc_parse::parse_line(l).unwrap())
        .collect();
    h.observer().on_lines(&ObservedBatch {
        source,
        role: LogRole::Live,
        live,
        lines: &parsed,
        replay: false,
        end_of_file: false,
    });
}

struct St {
    screen: StabilityScreen,
    env: TestEnv,
    themed: bool,
}

fn harness(h: &StabilityHandle) -> Harness<'static, St> {
    let env = TestEnv::new(FakeLocal::new(), Remote::offline());
    let mut hs = Harness::builder()
        .with_size(vec2(1100.0, 1000.0))
        .build_ui_state(
            |ui, s: &mut St| {
                if !s.themed {
                    gc_ui_kit::theme::apply(ui.ctx());
                    s.themed = true;
                    return;
                }
                let mut cx = s.env.cx();
                s.screen.show(ui, &mut cx);
            },
            St {
                screen: StabilityScreen::new(h.clone()),
                env,
                themed: false,
            },
        );
    hs.step();
    hs.step();
    hs
}

fn has(h: &Harness<'static, St>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

fn until(h: &mut Harness<'static, St>, what: &str, pred: impl Fn(&Harness<'static, St>) -> bool) {
    let t0 = Instant::now();
    loop {
        h.step();
        if pred(h) {
            return;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn it_is_a_local_tab() {
    let d = tempfile::tempdir().unwrap();
    let s = StabilityScreen::new(StabilityHandle::open(d.path(), d.path()));
    assert_eq!(s.id(), "stability");
    assert_eq!(s.title(), "Stability");
    assert_eq!(s.class(), ScreenClass::Local);
}

#[test]
fn session_health_lists_builds_with_verified_and_inferred_labels() {
    let d = tempfile::tempdir().unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    feed(&st, "/logs/a.log", false, &fixture());
    let h = harness(&st);
    assert!(has(&h, "4.8.184.9000001"), "the build row");
    assert!(has(&h, "Crashes (verified)"));
    assert!(has(&h, "Crashes (inferred)"));
    assert!(has(&h, "Avg session (inferred)"));
    assert!(has(&h, "2h 30m"), "average session length");
    assert!(has(&h, "idle 1"), "categories");
    assert!(has(&h, "SEGV_MAPERR"), "the recent crash");
    assert!(has(&h, "Verified: counted from explicit log lines"));
    assert!(
        h.state().env.actions.is_empty(),
        "first run: no replay asked"
    );
}

#[test]
fn ship_usage_lists_hours_per_ship() {
    let d = tempfile::tempdir().unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    feed(&st, "/logs/a.log", false, &fixture());
    let mut h = harness(&st);
    h.get_by_label("Ship usage").click();
    until(&mut h, "the ship table", |h| has(h, "Cutlass Black"));
    assert!(has(&h, "Arrow"));
    assert!(has(&h, "Hours (inferred)"));
    assert!(has(&h, "hour-bucket presence"), "the caveat is shown");
}

#[test]
fn empty_store_explains_itself() {
    let d = tempfile::tempdir().unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    let h = harness(&st);
    assert!(has(&h, "No sessions yet"));
}

#[test]
fn an_owed_replay_is_asked_once() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(gc_core::DB_FILE), b"").unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    let mut h = harness(&st);
    for _ in 0..5 {
        h.step();
    }
    let asked: Vec<_> = h
        .state()
        .env
        .actions
        .iter()
        .filter(|a| matches!(a, Action::Replay(n) if n == gc_stability::NAME))
        .collect();
    assert_eq!(asked.len(), 1);
}

#[test]
fn rescan_asks_for_a_replay() {
    let d = tempfile::tempdir().unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    let mut h = harness(&st);
    h.get_by_label("Rescan logs").click();
    h.step();
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Replay(n) if n == gc_stability::NAME)));
}

#[test]
fn new_lines_show_without_input() {
    let d = tempfile::tempdir().unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    let mut h = harness(&st);
    assert!(has(&h, "No sessions yet"));
    feed(&st, "/logs/a.log", false, &fixture());
    until(&mut h, "the new build", |h| has(h, "4.8.184.9000001"));
}

#[test]
fn server_health_says_how_to_turn_it_on_then_lists_servers() {
    let d = tempfile::tempdir().unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    let mut h = harness(&st);
    h.get_by_label("Server health").click();
    h.step();
    h.step();
    assert!(has(&h, "No server figures yet"));
    for (m, fps) in [(0, 28.0), (1, 11.0)] {
        st.add_health(&gc_stability::HealthSample {
            at: format!("2030-01-01T10:0{m}:00.000Z"),
            shard: Some("pub_test_one".into()),
            server_fps: Some(fps),
            server_fps_low: Some(fps - 2.0),
            ping_ms: Some(140.0),
            ..Default::default()
        });
    }
    until(&mut h, "figures", |h| has(h, "pub_test_one"));
    assert!(has(&h, "Between 11 and 28 over 2 minutes"));
    assert!(has(&h, "Reported by the game"));
    assert!(has(&h, "140.0"));
}
