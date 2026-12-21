//! Headless screen tests (egui_kittest) for the Game contracts tab.
//! Placeholder ids, made-up titles.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_cargo::contracts::{ContractsHandle, ContractsScreen, PREF_DENSITY, PREF_FILTER};
use gc_cargo::CargoHandle;
use gc_model::ParsedLine;
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Prefs, Remote, Screen};

const M1: &str = "11111111-1111-4111-8111-111111111111";
const M2: &str = "22222222-2222-4222-8222-222222222222";
const M3: &str = "33333333-3333-4333-8333-333333333333";
const O1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const O2: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const D1: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";

fn p(line: &str) -> ParsedLine {
    gc_parse::parse_line(line).expect("parses")
}

fn accept(t: &str, m: &str, title: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  {title}: \" [3] to queue. New queue size: 1, MissionId: [{m}], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]"))
}

fn marker(t: &str, m: &str, generator: &str, contract: &str, objective: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <CLocalMissionPhaseMarker::CreateMarker> Creating objective marker: missionId [{m}], generator name [{generator}], contract [{contract}], contractDefinitionId[{D1}], objectiveId [{objective}], markerEntityId [1], zoneHostId [2], position [x: 1.0, y: 2.0, z: 3.0] [Team_MissionFeatures][Missions]"))
}

fn new_objective(t: &str, m: &str, objective: &str, text: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: {text}: \" [4] to queue. New queue size: 2, MissionId: [{m}], ObjectiveId: [{objective}] [Team_CoreGameplayFeatures][Missions][Comms]"))
}

fn end(t: &str, m: &str, how: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <EndMission> Ending mission for player. MissionId[{m}] Player[TestPilot] PlayerId[1] CompletionType[{how}] Reason[Mission Ended] [Team_MissionFeatures][Missions]"))
}

/// An open bounty, a finished salvage job, and an open CleanAir haul.
fn lines() -> Vec<ParsedLine> {
    let drop = format!("dropoff_{O2}_0_0");
    vec![
        p("<2026-06-28T18:00:00.000Z> Log started on Sat Jun 28 18:00:00 2026"),
        marker(
            "2026-06-28T18:01:00.000Z",
            M1,
            "InterSec_KillShip",
            "InterSec_Bounty_Nyx_Easy",
            O1,
        ),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Placeholder Bounty Target <EM4>[300 Rep]</EM4>",
        ),
        new_objective("2026-06-28T18:01:00.000Z", M1, O1, "Neutralize Target"),
        marker(
            "2026-06-28T18:02:00.000Z",
            M2,
            "Adagio_ResourceGathering_ShipSalvage",
            "Adagio_RG_ShipSalvage_Stanton_Rank1_RMC_CMats",
            &format!("dropoff_{O1}_0"),
        ),
        accept(
            "2026-06-28T18:02:00.000Z",
            M2,
            "Placeholder Salvage Job <EM4>[100 Rep] [BP]*</EM4>",
        ),
        end("2026-06-28T18:30:00.000Z", M2, "Abandon"),
        marker(
            "2026-06-28T18:03:00.000Z",
            M3,
            "CleanAir",
            "CleanAir_Bulk_MedicalSupplies_0",
            &drop,
        ),
        accept(
            "2026-06-28T18:03:00.000Z",
            M3,
            "Placeholder Aid: Medical Cargo Haul",
        ),
        new_objective(
            "2026-06-28T18:03:00.000Z",
            M3,
            &drop,
            "Deliver 0/16 SCU of Medical Supplies to Placeholder Point",
        ),
    ]
}

struct St {
    screen: ContractsScreen,
    env: TestEnv,
    themed: bool,
}

/// The tab over the lines, with the Cargo board fed the same lines.
fn handles(lines: &[ParsedLine]) -> (ContractsHandle, CargoHandle) {
    let c = ContractsHandle::in_memory();
    let cargo = CargoHandle::in_memory();
    c.apply_lines(lines);
    cargo.apply_lines(lines);
    (c, cargo)
}

fn harness(h: ContractsHandle, cargo: CargoHandle, prefs: Prefs) -> Harness<'static, St> {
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
                screen: ContractsScreen::new(h, cargo),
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
fn the_tab_is_titled_and_says_what_it_is() {
    let (c, cargo) = handles(&[]);
    let s = ContractsScreen::new(c, cargo);
    assert_eq!(s.title(), "Game contracts");
    assert_eq!(s.id(), "game-contracts");
}

#[test]
fn an_empty_board_says_what_will_appear_and_that_payout_is_not_in_the_log() {
    let (c, cargo) = handles(&[]);
    let h = harness(c, cargo, Prefs::default());
    assert!(has(&h, "No contracts yet"));
    assert!(has(&h, "Accept any contract in game"));
    assert!(has(&h, "Payout is not in the game log"));
}

#[test]
fn the_tab_shows_active_and_done_sections() {
    let (c, cargo) = handles(&lines());
    let h = harness(c, cargo, Prefs::default());
    assert!(has(&h, "Active (2)"));
    assert!(has(&h, "Done this session (1)"));
    assert!(has(&h, "Placeholder Bounty Target"));
    assert!(has(&h, "Placeholder Salvage Job \u{b7} Salvage"));
    assert!(has(&h, "Abandoned"));
    // The haul carries its tag; the bounty its offered reputation.
    assert!(has(&h, "On the Cargo board"));
    assert!(has(&h, "300 Rep offered"));
    assert!(has(&h, "0 of 1 objectives"));
}

#[test]
fn compact_by_default_and_a_card_opens_to_its_objectives() {
    let (c, cargo) = handles(&lines());
    let mut h = harness(c, cargo, Prefs::default());
    assert_eq!(h.state().env.prefs.str(PREF_DENSITY), None);
    // The second line names the objective in progress.
    assert!(has(&h, "Neutralize Target \u{b7} Easy \u{b7} Nyx"));
    assert!(!has(&h, "Accepted at"));
    assert!(!has(&h, "InterSec_Bounty_Nyx_Easy"));
    assert_eq!(h.query_all_by_label("Show details").count(), 3);
    h.query_all_by_label("Show details").next().unwrap().click();
    h.run();
    assert_eq!(h.query_all_by_label("Hide details").count(), 1);
    assert_eq!(h.query_all_by_label_contains("Accepted at").count(), 1);
    assert!(has(&h, "in progress"));
    // Full opens every active card and is remembered.
    h.get_by_label("Full").click();
    h.run();
    assert_eq!(h.state().env.prefs.str(PREF_DENSITY), Some("full"));
    assert!(has(&h, "InterSec_Bounty_Nyx_Easy"));
    assert!(has(&h, "CleanAir_Bulk_MedicalSupplies_0"));
    assert!(has(
        &h,
        "Type: Delivery (read from the contract name, inferred)"
    ));
}

#[test]
fn the_family_chips_filter_and_are_remembered() {
    let (c, cargo) = handles(&lines());
    let mut h = harness(c.clone(), cargo.clone(), Prefs::default());
    for chip in ["All", "Bounty", "Delivery", "Salvage"] {
        assert!(
            h.query_by_role_and_label(Role::RadioButton, chip).is_some(),
            "{chip} chip"
        );
    }
    h.get_by_role_and_label(Role::RadioButton, "Salvage")
        .click();
    h.run();
    assert_eq!(h.state().env.prefs.str(PREF_FILTER), Some("Salvage"));
    assert!(has(&h, "Active (0)"));
    assert!(has(&h, "Done this session (1)"));
    assert!(!has(&h, "Placeholder Bounty Target"));
    // Opened again with the saved filter.
    let mut prefs = Prefs::default();
    prefs.set(PREF_FILTER, serde_json::json!("Salvage"));
    let mut h = harness(c, cargo, prefs);
    assert!(!has(&h, "Placeholder Bounty Target"));
    h.get_by_role_and_label(Role::RadioButton, "All").click();
    h.run();
    assert_eq!(h.state().env.prefs.str(PREF_FILTER), Some("all"));
    assert!(has(&h, "Placeholder Bounty Target"));
}

#[test]
fn mark_done_by_hand_then_undo() {
    let (c, cargo) = handles(&lines()[..4]);
    let mut h = harness(c.clone(), cargo, Prefs::default());
    h.get_by_label("Fix by hand").click();
    h.run();
    h.get_by_label("Mark done").click();
    h.run();
    assert!(has(&h, "Complete, set by you"));
    assert!(has(&h, "A later end line in the log still wins"));
    assert!(has(&h, "Done this session (1)"));
    h.get_by_label("Undo mark").click();
    h.run();
    assert!(has(&h, "Undid mark."));
    assert!(has(&h, "Active (1)"));
    assert!(c.board().contracts[M1].manual.is_none());
}

#[test]
fn clear_buttons_show_when_needed_and_undo_stays_on_an_empty_board() {
    let (c, cargo) = handles(&lines()[..4]);
    let mut h = harness(c.clone(), cargo.clone(), Prefs::default());
    assert!(!has(&h, "Clear carried over"));
    assert!(!has(&h, "Clear finished"));
    c.apply_lines(&[p(
        "<2026-06-29T10:00:00.000Z> Log started on Sun Jun 29 10:00:00 2026",
    )]);
    h.run();
    h.get_by_label("Clear carried over").click();
    h.run();
    assert!(has(&h, "Cleared 1 carried-over contract(s)."));
    assert!(c.board().contracts.is_empty());
    h.get_by_label("Undo clear").click();
    h.run();
    assert!(has(&h, "Active (1)"));
}

#[test]
fn resync_asks_for_this_boards_logs() {
    let (c, cargo) = handles(&lines());
    let mut h = harness(c, cargo, Prefs::default());
    h.get_by_label("Resync").click();
    h.run();
    assert!(has(&h, "Resync started"));
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, gc_screen::Action::Replay(n) if n == "contracts")));
}

#[test]
fn a_quiet_log_offers_a_resync() {
    let c = ContractsHandle::in_memory();
    let long_ago = std::time::Instant::now().checked_sub(gc_cargo::QUIET_LOG * 2);
    let Some(then) = long_ago else { return };
    c.apply_from(&lines(), gc_cargo::Source::Live, then);
    let h = harness(c, CargoHandle::in_memory(), Prefs::default());
    assert!(has(&h, "No new lines from Game.log"));
    assert!(has(&h, "Resync now"));
}
