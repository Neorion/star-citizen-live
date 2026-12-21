//! Contracts board tests on log lines in the shapes confirmed on Neo's
//! logs (2026-12-17), with placeholder ids, made-up titles and positions.

use super::board::{ContractBoard, End, ObjState};
use super::ContractsHandle;
use crate::board::{Manual, Source};
use crate::CargoHandle;
use gc_model::ParsedLine;

const M1: &str = "11111111-1111-4111-8111-111111111111";
const M2: &str = "22222222-2222-4222-8222-222222222222";
const M3: &str = "33333333-3333-4333-8333-333333333333";
const O1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const O2: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const O3: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const D1: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";

fn p(line: &str) -> ParsedLine {
    gc_parse::parse_line(line).expect("parses")
}

fn start(t: &str) -> ParsedLine {
    p(&format!("<{t}> Log started on Sat Jun 28 18:00:00 2026"))
}

/// `title` with any tags, e.g. `Placeholder Run <EM4>[300 Rep]</EM4>`.
fn accept(t: &str, m: &str, title: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  {title}: \" [3] to queue. New queue size: 1, MissionId: [{m}], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]"))
}

fn marker(t: &str, m: &str, generator: &str, contract: &str, objective: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <CLocalMissionPhaseMarker::CreateMarker> Creating objective marker: missionId [{m}], generator name [{generator}], contract [{contract}], contractDefinitionId[{D1}], objectiveId [{objective}], markerEntityId [1], zoneHostId [2], position [x: 1.0, y: 2.0, z: 3.0] [Team_MissionFeatures][Missions]"))
}

fn new_objective(t: &str, m: &str, objective: &str, text: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: {text}: \" [4] to queue. New queue size: 2, MissionId: [{m}], ObjectiveId: [{objective}] [Team_CoreGameplayFeatures][Missions][Comms]"))
}

fn withdrawn(t: &str, m: &str, objective: &str, text: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"Objective Withdrawn: {text}: \" [12] to queue. New queue size: 3, MissionId: [{m}], ObjectiveId: [{objective}] [Team_CoreGameplayFeatures][Missions][Comms]"))
}

fn upsert(t: &str, m: &str, objective: &str, state: &str, flags: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <ObjectiveUpserted> Received ObjectiveUpserted push message for: mission_id {m} - objective_id {objective} - state MISSION_OBJECTIVE_STATE_{state} - created 0 - flags={flags} [Team_GameServices][Missions]"))
}

fn end(t: &str, m: &str, how: &str, reason: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <EndMission> Ending mission for player. MissionId[{m}] Player[TestPilot] PlayerId[1] CompletionType[{how}] Reason[{reason}] [Team_MissionFeatures][Missions]"))
}

fn finished(t: &str, m: &str, how: &str, title: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract {how}: {title}: \" [10] to queue. New queue size: 2, MissionId: [{m}], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]"))
}

fn board(lines: &[ParsedLine]) -> ContractBoard {
    let mut b = ContractBoard::default();
    for l in lines {
        b.apply(l);
    }
    b
}

/// A bounty: accepted, two objectives, one withdrawn, done, ended.
fn bounty() -> Vec<ParsedLine> {
    vec![
        start("2026-06-28T18:00:00.000Z"),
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
            "Placeholder Bounty: Target One <EM4>[300 Rep]</EM4>",
        ),
        new_objective("2026-06-28T18:01:00.000Z", M1, O1, "Neutralize Target"),
        new_objective("2026-06-28T18:01:00.000Z", M1, O2, "Go to the coordinates."),
        upsert(
            "2026-06-28T18:01:01.000Z",
            M1,
            O1,
            "INPROGRESS",
            "ShowInLog|DisplayMarkerDistance|",
        ),
        // The game's own steps: not listed.
        upsert(
            "2026-06-28T18:01:01.000Z",
            M1,
            O3,
            "INPROGRESS",
            "Hidden|HiddenInUI|SilentUpdates|",
        ),
        withdrawn("2026-06-28T18:10:00.000Z", M1, O2, "Go to the coordinates."),
        upsert(
            "2026-06-28T18:20:00.000Z",
            M1,
            O1,
            "COMPLETED",
            "ShowInLog|",
        ),
        upsert(
            "2026-06-28T18:20:00.000Z",
            M1,
            &format!("phase_{O3}"),
            "COMPLETED",
            "Hidden|HiddenInUI|SilentUpdates|IgnoredForInheritedVisibility|OverallPhase|",
        ),
        end("2026-06-28T18:20:01.000Z", M1, "Complete", "Mission Ended"),
        finished(
            "2026-06-28T18:20:01.000Z",
            M1,
            "Complete",
            "Placeholder Bounty: Target One <EM4>[300 Rep]</EM4>",
        ),
    ]
}

#[test]
fn a_bounty_from_accept_through_objectives_to_complete() {
    let lines = bounty();
    // Part way: one objective in progress, the other withdrawn.
    let mid = board(&lines[..8]);
    let c = &mid.contracts[M1];
    assert_eq!(c.outcome(), None);
    assert_eq!(c.title.as_deref(), Some("Placeholder Bounty: Target One"));
    assert_eq!(c.family(), ("Bounty".into(), false));
    assert_eq!(c.difficulty().as_deref(), Some("Easy"));
    assert_eq!(c.system(), Some("Nyx"));
    assert_eq!(c.client().as_deref(), Some("Inter Sec"));
    assert_eq!(c.objectives.len(), 2, "the hidden step is not listed");
    assert_eq!(c.objectives[1].state, ObjState::Withdrawn);
    let pr = c.progress();
    assert_eq!((pr.done, pr.total), (0, 1));
    assert_eq!(
        c.current().and_then(|o| o.text.as_deref()),
        Some("Neutralize Target")
    );

    let b = board(&lines);
    let c = &b.contracts[M1];
    assert_eq!(c.outcome(), Some(End::Complete));
    assert!(!c.set_by_hand());
    assert_eq!(c.ended_at.as_deref(), Some("2026-06-28T18:20:01.000Z"));
    assert_eq!(c.objectives.len(), 2, "the phase is not listed");
    assert_eq!(c.objectives[0].state, ObjState::Completed);
    let pr = c.progress();
    assert_eq!((pr.done, pr.total), (1, 1));
    assert_eq!(c.minutes(None), Some(19));
    // A later "in progress" never reopens a finished objective, and every
    // line read twice changes nothing.
    let mut again = b.clone();
    for l in &lines {
        assert!(!again.apply(l));
    }
    assert_eq!(again.contracts, b.contracts);
    again.apply(&upsert(
        "2026-06-28T18:30:00.000Z",
        M1,
        O1,
        "INPROGRESS",
        "ShowInLog|",
    ));
    assert_eq!(again.contracts[M1].objectives[0].state, ObjState::Completed);
}

#[test]
fn a_salvage_contract_abandoned() {
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        marker(
            "2026-06-28T18:01:00.000Z",
            M2,
            "Adagio_ResourceGathering_ShipSalvage",
            "Adagio_RG_ShipSalvage_Stanton_Rank1_RMC_CMats",
            &format!("dropoff_{O1}_0"),
        ),
        accept(
            "2026-06-28T18:01:00.000Z",
            M2,
            "Placeholder Salvage Job <EM4>[100 Rep] [BP]*</EM4>",
        ),
        new_objective(
            "2026-06-28T18:01:00.000Z",
            M2,
            &format!("dropoff_{O1}_1"),
            "Deliver 0/3 SCU of Construction Materials to Stanton System",
        ),
        end("2026-06-28T18:40:00.000Z", M2, "Abandon", "Player left"),
    ]);
    let c = &b.contracts[M2];
    assert_eq!(c.family(), ("Salvage".into(), true));
    assert_eq!(c.outcome(), Some(End::Abandoned));
    assert_eq!(c.end_reason.as_deref(), Some("Player left"));
    assert_eq!(c.difficulty().as_deref(), Some("Rank 1"));
    assert_eq!(c.system(), Some("Stanton"));
    assert_eq!(c.minutes(None), Some(39));
}

/// A CleanAir medical haul in the build 4.6 shape: pickup and drop-off
/// markers, a delivery line, the drop-off completed, the end.
fn clean_air() -> Vec<ParsedLine> {
    let drop = format!("dropoff_{O2}_0_0");
    vec![
        start("2026-06-28T18:00:00.000Z"),
        marker(
            "2026-06-28T18:01:00.000Z",
            M3,
            "CleanAir",
            "CleanAir_Bulk_MedicalSupplies_0",
            &format!("pickup_{O1}_0"),
        ),
        marker(
            "2026-06-28T18:01:00.000Z",
            M3,
            "CleanAir",
            "CleanAir_Bulk_MedicalSupplies_0",
            &drop,
        ),
        accept(
            "2026-06-28T18:01:00.000Z",
            M3,
            "Placeholder Aid: Medical Cargo Haul - Large Scale",
        ),
        new_objective(
            "2026-06-28T18:01:00.000Z",
            M3,
            &drop,
            "Deliver 0/16 SCU of Medical Supplies to Placeholder Point",
        ),
        upsert(
            "2026-06-28T18:30:00.000Z",
            M3,
            &drop,
            "COMPLETED",
            "ShowInLog|",
        ),
        end("2026-06-28T18:30:01.000Z", M3, "Complete", "Mission Ended"),
    ]
}

#[test]
fn a_clean_air_delivery_reads_as_delivery_and_the_cargo_board_is_unchanged() {
    let lines = clean_air();
    let contracts = ContractsHandle::in_memory();
    let cargo = CargoHandle::in_memory();
    contracts.apply_lines(&lines);
    cargo.apply_lines(&lines);
    let c = &contracts.board().contracts[M3];
    assert_eq!(c.family(), ("Delivery".into(), true));
    assert_eq!(c.client().as_deref(), Some("Clean Air"));
    assert_eq!(c.outcome(), Some(End::Complete));
    assert_eq!(
        c.objectives[0].text.as_deref(),
        Some("Deliver 0/16 SCU of Medical Supplies to Placeholder Point")
    );
    assert_eq!(c.objectives[0].state, ObjState::Completed);
    // The Cargo board lists it as before: from the haul title, with its
    // stop delivered and the contract completed.
    let m = &cargo.board().missions[M3];
    assert_eq!(
        m.title.as_deref(),
        Some("Placeholder Aid: Medical Cargo Haul - Large Scale")
    );
    assert_eq!(m.outcome(), Some(crate::board::Outcome::Completed));
    let p = &m.parcels[&format!("dropoff_{O2}_0_0")];
    assert_eq!((p.scu_need, p.log_delivered), (16, true));
    assert!(cargo.has_contract(M3));
}

#[test]
fn a_hauling_contract_is_on_the_cargo_board_and_a_bounty_is_not() {
    let mut lines = bounty();
    lines.extend(clean_air().into_iter().skip(1));
    let contracts = ContractsHandle::in_memory();
    let cargo = CargoHandle::in_memory();
    contracts.apply_lines(&lines);
    cargo.apply_lines(&lines);
    let b = contracts.board();
    assert!(b.contracts.contains_key(M1) && b.contracts.contains_key(M3));
    assert!(cargo.has_contract(M3), "the haul is on the Cargo board");
    assert!(!cargo.has_contract(M1), "the bounty is not");
}

#[test]
fn offered_rep_and_bp_come_from_the_title() {
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Placeholder Ore Order <EM4>[300 Rep] [BP]*</EM4>",
        ),
        accept(
            "2026-06-28T18:02:00.000Z",
            M2,
            "Placeholder Patrol <EM4>[50/100/200 Rep]</EM4>",
        ),
    ]);
    let c = &b.contracts[M1];
    assert_eq!(c.title.as_deref(), Some("Placeholder Ore Order"));
    assert_eq!((c.rep.as_deref(), c.bp), (Some("300 Rep"), true));
    let c = &b.contracts[M2];
    assert_eq!((c.rep.as_deref(), c.bp), (Some("50/100/200 Rep"), false));
}

#[test]
fn a_contract_with_only_an_accept_line() {
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        accept("2026-06-28T18:01:00.000Z", M1, "Placeholder Sparse Job"),
    ]);
    let c = &b.contracts[M1];
    assert_eq!(c.title.as_deref(), Some("Placeholder Sparse Job"));
    assert_eq!(c.family(), ("Other".into(), false));
    assert!(c.objectives.is_empty());
    assert_eq!(c.outcome(), None);
    assert_eq!((c.progress().done, c.progress().total), (0, 0));
    assert_eq!((c.difficulty(), c.system()), (None, None));
    assert_eq!(c.accepted.as_deref(), Some("2026-06-28T18:01:00.000Z"));
}

#[test]
fn old_logs_only_update_contracts_already_on_the_board() {
    let mut b = ContractBoard::default();
    let lines = bounty();
    for l in &lines {
        assert!(!b.apply_from(l, Source::Archive) || l.kind == "session:start");
    }
    assert!(b.contracts.is_empty());
    assert_eq!(b.session, 0, "old logs start no session");
    // Live first, then an old log closes it.
    b.apply(&lines[0]);
    b.apply(&lines[2]);
    assert!(b.apply_from(&lines[10], Source::Archive));
    assert_eq!(b.contracts[M1].outcome(), Some(End::Complete));
}

#[test]
fn a_contract_notice_ends_it_when_the_end_line_is_missed() {
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        accept("2026-06-28T18:01:00.000Z", M1, "Placeholder Rescue"),
        finished(
            "2026-06-28T18:09:00.000Z",
            M1,
            "Failed",
            "Placeholder Rescue",
        ),
    ]);
    assert_eq!(b.contracts[M1].outcome(), Some(End::Failed));
}

#[test]
fn the_board_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let h = ContractsHandle::open(dir.path());
    h.apply_lines(&bounty()[..8]);
    assert!(dir.path().join(super::FILE_NAME).is_file());
    let again = ContractsHandle::open(dir.path());
    assert_eq!(again.board().contracts, h.board().contracts);
    assert_eq!(again.board().session, 1);
    // The same log read again after the restart starts no new session.
    again.apply_lines(&bounty());
    assert_eq!(again.board().session, 1);
    assert_eq!(again.board().contracts[M1].outcome(), Some(End::Complete));
    // A broken file starts empty, is kept aside, and says so.
    std::fs::write(dir.path().join(super::FILE_NAME), b"{ not json").unwrap();
    let broken = ContractsHandle::open(dir.path());
    assert!(broken.board().contracts.is_empty());
    assert!(broken.last_error().unwrap().contains("board.json.bad"));
}

#[test]
fn a_new_launch_carries_open_contracts_over_and_drops_finished_ones() {
    let mut b = board(&bounty());
    b.apply(&accept(
        "2026-06-28T18:30:00.000Z",
        M2,
        "Placeholder Open Job",
    ));
    assert_eq!(b.contracts.len(), 2);
    b.apply(&start("2026-06-29T10:00:00.000Z"));
    assert_eq!(b.session, 2);
    assert!(!b.contracts.contains_key(M1), "finished last launch: gone");
    let c = &b.contracts[M2];
    assert!(b.carried_over(c));
    // A line naming it brings it into this launch.
    b.apply(&upsert(
        "2026-06-29T10:05:00.000Z",
        M2,
        O1,
        "INPROGRESS",
        "ShowInLog|",
    ));
    assert!(!b.carried_over(&b.contracts[M2]));
}

#[test]
fn fix_by_hand_remove_restore_and_undo() {
    let h = ContractsHandle::in_memory();
    h.apply_lines(&bounty()[..8]);
    assert!(h.mark(M1, Some(Manual::Abandoned)));
    let c = &h.board().contracts[M1];
    assert_eq!(c.outcome(), Some(End::Abandoned));
    assert!(c.set_by_hand());
    assert_eq!(h.undo(), Some("mark"));
    assert_eq!(h.board().contracts[M1].outcome(), None);
    assert!(h.remove(M1));
    // Lines for a removed contract are ignored.
    h.apply_lines(&bounty()[8..]);
    assert!(h.board().contracts.is_empty());
    assert_eq!(h.undo_label(), Some("remove"));
    assert_eq!(h.undo(), Some("remove"));
    assert!(h.board().removed.is_empty());
    assert_eq!(h.board().contracts[M1].outcome(), None);
    // The log's end beats a hand mark.
    h.mark(M1, Some(Manual::Abandoned));
    h.apply_lines(&bounty()[10..]);
    let c = &h.board().contracts[M1];
    assert_eq!(c.outcome(), Some(End::Complete));
    assert!(!c.set_by_hand());
}

/// Last launch: one open job; this launch: a finished and an open one.
fn two_launches() -> ContractsHandle {
    let h = ContractsHandle::in_memory();
    h.apply_lines(&[
        start("2026-06-28T18:00:00.000Z"),
        accept("2026-06-28T18:01:00.000Z", M1, "Placeholder Old Job"),
        start("2026-06-29T10:00:00.000Z"),
        accept("2026-06-29T10:01:00.000Z", M2, "Placeholder Done Job"),
        end("2026-06-29T10:20:00.000Z", M2, "Complete", "Mission Ended"),
        accept("2026-06-29T10:30:00.000Z", M3, "Placeholder Open Job"),
    ]);
    h
}

#[test]
fn clears_take_only_their_contracts_and_undo_puts_them_back() {
    let h = two_launches();
    assert_eq!(h.clear_carried_over(), 1);
    assert_eq!(h.clear_carried_over(), 0);
    assert_eq!(h.clear_finished(), 1);
    let ids: Vec<String> = h.board().contracts.keys().cloned().collect();
    assert_eq!(ids, [M3]);
    assert_eq!(h.undo(), Some("clear"));
    assert_eq!(h.undo(), Some("clear"));
    assert_eq!(h.undo(), None);
    assert_eq!(h.board().contracts.len(), 3);
}

#[test]
fn a_resync_closes_a_missed_end_and_reads_only_the_logs_it_needs() {
    use gc_core::LineObserver;
    let h = two_launches();
    let mut o = h.observer();
    assert!(o.replay_live_first());
    let margin = crate::RESYNC_MARGIN.as_secs_f64() * 1000.0;
    let ms = |t| crate::board::log_ms(t).unwrap() - margin;
    assert_eq!(o.replay_since_ms(), Some(ms("2026-06-28T18:01:00.000Z")));
    let now = std::time::Instant::now();
    o.on_replay_start();
    o.on_replay_progress(1, 4);
    assert_eq!(h.health(now).resync_files, Some((1, 4)));
    h.apply_from(
        &[end(
            "2026-06-28T19:00:00.000Z",
            M1,
            "Abandon",
            "Player left",
        )],
        Source::Archive,
        now,
    );
    o.on_replay_end();
    assert!(!h.health(now).resyncing);
    assert_eq!(h.board().contracts[M1].outcome(), Some(End::Abandoned));
    assert_eq!(o.replay_since_ms(), Some(ms("2026-06-29T10:30:00.000Z")));
    // A full resync reads everything, once.
    h.full_resync_next();
    assert_eq!(o.replay_since_ms(), None);
    o.on_replay_end();
    assert!(o.replay_since_ms().is_some());
    // Nothing open: today's log only.
    let empty = ContractsHandle::in_memory();
    assert_eq!(empty.observer().replay_since_ms(), Some(f64::MAX));
}

#[test]
fn a_silent_log_with_open_contracts_is_reported() {
    use std::time::{Duration, Instant};
    let h = two_launches();
    let now = Instant::now();
    assert!(h.health(now).heard_live && !h.health(now).log_quiet());
    let later = now + crate::QUIET_LOG + Duration::from_secs(1);
    assert!(h.health(later).log_quiet());
    // Old log lines do not count as the game talking.
    h.apply_from(&bounty(), Source::Archive, later);
    assert!(h.health(later).log_quiet());
}
