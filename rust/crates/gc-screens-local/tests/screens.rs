//! Headless screen tests (egui_kittest, no GPU). Home, My logs and the feed
//! run against a real `gc_core::Core` started on copies of the golden
//! fixtures in a temp folder; the rest use `FakeLocal`. Fixture handles are
//! placeholders (`TestPilot`).

use egui::vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use gc_core::{Core, CoreConfig, Tuning};
use gc_model::{ApiResult, BusMessage, LocalApi, ParsedLine};
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Action, Remote, Screen};
use gc_screens_local::{FeedScreen, HomeScreen, LibraryScreen, MyLogsPage};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../golden/fixtures/{name}.log"))
}

/// A running engine over the fixtures: `sample-missions` is the live log,
/// the other fixtures sit in `logbackups`.
struct Engine {
    _tmp: tempfile::TempDir,
    live: PathBuf,
    core: Core,
}

fn engine() -> Engine {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    std::fs::create_dir_all(&backups).unwrap();
    let live = live_dir.join("Game.log");
    std::fs::copy(fixture("sample-missions"), &live).unwrap();
    for n in [
        "sample-combat",
        "sample-quantum-crime",
        "death-fatal-collision-pilot",
        "sample-audit",
    ] {
        std::fs::copy(fixture(n), backups.join(format!("{n}.log"))).unwrap();
    }
    let cfg = CoreConfig {
        data_dir: tmp.path().join("data"),
        log_path: Some(live.clone()),
        utc_offset_minutes: Some(0),
        backfill: true,
        ..Default::default()
    };
    let tuning = Tuning {
        poll_interval: Duration::from_millis(50),
        flush_interval: Duration::from_millis(50),
        scan_install_roots: false,
        corpus_cache: Duration::ZERO,
        analytics_cache: Duration::ZERO,
        ..Tuning::default()
    };
    let core = Core::start_with(cfg, tuning).unwrap();
    let api = core.api();
    let t0 = Instant::now();
    while api.monitor(Some(10)).unwrap()["historySync"]["status"] != "done" {
        assert!(t0.elapsed() < WAIT, "archive sync did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
    Engine {
        _tmp: tmp,
        live,
        core,
    }
}

struct St<S> {
    screen: S,
    env: TestEnv,
    themed: bool,
    /// Longest single `show` call so far.
    slowest: Duration,
}

fn harness<S: Screen + 'static>(screen: S, local: Arc<dyn LocalApi>) -> Harness<'static, St<S>> {
    let env = TestEnv::new(local, Remote::offline());
    let mut h = Harness::builder()
        .with_size(vec2(1200.0, 1400.0))
        .build_ui_state(
            |ui, s: &mut St<S>| {
                if !s.themed {
                    gc_ui_kit::theme::apply(ui.ctx());
                    s.themed = true;
                    return;
                }
                let t = Instant::now();
                let mut cx = s.env.cx();
                s.screen.show(ui, &mut cx);
                s.slowest = s.slowest.max(t.elapsed());
            },
            St {
                screen,
                env,
                themed: false,
                slowest: Duration::ZERO,
            },
        );
    h.step();
    h
}

/// Step frames until `pred` holds.
fn until<S>(
    h: &mut Harness<'static, St<S>>,
    what: &str,
    pred: impl Fn(&Harness<'static, St<S>>) -> bool,
) {
    let t0 = Instant::now();
    loop {
        h.step();
        if pred(h) {
            return;
        }
        assert!(t0.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Scroll a node into view, then click it (kittest clicks by pointer).
fn tap<S>(h: &mut Harness<'static, St<S>>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.step();
    h.step();
    h.get_by_label(label).click();
    h.step();
}

fn has<S>(h: &Harness<'static, St<S>>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

#[test]
fn home_shows_missions_and_donut_from_engine() {
    let e = engine();
    let mut h = harness(HomeScreen::new(), e.core.api());
    until(&mut h, "the donut legend", |h| has(h, "Completed: 1"));
    assert!(has(&h, "Abandoned: 1"));
    assert!(has(&h, "Failed: 1"));
    assert!(has(&h, "Mission outcomes: 3 ended missions"));
    assert!(has(&h, "Missions done: 1"));
    let m = h.state().screen.model().unwrap();
    assert_eq!(m.missions, 3);
    assert_eq!(m.qt_select, 2);
    assert!(m.kpis.iter().any(|k| k.label == "Deaths" && k.value == "3"));

    // Views: quantum destinations and the heatmap draw from the same data.
    h.get_by_label("Quantum").click();
    until(&mut h, "quantum destinations", |h| {
        has(h, "rs_ext_cru-leo1")
    });
    h.get_by_label("When you fly").click();
    until(&mut h, "the heatmap", |h| has(h, "When you fly: busiest"));
    h.get_by_label("Deaths & kills").click();
    until(&mut h, "the deaths table", |h| {
        has(h, "Deaths \u{2014} 3 in range")
    });
    until(&mut h, "the kills note", |h| has(h, "no kills yet"));

    // The "My logs…" button asks the shell to navigate.
    h.get_by_label("My logs\u{2026}").click();
    h.step();
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Navigate(r) if r == "/logs")));
}

#[test]
fn home_filters_change_what_is_listed() {
    let e = engine();
    let mut h = harness(HomeScreen::new(), e.core.api());
    until(&mut h, "analytics", |h| has(h, "Completed: 1"));
    h.get_by_label("Filters").click();
    until(&mut h, "the filter panel", |h| has(h, "TestPilotTwo"));

    // Pilot filter: TestPilotTwo flew no missions.
    h.get_by_label("TestPilotTwo").click();
    until(&mut h, "pilot filter", |h| {
        h.state().screen.model().unwrap().missions == 0
    });
    assert!(has(&h, "pilots: TestPilotTwo"));
    assert!(has(&h, "no ended missions in range yet"));
    // Clear it from its active-filter chip.
    h.get_by_label_contains("pilots: TestPilotTwo").click();
    until(&mut h, "filter cleared", |h| {
        h.state().screen.model().unwrap().missions == 3
    });

    // Outcome filter from the donut legend: bars keep every outcome, the
    // pilot list follows the outcome-free main set.
    tap(&mut h, "Failed: 1");
    until(&mut h, "outcome filter", |h| {
        h.state().screen.model().unwrap().ms_bars.len() == 1
    });

    // Month filter: June holds every mission.
    tap(&mut h, "Jun");
    until(&mut h, "month filter", |h| {
        h.state().screen.model().unwrap().missions == 0
    });
    assert!(has(&h, "2 months selected"));

    // Log scope persists in Prefs.
    h.get_by_label("\u{21ba} reset").click();
    h.step();
    h.get_by_label("My logs").click();
    h.step();
    h.step();
    assert_eq!(h.state().env.prefs.str("homeLogScope"), Some("mine"));
}

#[test]
fn advanced_panels_need_advanced_mode() {
    let e = engine();
    let mut h = harness(HomeScreen::new(), e.core.api());
    until(&mut h, "analytics", |h| has(h, "Completed: 1"));
    for v in ["Activity Tree", "Parser rules", "Raw log"] {
        assert!(
            h.query_by_label(v).is_none(),
            "{v} shown without Advanced mode"
        );
    }
    h.state_mut()
        .env
        .prefs
        .set("advancedMode", Value::Bool(true));
    h.step();
    h.step();
    h.get_by_label("Parser rules").click();
    until(&mut h, "the rules table", |h| has(h, "player:login"));
    h.get_by_label("Activity Tree").click();
    until(&mut h, "the tree", |h| has(h, "local leaves"));
    assert!(
        h.query_by_label("Publish to Group").is_none(),
        "publish needs Fabric"
    );
    h.get_by_label("Raw log").click();
    until(&mut h, "log info", |h| has(h, "Browse raw log"));
    until(&mut h, "log exists", |h| {
        h.query_by_label("Browse raw log")
            .is_some_and(|n| !n.accesskit_node().is_disabled())
    });
    h.get_by_label("Browse raw log").click();
    until(&mut h, "the slice", |h| has(h, "bytes 0\u{2013}"));
    // Advanced off again hides the views and falls back to Missions.
    h.state_mut()
        .env
        .prefs
        .set("advancedMode", Value::Bool(false));
    h.step();
    h.step();
    assert!(h.query_by_label("Raw log").is_none());
}

fn line(kind: &str, ts: &str, raw: &str) -> ParsedLine {
    serde_json::from_value(json!({
        "kind": kind, "channel": "Notice", "tag": "Jump Drive", "timestamp": ts,
        "raw": raw, "rest": raw, "verified": true
    }))
    .unwrap()
}

fn fake_monitor() -> Value {
    json!({
        "status": "STARTED",
        "missionStats": {"completed": 1, "abandoned": 1, "failed": 1, "active": 0},
        "loginfo": {"exists": true, "channel": "LIVE", "size": 3804, "mtime": "2026-06-17T08:00:00Z"},
        "feed": {
            "items": [{
                "id": "kill:1", "ts": "2026-06-17T08:41:01.103Z", "category": "combat",
                "source": "local", "kind": "player:death", "label": "death", "who": "TestPilot",
                "body": "TestPilot died (corpse marked for recovery)",
                "badges": [{"kind": "player", "label": "player", "value": "TestPilot"}],
                "raw": "<2026-06-17T08:41:01.103Z> [Notice] <Corpse> TestPilot corpse", "hasRaw": true,
                "provenance": {"label": "local", "detail": "This Game.log / node"}
            }, {
                "id": "peer:1", "ts": "2026-06-17T08:00:00Z", "category": "chat", "source": "peer",
                "kind": "ChatMessage", "label": "chat", "who": "TestPilotTwo", "body": "o7 from a peer",
                "badges": [], "raw": null, "hasRaw": false,
                "provenance": {"label": "TestPilotTwo", "peerId": "02ab"}
            }],
            "categories": [["mission","Missions"],["combat","Combat"],["quantum","Quantum"],["chat","Chat"],["log","Other"]],
            "sources": [["local","Local"],["peer","Peers"],["group","Groups"]]
        }
    })
}

#[test]
fn feed_shows_a_new_live_event_at_once_and_filters() {
    let fake = FakeLocal::new();
    fake.set("monitor", fake_monitor());
    fake.set("rules", json!({"type": "Collection", "data": [
        {"id": "rule-0", "kind": "player:death", "tag": null, "pattern": "corpse", "flags": "i", "verified": true}
    ]}));
    let mut h = harness(FeedScreen::new(), fake.clone());
    until(&mut h, "the monitor items", |h| has(h, "TestPilot died"));
    // Default sources: local only, so the peer chat is filtered out.
    assert!(!has(&h, "o7 from a peer"));
    assert!(has(&h, "1 shown / 2"));

    h.state_mut().screen.on_bus(&BusMessage::LiveEvent(line(
        "quantum:select",
        "2026-06-17T09:00:00.000Z",
        "<2026-06-17T09:00:00.000Z> [Notice] <Jump Drive> selected 'Port TestStation' as target",
    )));
    h.step();
    assert!(
        has(&h, "Selected quantum target: Port TestStation"),
        "a bus event must show on the next frame"
    );

    // Source chip "All" widens to peers and is saved in Prefs.
    let all = h.get_all_by_label("All").collect::<Vec<_>>();
    all[1].click();
    h.step();
    h.step();
    assert!(has(&h, "o7 from a peer"));
    assert_eq!(h.state().env.prefs.get("feedSources"), Some(&json!("all")));

    // Keyword filter.
    let field = h.get_by_role(egui::accesskit::Role::TextInput);
    field.focus();
    h.step();
    h.get_by_role(egui::accesskit::Role::TextInput)
        .type_text("teststation");
    h.step();
    h.step();
    assert!(has(&h, "Port TestStation"));
    assert!(!has(&h, "TestPilot died"));
}

#[test]
fn feed_follows_the_engine_bus() {
    let e = engine();
    let api = e.core.api();
    let rx: Receiver<BusMessage> = api.subscribe();
    let mut h = harness(FeedScreen::new(), api);
    until(&mut h, "the first read", |h| has(h, " shown"));
    std::fs::OpenOptions::new()
        .append(true)
        .open(&e.live)
        .and_then(|mut f| {
            use std::io::Write;
            writeln!(
                f,
                "<2026-06-17T09:10:00.000Z> [Notice] <Jump Drive Requesting State Change> Jump Drive state changed to Idle for 'Port TestStation' [Team_VehicleFeatures][Vehicle]"
            )
        })
        .unwrap();
    until(&mut h, "the appended line", |h| {
        let _ = h;
        true
    });
    let t0 = Instant::now();
    loop {
        for m in rx.try_iter() {
            h.state_mut().screen.on_bus(&m);
        }
        h.step();
        if has(&h, "TestStation") {
            break;
        }
        assert!(t0.elapsed() < WAIT, "live line never reached the feed");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn my_logs_lists_the_fixture_files() {
    let e = engine();
    let mut h = harness(MyLogsPage::new(), e.core.api());
    until(&mut h, "the corpus table", |h| has(h, "sample-combat.log"));
    assert!(has(&h, "Game.log"));
    assert!(has(&h, "5 files"));
    // The browser opens at the live log's folder.
    until(&mut h, "the folder listing", |h| has(h, "logbackups"));
    h.get_by_label("logbackups").click();
    until(&mut h, "the backups folder", |h| has(h, "sample-audit.log"));

    // A picked folder is imported (on a worker) and listed.
    let extra = e.live.parent().unwrap().parent().unwrap().join("extra");
    std::fs::create_dir_all(&extra).unwrap();
    std::fs::copy(fixture("sample-audit"), extra.join("old.log")).unwrap();
    h.get_by_label("Add folder\u{2026}").click();
    h.step();
    let id = h
        .state()
        .env
        .actions
        .iter()
        .find_map(|a| match a {
            Action::Pick { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a folder pick");
    h.state_mut()
        .screen
        .on_shell(&gc_screen::ShellEvent::Picked {
            id,
            paths: vec![extra.to_string_lossy().to_string()],
        });
    until(&mut h, "the import", |h| has(h, "1 imported folder"));
    until(&mut h, "the import status", |h| {
        has(h, "Imported 1 folder(s)")
    });
}

#[test]
fn library_lists_a_snapshot_and_hides_without_the_feature() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("snapshots");
    let store = gc_capture::SnapshotStore::open(&dir, 0).unwrap();
    let frame = gc_capture::Frame {
        width: 320,
        height: 180,
        rgb: vec![40; 320 * 180 * 3],
    };
    let entry = store
        .add(&gc_capture::encode_jpeg(&frame, 60).unwrap(), 320, 180)
        .unwrap();

    let lib = LibraryScreen::new();
    let mut gates = gc_screen::Gates::default();
    assert!(!lib.visible(&gates));
    gates.features.insert("library".into(), true);
    assert!(lib.visible(&gates));

    let mut h = harness(lib, FakeLocal::new());
    assert!(has(&h, "No snapshot folder"));
    h.state_mut().env.prefs.set(
        "snapshotsDir",
        Value::from(dir.to_string_lossy().to_string()),
    );
    until(&mut h, "the snapshot", |h| {
        has(h, &format!("Snapshot {}", entry.ts))
    });
    assert!(has(&h, "1 snapshot"));
    h.get_by_label("Snap now").click();
    h.step();
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Snapshot)));

    // Delete all asks first.
    h.get_by_label("Delete all").click();
    h.step();
    assert!(has(&h, "This cannot be undone"));
    h.get_by_label("Yes, delete all").click();
    h.step();
    // The screen asks the shell (which owns the store) and does not delete
    // anything itself.
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::DeleteSnapshots)));
    h.step();
    assert!(has(&h, "Deleting snapshots\u{2026}"));
    assert!(dir.join(&entry.file).exists());
    // Play the shell's part, then the grid empties on its re-read.
    assert_eq!(store.delete_all().unwrap(), 1);
    until(&mut h, "the delete", |h| has(h, "Deleted all snapshots"));
    until(&mut h, "the empty grid", |h| has(h, "No snapshots yet"));
}

/// A LocalApi whose every call sleeps first, to prove screens never call
/// it from `show`.
struct SlowLocal {
    inner: Arc<FakeLocal>,
    delay: Duration,
}

impl SlowLocal {
    fn wait(&self) {
        std::thread::sleep(self.delay);
    }
}

impl LocalApi for SlowLocal {
    fn status(&self) -> ApiResult {
        self.wait();
        self.inner.status()
    }
    fn monitor(&self, l: Option<usize>) -> ApiResult {
        self.wait();
        self.inner.monitor(l)
    }
    fn feed(&self, l: Option<usize>) -> ApiResult {
        self.wait();
        self.inner.feed(l)
    }
    fn rules(&self) -> ApiResult {
        self.wait();
        self.inner.rules()
    }
    fn mission_groups(&self) -> ApiResult {
        self.wait();
        self.inner.mission_groups()
    }
    fn combat(&self) -> ApiResult {
        self.wait();
        self.inner.combat()
    }
    fn analytics(&self) -> ApiResult {
        self.wait();
        self.inner.analytics()
    }
    fn corpus(&self) -> ApiResult {
        self.wait();
        self.inner.corpus()
    }
    fn corpus_sync(&self) -> ApiResult {
        self.wait();
        self.inner.corpus_sync()
    }
    fn corpus_import(&self, b: &Value) -> ApiResult {
        self.wait();
        self.inner.corpus_import(b)
    }
    fn corpus_remove(&self, b: &Value) -> ApiResult {
        self.wait();
        self.inner.corpus_remove(b)
    }
    fn fs_list(&self, p: &str) -> ApiResult {
        self.wait();
        self.inner.fs_list(p)
    }
    fn activity_tree(&self) -> ApiResult {
        self.wait();
        self.inner.activity_tree()
    }
    fn log_info(&self) -> ApiResult {
        self.wait();
        self.inner.log_info()
    }
    fn log_slice(&self, s: Option<u64>, b: Option<u64>) -> ApiResult {
        self.wait();
        self.inner.log_slice(s, b)
    }
    fn reparse_start(&self) -> ApiResult {
        self.wait();
        self.inner.reparse_start()
    }
    fn reparse_status(&self) -> ApiResult {
        self.wait();
        self.inner.reparse_status()
    }
    fn collection(&self, name: &str) -> Option<ApiResult> {
        self.wait();
        self.inner.collection(name)
    }
    fn subscribe(&self) -> Receiver<BusMessage> {
        self.inner.subscribe()
    }
}

fn slow() -> Arc<dyn LocalApi> {
    let fake = FakeLocal::new();
    fake.set("monitor", fake_monitor());
    fake.set(
        "analytics",
        json!({"missions": [], "deaths": [], "availableMonths": [], "heatcells": []}),
    );
    fake.set("corpus", json!({"files": [], "fileCount": 0}));
    Arc::new(SlowLocal {
        inner: fake,
        delay: Duration::from_millis(1500),
    })
}

const FAST: Duration = Duration::from_millis(400);

fn assert_fast<S>(h: &Harness<'static, St<S>>, what: &str) {
    assert!(
        h.state().slowest < FAST,
        "{what}: show took {:?}",
        h.state().slowest
    );
}

#[test]
fn no_screen_calls_local_api_on_the_ui_thread() {
    // Home, through every view including the advanced ones.
    let mut h = harness(HomeScreen::new(), slow());
    h.state_mut()
        .env
        .prefs
        .set("advancedMode", Value::Bool(true));
    for _ in 0..3 {
        h.step();
    }
    for v in [
        "Quantum",
        "Pilots",
        "Deaths & kills",
        "When you fly",
        "Activity Tree",
        "Parser rules",
        "Raw log",
    ] {
        if let Some(n) = h.query_by_label(v) {
            n.click();
        }
        h.step();
        h.step();
    }
    if let Some(n) = h.query_by_label("Re-scan logs") {
        n.click();
        h.step();
    }
    assert_fast(&h, "home");

    let mut h = harness(FeedScreen::new(), slow());
    for _ in 0..5 {
        h.step();
    }
    assert_fast(&h, "feed");

    let mut h = harness(MyLogsPage::new(), slow());
    for _ in 0..5 {
        h.step();
    }
    assert_fast(&h, "my logs");

    let d = tempfile::tempdir().unwrap();
    let mut h = harness(LibraryScreen::new(), slow());
    h.state_mut().env.prefs.set(
        "snapshotsDir",
        Value::from(d.path().to_string_lossy().to_string()),
    );
    for _ in 0..5 {
        h.step();
    }
    assert_fast(&h, "library");
}

/// Controls a screen reader would announce with no name (or only a
/// symbol): anything that takes a click or keyboard focus, static text
/// aside (review finding 17, item 6).
fn unnamed_controls<S>(h: &Harness<'static, St<S>>) -> Vec<String> {
    use egui::accesskit::{Action, Role};
    use egui_kittest::kittest::by;
    h.query_all(by().predicate(|n| {
        let d = n.data();
        let control = d.supports_action(Action::Click) || d.supports_action(Action::Focus);
        let skip = matches!(
            n.role(),
            Role::ScrollBar | Role::Window | Role::Pane | Role::Splitter | Role::Label
        );
        let named = |s: &str| s.chars().any(char::is_alphanumeric);
        let has_name = n.label().is_some_and(|l| named(&l)) || n.placeholder().is_some_and(named);
        control && !skip && !has_name && !n.is_hidden()
    }))
    .map(|n| {
        let a = n.accesskit_node();
        format!(
            "{:?} {:?} {:?} at {:?}",
            a.role(),
            a.label(),
            a.value(),
            n.rect()
        )
    })
    .collect()
}

/// A "where you are" handle fed one live place line, as gc-travel's
/// observer is in the app (placeholder player name).
fn here_at_levski() -> gc_travel::here::HereHandle {
    use gc_core::LineObserver;
    let here = gc_travel::here::HereHandle::default();
    let lines = [gc_parse::parse_line_current(
        "<2026-12-19T05:00:00.000Z> [Notice] <RequestLocationInventory> Player[TestPilot] requested inventory for Location[Nyx_Levski] [Team_CoreGameplayFeatures][Inventory]",
    )
    .unwrap()];
    here.observer().on_lines(&gc_core::ObservedBatch {
        source: "Game.log",
        role: gc_model::LogRole::Live,
        live: true,
        lines: &lines,
        replay: false,
        end_of_file: false,
    });
    here
}

#[test]
fn home_shows_where_you_are_with_no_sidecar_and_offline() {
    let home = HomeScreen::new().with_here(here_at_levski());
    let mut h = harness(home, FakeLocal::new());
    {
        let g = &mut h.state_mut().env.gates;
        g.sidecar_up = false;
        g.offline = true;
        assert!(!g.allows(gc_screen::ScreenClass::Sidecar));
        assert!(h.state().screen.visible(&h.state().env.gates));
    }
    h.step();
    assert!(has(
        &h,
        "Where you are (inferred from your Game.log, not reported by the game): last place Levski at 05:00 UTC"
    ));
    assert!(!has(&h, "TestPilot"));

    // Without a handle (a shell that did not wire one), no line at all.
    let mut bare = harness(HomeScreen::new(), FakeLocal::new());
    bare.step();
    assert!(!has(&bare, "Where you are"));
}

#[test]
fn home_with_data_names_its_controls() {
    let e = engine();
    let mut h = harness(HomeScreen::new().with_here(here_at_levski()), e.core.api());
    until(&mut h, "the donut legend", |h| has(h, "Completed: 1"));
    // The "where you are" line is in the accessibility tree as text.
    assert!(has(&h, "Where you are (inferred"));
    let mut bad: Vec<String> = unnamed_controls(&h)
        .into_iter()
        .map(|c| format!("Missions: {c}"))
        .collect();
    for (view, ready) in [
        ("Quantum", "rs_ext_cru-leo1"),
        ("When you fly", "When you fly: busiest"),
        ("Deaths & kills", "Deaths \u{2014} 3 in range"),
    ] {
        h.get_by_label(view).click();
        until(&mut h, view, |h| has(h, ready));
        bad.extend(
            unnamed_controls(&h)
                .into_iter()
                .map(|c| format!("{view}: {c}")),
        );
    }
    assert_eq!(bad, Vec::<String>::new());
}

#[test]
fn feed_adds_what_peers_and_groups_shared_when_widened() {
    use gc_screen::testing::FakeTransport;
    let local = FakeLocal::new();
    local.set("monitor", fake_monitor());
    local.set("rules", json!({"type": "Collection", "data": []}));
    let net = FakeTransport::new();
    let path = "/services/star-citizen/feed?limit=1000";
    net.on(
        &format!("GET {path}"),
        200,
        json!({"type": "LiveFeed", "items": [
            {"id": "p-1", "ts": "2026-06-17T09:30:00.000Z", "category": "quantum", "source": "peer",
             "kind": "quantum:arrive", "label": "quantum", "body": "Peer arrived at Placeholder Station",
             "provenance": {"label": "OtherPilot"}},
            {"id": "l-1", "ts": "2026-06-17T09:31:00.000Z", "category": "log", "source": "local",
             "kind": "log:raw", "label": "log", "body": "the sidecar's copy of a local line"}
        ]}),
    );
    let mut h = harness(FeedScreen::new(), local);
    h.state_mut().env.remote = net.remote();
    h.state_mut().env.gates.sidecar_up = true;
    until(&mut h, "the monitor items", |h| has(h, "TestPilot died"));
    assert!(net.requests().is_empty(), "local only asks nobody");
    let all = h.get_all_by_label("All").collect::<Vec<_>>();
    all[1].click();
    until(&mut h, "the peer's event", |h| {
        has(h, "Peer arrived at Placeholder Station")
    });
    assert!(has(&h, "OtherPilot"));
    assert!(!has(&h, "the sidecar's copy of a local line"));
    // The sidecar stops: the last events stay, and the feed says so.
    h.state_mut().env.gates.sidecar_up = false;
    h.step();
    assert!(h
        .query_by_label_contains("Peers and groups can't be read right now")
        .is_some());
}
