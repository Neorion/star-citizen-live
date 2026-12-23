//! Headless screen tests (egui_kittest) for the ship line, route strip and
//! load planner of the Cargo tab. Placeholder ids.

use egui::vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use gc_cargo::{ships, CargoHandle, CargoScreen, PREF_SHIP_SCU, PREF_SHOT_WATCH, PREF_VIEW};
use gc_model::ParsedLine;
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Prefs, Remote, Screen};
use std::sync::Arc;

const M1: &str = "11111111-1111-4111-8111-111111111111";
const M2: &str = "22222222-2222-4222-8222-222222222222";

fn p(line: &str) -> ParsedLine {
    gc_parse::parse_line(line).expect("parses")
}

fn ship_line(model: &str) -> ParsedLine {
    p(&format!("<2026-06-28T18:05:00.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [100] releasing control token for '{model}_1234567' [1234567] [Team_CGP4][Vehicle]"))
}

fn contracts() -> Vec<ParsedLine> {
    vec![
        p("<2026-06-28T18:00:00.000Z> Log started on Sat Jun 28 18:00:00 2026"),
        p(&format!("<2026-06-28T18:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Junior | Stellar Small Haul | from Seraphim Station <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{M1}], ObjectiveId: []")),
        p(&format!("<2026-06-28T18:02:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 0/7 SCU of Iron to HUR-L2 Faithful Dream Station: \" [8] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: [dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0] [Team_CoreGameplayFeatures][Missions][Comms]")),
        p(&format!("<2026-06-28T18:03:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 0/16 SCU of Hydrogen to ARC-L1 Wide Forest Station: \" [9] to queue. New queue size: 2, MissionId: [{M2}], ObjectiveId: [dropoff_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb_0] [Team_CoreGameplayFeatures][Missions][Comms]")),
    ]
}

struct St {
    screen: CargoScreen,
    env: TestEnv,
    themed: bool,
}

fn harness(screen: CargoScreen, prefs: Prefs) -> Harness<'static, St> {
    let mut prefs = prefs;
    if prefs.str(PREF_SHOT_WATCH).is_none() {
        prefs.set(PREF_SHOT_WATCH, serde_json::json!("off"));
    }
    let mut env = TestEnv::new(FakeLocal::new(), Remote::offline());
    env.prefs = prefs;
    let mut hn = Harness::builder()
        .with_size(vec2(1200.0, 1400.0))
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
                screen,
                env,
                themed: false,
            },
        );
    hn.run();
    hn
}

fn has(h: &Harness<'static, St>, needle: &str) -> bool {
    h.query_all_by_label_contains(needle).next().is_some()
}

fn board_with_ship(model: &str) -> CargoHandle {
    let b = CargoHandle::in_memory();
    let mut l = contracts();
    l.push(ship_line(model));
    b.apply_lines(&l);
    b
}

#[test]
fn the_ship_from_the_log_fills_the_hold_with_its_source() {
    let h = harness(
        CargoScreen::new(board_with_ship("ANVL_Asgard")),
        Prefs::default(),
    );
    assert!(has(&h, "Ship: Asgard"));
    assert!(has(&h, "from your game log"));
    assert!(has(&h, "Asgard's hold, built into the app"));
    assert!(has(&h, "Hold: about"));
    assert!(has(&h, "/ 180 SCU"));
    assert!(has(&h, "our layout, not checked in game"));
}

#[test]
fn a_typed_hold_is_kept_and_the_ship_offers_its_own() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_SHIP_SCU, serde_json::json!(100));
    let mut h = harness(CargoScreen::new(board_with_ship("ANVL_Asgard")), prefs);
    assert!(has(&h, "typed in; Asgard holds 180 SCU"));
    assert!(has(&h, "/ 100 SCU"));
    h.get_by_label("Use ship's hold").click();
    h.run();
    assert!(has(&h, "/ 180 SCU"));
}

#[test]
fn a_hold_set_for_one_ship_wins_until_reset_and_stays_with_that_ship() {
    let dir = tempfile::tempdir().unwrap();
    let b = CargoHandle::open(dir.path());
    let mut l = contracts();
    l.push(ship_line("ANVL_Asgard"));
    b.apply_lines(&l);
    b.set_hold("ANVL_Asgard", Some(150));
    let mut h = harness(CargoScreen::new(b), Prefs::default());
    let all = labels(&h);
    assert!(
        has(
            &h,
            "Asgard's hold, changed by you; the ship's is 180 SCU, built into the app"
        ),
        "{all:?}"
    );
    assert!(has(&h, "/ 150 SCU"));
    // Kept on this PC, and only for the Asgard.
    let again = CargoHandle::open(dir.path());
    assert_eq!(again.current_ship().unwrap().my_hold, Some(150));
    again.set_crew(Some("RSI_Hermes"));
    assert_eq!(again.current_ship().unwrap().my_hold, None);
    h.get_by_label("Use ship's hold").click();
    h.run();
    h.run();
    assert!(
        has(&h, "Asgard's hold, built into the app"),
        "{:?}",
        labels(&h)
    );
    assert!(has(&h, "/ 180 SCU"));
}

#[test]
fn typing_a_hold_with_a_ship_known_keeps_it_for_that_ship() {
    let b = board_with_ship("ANVL_Asgard");
    let mut h = harness(CargoScreen::new(b.clone()), Prefs::default());
    let field = h
        .query_all_by_label("Ship hold (SCU)")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::SpinButton)
        .expect("the hold field");
    field.click();
    h.run();
    let field = h
        .query_all_by_label("Ship hold (SCU)")
        .find(|n| n.accesskit_node().role() != egui::accesskit::Role::Label)
        .expect("the hold field, editing");
    field.type_text("150");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert_eq!(
        b.current_ship().unwrap().my_hold,
        Some(150),
        "{:?}",
        labels(&h)
    );
    assert!(has(&h, "Asgard's hold, changed by you"), "{:?}", labels(&h));
}

#[test]
fn a_ship_with_no_layout_of_ours_gets_one_from_online_sizes() {
    let fetcher: ships::Fetcher = Arc::new(|model: &str| {
        Ok(format!(
            r#"{{"data":[{{"class_name":"{model}","name":"Cutter","cargo_capacity":4,
            "cargo_grids":[{{"width":2.5,"length":2.5,"height":1.25,"scu":4,"max_scu_box":1}}]}}]}}"#
        ))
    });
    let screen = CargoScreen::new(board_with_ship("DRAK_Cutter")).with_ship_fetcher(Some(fetcher));
    let mut h = harness(screen, Prefs::default());
    for _ in 0..50 {
        h.step();
        if has(&h, "placement guessed") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let all = labels(&h);
    assert!(
        has(
            &h,
            "layout from online sizes, placement guessed (online (star-citizen.wiki))"
        ),
        "{all:?}"
    );
    assert!(has(&h, "1 cargo grid (4 SCU)"), "{all:?}");
    assert!(has(&h, "Cutter's hold, online (star-citizen.wiki)"));
}

#[test]
fn crewing_picks_another_ship_for_this_launch() {
    let b = board_with_ship("ANVL_Asgard");
    b.set_crew(Some("RSI_Hermes"));
    let h = harness(CargoScreen::new(b), Prefs::default());
    assert!(has(&h, "Ship: Hermes"));
    assert!(has(&h, "picked by you (crewing)"));
    assert!(has(&h, "/ 288 SCU"));
}

#[test]
fn online_data_replaces_the_built_in_hold_and_says_so() {
    let fetcher: ships::Fetcher = Arc::new(|model: &str| {
        Ok(format!(
            r#"{{"data":[{{"class_name":"{model}","name":"Asgard","cargo_capacity":200,
            "cargo_grids":[{{"width":6.25,"length":11.25,"height":5,"scu":180,"max_scu_box":16}}]}}]}}"#
        ))
    });
    let screen = CargoScreen::new(board_with_ship("ANVL_Asgard")).with_ship_fetcher(Some(fetcher));
    let mut h = harness(screen, Prefs::default());
    for _ in 0..50 {
        h.step();
        if has(&h, "online (star-citizen.wiki)") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(has(&h, "Asgard's hold, online (star-citizen.wiki)"));
    assert!(has(&h, "/ 200 SCU"));
}

#[test]
fn a_failed_fetch_says_so_and_keeps_the_built_in_hold() {
    let fetcher: ships::Fetcher = Arc::new(|_: &str| Err("offline".into()));
    let screen = CargoScreen::new(board_with_ship("ANVL_Asgard")).with_ship_fetcher(Some(fetcher));
    let mut h = harness(screen, Prefs::default());
    for _ in 0..50 {
        h.step();
        if has(&h, "Could not fetch ship data") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(has(&h, "Could not fetch ship data for Asgard: offline"));
    assert!(has(&h, "built into the app"));
}

#[test]
fn a_corrected_layout_is_saved_on_this_pc() {
    let dir = tempfile::tempdir().unwrap();
    let b = CargoHandle::open(dir.path());
    let mut l = contracts();
    l.push(ship_line("RSI_Hermes"));
    b.apply_lines(&l);
    let mut h = harness(CargoScreen::new(b), Prefs::default());
    h.get_by_label("Correct the layout").click();
    h.run();
    assert!(has(&h, "Correct the layout: Hermes"));
    h.get_by_label("Save layout").click();
    h.run();
    assert!(has(&h, "layout changed by you"));
    let again = CargoHandle::open(dir.path());
    let ship = again.current_ship().unwrap();
    assert_eq!(ship.layout.unwrap().1, gc_cargo::layouts::LayoutFrom::You);
    // The ship file holds models only, never the entity id.
    let saved = std::fs::read_to_string(dir.path().join(ships::FILE_NAME)).unwrap();
    assert!(saved.contains("RSI_Hermes") && !saved.contains("1234567"));
}

#[test]
fn with_no_ship_line_it_says_how_the_ship_is_found() {
    let b = CargoHandle::in_memory();
    b.apply_lines(&contracts());
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("fly"));
    let h = harness(CargoScreen::new(b), prefs);
    assert!(has(&h, "Ship: not known yet"));
    assert!(has(&h, "I'm crewing a:"));
}

fn labels(h: &Harness<'static, St>) -> Vec<String> {
    h.query_all_by_label_contains("")
        .filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()))
        .collect()
}

#[test]
fn the_route_strip_lists_stops_with_the_hold_between_and_reorders() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("fly"));
    let mut h = harness(CargoScreen::new(board_with_ship("ANVL_Asgard")), prefs);
    let all = labels(&h);
    assert!(has(&h, "Route order"), "{all:?}");
    assert!(has(&h, "Suggested order"));
    let first = all
        .iter()
        .position(|l| l.starts_with("1. "))
        .map(|i| all[i].clone())
        .expect("a first stop");
    assert!(has(&h, "Drop 7 SCU Iron"), "{all:?}");
    assert!(has(&h, "Drop 16 SCU Hydrogen"));
    assert!(has(&h, "/ 180"));
    // Later moves the first stop to second; the order is remembered.
    // The buttons sit below every line of the first card, not beside them
    // (cards overlapped in the app on 2026-12-22).
    let later = h.query_all_by_label("Later").next().unwrap().rect();
    let words = h
        .query_all_by_label_contains("Pick up")
        .chain(h.query_all_by_label_contains("Drop "))
        .map(|n| n.rect())
        .filter(|r| r.intersects(later))
        .count();
    assert_eq!(words, 0, "card text under its buttons");
    h.query_all_by_label("Later").next().unwrap().click();
    h.run();
    assert!(has(&h, "Your order"), "{:?}", labels(&h));
    let name = first.trim_start_matches("1. ").to_string();
    assert!(has(&h, &format!("2. {name}")), "{:?}", labels(&h));
    let saved = h
        .state()
        .env
        .prefs
        .get(gc_cargo::strip::PREF_ORDER)
        .cloned()
        .unwrap();
    assert_eq!(saved[1], serde_json::json!(name));
    h.get_by_label("Back to the suggested order").click();
    h.run();
    assert!(has(&h, &format!("1. {name}")));
    assert!(has(&h, "Suggested order"));
}

#[test]
fn the_strip_warns_when_the_hold_is_too_small() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("fly"));
    prefs.set(PREF_SHIP_SCU, serde_json::json!(10));
    let h = harness(CargoScreen::new(board_with_ship("ANVL_Asgard")), prefs);
    assert!(has(&h, "more than the 10 SCU it holds"), "{:?}", labels(&h));
    assert!(has(&h, "over the hold"));
}

fn load_prefs() -> Prefs {
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("load"));
    prefs
}

#[test]
fn the_load_plan_fits_both_contracts_and_says_where_each_sits() {
    let mut h = harness(
        CargoScreen::new(board_with_ship("ANVL_Asgard")),
        load_prefs(),
    );
    let all = labels(&h);
    assert!(has(&h, "Load plan"), "{all:?}");
    assert!(has(&h, "Everything fits: 23 SCU"), "{all:?}");
    assert!(has(&h, "7 SCU Iron"), "{all:?}");
    assert!(has(&h, "16 SCU Hydrogen"));
    assert!(has(&h, "Grid 1"), "{all:?}");
    assert!(has(&h, "Tight load A"));
    assert!(has(&h, "Tight load B"));
    assert!(has(&h, "Colours by cargo type:"));
    // The ship's ends and sides are always marked.
    for m in ["BOW", "STERN", "PORT", "STARBOARD", "RAMP"] {
        assert!(has(&h, m), "{m} missing: {all:?}");
    }
    h.get_by_label("Tight load (whole ship)").click();
    h.run();
    assert!(has(&h, "Everything fits"));
}

#[test]
fn a_load_that_does_not_fit_says_what_to_leave() {
    let b = board_with_ship("ANVL_Asgard");
    b.set_layout(
        "ANVL_Asgard",
        Some(gc_cargo::layouts::Layout {
            ramp: gc_cargo::layouts::Ramp::Stern,
            grids: vec![gc_cargo::layouts::Place {
                w: 2,
                l: 4,
                h: 1,
                x: 0,
                y: 0,
                z: 0,
                max_box: 8,
                note: String::new(),
                load_from: None,
            }],
            note: String::new(),
            by_you: true,
        }),
    );
    let h = harness(CargoScreen::new(b), load_prefs());
    let all = labels(&h);
    assert!(has(&h, "! Does not fit"), "{all:?}");
    assert!(has(&h, "for a second trip"), "{all:?}");
    assert!(has(&h, "no room"), "{all:?}");
}

#[test]
fn the_load_plan_without_a_ship_says_how_to_get_one() {
    let b = CargoHandle::in_memory();
    b.apply_lines(&contracts());
    let h = harness(CargoScreen::new(b), load_prefs());
    assert!(has(&h, "Pick your ship first"), "{:?}", labels(&h));
}

#[test]
fn the_next_stop_says_what_to_unload_and_where_it_sits() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("fly"));
    let h = harness(CargoScreen::new(board_with_ship("ANVL_Asgard")), prefs);
    let all = labels(&h);
    assert!(
        all.iter()
            .any(|l| l.starts_with("Unload block ") && l.contains("Grid 1")),
        "{all:?}"
    );
}

#[test]
fn plan_cards_say_where_each_contract_sits() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("plan"));
    prefs.set(gc_cargo::PREF_DENSITY, serde_json::json!("full"));
    let h = harness(CargoScreen::new(board_with_ship("ANVL_Asgard")), prefs);
    let all = labels(&h);
    let sits: Vec<_> = all
        .iter()
        .filter(|l| l.starts_with("Cargo sits: block "))
        .collect();
    assert_eq!(sits.len(), 2, "{all:?}");
    assert!(has(&h, "(metals, blue), Grid 1"), "{all:?}");
}

#[test]
fn a_delivered_contract_clears_its_blocks_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let b = CargoHandle::open(dir.path());
    let mut l = contracts();
    l.push(ship_line("ANVL_Asgard"));
    b.apply_lines(&l);
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("load"));
    let mut h = harness(CargoScreen::new(b.clone()), prefs);
    assert!(has(&h, "Everything fits: 23 SCU"), "{:?}", labels(&h));
    let file = dir.path().join(gc_cargo::loadplan::FILE_NAME);
    let before: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let iron: Vec<_> = before["boxes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["missionId"] == M1)
        .cloned()
        .collect();
    b.apply_lines(&[p(&format!("<2026-06-28T18:30:00.000Z> [Notice] <EndMission> Ending mission for player. MissionId[{M2}] Player[TestPilot] PlayerId[1] CompletionType[Complete] Reason[Mission Ended] [Team_MissionFeatures][Missions]"))]);
    for _ in 0..3 {
        h.step();
    }
    assert!(has(&h, "Everything fits: 7 SCU"), "{:?}", labels(&h));
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let left = after["boxes"].as_array().unwrap();
    assert!(left.iter().all(|x| x["missionId"] == M1));
    let by_n = |v: &[serde_json::Value]| {
        let mut v = v.to_vec();
        v.sort_by_key(|x| x["n"].as_u64());
        v
    };
    assert_eq!(by_n(left), by_n(&iron), "the iron stays where it was");
}

fn trip(n: u32, origin: &str, dest: &str, secs: f64) -> gc_travel::Trip {
    gc_travel::Trip {
        at: format!("2026-06-01T10:00:{n:02}.000Z"),
        origin: origin.into(),
        dest: dest.into(),
        secs,
        model: "ANVL_Asgard".into(),
    }
}

fn travel(trips: Vec<gc_travel::Trip>) -> Arc<dyn gc_cargo::legs::Times> {
    let mut store = gc_travel::TripStore::memory();
    for t in trips {
        store.add(t);
    }
    Arc::new(gc_travel::TravelHandle::with_store(store))
}

#[test]
fn the_strip_shows_learned_leg_times_and_unmatched_places() {
    // Seraphim Station to HUR-L2 (the log's id for it), flown twice.
    let t = travel(vec![
        trip(1, "Seraphim Station", "LOC_RR_S1_L2", 100.0),
        trip(2, "Seraphim Station", "LOC_RR_S1_L2", 114.0),
    ]);
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("fly"));
    let screen = CargoScreen::new(board_with_ship("ANVL_Asgard")).with_travel(Some(t));
    let h = harness(screen, prefs);
    let all = labels(&h);
    assert!(has(&h, "\u{2192} 1 min 47 s, yours"), "{all:?}");
    assert!(has(&h, "\u{2192} no time yet"), "{all:?}");
    assert!(
        has(
            &h,
            "Known travel: 1 min 47 s over 1 of 2 legs. 1 leg with no time yet, not counted."
        ),
        "{all:?}"
    );
    assert!(
        has(
            &h,
            "Not matched to any trip you have flown: ARC-L1 Wide Forest Station."
        ),
        "{all:?}"
    );
}

#[test]
fn suggest_order_is_a_proposal_until_use_and_then_reorders_the_load() {
    let t = travel(vec![
        trip(1, "Seraphim Station", "LOC_RR_S1_L2", 107.0),
        trip(2, "HUR-L2 Faithful Dream Station", "LOC_RR_S3_L1", 300.0),
    ]);
    let screen = CargoScreen::new(board_with_ship("ANVL_Asgard")).with_travel(Some(t));
    let mut h = harness(screen, load_prefs());
    assert!(has(&h, "1. ARC-L1 Wide Forest Station"), "{:?}", labels(&h));
    h.get_by_label("Suggest order").click();
    h.run();
    let all = labels(&h);
    assert!(
        has(
            &h,
            "Suggested: Seraphim Station \u{2192} HUR-L2 Faithful Dream Station \u{2192} ARC-L1 Wide Forest Station"
        ),
        "{all:?}"
    );
    assert!(has(&h, "legs with no time: 0 instead of 1"), "{all:?}");
    // Only a proposal: the order and the saved preference are unchanged.
    assert!(has(&h, "1. ARC-L1 Wide Forest Station"));
    assert!(h
        .state()
        .env
        .prefs
        .get(gc_cargo::strip::PREF_ORDER)
        .is_none());
    h.get_by_label("Use this order").click();
    h.run();
    assert!(has(&h, "1. Seraphim Station"), "{:?}", labels(&h));
    assert!(has(&h, "3. ARC-L1 Wide Forest Station"));
    assert!(h
        .state()
        .env
        .prefs
        .get(gc_cargo::strip::PREF_ORDER)
        .is_some());
    // The load plan follows: hydrogen now comes off last, so goes deepest.
    assert!(
        has(&h, "drop at stop 3: ARC-L1 Wide Forest Station"),
        "{:?}",
        labels(&h)
    );
    assert!(has(&h, "drop at stop 2: HUR-L2 Faithful Dream Station"));
}

#[test]
fn suggest_order_says_so_when_nothing_is_known() {
    let screen = CargoScreen::new(board_with_ship("ANVL_Asgard")).with_travel(Some(travel(vec![])));
    let mut h = harness(screen, load_prefs());
    assert!(
        has(&h, "Travel: no leg has a time yet (2 legs)"),
        "{:?}",
        labels(&h)
    );
    h.get_by_label("Suggest order").click();
    h.run();
    assert!(
        has(&h, "No leg between these stops has a time yet"),
        "{:?}",
        labels(&h)
    );
}

#[test]
fn the_loading_side_can_be_set_in_correct_the_layout_too() {
    let dir = tempfile::tempdir().unwrap();
    let b = CargoHandle::open(dir.path());
    let mut l = contracts();
    l.push(ship_line("ANVL_Asgard"));
    b.apply_lines(&l);
    let mut h = harness(CargoScreen::new(b), load_prefs());
    h.get_by_label("Correct the layout").click();
    h.run();
    side_combo(&h, "Loads from").click();
    h.run();
    h.get_by_label("front (bow)").click();
    h.run();
    h.get_by_label("Save layout").click();
    h.run();
    h.run();
    let all = labels(&h);
    assert!(has(&h, "layout changed by you"), "{all:?}");
    assert_eq!(
        side_combo(&h, "Grid 1 loads from")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("front (bow)"),
        "{all:?}"
    );
    // The same choice is kept for the ship on this PC.
    let again = CargoHandle::open(dir.path());
    let h2 = harness(CargoScreen::new(again), load_prefs());
    assert_eq!(
        side_combo(&h2, "Grid 1 loads from")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("front (bow)")
    );
}

fn side_combo<'a>(h: &'a Harness<'static, St>, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label)
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::ComboBox)
        .expect("the loading side choice")
}

#[test]
fn a_grid_can_load_from_another_side_and_it_is_kept_per_ship() {
    let dir = tempfile::tempdir().unwrap();
    let b = CargoHandle::open(dir.path());
    let mut l = contracts();
    l.push(ship_line("ANVL_Asgard"));
    b.apply_lines(&l);
    let mut h = harness(CargoScreen::new(b), load_prefs());
    assert_eq!(
        side_combo(&h, "Grid 1 loads from")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("rear (stern), by the ramp")
    );
    side_combo(&h, "Grid 1 loads from").click();
    h.run();
    h.get_by_label("front (bow)").click();
    h.run();
    let all = labels(&h);
    assert!(
        has(&h, "Grid 1 now loads from the front (bow); planned again."),
        "{all:?}"
    );
    assert_eq!(
        side_combo(&h, "Grid 1 loads from")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("front (bow)")
    );
    assert!(has(&h, "Grid 1 loads from the front (bow)."), "{all:?}");
    assert!(has(&h, "Everything fits: 23 SCU"));
    // The iron comes off last: it goes deepest, now at the rear; the
    // hydrogen sits nearer the front.
    assert!(has(&h, "Grid 1, rear, centre"), "{all:?}");
    assert!(has(&h, "Grid 1, middle, centre"), "{all:?}");
    // Kept for this ship on this PC.
    let again = CargoHandle::open(dir.path());
    let h2 = harness(CargoScreen::new(again), load_prefs());
    assert_eq!(
        side_combo(&h2, "Grid 1 loads from")
            .accesskit_node()
            .value()
            .as_deref(),
        Some("front (bow)")
    );
}
