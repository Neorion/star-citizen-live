//! Board and route tests on log lines in the fork's verified shapes, with
//! placeholder ids and times.

use crate::board::{Board, Outcome};
use crate::route;
use crate::CargoHandle;
use gc_model::ParsedLine;

pub const M1: &str = "11111111-1111-4111-8111-111111111111";
pub const M2: &str = "22222222-2222-4222-8222-222222222222";
pub const M3: &str = "33333333-3333-4333-8333-333333333333";
pub const G1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub const G2: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
pub const G3: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

fn p(line: &str) -> ParsedLine {
    gc_parse::parse_line(line).expect("parses")
}

pub fn start(t: &str) -> ParsedLine {
    p(&format!("<{t}> Log started on Sat Jun 28 18:00:00 2026"))
}

pub fn accept(t: &str, mission: &str, title: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  {title} <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{mission}], ObjectiveId: []"))
}

pub fn deliver(
    t: &str,
    mission: &str,
    guid: &str,
    have: u32,
    need: u32,
    what: &str,
    to: &str,
) -> ParsedLine {
    p(&format!("<{t}> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver {have}/{need} SCU of {what} to {to}: \" [8] to queue. New queue size: 2, MissionId: [{mission}], ObjectiveId: [dropoff_{guid}_0] [Team_CoreGameplayFeatures][Missions][Comms]"))
}

pub fn dropoff(t: &str, guid: &str, station: &str, token: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <CreateHaulingObjectiveHandler> Dropoff created - [Cient] sourcename: X, missionId: 00000000-0000-0000-0000-000000000000, locationName: {station} [{token}], locationHash: 1, objectiveId: dropoff_{guid}_0_0"))
}

/// The game's objective-state line; `key` is `dropoff_<guid>_<n>` or
/// `pickup_<guid>_<n>`, `state` is `INPROGRESS` or `COMPLETED`.
pub fn upsert(t: &str, mission: &str, key: &str, state: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <ObjectiveUpserted> Received ObjectiveUpserted push message for: mission_id {mission} - objective_id {key} - state MISSION_OBJECTIVE_STATE_{state} - created 0 - flags=ShowInLog| [Team_GameServices][Missions]"))
}

pub fn end(t: &str, mission: &str, how: &str) -> ParsedLine {
    p(&format!("<{t}> [Notice] <EndMission> Ending mission for player. MissionId[{mission}] Player[TestPilot] PlayerId[1] CompletionType[{how}] Reason[x]"))
}

fn board(lines: &[ParsedLine]) -> Board {
    let mut b = Board::default();
    for l in lines {
        b.apply(l);
    }
    b
}

#[test]
fn test_lines_parse_as_upstream_kinds() {
    // The base parser keeps upstream's kinds; the board reads the raw text.
    assert_eq!(
        accept("2026-06-28T18:01:00.000Z", M1, "A | Haul | from X").kind,
        "mission:notification"
    );
    assert_eq!(
        end("2026-06-28T18:01:00.000Z", M1, "Complete").kind,
        "mission:end"
    );
    assert_eq!(start("2026-06-28T18:00:00.000Z").kind, "session:start");
}

#[test]
fn joins_accept_delivery_and_named_station() {
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Junior | Stellar Small Haul | from Fallow Field",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G1,
            0,
            7,
            "Iron",
            "Pyro System",
        ),
        dropoff(
            "2026-06-28T18:02:01.000Z",
            G1,
            "Ruin Station",
            "RuinStation_Pyro5",
        ),
    ]);
    let m = &b.missions[M1];
    assert_eq!(m.pickup.as_deref(), Some("Fallow Field"));
    assert_eq!(m.reward.as_deref(), Some("50/100 Rep"));
    let parcel = m.parcels.values().next().unwrap();
    assert_eq!(parcel.station.as_deref(), Some("Ruin Station"));
    assert_eq!(parcel.body.as_deref(), Some("Pyro"));
    assert_eq!(parcel.remaining(), 7);
}

#[test]
fn a_station_line_before_the_objective_still_joins() {
    let b = board(&[
        dropoff(
            "2026-06-28T18:02:00.000Z",
            G1,
            "Placeholder Station",
            "X_Stanton2",
        ),
        deliver(
            "2026-06-28T18:02:01.000Z",
            M1,
            G1,
            0,
            4,
            "Iron",
            "Stanton System",
        ),
    ]);
    let parcel = b.missions[M1].parcels.values().next().unwrap();
    assert_eq!(parcel.station.as_deref(), Some("Placeholder Station"));
    assert_eq!(parcel.body.as_deref(), Some("Crusader"));
}

#[test]
fn non_hauling_accepts_are_skipped_and_lines_are_idempotent() {
    let lines = [
        start("2026-06-28T18:00:00.000Z"),
        accept(
            "2026-06-28T18:01:00.000Z",
            M2,
            "Bounty Assignment: Placeholder",
        ),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Senior | Interstellar Linehaul | to Ruin Station",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G1,
            0,
            7,
            "Iron",
            "HUR-L2 Faithful Dream Station",
        ),
    ];
    let mut b = board(&lines);
    assert!(!b.missions.contains_key(M2));
    let snapshot = b.clone();
    for l in &lines {
        assert!(!b.apply(l), "re-reading {} changed the board", l.kind);
    }
    assert_eq!(b, snapshot);
    assert_eq!(b.session, 1);
}

#[test]
fn mission_end_and_full_delivery_finish_a_mission() {
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G1,
            7,
            7,
            "Iron",
            "HUR-L2 Faithful Dream Station",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M2,
            G2,
            0,
            3,
            "Gold",
            "Seraphim Station",
        ),
        end("2026-06-28T18:09:00.000Z", M2, "Abandon"),
    ]);
    assert_eq!(b.missions[M1].outcome(), Some(Outcome::Completed));
    assert_eq!(b.missions[M2].outcome(), Some(Outcome::Abandoned));
    let r = route::build(&b, None);
    assert!(r.hubs.is_empty());
    assert_eq!(r.done.len(), 2);
}

#[test]
fn a_new_launch_carries_open_missions_and_drops_finished_ones() {
    let mut b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G1,
            0,
            7,
            "Iron",
            "HUR-L2 Faithful Dream Station",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M2,
            G2,
            3,
            3,
            "Gold",
            "Seraphim Station",
        ),
        start("2026-06-29T18:00:00.000Z"),
    ]);
    assert_eq!(b.session, 2);
    assert!(
        !b.missions.contains_key(M2),
        "finished in an earlier launch"
    );
    assert!(b.carried_over(&b.missions[M1]));
    let r = route::build(&b, None);
    assert_eq!(r.carried_over, 1);
    assert!(r.notes.iter().any(|n| n.contains("carried over")));
    // Seen again in this launch: no longer carried over.
    b.apply(&deliver(
        "2026-06-29T18:05:00.000Z",
        M1,
        G1,
        2,
        7,
        "Iron",
        "HUR-L2 Faithful Dream Station",
    ));
    assert!(!b.carried_over(&b.missions[M1]));
    assert_eq!(b.clear_carried_over().len(), 0);
}

#[test]
fn route_groups_by_pickup_and_orders_dropoffs_by_planet() {
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Junior | Small Haul | from Seraphim Station",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G1,
            0,
            10,
            "Iron",
            "MIC-L1 Shallow Frontier Station",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G2,
            0,
            6,
            "Gold",
            "HUR-L2 Faithful Dream Station",
        ),
        accept(
            "2026-06-28T18:03:00.000Z",
            M2,
            "Junior | Small Haul | from Seraphim Station",
        ),
        deliver(
            "2026-06-28T18:04:00.000Z",
            M2,
            G3,
            2,
            8,
            "Tin",
            "ARC-L1 Wide Forest Station",
        ),
        accept(
            "2026-06-28T18:05:00.000Z",
            M3,
            "Junior | Small Haul | to Ruin Station",
        ),
    ]);
    let r = route::build(&b, Some(16));
    assert_eq!(r.missions, 3);
    let hub = &r.hubs[0];
    assert_eq!(hub.pickup.as_deref(), Some("Seraphim Station"));
    assert_eq!(hub.body.as_deref(), Some("Crusader"));
    assert_eq!(hub.collect_scu, 22);
    let bodies: Vec<_> = hub
        .legs
        .iter()
        .map(|l| l.body.as_deref().unwrap())
        .collect();
    assert_eq!(bodies, ["Hurston", "ArcCorp", "microTech"]);
    // The "to" contract has no pickup in the log and no cargo yet.
    let other = &r.hubs[1];
    assert_eq!(other.pickup, None);
    assert!(other.legs[0].awaiting);
    assert_eq!(other.legs[0].dropoff.as_deref(), Some("Ruin Station"));
    assert_eq!(r.awaiting, 1);
    assert!(r
        .notes
        .iter()
        .any(|n| n.contains("22 SCU, more than your 16 SCU hold: about 2 loads")));
    assert!(r
        .notes
        .iter()
        .any(|n| n.contains("do not log their pickup")));
}

#[test]
fn the_board_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let h = CargoHandle::open(dir.path());
    assert!(h.apply_lines(&[
        start("2026-06-28T18:00:00.000Z"),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G1,
            0,
            7,
            "Iron",
            "HUR-L2 Faithful Dream Station"
        ),
    ]));
    assert_eq!(h.last_error(), None);
    let again = CargoHandle::open(dir.path());
    assert_eq!(again.board(), h.board());
    // The same log read again after the restart starts no new session.
    assert!(!again.apply_lines(&[start("2026-06-28T18:00:00.000Z")]));
    assert_eq!(again.board().session, 1);
}

#[test]
fn a_broken_file_starts_empty_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(crate::FILE_NAME), b"{ not json").unwrap();
    let h = CargoHandle::open(dir.path());
    assert!(h.board().missions.is_empty());
    assert!(h.last_error().unwrap().contains("unreadable"));
}

#[test]
fn cards_by_stage_and_stops_in_route_order() {
    use crate::route::{cards, next_stop, stops, Position, Stage, StopKind};
    let b = board(&[
        start("2026-06-28T18:00:00.000Z"),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Junior | Small Haul | from Seraphim Station",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G1,
            0,
            10,
            "Iron",
            "MIC-L1 Shallow Frontier Station",
        ),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M1,
            G2,
            2,
            6,
            "Gold",
            "HUR-L2 Faithful Dream Station",
        ),
        accept(
            "2026-06-28T18:03:00.000Z",
            M2,
            "Junior | Small Haul | from Seraphim Station",
        ),
        accept(
            "2026-06-28T18:04:00.000Z",
            M3,
            "Junior | Small Haul | to Ruin Station",
        ),
    ]);
    let c = cards(&b);
    let stage = |id: &str| c.iter().find(|x| x.mission_id == id).unwrap().stage;
    assert_eq!(stage(M1), Stage::PartlyDelivered);
    assert_eq!(stage(M2), Stage::Accepted);
    assert_eq!(stage(M3), Stage::Accepted);
    let m1 = c.iter().find(|x| x.mission_id == M1).unwrap();
    assert_eq!((m1.scu_done, m1.scu_total), (2, 16));
    assert_eq!(
        m1.dropoffs[0], "HUR-L2 Faithful Dream Station",
        "planet order"
    );

    let r = route::build(&b, None);
    let s = stops(&r);
    // M2 still needs its pickup, so the pickup comes first, then drops by planet.
    assert_eq!(s[0].kind, StopKind::Pickup);
    assert_eq!(s[0].place, "Seraphim Station");
    assert_eq!(s[1].place, "HUR-L2 Faithful Dream Station");
    assert_eq!(s[1].items, ["4 SCU Gold"]);
    assert_eq!(s[2].place, "MIC-L1 Shallow Frontier Station");
    assert_eq!(s.last().unwrap().place, "Ruin Station");
    assert_eq!(route::carrying_scu(&r), 14);

    assert_eq!(next_stop(&s, None), Some(0));
    let at = Position {
        places: vec!["microTech".into(), "MIC-L1 Shallow Frontier Station".into()],
        source: "t".into(),
    };
    assert_eq!(next_stop(&s, Some(&at)), Some(2));
    let nowhere = Position {
        places: vec!["Somewhere".into()],
        source: "t".into(),
    };
    assert_eq!(next_stop(&s, Some(&nowhere)), Some(0));
    assert_eq!(next_stop(&[], Some(&at)), None);
}

#[test]
fn being_in_a_system_or_at_a_planet_is_not_being_at_its_stops() {
    use crate::route::Position;
    let at = |places: &[&str]| Position {
        places: places.iter().map(|p| p.to_string()).collect(),
        source: "test".into(),
    };
    let endgame = "Endgame at the L3 Lagrange of Pyro VI";
    assert!(!at(&["Pyro"]).at(endgame));
    assert!(!at(&["Pyro", "Pyro VI"]).at(endgame));
    assert!(at(&["Pyro", "Pyro VI", "Endgame"]).at(endgame));
    assert!(!at(&["Stanton"]).at("Stanton Gateway"));
    assert!(at(&["Pyro", "Stanton Gateway"]).at("Stanton Gateway"));
    assert!(!at(&["Stanton", "Hurston"]).at("HUR-L1 Green Glade Station"));
    assert!(at(&["Stanton", "Green Glade Station"]).at("HUR-L1 Green Glade Station"));
    assert!(!at(&["Stanton", "Hurston"]).at(""));
}
