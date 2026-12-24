//! The disconnect safety net on placeholder lines (golden fixture style:
//! documentation addresses, a fake pilot name and zero ids).

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_core::{LineObserver, ObservedBatch};
use gc_model::LogRole;
use gc_safety::checklist::steps;
use gc_safety::{
    AtRisk, Basis, ContractAtRisk, SafetyBanner, SafetyHandle, SafetyScreen, ShipAtRisk,
};
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Action, Remote, Screen};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn disconnect(ts: &str, cause: &str, host: &str) -> String {
    format!(
        "<{ts}> [Notice] <Channel Process Disconnection> cause={cause} reason=\"Test reason\" \
         frame=9 isRemote=1 map=\"megamap\" gamerules=\"SC_Default\" hostType=\"{host}\" \
         remoteAddr=192.0.2.10:1 localAddr=192.0.2.20:1 connection={{{{3, 0}}}} \
         session=00000000000000000000000000000001 node_id=x nickname=\"TestPilot\" \
         playerGEID=900000000001 uptime_secs=1800.0 [Team_Network][Network][Gateway][Disconnection]"
    )
}

fn risk() -> AtRisk {
    AtRisk {
        ship: Some(ShipAtRisk {
            name: "Test Hauler".into(),
            why: Some("from your game log".into()),
            left_at_place: Some("Test Station".into()),
            left_at_time: Some("2026-12-24T08:50:00.000Z".into()),
            place_basis: Some(Basis::Verified),
            fate: None,
            law: None,
        }),
        carrying_scu: Some(96),
        contracts: vec![ContractAtRisk {
            title: "Hauling".into(),
            stage: "Carrying".into(),
            reward: Some("40,000".into()),
            cargo: Some("Test Cargo".into()),
            scu_done: 0,
            scu_total: 96,
            dropoffs: vec!["Test Outpost".into()],
            tracked: true,
        }],
        tracked: Some("Deliver 96 SCU to Test Outpost".into()),
        place: Some("Test Station".into()),
        place_time: Some("2026-12-24T08:55:00.000Z".into()),
    }
}

fn feed(obs: &mut dyn LineObserver, lines: &[String], live: bool, replay: bool) {
    let parsed: Vec<_> = lines
        .iter()
        .map(|l| gc_parse::parse_line(l).unwrap())
        .collect();
    obs.on_lines(&ObservedBatch {
        source: "live",
        role: LogRole::Live,
        live,
        lines: &parsed,
        replay,
        end_of_file: false,
    });
}

fn counting(h: &SafetyHandle) -> (gc_safety::SafetyObserver, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = Arc::clone(&n);
    let obs = h.observer(Arc::new(move || {
        n2.fetch_add(1, Ordering::Relaxed);
        risk()
    }));
    (obs, n)
}

#[test]
fn a_live_timeout_keeps_what_was_at_risk() {
    let h = SafetyHandle::memory();
    let (mut obs, calls) = counting(&h);
    feed(
        &mut obs,
        &[disconnect("2026-12-24T09:00:00.000Z", "30000", "Replicant")],
        true,
        false,
    );
    let list = h.list();
    assert_eq!(list.len(), 1);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let d = &list[0];
    assert_eq!(d.code, "30000");
    assert!(d.what.contains("timed out"), "{}", d.what);
    assert_eq!(d.uptime_secs, Some(1800.0));
    assert_eq!(d.risk, risk());
    assert!(h.unseen().is_some());
}

#[test]
fn only_live_worrying_server_disconnects_count() {
    let h = SafetyHandle::memory();
    let (mut obs, calls) = counting(&h);
    let t = "2026-12-24T09:00:00.000Z";
    // Archive read, replay, the local echo, routine closes, and the
    // player's own quit: none of them.
    feed(
        &mut obs,
        &[disconnect(t, "30000", "Replicant")],
        false,
        false,
    );
    feed(&mut obs, &[disconnect(t, "30000", "Replicant")], true, true);
    feed(
        &mut obs,
        &[disconnect(t, "30000", "GameClient")],
        true,
        false,
    );
    for cause in ["30010", "30020", "30016"] {
        feed(&mut obs, &[disconnect(t, cause, "Replicant")], true, false);
    }
    assert!(h.list().is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    // A crash, a server cause and an unknown cause do count.
    for (i, cause) in ["30013", "30009", "39999"].iter().enumerate() {
        let ts = format!("2026-12-24T09:0{}:00.000Z", i + 1);
        feed(
            &mut obs,
            &[disconnect(&ts, cause, "Replicant")],
            true,
            false,
        );
    }
    assert_eq!(h.list().len(), 3);
}

#[test]
fn the_same_line_twice_is_one_record() {
    let h = SafetyHandle::memory();
    let (mut obs, _) = counting(&h);
    let l = disconnect("2026-12-24T09:00:00.000Z", "30000", "Replicant");
    feed(&mut obs, std::slice::from_ref(&l), true, false);
    feed(&mut obs, &[l], true, false);
    assert_eq!(h.list().len(), 1);
}

#[test]
fn records_are_saved_without_any_id_name_or_address() {
    let dir = tempfile::tempdir().unwrap();
    let h = SafetyHandle::open(dir.path());
    let (mut obs, _) = counting(&h);
    feed(
        &mut obs,
        &[disconnect("2026-12-24T09:00:00.000Z", "30000", "Replicant")],
        true,
        false,
    );
    let id = h.list()[0].id.clone();
    h.tick(&id, "ship", true);
    let path = dir.path().join("safety").join("disconnects.json");
    let body = std::fs::read_to_string(&path).unwrap();
    for bad in [
        "TestPilot",
        "900000000001",
        "192.0.2",
        "0000000000000001",
        "nickname",
    ] {
        assert!(!body.contains(bad), "{bad} in {body}");
    }
    // Opened again: the record and the tick are still there.
    let again = SafetyHandle::open(dir.path());
    let list = again.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].ticked, vec!["ship".to_string()]);
}

#[test]
fn a_broken_file_is_kept_aside() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("safety");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("disconnects.json"), "not json").unwrap();
    let h = SafetyHandle::open(dir.path());
    assert!(h.list().is_empty());
    assert!(h.error().is_some());
    assert!(d.join("disconnects.json.bad").exists());
}

#[test]
fn the_list_keeps_the_newest_twenty() {
    let h = SafetyHandle::memory();
    let (mut obs, _) = counting(&h);
    for i in 0..25 {
        let ts = format!("2026-12-24T{:02}:00:00.000Z", i % 24);
        let ts = if i >= 24 {
            "2026-12-25T00:00:00.000Z".to_string()
        } else {
            ts
        };
        feed(
            &mut obs,
            &[disconnect(&ts, "30000", "Replicant")],
            true,
            false,
        );
    }
    let list = h.list();
    assert_eq!(list.len(), gc_safety::MAX_RECORDS);
    assert_eq!(list[0].at.as_deref(), Some("2026-12-25T00:00:00.000Z"));
}

#[test]
fn the_checklist_names_the_ship_cargo_and_contracts() {
    let h = SafetyHandle::memory();
    let (mut obs, _) = counting(&h);
    feed(
        &mut obs,
        &[disconnect("2026-12-24T09:00:00.000Z", "30000", "Replicant")],
        true,
        false,
    );
    let d = &h.list()[0];
    let s = steps(d);
    let keys: Vec<_> = s.iter().map(|s| s.key).collect();
    assert_eq!(
        keys,
        [
            "relaunch",
            "ship",
            "claim",
            "cargo",
            "contracts",
            "track",
            "report"
        ]
    );
    let all: String = s.iter().map(|s| s.text.as_str()).collect();
    assert!(all.contains("Test Hauler"));
    assert!(all.contains("Test Station"));
    assert!(all.contains("96 SCU"));
    assert!(all.contains("09:00 UTC"));
    // Acronyms are spelled out the first time.
    assert!(all.contains("Standard Cargo Units"));
    assert!(all.contains("Cloud Imperium Games"));
}

#[test]
fn the_checklist_is_short_when_nothing_was_seen() {
    let h = SafetyHandle::memory();
    let mut obs = h.observer(Arc::new(AtRisk::default));
    feed(
        &mut obs,
        &[disconnect("2026-12-24T09:00:00.000Z", "30013", "Replicant")],
        true,
        false,
    );
    let keys: Vec<_> = steps(&h.list()[0]).iter().map(|s| s.key).collect();
    assert_eq!(keys, ["relaunch", "crashes", "report"]);
}

struct St<S> {
    screen: S,
    env: TestEnv,
    themed: bool,
}

fn harness<S: Screen + 'static>(screen: S) -> Harness<'static, St<S>> {
    let env = TestEnv::new(FakeLocal::new(), Remote::offline());
    let mut hs = Harness::builder()
        .with_size(vec2(1100.0, 900.0))
        .build_ui_state(
            |ui, s: &mut St<S>| {
                if !s.themed {
                    gc_ui_kit::theme::apply(ui.ctx());
                    s.themed = true;
                    return;
                }
                let mut cx = s.env.cx();
                s.screen.show(ui, &mut cx);
            },
            St {
                screen,
                env,
                themed: false,
            },
        );
    hs.step();
    hs.step();
    hs
}

fn has<S>(h: &Harness<'static, St<S>>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

#[test]
fn the_tab_shows_the_risk_and_the_checklist_and_marks_it_seen() {
    let h = SafetyHandle::memory();
    let (mut obs, _) = counting(&h);
    let mut hs = harness(SafetyScreen::new(h.clone()));
    assert!(has(&hs, "No disconnects yet"));
    feed(
        &mut obs,
        &[disconnect("2026-12-24T09:00:00.000Z", "30000", "Replicant")],
        true,
        false,
    );
    hs.step();
    hs.step();
    assert!(has(&hs, "Disconnected at 09:00 UTC"));
    assert!(has(&hs, "Test Hauler"));
    assert!(has(&hs, "96 SCU"));
    assert!(has(&hs, "Recovery checklist"));
    assert!(has(&hs, "Test Outpost"));
    assert!(h.unseen().is_none(), "opening the tab marks it seen");
    // Ticking a step is kept.
    hs.get_by_label_contains("Open Contracts in your mobiGlas")
        .click();
    hs.step();
    hs.step();
    assert_eq!(h.list()[0].ticked, vec!["contracts".to_string()]);
}

#[test]
fn the_banner_opens_the_tab_and_goes_away_once_dismissed() {
    let h = SafetyHandle::memory();
    let (mut obs, _) = counting(&h);
    let mut hs = harness(SafetyBanner::new(h.clone()));
    assert!(!has(&hs, "Disconnected"));
    feed(
        &mut obs,
        &[disconnect("2026-12-24T09:00:00.000Z", "30000", "Replicant")],
        true,
        false,
    );
    hs.step();
    hs.step();
    assert!(has(
        &hs,
        "At risk: your Test Hauler, about 96 SCU of cargo and 1 open contract."
    ));
    hs.get_by_label("See what was at risk").click();
    hs.step();
    assert!(hs
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Navigate(t) if t == "safety")));
    hs.get_by_label("Dismiss").click();
    hs.step();
    hs.step();
    assert!(h.unseen().is_none());
    assert!(!has(&hs, "Disconnected"));
}
