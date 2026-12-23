//! Headless screen tests (egui_kittest) for the Cargo tab. Placeholder ids.

use egui::vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use gc_cargo::reader::TextReader;
use gc_cargo::route::Position;
use gc_cargo::{
    CargoHandle, CargoScreen, View, PREF_DENSITY, PREF_SHIP_SCU, PREF_SHOT_FOLDER, PREF_SHOT_WATCH,
    PREF_VIEW,
};
use gc_model::ParsedLine;
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Prefs, Remote, Screen};
use std::sync::Arc;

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
    harness_reading(h, prefs, None)
}

/// A harness whose screen reads screenshots with `reader` (none: as on a
/// system with no text reader).
fn harness_reading(
    h: CargoHandle,
    prefs: Prefs,
    reader: Option<Arc<dyn TextReader>>,
) -> Harness<'static, St> {
    // Tests of the button keep folder watching off unless they ask for it:
    // its timed repaints can outlast the harness's step limit on a busy PC.
    let mut prefs = prefs;
    if prefs.str(PREF_SHOT_WATCH).is_none() {
        prefs.set(PREF_SHOT_WATCH, serde_json::json!("off"));
    }
    harness_screen(CargoScreen::new(h).with_reader(reader), prefs)
}

fn harness_screen(screen: CargoScreen, prefs: Prefs) -> Harness<'static, St> {
    harness_sized(screen, prefs, 1100.0)
}

/// A harness `width` px wide (1100 px high: the ship line under the
/// toolbar took the room the third card picture needs at 1000).
fn harness_sized(screen: CargoScreen, prefs: Prefs, width: f32) -> Harness<'static, St> {
    let mut env = TestEnv::new(FakeLocal::new(), Remote::offline());
    env.prefs = prefs;
    let mut hn = Harness::builder()
        .with_size(vec2(width, 1100.0))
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
    // Full cards, so the details (pickups, From) show.
    let mut h = harness_with(board.clone(), full(Prefs::default()));
    assert_eq!(h.state().screen.view(), View::Fly);
    h.get_by_label("Plan").click();
    h.run();
    assert_eq!(h.state().screen.view(), View::Plan);
    assert_eq!(h.state().env.prefs.str(PREF_VIEW), Some("plan"));
    // Accepted until the game says the cargo is picked up.
    assert!(has(&h, "Accepted (1)"));
    assert!(has(&h, "Carrying (0)"));
    board.apply_lines(&[p(&format!("<2026-06-28T18:04:00.000Z> [Notice] <ObjectiveUpserted> Received ObjectiveUpserted push message for: mission_id {M1} - objective_id pickup_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0 - state MISSION_OBJECTIVE_STATE_COMPLETED - created 0 - flags=ShowInLog| [Team_GameServices][Missions]"))]);
    h.run();
    assert!(has(&h, "Carrying (1)"));
    assert!(has(&h, "Picked up 1 of 1"));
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
    assert!(has(
        &h,
        "You are at HUR-L2 Faithful Dream Station, reported by game telemetry (test)."
    ));
}

fn plan_prefs() -> Prefs {
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("plan"));
    prefs
}

/// `prefs` with every Plan card open.
fn full(mut prefs: Prefs) -> Prefs {
    prefs.set(PREF_DENSITY, serde_json::json!("full"));
    prefs
}

#[test]
fn a_quiet_log_with_open_contracts_shows_a_banner_and_resync() {
    let board = CargoHandle::in_memory();
    let Some(then) = std::time::Instant::now().checked_sub(gc_cargo::QUIET_LOG * 2) else {
        return; // the machine has been up for less than 20 minutes
    };
    board.apply_from(&lines(), gc_cargo::Source::Live, then);
    let mut h = harness(board.clone());
    assert!(has(&h, "No new lines from Game.log for 20 min"));
    h.get_by_label("Resync now").click();
    h.run();
    assert!(matches!(
        h.state().env.actions.last(),
        Some(gc_screen::Action::Replay(name)) if name == "cargo"
    ));
    // Fresh lines: no banner.
    board.apply_lines(&lines()[2..3]);
    h.run();
    assert!(!has(&h, "No new lines from Game.log"));
}

#[test]
fn the_toolbar_resync_asks_for_a_replay() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness(board);
    assert!(!has(&h, "No new lines from Game.log"));
    h.get_by_label("Resync").click();
    h.run();
    assert!(matches!(
        h.state().env.actions.last(),
        Some(gc_screen::Action::Replay(name)) if name == "cargo"
    ));
    assert!(has(&h, "Resync started"));
}

#[test]
fn full_resync_is_in_the_more_menu() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness(board);
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Full resync").click();
    h.run();
    assert!(matches!(
        h.state().env.actions.last(),
        Some(gc_screen::Action::Replay(name)) if name == "cargo"
    ));
    assert!(has(&h, "Full resync started"));
}

#[test]
fn a_running_resync_shows_how_far_it_is() {
    use gc_core::LineObserver;
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut o = board.observer();
    let mut h = harness(board);
    o.on_replay_start();
    o.on_replay_progress(0, 40);
    h.run();
    assert!(has(&h, "reading today's log first"));
    o.on_replay_progress(10, 40);
    h.run();
    assert!(has(&h, "Log files: 10 of 40"));
    o.on_replay_end();
    h.run();
    assert!(!has(&h, "Resync running"));
}

#[test]
fn mark_done_by_hand_then_undo() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness_with(board.clone(), plan_prefs());
    h.query_all_by_label("Fix by hand").next().unwrap().click();
    h.run();
    h.get_by_label("Mark done").click();
    h.run();
    assert!(has(&h, "completed, set by you"));
    assert!(has(&h, "A later end line in the log still wins"));
    assert!(board.board().missions[M1].manual.is_some());
    h.get_by_label("Undo mark").click();
    h.run();
    assert!(board.board().missions[M1].manual.is_none());
    assert!(has(&h, "Undid mark."));
}

#[test]
fn remove_then_restore() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness_with(board.clone(), plan_prefs());
    h.query_all_by_label("Fix by hand").next().unwrap().click();
    h.run();
    h.get_by_label("Remove").click();
    h.run();
    assert!(has(&h, "Removed (1)"));
    assert_eq!(board.board().removed.len(), 1);
    h.get_by_label("Restore").click();
    h.run();
    assert!(board.board().removed.is_empty());
    assert!(!has(&h, "Removed (1)"));
}

#[test]
fn fly_marks_a_stop_delivered_by_hand() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness(board.clone());
    h.get_by_label("Mark delivered here").click();
    h.run();
    assert!(board.board().missions[M1].outcome().is_some());
    assert!(has(&h, "Undo puts them back"));
    assert!(has(&h, "Undo mark delivered"));
}

// Board by location and typed-in SCU (H2 and H4). Made-up positions.

const WASTE: &str =
    "RedWind_Pyro_SupplyGrade_Solar_CFP_RuinToStation_Waste_CargoHauling_SingleToMulti2";

fn marker_at(mission: &str, objective: &str, x: f64) -> ParsedLine {
    p(&format!("<2026-06-28T18:01:00.000Z> [Notice] <CLocalMissionPhaseMarker::CreateMarker> Creating objective marker: missionId [{mission}], generator name [RedWind_Hauling], contract [{WASTE}], contractDefinitionId[cccccccc-cccc-4ccc-8ccc-cccccccccccc], objectiveId [{objective}], markerEntityId [1], zoneHostId [2], position [x: {x:.6}, y: 2.000000, z: 3.000000] [Team_MissionFeatures][Missions]"))
}

/// Two contracts from Ruin Station with no delivery lines: both drop at
/// one place, the first also at a second.
fn unnamed_stops() -> Vec<ParsedLine> {
    let accept = |m: &str| {
        p(&format!("<2026-06-28T18:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Member | Stellar Medium Haul | from Ruin Station <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{m}], ObjectiveId: []"))
    };
    vec![
        p("<2026-06-28T18:00:00.000Z> Log started on Sat Jun 28 18:00:00 2026"),
        marker_at(M1, "dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0", 100.0),
        marker_at(M1, "dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_1", 5000.0),
        marker_at(M1, "pickup_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0", 9000.0),
        accept(M1),
        marker_at(M2, "dropoff_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb_0", 100.0),
        marker_at(M2, "pickup_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb_0", 9000.0),
        accept(M2),
    ]
}

fn places_prefs() -> Prefs {
    let mut prefs = Prefs::default();
    prefs.set(PREF_VIEW, serde_json::json!("places"));
    prefs
}

#[test]
fn by_location_groups_pickups_and_drop_offs_by_place_and_is_remembered() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let mut h = harness(board.clone());
    h.get_by_label("By location").click();
    h.run();
    assert_eq!(h.state().screen.view(), View::Places);
    assert_eq!(h.state().env.prefs.str(PREF_VIEW), Some("places"));
    // The pickup is named by the contract titles, and says so.
    assert!(has(&h, "Ruin Station (Pyro)"));
    assert!(has(&h, "name from a contract title (inferred)"));
    assert!(has(&h, "Pick up here: 3 stop(s) with no amount in the log"));
    // The drop-offs have no name in the log: neutral labels, by position.
    assert!(has(&h, "Unnamed stop A"));
    assert!(has(&h, "Unnamed stop B"));
    assert!(has(&h, "no name in the log for this place yet"));
    assert!(has(
        &h,
        "Drop off here: 2 stop(s) with no amount in the log"
    ));
    assert!(has(
        &h,
        "To do: Stellar Medium Haul \u{b7} Waste \u{b7} SCU not in the log"
    ));
    assert!(has(&h, "Places to visit"));
    // The game completes a stop: it is ticked without a restart.
    board.apply_lines(&[p(&format!("<2026-06-28T18:20:00.000Z> [Notice] <ObjectiveUpserted> Received ObjectiveUpserted push message for: mission_id {M1} - objective_id dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_1 - state MISSION_OBJECTIVE_STATE_COMPLETED - created 0 - flags=ShowInLog| [Team_GameServices][Missions]"))]);
    h.run();
    assert!(has(&h, "Drop off here: all done"));
    assert!(has(&h, "Done: Stellar Medium Haul"));
}

#[test]
fn a_saved_by_location_view_opens_there_and_names_a_learned_place() {
    let board = CargoHandle::in_memory();
    let mut lines = unnamed_stops();
    // One delivery line names the place both contracts drop at.
    lines.push(p(&format!("<2026-06-28T18:02:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 0/75 SCU of Waste to Checkmate: \" [8] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: [dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0] [Team_CoreGameplayFeatures][Missions][Comms]")));
    board.apply_lines(&lines);
    let h = harness_with(board, places_prefs());
    assert_eq!(h.state().screen.view(), View::Places);
    assert!(has(&h, "Checkmate (Pyro)"));
    assert!(has(
        &h,
        "Drop off here: 75 SCU + 1 stop(s) with no amount in the log"
    ));
    assert!(has(&h, "75 SCU (from the log)"));
    // The other drop-off place is the only unnamed one.
    assert!(has(&h, "Unnamed stop A"));
    assert!(!has(&h, "Unnamed stop B"));
}

#[test]
fn type_in_the_scu_for_a_stop_then_undo() {
    use egui::accesskit::Role;
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let mut h = harness_with(board.clone(), full(places_prefs()));
    let k0 = "dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0";
    // One button per drop-off stop with no amount; none on pickups.
    assert_eq!(h.query_all_by_label("Type in SCU").count(), 3);
    h.query_all_by_label("Type in SCU").next().unwrap().click();
    h.run();
    h.get_by_role(Role::TextInput).focus();
    h.run();
    h.get_by_role(Role::TextInput).type_text("75");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(board.board().missions[M1].parcels[k0].scu_typed, Some(75));
    assert!(has(&h, "Saved 75 SCU, typed in"));
    assert!(has(&h, "75 SCU (typed in)"));
    assert!(has(
        &h,
        "Drop off here: 75 SCU (75 typed in) + 1 stop(s) with no amount in the log"
    ));
    assert!(has(&h, "Change SCU"));
    // The Plan card says the same, under the same place label.
    h.get_by_label("Plan").click();
    h.run();
    assert!(has(&h, "Unnamed stop A: 75 SCU, typed in"));
    assert!(has(&h, "Unnamed stop B: SCU not in the log"));
    h.get_by_label("Undo typed SCU").click();
    h.run();
    assert_eq!(board.board().missions[M1].parcels[k0].scu_typed, None);
    assert!(!has(&h, "75 SCU, typed in"));
    // An amount from the log takes the button away.
    board.apply_lines(&[p(&format!("<2026-06-28T18:02:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 0/60 SCU of Waste to Checkmate: \" [8] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: [{k0}] [Team_CoreGameplayFeatures][Missions][Comms]"))]);
    h.get_by_label("By location").click();
    h.run();
    assert!(has(&h, "60 SCU (from the log)"));
    assert_eq!(h.query_all_by_label("Type in SCU").count(), 2);
}

#[test]
fn cancel_leaves_the_amount_alone() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let mut h = harness_with(board.clone(), places_prefs());
    h.query_all_by_label("Type in SCU").next().unwrap().click();
    h.run();
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(h.query_all_by_label("Type in SCU").count(), 3);
    assert!(board
        .board()
        .missions
        .values()
        .all(|m| m.parcels.values().all(|p| p.scu_typed.is_none())));
}

// Naming a place by hand, and typed-in SCU in the Fly view (H8, H9).

#[test]
fn name_an_unnamed_place_then_undo() {
    use egui::accesskit::Role;
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let mut h = harness_with(board.clone(), full(places_prefs()));
    // One button per place the log has not named; none on Ruin Station.
    assert_eq!(h.query_all_by_label("Name this place").count(), 2);
    h.query_all_by_label("Name this place")
        .next()
        .unwrap()
        .click();
    h.run();
    h.get_by_role(Role::TextInput).focus();
    h.run();
    h.get_by_role(Role::TextInput).type_text("Checkmate");
    h.run();
    h.get_by_label("Save name").click();
    h.run();
    assert!(has(&h, "Checkmate (Pyro)"));
    assert!(has(&h, "named by you"));
    assert!(has(&h, "Named \"Checkmate\", by you"));
    assert!(has(&h, "Rename"));
    assert!(!has(&h, "Unnamed stop A"));
    assert_eq!(board.places().named(), 2);
    // The Plan card uses the same name.
    h.get_by_label("Plan").click();
    h.run();
    assert!(has(&h, "Checkmate: SCU not in the log"));
    h.get_by_label("Undo place name").click();
    h.run();
    assert!(has(&h, "Unnamed stop A: SCU not in the log"));
    assert_eq!(board.places().named(), 1);
}

#[test]
fn a_typed_in_amount_shows_in_the_fly_view() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    board.set_scu(
        M1,
        "dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0",
        Some(75),
    );
    let mut prefs = Prefs::default();
    prefs.set(PREF_SHIP_SCU, serde_json::json!(100));
    let mut h = harness_with(board.clone(), prefs);
    assert_eq!(h.state().screen.view(), View::Fly);
    assert!(has(&h, "Drop 75 SCU Waste at Unnamed stop A (typed in)"));
    assert!(has(&h, "Hold: about 75 / 100 SCU"));
    assert_eq!(h.state().screen.route().total_scu, 75);
    // The game tracks that stop: the Fly card says so and leads with it.
    board.apply_lines(&[p(&format!("<2026-06-28T18:10:00.000Z> [Notice] <ObjectiveUpserted> Received ObjectiveUpserted push message for: mission_id {M1} - objective_id dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0 - state MISSION_OBJECTIVE_STATE_INPROGRESS - created 0 - flags=ShowInLog| [Team_GameServices][Missions]"))]);
    h.run();
    assert!(has(&h, "Next: drop off"));
    assert!(has(&h, "tracked in game"));
    assert!(has(&h, "Drop: 75 SCU Waste (typed in)"));
    h.get_by_label("Plan").click();
    h.run();
    assert!(has(&h, "SCU to move (part typed in)"));
}

// Contract details from screenshots (cargo planner Phase 3, first slice).

/// Stands in for the Windows text reader: the text by file name.
struct FakeReader;

impl TextReader for FakeReader {
    fn read(&self, file: &std::path::Path) -> Result<Vec<String>, String> {
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        let contract = |objectives: &[&str]| {
            let mut l = vec!["Contracted By", "PRIMARY OBJECTIVES"];
            l.extend(objectives);
            l.push("ABANDON");
            l.into_iter().map(str::to_string).collect()
        };
        Ok(match name.as_str() {
            "two-1.png" | "two-2.png" => contract(&[
                "O Deliver 0/75 SCU of Waste to Checkmate at the L4",
                "Lagrange of Pyro Il.",
                "o Collect Waste from Ruin Station.",
                "O Deliver 0/40 SCU of Waste to Starlight Service Station.",
            ]),
            "one.png" | "one-2.png" => contract(&[
                "Deliver 0/60 SCU of Waste to Checkmate at the L4 Lagrange of Pyro II.",
                "o Collect Waste from Ruin Station.",
            ]),
            "to.png" => contract(&[
                "Deliver 0/75 SCU of Waste to Placeholder Station.",
                "o Collect Waste from Placeholder Yard.",
            ]),
            "multi.png" => contract(&[
                "Deliver 0/141 SCU of Waste to Placeholder Station.",
                "o Collect Waste from Placeholder Yard.",
                "O Collect Waste from Placeholder Dock.",
            ]),
            "five.png" => contract(&[
                "Deliver 0/1 SCU of Waste to Orbituary.",
                "Deliver 0/2 SCU of Waste to Endgame.",
                "Deliver 0/3 SCU of Waste to Rat's Nest.",
                "Deliver 0/4 SCU of Waste to Dudley and Daughters.",
                "Deliver 0/5 SCU of Waste to Megumi Refueling.",
            ]),
            _ => vec!["FPS 60".to_string()],
        })
    }
}

fn shots(files: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for f in files {
        std::fs::write(dir.path().join(f), b"x").unwrap();
    }
    dir
}

fn folder_prefs(dir: &tempfile::TempDir) -> Prefs {
    let mut prefs = plan_prefs();
    prefs.set(
        PREF_SHOT_FOLDER,
        serde_json::json!(dir.path().to_string_lossy()),
    );
    prefs
}

/// Opens every closed Plan card.
fn open_all(h: &mut Harness<'static, St>) {
    while h.query_all_by_label("Show details").next().is_some() {
        h.query_all_by_label("Show details").next().unwrap().click();
        h.run();
    }
}

/// Closes every open Plan card.
fn close_all(h: &mut Harness<'static, St>) {
    while h.query_all_by_label("Hide details").next().is_some() {
        h.query_all_by_label("Hide details").next().unwrap().click();
        h.run();
    }
}

/// Steps until the helper threads have read the folder and cut the drafts'
/// pictures.
fn wait_read(h: &mut Harness<'static, St>) {
    let t0 = std::time::Instant::now();
    // A fixed number of steps first: starting a read can take more frames to
    // settle than `run`'s limit on a slow machine (seen on GitHub's Windows
    // runner: 6 steps against a limit of 4).
    h.run_steps(8);
    while h.state().screen.reading_shots() || h.state().screen.cutting_pictures() {
        assert!(
            t0.elapsed().as_secs() < 20,
            "the folder read never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    // Fixed steps, not `run`: with folder watching on, its helper thread
    // can wake a frame after `run`'s limit on a busy PC.
    h.run_steps(8);
}

#[test]
fn choose_the_screenshot_folder_then_read_it() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = shots(&["one.png", "flight.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), plan_prefs(), Some(reader));
    assert_eq!(h.state().screen.shot_folder(), None);
    // No folder yet: the button asks for one.
    h.get_by_label("Read screenshots").click();
    h.run();
    let id = match h.state().env.actions.last() {
        Some(gc_screen::Action::Pick {
            id,
            kind: gc_screen::PickKind::Folder,
        }) => *id,
        _ => panic!("no folder pick"),
    };
    // A pick for another screen is ignored; a cancelled one changes nothing.
    let folder = dir.path().to_string_lossy().into_owned();
    h.state_mut()
        .screen
        .on_shell(&gc_screen::ShellEvent::Picked {
            id: 1,
            paths: vec![folder.clone()],
        });
    h.run();
    assert_eq!(h.state().screen.shot_folder(), None);
    h.state_mut()
        .screen
        .on_shell(&gc_screen::ShellEvent::Picked {
            id,
            paths: vec![folder.clone()],
        });
    wait_read(&mut h);
    // The folder is remembered, and was read straight away.
    assert_eq!(h.state().screen.shot_folder(), Some(folder.as_str()));
    assert_eq!(
        h.state().env.prefs.str(PREF_SHOT_FOLDER),
        Some(folder.as_str())
    );
    assert!(has(&h, "Read 2 screenshot(s)"));
    assert!(has(&h, "From your screenshots"));
    assert_eq!(h.state().screen.drafts(), 1);
    // More > Choose screenshot folder asks again, without reading.
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Choose screenshot folder").click();
    h.run();
    assert!(matches!(
        h.state().env.actions.last(),
        Some(gc_screen::Action::Pick { id: again, .. }) if *again != id
    ));
}

#[test]
fn fill_contracts_from_screenshots_without_adding_any() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = shots(&[
        "two-1.png",
        "two-2.png",
        "one.png",
        "five.png",
        "flight.png",
    ]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    // Five screenshots: two of one contract make one draft, one more
    // draft, and the five-stop contract fits nothing on the board.
    assert!(has(&h, "Read 5 screenshot(s)"));
    assert!(has(&h, "2 contract(s) to fill in"));
    assert!(has(&h, "1 contract(s) that match no open contract"));
    assert!(has(&h, "on 2 screenshot(s)"));
    assert!(has(
        &h,
        "60 SCU Waste to Checkmate at the L4 Lagrange of Pyro II"
    ));
    assert_eq!(board.board().missions.len(), 2);
    // Fill both in.
    while h.state().screen.drafts() > 0 {
        h.query_all_by_label("Fill in").next().unwrap().click();
        h.run();
    }
    assert!(has(&h, "Filled in from your screenshot"));
    let b = board.board();
    assert_eq!(b.missions.len(), 2, "no contract was added");
    let amounts: Vec<u32> = b
        .missions
        .values()
        .flat_map(|m| m.parcels.values())
        .filter_map(|p| p.amount())
        .map(|a| a.0)
        .collect();
    assert_eq!(amounts.iter().sum::<u32>(), 175, "{amounts:?}");
    // Both contracts stop at the first place: the one-stop screenshot
    // named it, which placed the other contract's two stops. Each stop's
    // source shows on the open cards.
    open_all(&mut h);
    assert!(has(&h, "SCU, from screenshot"));
    assert!(!has(&h, "SCU not in the log"));
    assert!(has(&h, "SCU to move (part from screenshots)"));
    close_all(&mut h);
    // A second press offers nothing again; the unmatched one is re-read.
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert!(has(&h, "Read 1 screenshot(s)"));
    assert!(has(&h, "4 skipped as already read"));
    assert_eq!(h.state().screen.drafts(), 0);
    // Undo takes the last fill back.
    h.get_by_label("Undo screenshot fill").click();
    h.run();
    open_all(&mut h);
    assert!(has(&h, "SCU not in the log"));
}

#[test]
fn skip_a_draft_and_no_reader_on_this_system() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = shots(&["one.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    let before = board.board();
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    h.get_by_label("Skip").click();
    h.run();
    assert!(has(&h, "Skipped"));
    assert_eq!(board.board(), before);
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert!(has(&h, "1 skipped as already read"));
    // With no text reader the button is there but off.
    let mut h = harness_reading(board, folder_prefs(&dir), None);
    h.get_by_label("Read screenshots").click();
    h.run();
    assert!(!h.state().screen.reading_shots());
    assert!(!has(&h, "Read 1 screenshot(s)"));
}

// Compact Plan cards and the density switch.

#[test]
fn compact_is_the_default_and_sums_up_a_contract() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let h = harness_with(board, plan_prefs());
    assert_eq!(h.state().env.prefs.str(PREF_DENSITY), None);
    assert!(has(&h, "Stellar Small Haul"));
    assert!(has(&h, "0 / 7 SCU delivered"));
    assert!(has(
        &h,
        "Seraphim Station \u{2192} HUR-L2 Faithful Dream Station \u{b7} Iron"
    ));
    assert!(has(&h, "0 of 1 stops"));
    // The details wait until the card is opened.
    assert!(!has(&h, "Cargo: Iron"));
    assert!(!has(&h, "From Seraphim Station"));
    assert!(has(&h, "Show details"));
}

#[test]
fn a_contract_with_no_amounts_asks_for_them() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let mut h = harness_with(board, plan_prefs());
    assert!(has(&h, "SCU not in the log"));
    assert!(has(&h, "Ruin Station \u{2192}"));
    assert_eq!(h.query_all_by_label("Type in SCU").count(), 0);
    // The contract with two stops: the button opens it.
    h.get_by_label("Add amounts (2)").click();
    h.run();
    assert!(has(&h, "Unnamed stop A: SCU not in the log"));
    assert!(has(&h, "Unnamed stop B: SCU not in the log"));
    assert_eq!(h.query_all_by_label("Type in SCU").count(), 2);
    assert!(has(&h, "Add amounts (1)"), "the other card stays closed");
}

#[test]
fn the_density_switch_changes_and_is_remembered() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    let mut h = harness_with(board.clone(), plan_prefs());
    assert!(!has(&h, "Cargo: Iron"));
    h.get_by_label("Full").click();
    h.run();
    assert_eq!(h.state().env.prefs.str(PREF_DENSITY), Some("full"));
    assert!(has(&h, "Cargo: Iron"));
    h.get_by_label("Compact").click();
    h.run();
    assert_eq!(h.state().env.prefs.str(PREF_DENSITY), Some("compact"));
    assert!(!has(&h, "Cargo: Iron"));
    // A saved "full" opens that way; the switch shows on Plan only.
    let h = harness_with(board.clone(), full(plan_prefs()));
    assert!(has(&h, "Cargo: Iron"));
    let h = harness_with(board, full(Prefs::default()));
    assert!(!has(&h, "Compact"));
}

#[test]
fn a_done_contract_is_a_one_line_row_that_can_open() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&lines());
    // Even with every card open, the Done row stays one line.
    let mut h = harness_with(board, full(plan_prefs()));
    assert!(has(&h, "Done (1)"));
    assert!(h.query_all_by_label("completed").next().is_some());
    assert!(!has(&h, "4 / 4 SCU delivered"));
    h.get_by_label("Show details").click();
    h.run();
    assert!(has(&h, "4 / 4 SCU delivered"));
    assert!(has(&h, "completed, from game log"));
    h.get_by_label("Hide details").click();
    h.run();
    assert!(!has(&h, "4 / 4 SCU delivered"));
}

#[test]
fn opening_one_card_shows_only_its_details() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let mut h = harness_with(board, plan_prefs());
    assert_eq!(h.query_all_by_label("Show details").count(), 2);
    assert!(!has(&h, "From Ruin Station"));
    h.query_all_by_label("Show details").next().unwrap().click();
    h.run();
    assert_eq!(h.query_all_by_label("Hide details").count(), 1);
    assert_eq!(h.query_all_by_label("Show details").count(), 1);
    assert_eq!(h.query_all_by_label("From Ruin Station").count(), 1);
    // The keyboard closes it again: focus the caret, press Enter.
    h.get_by_label("Hide details").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.query_all_by_label("Show details").count(), 2);
    assert!(!has(&h, "From Ruin Station"));
}

// Screenshots that could be more than one contract, and the picture kept
// with a contract (cargo planner Phase 3, second slice). Made-up
// contracts and positions.

/// Two one-stop contracts from Ruin Station that nothing in the log tells
/// apart: no amounts, no drop-off names. The first stops at x = 100, the
/// second at `second_x` (100 too: the same place, identical contracts).
fn look_alikes(second_x: f64) -> Vec<ParsedLine> {
    let accept = |m: &str| {
        p(&format!("<2026-06-28T18:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Member | Stellar Medium Haul | from Ruin Station <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{m}], ObjectiveId: []"))
    };
    vec![
        p("<2026-06-28T18:00:00.000Z> Log started on Sat Jun 28 18:00:00 2026"),
        marker_at(M1, "dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0", 100.0),
        marker_at(M1, "pickup_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0", 9000.0),
        accept(M1),
        marker_at(
            M2,
            "dropoff_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb_0",
            second_x,
        ),
        marker_at(M2, "pickup_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb_0", 9000.0),
        accept(M2),
    ]
}

/// The screenshot amount on each contract's one stop (`None`: none).
fn shot_amounts(board: &CargoHandle) -> Vec<Option<u32>> {
    let b = board.board();
    [M1, M2]
        .iter()
        .map(|m| {
            b.missions[*m]
                .parcels
                .values()
                .next()
                .and_then(|p| p.amount())
                .map(|a| a.0)
        })
        .collect()
}

fn count(h: &Harness<'static, St>, label: &str) -> usize {
    h.query_all_by_label(label).count()
}

#[test]
fn a_screenshot_that_fits_two_contracts_is_picked_on_the_plan_view() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&look_alikes(5000.0));
    let dir = shots(&["one.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    // The Fly view: no cards to mark.
    let mut prefs = Prefs::default();
    prefs.set(
        PREF_SHOT_FOLDER,
        serde_json::json!(dir.path().to_string_lossy()),
    );
    let mut h = harness_reading(board.clone(), prefs, Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert_eq!(h.state().screen.drafts(), 1);
    assert!(has(
        &h,
        "Could be one of 2 contracts: pick one on the Plan view."
    ));
    assert_eq!(count(&h, "Fill in"), 0);
    assert_eq!(count(&h, "Could be this one"), 0);
    // "Show which" goes to the Plan view, where both are marked and open.
    h.get_by_label("Show which").click();
    h.run();
    assert_eq!(h.state().screen.view(), View::Plan);
    assert_eq!(h.state().env.prefs.str(PREF_VIEW), Some("plan"));
    assert!(has(&h, "They are marked \"Could be this one\"."));
    assert_eq!(count(&h, "Could be this one"), 2);
    assert_eq!(count(&h, "Use for this contract"), 2);
    assert_eq!(count(&h, "Show details"), 0, "candidate cards are open");
    // The player picks one: it is filled, and the marks go.
    h.query_all_by_label("Use for this contract")
        .next()
        .unwrap()
        .click();
    h.run();
    let amounts = shot_amounts(&board);
    assert_eq!(
        amounts.iter().filter(|a| **a == Some(60)).count(),
        1,
        "{amounts:?}"
    );
    assert!(amounts.contains(&None), "{amounts:?}");
    assert!(has(&h, "Filled in from your screenshot"));
    assert_eq!(h.state().screen.drafts(), 0);
    assert_eq!(count(&h, "Could be this one"), 0);
    assert_eq!(count(&h, "Use for this contract"), 0);
    assert!(!has(&h, "From your screenshots"));
    assert!(has(&h, "Undo screenshot fill"));
}

#[test]
fn identical_contracts_are_filled_one_after_the_other_from_one_draft() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&look_alikes(100.0));
    // Two screenshots of the same screen: one for each contract.
    let dir = shots(&["one.png", "one-2.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert_eq!(h.state().screen.drafts(), 1);
    assert!(has(&h, "on 2 screenshot(s)"));
    assert_eq!(count(&h, "Use for this contract"), 2);
    h.query_all_by_label("Use for this contract")
        .next()
        .unwrap()
        .click();
    h.run();
    // The draft stays for the other contract, which is now the only one.
    assert_eq!(h.state().screen.drafts(), 1);
    let amounts = shot_amounts(&board);
    assert!(
        amounts.contains(&Some(60)) && amounts.contains(&None),
        "{amounts:?}"
    );
    assert_eq!(count(&h, "Could be this one"), 0);
    assert_eq!(count(&h, "Fill in"), 1);
    h.get_by_label("Fill in").click();
    h.run();
    assert_eq!(shot_amounts(&board), [Some(60), Some(60)]);
    assert_eq!(h.state().screen.drafts(), 0);
    // Both screenshots are dealt with.
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert!(has(&h, "2 skipped as already read"));
    assert_eq!(h.state().screen.drafts(), 0);
}

#[test]
fn skipping_a_draft_takes_the_marks_off() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&look_alikes(5000.0));
    let dir = shots(&["one.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    let before = board.board();
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    // On the Plan view already: the first draft to pick is marked.
    assert_eq!(count(&h, "Could be this one"), 2);
    h.get_by_label("Skip").click();
    h.run();
    assert!(has(&h, "Skipped"));
    assert_eq!(h.state().screen.drafts(), 0);
    assert_eq!(count(&h, "Could be this one"), 0);
    assert_eq!(count(&h, "Use for this contract"), 0);
    assert_eq!(board.board(), before);
}

/// [`FakeReader`] that also gives word boxes, so the contract panel can
/// be found on the screenshot (a made-up 400 x 200 screen).
struct PanelReader;

impl TextReader for PanelReader {
    fn read(&self, file: &std::path::Path) -> Result<Vec<String>, String> {
        FakeReader.read(file)
    }

    fn read_page(&self, file: &std::path::Path) -> Result<gc_cargo::reader::Page, String> {
        use gc_cargo::reader::{Page, Word};
        let word = |text: &str, x: f32, y: f32, w: f32| Word {
            text: text.into(),
            x,
            y,
            w,
            h: 10.0,
        };
        Ok(Page {
            lines: self.read(file)?,
            words: vec![
                word("OFFERS", 10.0, 10.0, 40.0),
                word("ACCEPTED", 60.0, 10.0, 60.0),
                word("OBJECTIVES", 50.0, 50.0, 60.0),
                word("ABANDON", 10.0, 150.0, 50.0),
                word("TRACK", 200.0, 150.0, 40.0),
            ],
            width: 400,
            height: 200,
        })
    }
}

#[test]
fn a_filled_contract_keeps_a_picture_that_opens_large() {
    let data = tempfile::tempdir().unwrap();
    let board = CargoHandle::open(&data.path().join("cargo"));
    board.apply_lines(&unnamed_stops());
    // A real (made-up, grey) screenshot, so a picture can be cut from it.
    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::from_pixel(400, 200, image::Rgb([90, 90, 90]))
        .save(dir.path().join("one.png"))
        .unwrap();
    let reader: Arc<dyn TextReader> = Arc::new(PanelReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    assert_eq!(count(&h, "Picture of the contract screen"), 0);
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    h.get_by_label("Fill in").click();
    h.run();
    let file = board.shot_image_path(M2).expect("a picture is kept");
    assert!(file.is_file());
    // The closed card shows the picture icon; a click opens the card.
    assert_eq!(count(&h, "Picture of the contract screen"), 1);
    assert_eq!(count(&h, "Show the picture larger"), 0);
    h.get_by_label("Picture of the contract screen").click();
    h.run();
    assert_eq!(count(&h, "Picture of the contract screen"), 0);
    assert_eq!(count(&h, "Show the picture larger"), 1);
    // The thumbnail shows it large; Close closes it.
    h.get_by_label("Show the picture larger").click();
    h.run();
    assert!(has(&h, "Contract screen, enlarged"));
    h.get_by_label("Close").click();
    h.run();
    assert!(!has(&h, "Contract screen, enlarged"));
    // And so does Escape.
    h.get_by_label("Show the picture larger").click();
    h.run();
    assert!(has(&h, "Contract screen, enlarged"));
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!has(&h, "Contract screen, enlarged"));
    assert!(has(&h, "Show the picture larger"));
    drop(h);
    // A picture file that cannot be read: a plain note, nothing else.
    std::fs::write(&file, b"not a picture").unwrap();
    let mut h = harness_reading(board, folder_prefs(&dir), None);
    h.get_by_label("Picture of the contract screen").click();
    h.run();
    assert!(has(&h, "Picture could not be loaded"));
    assert_eq!(count(&h, "Show the picture larger"), 0);
}

// The screenshot's picture while choosing, before any fill.

const SHOT_THUMB: &str = "Show the contract screenshot larger";
const SHOT_LARGE: &str = "Contract screenshot, enlarged";
const NO_PANEL: &str = "No picture: the contract panel could not be found on this screenshot";

/// A folder with one real (made-up, grey) 400 x 200 screenshot, so
/// [`PanelReader`] finds a panel to cut out.
fn grey_shot() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    image::RgbImage::from_pixel(400, 200, image::Rgb([90, 90, 90]))
        .save(dir.path().join("one.png"))
        .unwrap();
    dir
}

/// `b` starts right of `a` and its top is level with part of `a`.
fn beside(a: egui::Rect, b: egui::Rect) -> bool {
    b.left() >= a.right() - 0.5 && b.top() <= a.bottom() && b.bottom() >= a.top()
}

/// `b` is beside `a`, or (on a card too narrow for both on one line)
/// straight under it, with no more than a small gap.
fn next_to(a: egui::Rect, b: egui::Rect) -> bool {
    beside(a, b)
        || (b.top() >= a.bottom() - 0.5
            && b.top() - a.bottom() <= 12.0
            && b.left() < a.right()
            && b.right() > a.left())
}

#[test]
fn a_draft_that_fits_two_contracts_shows_its_screenshot_on_each() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&look_alikes(5000.0));
    let dir = grey_shot();
    let reader: Arc<dyn TextReader> = Arc::new(PanelReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert_eq!(h.state().screen.drafts(), 1);
    // On the Plan view the two candidates are marked: the picture shows in
    // the drafts panel and on each candidate card, by its button (on a
    // four-column board the card is too narrow for both on one line).
    assert_eq!(count(&h, "Could be this one"), 2);
    assert_eq!(count(&h, SHOT_THUMB), 3);
    assert!(!has(&h, NO_PANEL));
    let thumbs = rects(&h, SHOT_THUMB);
    let uses = rects(&h, "Use for this contract");
    for u in &uses {
        assert!(
            thumbs.iter().any(|t| next_to(*t, *u)),
            "{thumbs:?} {uses:?}"
        );
    }
    let show = rects(&h, "Show which")[0];
    assert!(beside(thumbs[0], show), "{thumbs:?} {show:?}");
    // A click shows it large; Close closes it.
    h.query_all_by_label(SHOT_THUMB).next().unwrap().click();
    h.run();
    assert!(has(&h, SHOT_LARGE));
    assert!(has(&h, "From your screenshot: Contract from Ruin Station"));
    h.get_by_label("Close").click();
    h.run();
    assert!(!has(&h, SHOT_LARGE));
    // From a candidate card too, and Escape closes it.
    h.query_all_by_label(SHOT_THUMB).nth(2).unwrap().click();
    h.run();
    assert!(has(&h, SHOT_LARGE));
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!has(&h, SHOT_LARGE));
    // Nothing was filled or saved by looking.
    assert_eq!(shot_amounts(&board), [None, None]);
    assert_eq!(h.state().screen.drafts(), 1);
    // Picking one fills it; the draft and its pictures go.
    h.query_all_by_label("Use for this contract")
        .next()
        .unwrap()
        .click();
    h.run();
    assert_eq!(h.state().screen.drafts(), 0);
    assert_eq!(count(&h, SHOT_THUMB), 0);
}

#[test]
fn a_draft_that_fits_one_contract_shows_its_screenshot_by_fill_in() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = grey_shot();
    let reader: Arc<dyn TextReader> = Arc::new(PanelReader);
    let mut h = harness_reading(board, folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert_eq!(count(&h, "Fill in"), 1);
    assert_eq!(count(&h, SHOT_THUMB), 1);
    let thumb = rects(&h, SHOT_THUMB)[0];
    let fill = rects(&h, "Fill in")[0];
    assert!(beside(thumb, fill), "{thumb:?} {fill:?}");
    h.get_by_label(SHOT_THUMB).click();
    h.run();
    assert!(has(&h, SHOT_LARGE));
    h.get_by_label("Close").click();
    h.run();
    assert!(!has(&h, SHOT_LARGE));
    assert!(has(&h, "Fill in"));
}

#[test]
fn a_draft_whose_panel_was_not_found_says_there_is_no_picture() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&look_alikes(5000.0));
    // The plain fake reader gives no word boxes: no panel can be found.
    let dir = shots(&["one.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board, folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert_eq!(h.state().screen.drafts(), 1);
    assert!(has(&h, NO_PANEL));
    assert_eq!(count(&h, SHOT_THUMB), 0);
    // The candidates are still marked and can be picked.
    assert_eq!(count(&h, "Use for this contract"), 2);
}

// The whole screenshot, shown large on request.

const WHOLE: &str = "Show the whole screenshot";
const WHOLE_LARGE: &str = "Whole screenshot, enlarged";
const BACK_TO_PANEL: &str = "Show the contract panel";

/// Steps until a whole screenshot asked for has loaded (or failed).
fn wait_whole(h: &mut Harness<'static, St>) {
    let t0 = std::time::Instant::now();
    h.run_steps(4);
    while h.state().screen.loading_screenshot() {
        assert!(t0.elapsed().as_secs() < 20, "the screenshot never loaded");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    h.run_steps(4);
}

/// True when the node labelled `label` is turned off.
fn disabled(h: &Harness<'static, St>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn a_drafts_enlarged_picture_can_show_the_whole_screenshot() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = grey_shot();
    let reader: Arc<dyn TextReader> = Arc::new(PanelReader);
    let mut h = harness_reading(board, folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    // Only the enlarged view offers it when a panel was found.
    assert_eq!(count(&h, WHOLE), 0);
    h.get_by_label(SHOT_THUMB).click();
    h.run();
    assert!(has(&h, SHOT_LARGE));
    assert!(!disabled(&h, WHOLE));
    h.get_by_label(WHOLE).click();
    wait_whole(&mut h);
    assert!(has(&h, WHOLE_LARGE));
    assert!(!has(&h, SHOT_LARGE));
    assert!(has(&h, "From your screenshot: Contract from Ruin Station"));
    // The whole 400 x 200 screenshot, not the cut panel.
    let r = rects(&h, WHOLE_LARGE)[0];
    assert!((r.width() / r.height() - 2.0).abs() < 0.05, "{r:?}");
    assert_eq!(count(&h, WHOLE), 0);
    // Back to the panel.
    h.get_by_label(BACK_TO_PANEL).click();
    h.run();
    assert!(has(&h, SHOT_LARGE));
    assert!(!has(&h, WHOLE_LARGE));
    assert!(!h.state().screen.loading_screenshot());
    // Again, then Escape closes it all.
    h.get_by_label(WHOLE).click();
    wait_whole(&mut h);
    assert!(has(&h, WHOLE_LARGE));
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!has(&h, WHOLE_LARGE));
    assert!(!has(&h, SHOT_LARGE));
    assert!(has(&h, "Fill in"));
}

// Zooming the enlarged picture.

const ZOOM_PANEL: &str = "Zoom to contract panel";

/// The zoom the enlarged view shows, as "Zoom: 253%".
fn zoom_shown(h: &Harness<'static, St>) -> String {
    let labels: Vec<String> = h
        .query_all(
            egui_kittest::kittest::By::new()
                .role(egui::accesskit::Role::Label)
                .label_contains("Zoom: "),
        )
        .filter_map(|n| n.accesskit_node().value())
        .collect();
    assert_eq!(labels.len(), 1, "{labels:?}");
    labels[0].clone()
}

#[test]
fn the_whole_screenshot_can_be_zoomed() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = grey_shot();
    let reader: Arc<dyn TextReader> = Arc::new(PanelReader);
    let mut h = harness_reading(board, folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert_eq!(count(&h, "Zoom in"), 0);
    h.get_by_label(SHOT_THUMB).click();
    h.run();
    // The cut panel zooms too, but is the panel already.
    for b in ["Fit", "100%", "Zoom in", "Zoom out"] {
        assert_eq!(count(&h, b), 1, "{b}");
    }
    assert_eq!(count(&h, ZOOM_PANEL), 0);
    h.get_by_label(WHOLE).click();
    wait_whole(&mut h);
    assert!(has(&h, WHOLE_LARGE));
    for b in ["Fit", "100%", "Zoom in", "Zoom out", ZOOM_PANEL] {
        assert_eq!(count(&h, b), 1, "{b}");
    }
    // Fitted at first: the whole picture is in view.
    let fitted = zoom_shown(&h);
    let whole = rects(&h, WHOLE_LARGE)[0];
    // Zoom in: more zoom, and the picture shown is cut to the view.
    h.get_by_label("Zoom in").click();
    h.run();
    let zoomed = zoom_shown(&h);
    assert_ne!(zoomed, fitted);
    let r = rects(&h, WHOLE_LARGE)[0];
    assert!(r.width() <= whole.width() + 0.5, "{r:?} {whole:?}");
    // Fit puts it back.
    h.get_by_label("Fit").click();
    h.run();
    assert_eq!(zoom_shown(&h), fitted);
    assert_eq!(rects(&h, WHOLE_LARGE)[0], whole);
    // Zoom out stops at fitted.
    h.get_by_label("Zoom out").click();
    h.run();
    assert_eq!(zoom_shown(&h), fitted);
    // Zoom to the contract panel: zoomed in on it.
    h.get_by_label(ZOOM_PANEL).click();
    h.run();
    assert_ne!(zoom_shown(&h), fitted);
    // The keys: 0 fits, + zooms in, - zooms out.
    h.key_press(egui::Key::Num0);
    h.run();
    assert_eq!(zoom_shown(&h), fitted);
    h.key_press(egui::Key::Plus);
    h.run();
    assert_eq!(zoom_shown(&h), zoomed);
    h.key_press(egui::Key::Minus);
    h.run();
    assert_eq!(zoom_shown(&h), fitted);
    // Going back to the panel and closing start fitted again.
    h.get_by_label("Zoom in").click();
    h.run();
    h.get_by_label(BACK_TO_PANEL).click();
    h.run();
    assert!(has(&h, SHOT_LARGE));
    let panel_fitted = zoom_shown(&h);
    h.get_by_label("Zoom in").click();
    h.run();
    assert_ne!(zoom_shown(&h), panel_fitted);
    h.get_by_label("Close").click();
    h.run();
    assert_eq!(count(&h, "Zoom in"), 0);
    h.get_by_label(SHOT_THUMB).click();
    h.run();
    assert_eq!(zoom_shown(&h), panel_fitted);
}

#[test]
fn no_zoom_to_the_panel_when_no_panel_was_found() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&look_alikes(5000.0));
    let dir = grey_shot();
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board, folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    h.get_by_label(WHOLE).click();
    wait_whole(&mut h);
    assert!(has(&h, WHOLE_LARGE));
    assert_eq!(count(&h, "Zoom in"), 1);
    assert_eq!(count(&h, ZOOM_PANEL), 0);
    let fitted = zoom_shown(&h);
    h.get_by_label("Zoom in").click();
    h.run();
    assert_ne!(zoom_shown(&h), fitted);
}

#[test]
fn a_draft_with_no_panel_offers_the_whole_screenshot() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&look_alikes(5000.0));
    // A real picture, but the plain fake reader finds no panel on it.
    let dir = grey_shot();
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board, folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert!(has(&h, NO_PANEL));
    assert_eq!(count(&h, SHOT_THUMB), 0);
    // Beside the note.
    let note = rects(&h, NO_PANEL)[0];
    let button = rects(&h, WHOLE)[0];
    assert!(next_to(note, button), "{note:?} {button:?}");
    assert!(!disabled(&h, WHOLE));
    h.get_by_label(WHOLE).click();
    wait_whole(&mut h);
    assert!(has(&h, WHOLE_LARGE));
    assert!(has(&h, "From your screenshot: Contract from Ruin Station"));
    // No panel to go back to.
    assert_eq!(count(&h, BACK_TO_PANEL), 0);
    h.get_by_label("Close").click();
    h.run();
    assert!(!has(&h, WHOLE_LARGE));
    assert!(!h.state().screen.loading_screenshot());
    // A file that is not a picture says why.
    std::fs::write(dir.path().join("one.png"), b"not a picture").unwrap();
    h.get_by_label(WHOLE).click();
    wait_whole(&mut h);
    assert!(has(&h, "Could not open the screenshot: "));
    assert!(!has(&h, WHOLE_LARGE));
    h.get_by_label("Close").click();
    h.run();
    // A screenshot gone from its folder: the button is turned off.
    std::fs::remove_file(dir.path().join("one.png")).unwrap();
    h.run();
    assert!(disabled(&h, WHOLE));
    h.get_by_label(WHOLE).click();
    h.run();
    assert!(!h.state().screen.loading_screenshot());
    assert!(!has(&h, "From your screenshot: "));
    assert_eq!(h.state().screen.drafts(), 1);
}

#[test]
fn a_filled_contracts_picture_can_show_the_whole_screenshot() {
    let data = tempfile::tempdir().unwrap();
    let board = CargoHandle::open(&data.path().join("cargo"));
    board.apply_lines(&unnamed_stops());
    let dir = grey_shot();
    let reader: Arc<dyn TextReader> = Arc::new(PanelReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    h.get_by_label("Fill in").click();
    h.run();
    assert_eq!(board.shot_source(M2), Some(dir.path().join("one.png")));
    h.get_by_label("Picture of the contract screen").click();
    h.run();
    h.get_by_label("Show the picture larger").click();
    h.run();
    assert!(has(&h, "Contract screen, enlarged"));
    h.get_by_label(WHOLE).click();
    wait_whole(&mut h);
    assert!(has(&h, WHOLE_LARGE));
    assert!(!has(&h, "Contract screen, enlarged"));
    h.get_by_label(BACK_TO_PANEL).click();
    h.run();
    assert!(has(&h, "Contract screen, enlarged"));
    assert!(!has(&h, WHOLE_LARGE));
    h.get_by_label("Close").click();
    h.run();
    // The screenshot gone from its folder: the button is turned off, the
    // saved picture still shows.
    std::fs::remove_file(dir.path().join("one.png")).unwrap();
    h.get_by_label("Show the picture larger").click();
    h.run();
    assert!(has(&h, "Contract screen, enlarged"));
    assert!(disabled(&h, WHOLE));
    h.get_by_label(WHOLE).click();
    h.run();
    assert!(!h.state().screen.loading_screenshot());
    assert!(!has(&h, WHOLE_LARGE));
}

// Reading new screenshots without a press.

/// [`FakeReader`] that counts the screenshots it reads.
#[derive(Default)]
struct CountingReader(std::sync::atomic::AtomicUsize);

impl CountingReader {
    fn reads(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl TextReader for CountingReader {
    fn read(&self, file: &std::path::Path) -> Result<Vec<String>, String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        FakeReader.read(file)
    }
}

/// A harness that looks at the screenshot folder every 20 ms.
fn harness_watching(
    board: CargoHandle,
    prefs: Prefs,
    reader: &Arc<CountingReader>,
) -> Harness<'static, St> {
    let reader: Arc<dyn TextReader> = reader.clone();
    let screen = CargoScreen::new(board)
        .with_reader(Some(reader))
        .with_watch_every(std::time::Duration::from_millis(20));
    harness_screen(screen, prefs)
}

/// Steps until the folder has been looked at `n` more times.
fn wait_checks(h: &mut Harness<'static, St>, n: u64) {
    let target = h.state().screen.shot_checks() + n;
    let t0 = std::time::Instant::now();
    while h.state().screen.shot_checks() < target {
        assert!(t0.elapsed().as_secs() < 20, "the folder was not looked at");
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    // Fixed steps, not `run`: the next look can wake a frame after `run`'s
    // limit on a busy PC.
    h.run_steps(8);
}

/// Puts a screenshot in the folder, last changed a minute ago (so it has
/// stopped changing). Returns its key in the seen-list.
fn add_shot(dir: &std::path::Path, name: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, b"x").unwrap();
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(then)
        .unwrap();
    let secs = std::fs::metadata(&path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    format!("{name}|1|{secs}")
}

#[test]
fn a_new_screenshot_is_read_without_a_press() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let before = board.board();
    let dir = shots(&["flight.png"]);
    let reader = Arc::new(CountingReader::default());
    let mut h = harness_watching(board.clone(), folder_prefs(&dir), &reader);
    // The first look only notes what is there: that is left to the button.
    wait_checks(&mut h, 1);
    assert!(has(&h, "Watching for new screenshots"));
    assert_eq!(reader.reads(), 0);
    // A new contract screenshot appears: it is read on its own.
    add_shot(dir.path(), "one.png");
    let t0 = std::time::Instant::now();
    while h.state().screen.drafts() == 0 {
        assert!(
            t0.elapsed().as_secs() < 20,
            "the new screenshot was not read"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    wait_read(&mut h);
    assert_eq!(h.state().screen.drafts(), 1);
    assert!(has(&h, "From your screenshots"));
    assert!(has(&h, "New screenshot: read 2 screenshot(s)"));
    assert!(has(&h, "Last checked"));
    // Nothing is filled in without the player.
    assert_eq!(board.board(), before);
    // It is not read again while nothing new appears.
    let reads = reader.reads();
    wait_checks(&mut h, 3);
    assert_eq!(reader.reads(), reads);
}

#[test]
fn with_watching_off_a_new_screenshot_waits_for_the_button() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = shots(&[]);
    let mut prefs = folder_prefs(&dir);
    prefs.set(PREF_SHOT_WATCH, serde_json::json!("off"));
    let reader = Arc::new(CountingReader::default());
    let mut h = harness_watching(board.clone(), prefs, &reader);
    add_shot(dir.path(), "one.png");
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    h.run();
    assert_eq!(
        h.state().screen.shot_checks(),
        0,
        "the folder was looked at"
    );
    assert_eq!(reader.reads(), 0);
    assert_eq!(h.state().screen.drafts(), 0);
    assert!(!has(&h, "Watching for new screenshots"));
    // The button still reads it.
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert_eq!(h.state().screen.drafts(), 1);
    // Turned on under More: saved, and watching starts from a fresh look.
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Read new screenshots automatically").click();
    // Fixed steps: the first look's helper thread can wake a frame after
    // `run`'s limit on a busy PC.
    h.run_steps(8);
    assert_eq!(h.state().env.prefs.str(PREF_SHOT_WATCH), Some("on"));
    wait_checks(&mut h, 2);
    assert!(has(&h, "Watching for new screenshots"));
}

#[test]
fn a_new_screenshot_already_dealt_with_is_not_read() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = shots(&[]);
    let reader = Arc::new(CountingReader::default());
    let mut h = harness_watching(board.clone(), folder_prefs(&dir), &reader);
    wait_checks(&mut h, 1);
    let key = add_shot(dir.path(), "one.png");
    board.mark_shots_seen(&[key]);
    wait_checks(&mut h, 3);
    assert!(!h.state().screen.reading_shots());
    assert_eq!(reader.reads(), 0);
    assert_eq!(h.state().screen.drafts(), 0);
}

#[test]
fn a_missing_screenshot_folder_is_said_once_and_watching_stops() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone");
    let mut prefs = plan_prefs();
    prefs.set(PREF_SHOT_FOLDER, serde_json::json!(gone.to_string_lossy()));
    let reader = Arc::new(CountingReader::default());
    let mut h = harness_watching(board.clone(), prefs, &reader);
    let t0 = std::time::Instant::now();
    while !has(&h, "Stopped watching for new screenshots") {
        assert!(
            t0.elapsed().as_secs() < 20,
            "no message for the missing folder"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.step();
    }
    h.run();
    assert_eq!(
        h.query_all_by_label_contains("could not open the screenshot folder")
            .count(),
        1
    );
    assert_eq!(h.state().screen.shot_checks(), 0);
    assert!(!has(&h, "Watching for new screenshots"));
    // Choosing the folder again starts watching again.
    std::fs::create_dir(&gone).unwrap();
    h.get_by_label("More").click();
    h.run();
    h.get_by_label("Choose screenshot folder").click();
    h.run();
    let id = match h.state().env.actions.last() {
        Some(gc_screen::Action::Pick { id, .. }) => *id,
        _ => panic!("no folder pick"),
    };
    h.state_mut()
        .screen
        .on_shell(&gc_screen::ShellEvent::Picked {
            id,
            paths: vec![gone.to_string_lossy().into_owned()],
        });
    wait_checks(&mut h, 1);
    assert_eq!(
        h.query_all_by_label_contains("could not open the screenshot folder")
            .count(),
        0
    );
    assert!(has(&h, "Watching for new screenshots"));
}

// By location rows and Fly route rows read like the Plan cards: the
// amount at the right with a small source tag, the whole sentence kept as
// the row's label.

const K0: &str = "dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0";

/// Where the nodes labelled exactly `label` are.
fn rects(h: &Harness<'static, St>, label: &str) -> Vec<egui::Rect> {
    h.query_all_by_label(label).map(|n| n.rect()).collect()
}

/// Where the nodes whose label contains `label` are.
fn rects_containing(h: &Harness<'static, St>, label: &str) -> Vec<egui::Rect> {
    h.query_all_by_label_contains(label)
        .map(|n| n.rect())
        .collect()
}

/// True when one of `others` is on the same line as `a`, to its right.
fn right_of(a: egui::Rect, others: &[egui::Rect]) -> bool {
    others
        .iter()
        .any(|b| (b.center().y - a.center().y).abs() < 8.0 && b.left() >= a.right() - 0.5)
}

/// Nothing on the screen starts left of its left edge.
fn nothing_off_the_left(h: &Harness<'static, St>) {
    // Some container nodes have no box: only nodes with one are checked.
    let off: Vec<String> = h
        .query_all_by(|n| {
            n.bounding_box()
                .is_some_and(|b| b.width() > 0.0 && b.x0 < -0.5)
        })
        .map(|n| format!("{n:?} at x = {}", n.rect().left()))
        .collect();
    assert!(off.is_empty(), "off the left edge: {off:?}");
}

/// A screenshot of contract M2's screen: 60 SCU to one named place.
fn one_stop_shot() -> gc_cargo::shot::Shot {
    let lines: Vec<String> = [
        "Contracted By",
        "PRIMARY OBJECTIVES",
        "Deliver 0/60 SCU of Waste to Checkmate at the L4 Lagrange of Pyro II.",
        "o Collect Waste from Ruin Station.",
        "ABANDON",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    match gc_cargo::shot::read(&lines) {
        gc_cargo::shot::Read::Contract(s) => *s,
        other => panic!("not read as a contract: {other:?}"),
    }
}

#[test]
fn a_by_location_row_with_a_typed_amount_shows_it_with_a_typed_in_tag() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    board.set_scu(M1, K0, Some(75));
    let h = harness_with(board, places_prefs());
    // The whole sentence is still the row's label.
    let rows = rects_containing(&h, "Waste \u{b7} 75 SCU (typed in)");
    assert!(!rows.is_empty());
    let amounts = rects(&h, "75 SCU");
    let tags = rects(&h, "typed in");
    for row in rows {
        assert!(right_of(row, &amounts), "no amount right of the row");
        assert!(right_of(row, &tags), "no tag right of the row");
    }
    // The tag follows the amount, as on the cards.
    assert!(amounts.iter().any(|a| right_of(*a, &tags)));
    assert!(has(&h, "Change SCU"));
}

#[test]
fn a_by_location_row_with_a_screenshot_amount_says_from_screenshot() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    assert!(board.fill_from_shot(M2, &one_stop_shot()));
    let h = harness_with(board, places_prefs());
    let rows = rects_containing(&h, "Waste \u{b7} 60 SCU (from screenshot)");
    assert!(!rows.is_empty());
    let amounts = rects(&h, "60 SCU");
    let tags = rects(&h, "from screenshot");
    for row in rows {
        assert!(right_of(row, &amounts), "no amount right of the row");
        assert!(right_of(row, &tags), "no tag right of the row");
    }
}

#[test]
fn a_by_location_row_with_no_amount_keeps_type_in_scu_on_its_line() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    let h = harness_with(board, places_prefs());
    let rows = rects_containing(&h, "Waste \u{b7} SCU not in the log");
    let needs = rects(&h, "SCU not in the log");
    let buttons = rects(&h, "Type in SCU");
    assert_eq!(buttons.len(), 3);
    // Every row says so at its right, in amber with a "!".
    for row in &rows {
        assert!(
            right_of(*row, &needs),
            "no \"SCU not in the log\" on the row"
        );
    }
    // Each drop-off's button sits on its line, after the words.
    for b in &buttons {
        assert!(
            needs
                .iter()
                .any(|n| (n.center().y - b.center().y).abs() < 8.0 && n.right() <= b.left()),
            "a Type in SCU button left its line"
        );
    }
}

#[test]
fn a_fly_route_row_shows_the_amount_and_its_tag() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    board.set_scu(M1, K0, Some(75));
    let h = harness(board);
    assert_eq!(h.state().screen.view(), View::Fly);
    let rows = rects_containing(&h, "Drop 75 SCU Waste at Unnamed stop A (typed in)");
    assert!(!rows.is_empty());
    let amounts = rects(&h, "75 SCU");
    let tags = rects(&h, "typed in");
    for row in rows {
        assert!(right_of(row, &amounts), "no amount right of the row");
        assert!(right_of(row, &tags), "no tag right of the row");
    }
}

#[test]
fn rows_stay_inside_a_narrow_window() {
    for width in [420.0, 600.0] {
        for view in ["places", "fly"] {
            let board = CargoHandle::in_memory();
            board.apply_lines(&unnamed_stops());
            board.set_scu(M1, K0, Some(75));
            assert!(board.fill_from_shot(M2, &one_stop_shot()));
            let mut prefs = Prefs::default();
            prefs.set(PREF_VIEW, serde_json::json!(view));
            let h = harness_sized(CargoScreen::new(board), prefs, width);
            nothing_off_the_left(&h);
            // The sentence and the buttons are all still there.
            if view == "places" {
                assert!(has(&h, "75 SCU (typed in)"));
                assert!(has(&h, "60 SCU (from screenshot)"));
                assert!(!rects(&h, "Type in SCU").is_empty());
            } else {
                // The screenshot named the place both contracts stop at.
                assert!(has(&h, "Drop 75 SCU Waste at Checkmate"));
                assert!(has(&h, "(typed in)"));
                assert!(has(&h, "(from screenshot)"));
            }
        }
    }
}

// The pickup from a contract screenshot (Neo, 2026-12-18). Made-up places.

/// A "to" contract: the log names no pickup. One drop-off, one pickup
/// marker per x in `pickups`.
fn to_contract(pickups: &[f64]) -> Vec<ParsedLine> {
    let mut l = vec![
        p("<2026-06-28T18:00:00.000Z> Log started on Sat Jun 28 18:00:00 2026"),
        marker_at(M1, "dropoff_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_0", 100.0),
    ];
    for (n, x) in pickups.iter().enumerate() {
        l.push(marker_at(
            M1,
            &format!("pickup_aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa_{n}"),
            *x,
        ));
    }
    l.push(p(&format!("<2026-06-28T18:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Member | Stellar Medium Haul | to Placeholder Station <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{M1}], ObjectiveId: []")));
    l
}

/// Reads the folder and fills in its one draft.
fn fill_the_draft(h: &mut Harness<'static, St>) {
    h.get_by_label("Read screenshots").click();
    wait_read(h);
    assert_eq!(count(h, "Fill in"), 1);
    h.get_by_label("Fill in").click();
    h.run();
}

#[test]
fn a_screenshots_pickup_shows_on_every_view_and_undo_takes_it_back() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&to_contract(&[9000.0]));
    let dir = shots(&["to.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    assert!(has(&h, "Pickup not in log \u{2192} Placeholder Station"));
    fill_the_draft(&mut h);
    // Plan: the card's route line, and on the open card the source.
    assert!(has(&h, "Placeholder Yard \u{2192} Placeholder Station"));
    assert!(!has(&h, "Pickup not in log"));
    let tags = count(&h, "from screenshot");
    open_all(&mut h);
    assert!(has(&h, "From Placeholder Yard"));
    assert_eq!(count(&h, "from screenshot"), tags + 1);
    close_all(&mut h);
    // Fly: the stop group says where the pickup is, and where that came from.
    h.get_by_label("Fly").click();
    h.run();
    assert!(has(
        &h,
        "Stop group 1: Pick up at Placeholder Yard (from screenshot)"
    ));
    assert!(!has(&h, "do not log their pickup"));
    // By location: the pickup place has the screenshot's name, and says so.
    h.get_by_label("By location").click();
    h.run();
    assert!(has(&h, "Placeholder Yard"));
    assert!(has(&h, "name from your contract screenshot"));
    assert!(has(&h, "Pick up here: 75 SCU (75 from screenshot)"));
    // Undo puts it back on every view.
    h.get_by_label("Undo screenshot fill").click();
    h.run();
    assert!(!has(&h, "Placeholder Yard"));
    h.get_by_label("Plan").click();
    h.run();
    assert!(has(&h, "Pickup not in log \u{2192} Placeholder Station"));
}

#[test]
fn a_pickup_the_log_names_later_replaces_the_screenshots() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&to_contract(&[9000.0]));
    let dir = shots(&["to.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), full(folder_prefs(&dir)), Some(reader));
    fill_the_draft(&mut h);
    open_all(&mut h);
    assert!(has(&h, "From Placeholder Yard"));
    board.apply_lines(&[p(&format!("<2026-06-28T18:05:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Member | Stellar Medium Haul | from Placeholder Depot <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{M1}], ObjectiveId: []"))]);
    h.run();
    open_all(&mut h);
    assert!(has(&h, "From Placeholder Depot"));
    assert!(!has(&h, "Placeholder Yard"));
    h.get_by_label("Fly").click();
    h.run();
    assert!(has(&h, "Stop group 1: Pick up at Placeholder Depot \u{b7}"));
}

#[test]
fn a_screenshot_with_several_pickups_shows_them_on_every_view() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&to_contract(&[9000.0, 3000.0]));
    let dir = shots(&["multi.png"]);
    let reader: Arc<dyn TextReader> = Arc::new(FakeReader);
    let mut h = harness_reading(board.clone(), folder_prefs(&dir), Some(reader));
    h.get_by_label("Read screenshots").click();
    wait_read(&mut h);
    assert!(has(&h, "Contract from 2 pickups, on 1 screenshot(s)"));
    h.get_by_label("Fill in").click();
    h.run();
    assert!(has(&h, "2 pickups \u{2192} Placeholder Station"));
    open_all(&mut h);
    assert!(has(
        &h,
        "From 2 pickups: Placeholder Yard, Placeholder Dock"
    ));
    close_all(&mut h);
    h.get_by_label("Fly").click();
    h.run();
    assert!(has(
        &h,
        "Pick up at 2 places (from screenshot): Placeholder Yard, Placeholder Dock"
    ));
    // By location: the two pickup places cannot be told apart yet (the
    // drop-off is named from the screenshot).
    h.get_by_label("By location").click();
    h.run();
    assert!(has(&h, "Unnamed stop A"));
    assert!(has(&h, "Unnamed stop B"));
    assert!(!has(&h, "Placeholder Yard"));
    let m = &board.board().missions[M1];
    assert_eq!((m.pickup.as_deref(), m.shot_pickups.len()), (None, 2));
}

// Screenshot marks and typed amounts (Neo, 2026-12-18). Made-up places.

const K2: &str = "dropoff_bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb_0";
const LEGEND: &str = "Violet: filled from your contract screenshots";

#[test]
fn a_screenshot_never_replaces_a_typed_amount_and_offers_its_own() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    assert!(board.set_scu(M2, K2, Some(55)));
    assert!(board.fill_from_shot(M2, &one_stop_shot()));
    // By location: the typed amount stays, with the screenshot's beside it.
    let mut h = harness_with(board.clone(), places_prefs());
    assert!(has(&h, "55 SCU (typed in)"));
    assert!(has(&h, "Screenshot shows 60 SCU"));
    assert_eq!(count(&h, "Use screenshot amount"), 1);
    h.get_by_label("Use screenshot amount").click();
    h.run();
    assert!(has(&h, "60 SCU (from screenshot)"));
    assert!(!has(&h, "Screenshot shows 60 SCU"));
    assert!(has(&h, "Now using the screenshot's amount"));
    h.get_by_label("Undo screenshot amount").click();
    h.run();
    assert!(has(&h, "55 SCU (typed in)"));
    assert!(has(&h, "Screenshot shows 60 SCU"));
    // The open Plan card says the same, and its button works too.
    h.get_by_label("Plan").click();
    h.run();
    open_all(&mut h);
    assert!(has(&h, "55 SCU, typed in"));
    assert!(has(&h, "Screenshot shows 60 SCU"));
    h.get_by_label("Use screenshot amount").click();
    h.run();
    assert!(!has(&h, "Screenshot shows 60 SCU"));
    let p = board.board().missions[M2].parcels[K2].clone();
    assert_eq!(p.scu_typed, Some(60));
    assert!(p.scu_shot);
}

#[test]
fn a_typed_amount_that_matches_the_screenshot_has_no_note() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    assert!(board.set_scu(M2, K2, Some(60)));
    board.fill_from_shot(M2, &one_stop_shot());
    let h = harness_with(board, places_prefs());
    assert!(has(&h, "60 SCU (typed in)"));
    assert!(!has(&h, "Screenshot shows"));
    assert_eq!(count(&h, "Use screenshot amount"), 0);
}

#[test]
fn a_place_a_screenshot_named_is_violet_tagged_on_every_view() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    // No screenshot value yet: no legend.
    let mut h = harness_with(board.clone(), full(plan_prefs()));
    assert!(!has(&h, LEGEND));
    h.get_by_label("By location").click();
    h.run();
    assert!(!has(&h, LEGEND));
    assert!(board.fill_from_shot(M2, &one_stop_shot()));
    h.run();
    // By location: the legend, and each place's tag (no longer grey
    // text): the drop-off, and the pickup the screenshot also names.
    assert!(has(&h, LEGEND));
    assert_eq!(count(&h, "name from your contract screenshot"), 2);
    // Plan: the legend, and each open card's drop-off line is tagged.
    h.get_by_label("Plan").click();
    h.run();
    assert!(has(&h, LEGEND));
    assert!(has(&h, "To Checkmate at the L4 Lagrange of Pyro II"));
    assert_eq!(count(&h, "name from your contract screenshot"), 2);
    // Fly has its own tag, and no legend.
    h.get_by_label("Fly").click();
    h.run();
    assert!(!has(&h, LEGEND));
    // Undo: the marks go with the fill.
    h.get_by_label("Undo screenshot fill").click();
    h.run();
    h.get_by_label("Plan").click();
    h.run();
    assert!(!has(&h, LEGEND));
    assert!(!has(&h, "name from your contract screenshot"));
}

#[test]
fn a_compact_card_keeps_its_route_words_when_a_screenshot_named_a_stop() {
    let board = CargoHandle::in_memory();
    board.apply_lines(&unnamed_stops());
    assert!(board.fill_from_shot(M2, &one_stop_shot()));
    let h = harness_with(board, plan_prefs());
    // The compact line keeps its words (the screenshot name is violet,
    // and its hover says so in words).
    assert!(has(&h, "Ruin Station \u{2192} Checkmate"));
    assert!(has(&h, LEGEND));
}
