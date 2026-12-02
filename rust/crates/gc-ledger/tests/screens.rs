//! Headless screen tests (egui_kittest, no GPU) for the Ledger and Mining
//! tabs. Ledger rows come from placeholder lines fed through the observer.

mod common;

use common::*;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_ledger::{LedgerHandle, LedgerScreen, MiningScreen, OBSERVER};
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Action, PickKind, Remote, Screen, ShellEvent};
use serde_json::json;
use std::time::{Duration, Instant};

struct St<S> {
    screen: S,
    env: TestEnv,
    themed: bool,
}

fn harness<S: Screen + 'static>(
    screen: S,
    prep: impl FnOnce(&mut TestEnv),
) -> Harness<'static, St<S>> {
    harness_sized(screen, prep, vec2(1500.0, 1100.0))
}

fn harness_sized<S: Screen + 'static>(
    screen: S,
    prep: impl FnOnce(&mut TestEnv),
    size: egui::Vec2,
) -> Harness<'static, St<S>> {
    let mut env = TestEnv::new(FakeLocal::new(), Remote::offline());
    prep(&mut env);
    let mut h = Harness::builder().with_size(size).build_ui_state(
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
    h.step();
    h.step();
    h
}

fn has<S>(h: &Harness<'static, St<S>>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

fn tap<S>(h: &mut Harness<'static, St<S>>, label: &str) {
    h.get_by_label(label).click();
    h.step();
    h.step();
}

fn replays<S>(h: &Harness<'static, St<S>>) -> usize {
    h.state()
        .env
        .actions
        .iter()
        .filter(|a| matches!(a, Action::Replay(n) if n == OBSERVER))
        .count()
}

fn sample() -> LedgerHandle {
    let h = LedgerHandle::in_memory();
    let mut o = h.observer();
    live(
        &mut o,
        &[
            LOC,
            BUY,
            OK,
            &sell(),
            OK,
            &LOC.replace(DEPOT, "Stanton2_Orison"),
            &kiosk_buy(),
            &OK.replace("result[Success]", "result[Failed]"),
        ],
    );
    h
}

#[test]
fn ledger_shows_totals_rows_and_filters() {
    let mut h = harness(LedgerScreen::new(sample()), |_| {});
    assert!(has(&h, "SPENT"));
    assert!(has(&h, "2,523,136 aUEC"));
    assert!(has(&h, "400,000 aUEC"));
    assert!(has(&h, "FEO Canyon Depot, Fairo (Pyro V d)"));
    assert!(has(&h, "net: Pyro -2,123,136"));
    assert!(!has(&h, "Failed"), "failed rows are hidden by default");

    tap(&mut h, "Spend (1)");
    assert!(!has(&h, "+400,000 aUEC"));
    assert!(has(&h, "\u{2212}2,523,136 aUEC"));
    tap(&mut h, "All (2)");
    assert!(has(&h, "+400,000 aUEC"));

    tap(&mut h, "Include failed");
    assert!(has(&h, "Failed"));
    assert!(
        has(&h, "Stanton2_Orison"),
        "an unknown place shows its raw id"
    );
    assert!(has(&h, "All (3)"));

    // The free-text filter.
    h.get_by_role(Role::TextInput).focus();
    h.step();
    h.get_by_role(Role::TextInput).type_text("hemozal");
    h.step();
    h.step();
    assert!(has(&h, "Hemozal"));
    assert!(!has(&h, "FEO Canyon Depot, Fairo (Pyro V d)"));
    // Nothing on screen asks for frames while idle.
    h.run();
}

#[test]
fn rescan_asks_the_shell_for_a_replay() {
    let mut h = harness(LedgerScreen::new(sample()), |_| {});
    assert_eq!(
        replays(&h),
        0,
        "a ledger with rows does not replay by itself"
    );
    tap(&mut h, "Rescan");
    assert_eq!(replays(&h), 1);
}

#[test]
fn a_new_store_replays_once() {
    let d = tempfile::tempdir().unwrap();
    let ledger = LedgerHandle::open(&d.path().join("ledger"));
    let mut h = harness(LedgerScreen::new(ledger), |_| {});
    assert!(has(&h, "No transactions on record yet"));
    h.step();
    h.step();
    assert_eq!(replays(&h), 1);
}

#[test]
fn export_writes_a_csv_into_the_picked_folder() {
    let mut h = harness(LedgerScreen::new(sample()), |_| {});
    tap(&mut h, "Export CSV\u{2026}");
    let id = h
        .state()
        .env
        .actions
        .iter()
        .find_map(|a| match a {
            Action::Pick {
                id,
                kind: PickKind::Folder,
            } => Some(*id),
            _ => None,
        })
        .expect("a folder pick");
    let out = tempfile::tempdir().unwrap();
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id,
        paths: vec![out.path().to_string_lossy().into_owned()],
    });
    let file = out.path().join("ledger.csv");
    let t0 = Instant::now();
    while !h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Toast(t) if t.text.contains("ledger.csv")))
    {
        assert!(t0.elapsed() < Duration::from_secs(10), "no export toast");
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
    let csv = std::fs::read_to_string(file).unwrap();
    assert!(csv.starts_with("id,utcTs,sessionFile"));
    assert_eq!(csv.lines().count(), 3, "header and the two successful rows");
    // A pick for someone else is ignored.
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id: 1,
        paths: vec![out.path().to_string_lossy().into_owned()],
    });
    assert!(!out.path().join("ledger-2.csv").exists());
}

#[test]
fn name_it_saves_a_place_name() {
    let ledger = sample();
    let mut h = harness(LedgerScreen::new(ledger.clone()), |_| {});
    assert!(!has(&h, "name it"), "exact places need no name");
    tap(&mut h, "Include failed");
    tap(&mut h, "name it");
    assert!(has(&h, "Name for"));
    let fields: Vec<_> = h.get_all_by_role(Role::TextInput).collect();
    assert_eq!(fields.len(), 2);
    fields[1].focus();
    h.step();
    let fields: Vec<_> = h.get_all_by_role(Role::TextInput).collect();
    fields[1].type_text("Placeholder Landing");
    h.step();
    tap(&mut h, "Save name");
    assert_eq!(
        ledger
            .lock()
            .ledger
            .overrides
            .locations
            .get("Stanton2_Orison")
            .map(String::as_str),
        Some("Placeholder Landing")
    );
    h.step();
    h.step();
    assert!(has(&h, "Placeholder Landing"));
    assert!(!has(&h, "Name for"));
}

fn mining_prefs(rock: serde_json::Value, mounts: serde_json::Value) -> impl FnOnce(&mut TestEnv) {
    move |env: &mut TestEnv| {
        env.prefs.set(
            "mining.v1",
            json!({"ship": "prospector", "mounts": mounts, "gadget": null, "rock": rock,
                   "combine": "per-head", "margin": 15}),
        );
        env.prefs.take_dirty();
    }
}

#[test]
fn mining_asks_for_the_rock_first() {
    let h = harness(MiningScreen::new(), |_| {});
    assert!(has(&h, "Enter the rock's mass and resistance."));
    assert!(has(&h, "Star Citizen Wiki"), "the data is credited");
}

/// Every node of the mining screen ends inside a window `width` wide.
fn mining_fits(width: f32) {
    let mut h = harness_sized(
        MiningScreen::new(),
        mining_prefs(
            json!({"mass": "9200", "resistance": "25", "instability": "30"}),
            json!([{"head": "helix-i-mining-laser", "modules": [null, null]}]),
        ),
        vec2(width, 820.0),
    );
    h.step();
    assert!(has(&h, "Crackable"));
    let mut seen = 0;
    for n in h.query_all(egui_kittest::kittest::by().predicate(|n| n.raw_bounds().is_some())) {
        let r = n.rect();
        if r.width() <= 0.0 || r.width() >= width {
            continue; // the root, scroll areas and empty nodes
        }
        seen += 1;
        assert!(
            r.right() <= width + 0.5,
            "a node at {r:?} ends past a {width} pt window"
        );
    }
    assert!(seen > 20);
    // The rock fields keep their width.
    let mass = h.get_by_label("Mass").rect();
    let field = h
        .query_all(egui_kittest::kittest::by().role(Role::TextInput))
        .map(|n| n.rect())
        .find(|r| (r.center().y - mass.center().y).abs() < 8.0)
        .expect("the mass field");
    assert!(field.width() >= 100.0, "mass field is {} pt", field.width());
}

#[test]
fn mining_fits_a_1280_window() {
    mining_fits(1280.0);
}

#[test]
fn mining_fits_an_800_window() {
    mining_fits(800.0);
}

#[test]
fn mining_shows_the_verdict_and_applies_a_tip() {
    let mut h = harness(
        MiningScreen::new(),
        mining_prefs(
            json!({"mass": "13000", "resistance": "55", "instability": ""}),
            json!([{"head": "helix-i-mining-laser", "modules": [{"id": "surge-module", "active": false}, null]}]),
        ),
    );
    assert!(has(&h, "Not with this loadout"));
    let tip = h
        .query_all_by_label_contains("gadget: Sabir")
        .next()
        .is_some();
    assert!(tip, "the Sabir tip is offered");
    h.get_by_label_contains("gadget: Sabir").click();
    h.step();
    h.step();
    assert!(has(&h, "Crackable"));
    let saved = h.state().env.prefs.get("mining.v1").cloned().unwrap();
    assert_eq!(saved["gadget"], "sabir");
}

#[test]
fn mining_ship_choice_sets_the_mounts() {
    let mut h = harness(
        MiningScreen::new(),
        mining_prefs(
            json!({"mass": "10000", "resistance": "0", "instability": ""}),
            json!([{"head": "helix-i-mining-laser", "modules": []}]),
        ),
    );
    assert!(has(&h, "Run every laser at 51.3 % throttle."));
    tap(&mut h, "MOLE");
    assert!(has(&h, "Laser 3"));
    let saved = h.state().env.prefs.get("mining.v1").cloned().unwrap();
    assert_eq!(saved["ship"], "mole");
    assert_eq!(saved["mounts"].as_array().unwrap().len(), 3);
    h.run();
}
