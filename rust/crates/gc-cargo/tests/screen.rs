//! Headless screen tests (egui_kittest) for the Cargo tab. Placeholder ids.

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_cargo::route::Position;
use gc_cargo::{CargoHandle, CargoScreen, View, PREF_SHIP_SCU, PREF_VIEW};
use gc_model::ParsedLine;
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Prefs, Remote, Screen};

const M1: &str = "11111111-1111-4111-8111-111111111111";
const M2: &str = "22222222-2222-4222-8222-222222222222";

fn p(line: &str) -> ParsedLine {
    gc_parse::parse_line(line).expect("parses")
}

fn lines() -> Vec<ParsedLine> {
    vec![
        p("<2026-06-28T18:00:00.000Z> Log started on Sat Jun 28 18:00:00 2026"),
        p(&format!("<2026-06-28T18:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Junior | Stellar Small Haul | from Seraphim Station <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{M1}], ObjectiveId: []")),
        p(&format!("<2026-06-28T18:02:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 0/7 SCU of Iron to HUR-L2 Faithful Dream Station: \" [8] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: [dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0] [Team_CoreGameplayFeatures][Missions][Comms]")),
        p(&format!("<2026-06-28T18:03:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 4/4 SCU of Gold to ARC-L1 Wide Forest Station: \" [9] to queue. New queue size: 2, MissionId: [{M2}], ObjectiveId: [dropoff_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb_0] [Team_CoreGameplayFeatures][Missions][Comms]")),
    ]
}

struct St {
    screen: CargoScreen,
    env: TestEnv,
    themed: bool,
}

fn harness(h: CargoHandle) -> Harness<'static, St> {
    harness_with(h, Prefs::default())
}

fn harness_with(h: CargoHandle, prefs: Prefs) -> Harness<'static, St> {
    let mut env = TestEnv::new(FakeLocal::new(), Remote::offline());
    env.prefs = prefs;
    let mut hn = Harness::builder()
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
                screen: CargoScreen::new(h),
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

#[test]
fn empty_board_says_how_it_fills() {
    let h = harness(CargoHandle::in_memory());
    assert!(has(&h, "No hauling contracts yet"));
}

#[test]
fn shows_the_route_and_finishes_and_clears() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness(board.clone());
    assert!(has(
        &h,
        "Stop group 1: Pick up at Seraphim Station (Crusader)"
    ));
    assert!(has(
        &h,
        "1. Drop 7 SCU Iron at HUR-L2 Faithful Dream Station (Hurston)"
    ));
    assert!(has(&h, "Stellar Small Haul"));
    // Fly view first: the next stop is the first drop-off.
    assert!(has(&h, "Next: drop off"));
    assert!(has(&h, "Drop: 7 SCU Iron"));
    h.get_by_label("Clear finished").click();
    h.run();
    assert!(has(&h, "Cleared 1 finished contract(s)."));
    assert_eq!(board.board().missions.len(), 1);
}

#[test]
fn new_lines_show_without_a_restart() {
    let board = CargoHandle::in_memory();
    let mut h = harness(board.clone());
    assert!(has(&h, "No hauling contracts yet"));
    board.apply_lines(&lines());
    h.run();
    assert!(has(&h, "Route"));
    assert_eq!(h.state().screen.route().total_scu, 7);
}

#[test]
fn a_saved_ship_hold_flags_extra_loads() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut prefs = Prefs::default();
    prefs.set(PREF_SHIP_SCU, serde_json::json!(4));
    let h = harness_with(board, prefs);
    assert!(has(&h, "7 SCU, more than your 4 SCU hold: about 2 loads"));
}

#[test]
fn plan_view_shows_contracts_by_status_and_is_remembered() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness(board);
    assert_eq!(h.state().screen.view(), View::Fly);
    h.get_by_label("Plan").click();
    h.run();
    assert_eq!(h.state().screen.view(), View::Plan);
    assert_eq!(h.state().env.prefs.str(PREF_VIEW), Some("plan"));
    assert!(has(&h, "Carrying (1)"));
    assert!(has(&h, "Done (1)"));
    assert!(has(&h, "Accepted (0)"));
    assert!(has(&h, "0 / 7 SCU delivered"));
    assert!(has(&h, "From Seraphim Station"));
}

#[test]
fn a_saved_plan_view_opens_on_plan() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("plan"));
    let h = harness_with(board, prefs);
    assert_eq!(h.state().screen.view(), View::Plan);
    assert!(has(&h, "Partly delivered (0)"));
}

#[test]
fn a_live_position_marks_the_stop_you_are_at() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness(board.clone());
    assert!(has(&h, "Location: not known"));
    board.set_position(Some(Position {
        places: vec![
            "Stanton".into(),
            "Hurston".into(),
            "HUR-L2 Faithful Dream Station".into(),
        ],
        source: "game telemetry (test)".into(),
    }));
    h.run();
    assert!(has(&h, "You are here"));
    assert!(has(&h, "Location from game telemetry (test)."));
}
