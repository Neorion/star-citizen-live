//! Headless screen tests (egui_kittest) for the Cargo tab. Placeholder ids.

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_cargo::{CargoHandle, CargoScreen, PREF_SHIP_SCU};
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
    assert!(has(&h, "Finished"));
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
    assert!(has(&h, "Suggested route"));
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
