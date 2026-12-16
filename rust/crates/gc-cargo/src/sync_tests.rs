//! Keeping the board in step with the game: one test per way it could
//! drift (Neo, 2026-12-14). Placeholder ids and times only.

use crate::board::{Board, Manual, Outcome, Source};
use crate::route;
use crate::tests::{accept, deliver, dropoff, end, start, upsert, G1, G2, M1, M2, M3};
use crate::{CargoHandle, QUIET_LOG};
use gc_model::ParsedLine;
use std::time::{Duration, Instant};

const T0: &str = "2026-06-28T18:00:00.000Z";
const FD: &str = "HUR-L2 Faithful Dream Station";

fn marker(t: &str, mission: &str, generator: &str) -> ParsedLine {
    let l = gc_parse::parse_line(&format!(
        "<{t}> [Notice] <CLocalMissionPhaseMarker::CreateMarker> Creating objective marker: missionId [{mission}], generator name [{generator}], contract [x]"
    ))
    .expect("parses");
    assert_eq!(l.kind, "mission:marker");
    l
}

fn objective(t: &str, text: &str) -> ParsedLine {
    let l = gc_parse::parse_line(&format!(
        "<{t}> [Notice] <CMissionLogEntry::UpdateActiveObjective> Objective updated id=44444444-4444-4444-8444-444444444444, flags=ShowInLog|, hidden=0, uiDisplay[Priority=1][Text={text}] [Team_MissionFeatures][Missions]"
    ))
    .expect("parses");
    assert_eq!(l.kind, "mission:objective");
    l
}

fn live(lines: &[ParsedLine]) -> Board {
    let mut b = Board::default();
    for l in lines {
        b.apply(l);
    }
    b
}

fn hauling() -> Vec<ParsedLine> {
    vec![
        start(T0),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Junior | Small Haul | from Seraphim Station",
        ),
        deliver("2026-06-28T18:02:00.000Z", M1, G1, 0, 7, "Iron", FD),
    ]
}

#[test]
fn progress_never_goes_backwards() {
    let mut b = live(&hauling());
    b.apply(&deliver(
        "2026-06-28T18:05:00.000Z",
        M1,
        G1,
        4,
        7,
        "Iron",
        FD,
    ));
    // An older "0/7" read late (a repeated notification) is ignored.
    assert!(b.apply(&deliver(
        "2026-06-28T18:06:00.000Z",
        M1,
        G1,
        0,
        7,
        "Iron",
        FD
    )));
    assert_eq!(b.missions[M1].parcels.values().next().unwrap().scu_have, 4);
    assert_eq!(b.diagnostics.backwards, 1);
    assert!(route::build(&b, None)
        .notes
        .iter()
        .any(|n| n.contains("were ignored")));
}

#[test]
fn lines_after_the_end_never_reopen_a_contract() {
    let mut b = live(&hauling());
    b.apply(&end("2026-06-28T18:10:00.000Z", M1, "Abandon"));
    b.apply(&deliver(
        "2026-06-28T18:11:00.000Z",
        M1,
        G1,
        0,
        7,
        "Iron",
        FD,
    ));
    b.apply(&accept(
        "2026-06-28T18:11:00.000Z",
        M1,
        "Junior | Small Haul | from X",
    ));
    assert_eq!(b.missions[M1].outcome(), Some(Outcome::Abandoned));
    assert_eq!(b.missions[M1].parcels.values().next().unwrap().scu_have, 0);
    assert_eq!(b.diagnostics.after_end, 2);
}

#[test]
fn an_old_log_closes_a_contract_but_never_adds_one() {
    // Hauled with the app open, then the game was played with it closed.
    let mut b = live(&hauling());
    b.apply(&start("2026-06-29T18:00:00.000Z"));
    assert!(b.carried_over(&b.missions[M1]));
    // That session arrives later as an old (archive) log.
    let old = [
        start(T0),
        deliver("2026-06-28T20:00:00.000Z", M1, G1, 7, 7, "Iron", FD),
        end("2026-06-28T20:01:00.000Z", M1, "Complete"),
        accept(
            "2026-06-28T20:02:00.000Z",
            M2,
            "Junior | Small Haul | from X",
        ),
        deliver("2026-06-28T20:03:00.000Z", M2, G2, 0, 5, "Tin", FD),
        marker("2026-06-28T20:03:00.000Z", M3, "Covalex_Hauling"),
    ];
    for l in &old {
        b.apply_from(l, Source::Archive);
    }
    assert_eq!(b.missions[M1].outcome(), Some(Outcome::Completed));
    assert_eq!(b.missions[M1].ended, Some(Outcome::Completed));
    assert!(
        !b.missions.contains_key(M2),
        "archive lines add no contract"
    );
    assert!(!b.missions.contains_key(M3));
    assert_eq!(b.session, 2, "archive lines start no session");
}

#[test]
fn an_active_hauling_mission_shows_from_its_marker_alone() {
    // The app started mid-run: no accept line, only the mission marker.
    let mut b = live(&[start(T0)]);
    assert!(b.apply(&marker("2026-06-28T18:01:00.000Z", M1, "Covalex_Hauling")));
    assert!(!b.apply(&marker("2026-06-28T18:01:00.000Z", M2, "Bounty_Hunter")));
    let m = &b.missions[M1];
    assert!(!m.details_known());
    assert_eq!(m.outcome(), None);
    let r = route::build(&b, None);
    assert_eq!(r.details_unknown, 1);
    assert!(r.notes.iter().any(|n| n.contains("mission markers")));
    let c = route::cards(&b);
    assert!(!c[0].details_known);
    // The first cargo line fills it in.
    b.apply(&deliver(
        "2026-06-28T18:02:00.000Z",
        M1,
        G1,
        0,
        7,
        "Iron",
        FD,
    ));
    assert!(b.missions[M1].details_known());
    assert_eq!(route::build(&b, None).details_unknown, 0);
}

#[test]
fn the_games_tracked_objective_marks_its_stop() {
    let mut b = live(&hauling());
    b.apply(&objective(
        "2026-06-28T18:03:00.000Z",
        &format!("Deliver 0/7 SCU of Iron to {FD}"),
    ));
    let t = b.tracked.clone().unwrap();
    assert_eq!(t.place.as_deref(), Some(FD));
    let r = route::build(&b, None);
    let s = route::stops_tracked(&r, t.place.as_deref());
    let drop = s.iter().find(|s| s.place == FD).unwrap();
    assert!(drop.tracked);
    assert_eq!(drop.parcels.len(), 1);
    // With no live position, the tracked stop leads the Fly view.
    let i = route::next_stop(&s, None).unwrap();
    assert_eq!(s[i].place, FD);
    // It never changes progress (the line has no mission id).
    assert_eq!(b.missions[M1].parcels.values().next().unwrap().scu_have, 0);
    // A non-delivery objective is kept as text only.
    b.apply(&objective(
        "2026-06-28T18:04:00.000Z",
        "Defeat Hostile Ship",
    ));
    assert_eq!(b.tracked.as_ref().unwrap().place, None);
}

#[test]
fn every_line_naming_a_contract_keeps_it_fresh() {
    let mut b = live(&hauling());
    b.apply(&start("2026-06-29T18:00:00.000Z"));
    assert!(b.carried_over(&b.missions[M1]));
    // The marker after a relaunch says it is still active.
    b.apply(&marker("2026-06-29T18:00:30.000Z", M1, "Covalex_Hauling"));
    assert!(!b.carried_over(&b.missions[M1]));
    assert_eq!(
        b.missions[M1].last_seen.as_deref(),
        Some("2026-06-29T18:00:30.000Z")
    );
}

#[test]
fn quiet_minutes_and_the_check_in_game_tag() {
    let mut b = live(&hauling());
    accept_other(&mut b, "2026-06-28T18:45:00.000Z");
    let c = route::cards(&b);
    let m1 = c.iter().find(|c| c.mission_id == M1).unwrap();
    assert_eq!(m1.quiet_minutes, Some(43));
    assert!(m1.check_in_game());
    let m2 = c.iter().find(|c| c.mission_id == M2).unwrap();
    assert!(!m2.check_in_game());
}

fn accept_other(b: &mut Board, t: &str) {
    b.apply(&accept(t, M2, "Junior | Small Haul | from X"));
}

#[test]
fn unreadable_cargo_lines_are_counted_and_garbage_never_panics() {
    let mut b = live(&[start(T0)]);
    let odd = gc_parse::parse_line(&format!(
        "<2026-06-28T18:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Haul 7 SCU of Iron somewhere\" [8] to queue. MissionId: [{M1}]"
    ))
    .unwrap();
    assert!(b.apply(&odd));
    assert_eq!(b.diagnostics.unreadable, 1);
    assert!(route::build(&b, None)
        .notes
        .iter()
        .any(|n| n.contains("could not be read")));
    let huge = format!(
        "<{T0}> [Notice] Deliver {}/7 SCU of {} to ",
        "9".repeat(50),
        "x".repeat(100_000)
    );
    for raw in [
        huge.as_str(),
        "",
        "<",
        "Contract Accepted:",
        "Dropoff created",
        "\u{0}\u{ffff}SCU of",
    ] {
        if let Some(l) = gc_parse::parse_line(raw) {
            b.apply(&l);
            b.apply_from(&l, Source::Archive);
        }
        let _ = crate::parse::line(raw);
        let _ = crate::parse::tracked_delivery(raw);
    }
}

#[test]
fn a_new_launch_clears_the_tracked_objective_and_counts() {
    let mut b = live(&hauling());
    b.apply(&objective(
        "2026-06-28T18:03:00.000Z",
        "Defeat Hostile Ship",
    ));
    b.diagnostics.unreadable = 3;
    b.apply(&start("2026-06-29T18:00:00.000Z"));
    assert_eq!(b.tracked, None);
    assert_eq!(b.diagnostics.unreadable, 0);
}

// Hand fixes, through the handle (where Undo lives).

fn handle() -> CargoHandle {
    let h = CargoHandle::in_memory();
    h.apply_lines(&hauling());
    h
}

#[test]
fn mark_done_then_undo() {
    let h = handle();
    assert!(h.mark(M1, Some(Manual::Done)));
    let m = h.board().missions[M1].clone();
    assert_eq!(m.outcome(), Some(Outcome::Completed));
    assert!(m.set_by_hand());
    assert_eq!(h.undo_label(), Some("mark"));
    assert_eq!(h.undo(), Some("mark"));
    assert_eq!(h.board().missions[M1].outcome(), None);
    assert_eq!(h.undo(), None, "nothing left to undo");
}

#[test]
fn the_logs_end_line_beats_a_hand_mark() {
    let h = handle();
    h.mark(M1, Some(Manual::Done));
    h.apply_lines(&[end("2026-06-28T18:20:00.000Z", M1, "Fail")]);
    let m = h.board().missions[M1].clone();
    assert_eq!(m.outcome(), Some(Outcome::Failed));
    assert!(!m.set_by_hand());
    let c = route::cards(&h.board());
    assert!(c[0].ended_in_log);
}

#[test]
fn mark_delivered_then_undo_and_the_log_still_moves_it() {
    let h = handle();
    let keys: Vec<(String, String)> = route::cards(&h.board())[0].open_parcels.clone();
    assert_eq!(h.mark_delivered(&keys), 1);
    assert_eq!(h.mark_delivered(&keys), 0, "already marked");
    assert_eq!(h.board().missions[M1].outcome(), Some(Outcome::Completed));
    // A later log line keeps the hand mark (hand beats progress).
    h.apply_lines(&[deliver(
        "2026-06-28T18:05:00.000Z",
        M1,
        G1,
        3,
        7,
        "Iron",
        FD,
    )]);
    let b = h.board();
    let p = b.missions[M1].parcels.values().next().unwrap();
    assert!(p.hand_delivered);
    assert_eq!(p.scu_have, 3);
    assert_eq!(h.undo(), Some("mark delivered"));
    let b = h.board();
    assert_eq!(
        b.missions[M1].parcels.values().next().unwrap().remaining(),
        4
    );
}

#[test]
fn a_removed_contract_stays_gone_until_restored() {
    let h = handle();
    assert!(h.remove(M1));
    h.apply_lines(&[
        deliver("2026-06-28T18:05:00.000Z", M1, G1, 3, 7, "Iron", FD),
        marker("2026-06-28T18:05:00.000Z", M1, "Covalex_Hauling"),
        accept(
            "2026-06-28T18:05:00.000Z",
            M1,
            "Junior | Small Haul | from X",
        ),
    ]);
    let b = h.board();
    assert!(!b.missions.contains_key(M1), "not brought back by the log");
    assert!(b.removed.contains_key(M1));
    assert!(h.restore(M1));
    assert!(h.board().missions.contains_key(M1));
    assert_eq!(h.undo(), Some("restore"));
    assert!(!h.board().missions.contains_key(M1));
    assert_eq!(h.undo(), Some("remove"));
    assert!(h.board().missions.contains_key(M1));
    assert!(h.board().removed.is_empty());
}

#[test]
fn clear_finished_can_be_undone() {
    let h = handle();
    h.apply_lines(&[end("2026-06-28T18:20:00.000Z", M1, "Complete")]);
    assert_eq!(h.clear_finished(), 1);
    assert!(h.board().missions.is_empty());
    assert_eq!(h.undo(), Some("clear"));
    assert_eq!(h.board().missions[M1].outcome(), Some(Outcome::Completed));
}

// Sync health and the observer.

#[test]
fn the_banner_shows_when_the_live_log_goes_quiet() {
    let h = CargoHandle::in_memory();
    let t = Instant::now();
    h.apply_from(&hauling(), Source::Live, t);
    let ok = h.health(t + Duration::from_secs(60));
    assert!(ok.heard_live && !ok.log_quiet());
    let quiet = h.health(t + QUIET_LOG + Duration::from_secs(1));
    assert!(quiet.log_quiet());
    assert_eq!(quiet.open, 1);
    // Nothing open: nothing to warn about.
    h.mark(M1, Some(Manual::Abandoned));
    assert!(!h.health(t + QUIET_LOG * 2).log_quiet());
}

#[test]
fn the_observer_reads_archive_and_resync_batches_as_updates_only() {
    use gc_core::{LineObserver, ObservedBatch};
    let h = handle();
    let mut obs = h.observer();
    let old = [
        end("2026-06-28T18:30:00.000Z", M1, "Complete"),
        accept(
            "2026-06-28T18:31:00.000Z",
            M2,
            "Junior | Small Haul | from X",
        ),
    ];
    obs.on_replay_start();
    assert!(h.health(Instant::now()).resyncing);
    let b = ObservedBatch {
        replay: true,
        ..batch(&old, true)
    };
    obs.on_lines(&b);
    obs.on_replay_end();
    let board = h.board();
    assert_eq!(board.missions[M1].ended, Some(Outcome::Completed));
    assert!(!board.missions.contains_key(M2));
    assert!(!h.health(Instant::now()).resyncing);
    // A live batch adds.
    obs.on_lines(&batch(&old[1..], true));
    assert!(h.board().missions.contains_key(M2));
}

fn batch(lines: &[ParsedLine], live: bool) -> gc_core::ObservedBatch<'_> {
    gc_core::ObservedBatch {
        source: "Game.log",
        role: gc_model::LogRole::Live,
        live,
        lines,
        replay: false,
        end_of_file: true,
    }
}

// Storage.

#[test]
fn a_broken_file_is_kept_aside() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(crate::FILE_NAME);
    std::fs::write(&f, b"{ not json").unwrap();
    let h = CargoHandle::open(dir.path());
    assert!(h.last_error().unwrap().contains("board.json.bad"));
    assert_eq!(
        std::fs::read(dir.path().join("board.json.bad")).unwrap(),
        b"{ not json"
    );
    h.dismiss_note();
    assert_eq!(h.last_error(), None);
}

#[test]
fn a_failed_save_is_shown_then_clears_when_saving_works_again() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(crate::FILE_NAME);
    std::fs::create_dir(&f).unwrap(); // a folder where the file goes
    let h = CargoHandle::open(dir.path());
    h.apply_lines(&hauling());
    assert!(h.last_error().unwrap().contains("could not save"));
    assert!(h.board().missions.contains_key(M1), "kept in memory");
    std::fs::remove_dir(&f).unwrap();
    h.apply_lines(&[dropoff(
        "2026-06-28T18:09:00.000Z",
        G2,
        "Port Tressler",
        "Stanton_4",
    )]);
    assert_eq!(h.last_error(), None);
    let again = CargoHandle::open(dir.path());
    assert!(again.board().missions.contains_key(M1));
}

#[test]
fn a_version_1_file_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let v1 = format!(
        r#"{{"version":1,"session":1,"sessionKey":"{T0}","missions":{{"{M1}":{{"missionId":"{M1}","title":"Junior | Small Haul | from X","session":1,"parcels":{{"dropoff_{G1}_0":{{"dropKey":"dropoff_{G1}_0","commodity":"Iron","scuHave":2,"scuNeed":7,"destination":"{FD}"}}}}}}}},"stations":{{}}}}"#
    );
    std::fs::write(dir.path().join(crate::FILE_NAME), v1).unwrap();
    let h = CargoHandle::open(dir.path());
    assert_eq!(h.last_error(), None);
    let b = h.board();
    assert_eq!(
        b.missions[M1].parcels.values().next().unwrap().remaining(),
        5
    );
    assert!(b.removed.is_empty());
}

// Stops completed by the game's objective-state line (2026-12-16). Shapes
// are from Neo's logs, builds 4.6, 4.8 and 4.10; ids are placeholders.

fn key(guid: &str) -> String {
    format!("dropoff_{guid}_0")
}

#[test]
fn the_game_completing_a_stop_marks_it_delivered() {
    let mut b = live(&hauling());
    // The delivery line came at accept: nothing is on board yet.
    assert_eq!(route::cards(&b)[0].stage, route::Stage::Accepted);
    assert!(b.apply(&upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &key(G1),
        "COMPLETED"
    )));
    let p = &b.missions[M1].parcels[&key(G1)];
    assert!(p.log_delivered);
    assert_eq!((p.scu_have, p.scu_need, p.remaining()), (7, 7, 0));
    assert_eq!(b.missions[M1].outcome(), Some(Outcome::Completed));
    let c = &route::cards(&b)[0];
    assert_eq!((c.stage, c.scu_done), (route::Stage::Done, 7));
    assert!(!c.set_by_you);
    // Reading the line again changes nothing.
    assert!(!b.apply(&upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &key(G1),
        "COMPLETED"
    )));
}

#[test]
fn one_stop_of_two_done_is_partly_delivered_and_stays_done() {
    let mut b = live(&hauling());
    b.apply(&deliver(
        "2026-06-28T18:02:00.000Z",
        M1,
        G2,
        0,
        5,
        "Iron",
        "Everus Harbor",
    ));
    b.apply(&upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &key(G1),
        "COMPLETED",
    ));
    assert_eq!(b.missions[M1].outcome(), None);
    let c = &route::cards(&b)[0];
    assert_eq!(
        (c.stage, c.scu_done, c.scu_total),
        (route::Stage::PartlyDelivered, 7, 12)
    );
    assert_eq!(c.open_parcels, vec![(M1.to_string(), key(G2))]);
    // After a relaunch the game sends "0/7" for the done stop again: it
    // stays done, and that is not counted as an out-of-order line.
    b.apply(&start("2026-06-29T18:00:00.000Z"));
    b.apply(&deliver(
        "2026-06-29T18:00:30.000Z",
        M1,
        G1,
        0,
        7,
        "Iron",
        FD,
    ));
    let p = &b.missions[M1].parcels[&key(G1)];
    assert!(p.log_delivered);
    assert_eq!((p.scu_have, p.remaining()), (7, 0));
    assert_eq!(b.diagnostics.backwards, 0);
}

#[test]
fn a_stop_completed_before_its_delivery_line_keeps_both() {
    // The app started mid-run: the marker adds the contract, the stop is
    // completed, and only then does a delivery line name the cargo.
    let mut b = live(&[
        start(T0),
        marker("2026-06-28T18:01:00.000Z", M1, "Covalex_Hauling"),
        upsert("2026-06-28T18:10:00.000Z", M1, &key(G1), "COMPLETED"),
    ]);
    let p = &b.missions[M1].parcels[&key(G1)];
    assert!(p.log_delivered);
    assert_eq!(p.scu_need, 0);
    // One stop known done says nothing about stops the log has not named.
    assert_eq!(b.missions[M1].outcome(), None);
    b.apply(&deliver(
        "2026-06-28T18:11:00.000Z",
        M1,
        G1,
        0,
        7,
        "Iron",
        FD,
    ));
    let p = &b.missions[M1].parcels[&key(G1)];
    assert!(p.log_delivered);
    assert_eq!(
        (p.scu_have, p.scu_need, p.commodity.as_str()),
        (7, 7, "Iron")
    );
}

#[test]
fn the_same_drop_off_id_in_two_contracts_stays_apart() {
    // The id's guid belongs to the contract type, not the mission.
    let mut b = live(&hauling());
    b.apply(&accept(
        "2026-06-28T18:03:00.000Z",
        M2,
        "Junior | Small Haul | from Seraphim Station",
    ));
    b.apply(&deliver(
        "2026-06-28T18:03:00.000Z",
        M2,
        G1,
        0,
        9,
        "Iron",
        FD,
    ));
    b.apply(&upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &key(G1),
        "COMPLETED",
    ));
    assert_eq!(b.missions[M1].parcels[&key(G1)].remaining(), 0);
    assert_eq!(b.missions[M2].parcels[&key(G1)].remaining(), 9);
    assert_eq!(b.missions[M2].outcome(), None);
}

#[test]
fn a_stop_in_progress_is_tracked_until_it_is_done() {
    let mut b = live(&hauling());
    // Hauling objectives carry only a placeholder text: never shown.
    assert!(!b.apply(&objective(
        "2026-06-28T18:03:00.000Z",
        crate::parse::NO_OBJECTIVE_TEXT
    )));
    assert_eq!(b.tracked, None);
    assert!(b.apply(&upsert(
        "2026-06-28T18:10:00.000Z",
        M1,
        &key(G1),
        "INPROGRESS"
    )));
    let t = b.tracked.clone().unwrap();
    assert_eq!(t.place.as_deref(), Some(FD));
    assert_eq!(t.text, format!("Deliver Iron to {FD}"));
    let r = route::build(&b, None);
    let s = route::stops_tracked(&r, t.place.as_deref());
    assert!(s.iter().find(|s| s.place == FD).unwrap().tracked);
    // In progress never changes progress.
    assert_eq!(b.missions[M1].parcels[&key(G1)].remaining(), 7);
    // A pickup changing state only keeps the contract fresh.
    b.apply(&upsert(
        "2026-06-28T18:11:00.000Z",
        M1,
        &format!("pickup_{G1}_0"),
        "COMPLETED",
    ));
    assert_eq!(b.missions[M1].parcels.len(), 1);
    assert_eq!(
        b.missions[M1].last_seen.as_deref(),
        Some("2026-06-28T18:11:00.000Z")
    );
    assert!(b.tracked.is_some());
    // Done: no longer tracked.
    b.apply(&upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &key(G1),
        "COMPLETED",
    ));
    assert_eq!(b.tracked, None);
}

#[test]
fn an_old_log_completes_a_stop_but_never_adds_a_contract() {
    let mut b = live(&hauling());
    let done = upsert("2026-06-28T18:20:00.000Z", M1, &key(G1), "COMPLETED");
    assert!(b.apply_from(&done, Source::Archive));
    assert_eq!(b.missions[M1].parcels[&key(G1)].remaining(), 0);
    // An objective line for a mission not on the board adds nothing, live
    // or from an old log.
    let other = upsert("2026-06-28T18:21:00.000Z", M3, &key(G2), "COMPLETED");
    assert!(!b.apply_from(&other, Source::Archive));
    assert!(!b.apply(&other));
    assert!(!b.missions.contains_key(M3));
    // In progress from an old log is not "tracked now".
    let mut c = live(&hauling());
    c.apply_from(
        &upsert("2026-06-28T18:10:00.000Z", M1, &key(G1), "INPROGRESS"),
        Source::Archive,
    );
    assert_eq!(c.tracked, None);
}

#[test]
fn a_saved_board_from_before_loads_with_no_stop_marked_done() {
    // Format 2 had no `logDelivered` and no tracked parcel.
    let old = format!(
        r#"{{"version":2,"session":1,"missions":{{"{M1}":{{"missionId":"{M1}","session":1,"parcels":{{"{k}":{{"dropKey":"{k}","commodity":"Iron","scuHave":0,"scuNeed":7,"destination":"{FD}","station":"{FD}"}}}}}}}},"tracked":{{"text":"x"}}}}"#,
        k = key(G1)
    );
    let b: Board = serde_json::from_str(&old).unwrap();
    let p = &b.missions[M1].parcels[&key(G1)];
    assert!(!p.log_delivered);
    assert_eq!(p.remaining(), 7);
    assert_eq!(b.tracked.unwrap().drop_key, None);
}

// Marker lines and pickups (2026-12-16, from Neo's live session: six Red
// Wind contracts, delivery lines for the first only, seven pickups done).

const WASTE2: &str =
    "RedWind_Pyro_SupplyGrade_Solar_CFP_RuinToStation_Waste_CargoHauling_SingleToMulti2";

fn stop_marker(t: &str, mission: &str, contract: &str, objective: &str) -> ParsedLine {
    let l = gc_parse::parse_line(&format!(
        "<{t}> [Notice] <CLocalMissionPhaseMarker::CreateMarker> Creating objective marker: missionId [{mission}], generator name [RedWind_Hauling], contract [{contract}], contractDefinitionId[{G2}], objectiveId [{objective}], markerEntityId [1], zoneHostId [2], position [x: 1.0, y: 2.0, z: 3.0] [Team_MissionFeatures][Missions]"
    ))
    .expect("parses");
    assert_eq!(l.kind, "mission:marker");
    l
}

/// A contract the game writes no delivery lines for: markers and accept.
fn untracked() -> Vec<ParsedLine> {
    let t = "2026-06-28T18:01:00.000Z";
    vec![
        start(T0),
        stop_marker(t, M1, WASTE2, &format!("dropoff_{G1}_0")),
        stop_marker(t, M1, WASTE2, &format!("dropoff_{G1}_1")),
        stop_marker(t, M1, WASTE2, &format!("pickup_{G1}_0")),
        accept(t, M1, "Member | Stellar Medium Haul | from Ruin Station"),
    ]
}

fn card(b: &Board, mission: &str) -> route::Card {
    route::cards(b)
        .into_iter()
        .find(|c| c.mission_id == mission)
        .unwrap()
}

#[test]
fn a_contract_with_no_delivery_lines_shows_its_cargo_and_stops() {
    let b = live(&untracked());
    let m = &b.missions[M1];
    assert_eq!(m.commodity.as_deref(), Some("Waste"));
    assert_eq!(m.contract.as_deref(), Some(WASTE2));
    assert!(m.details_known());
    let c = card(&b, M1);
    assert_eq!(c.stage, route::Stage::Accepted);
    assert_eq!(c.commodity.as_deref(), Some("Waste"));
    assert_eq!((c.stops_done, c.stops_total), (0, 2));
    assert_eq!((c.pickups_done, c.pickups_total), (0, 1));
    assert_eq!(c.scu_total, 0);
    // Reading the markers again changes nothing.
    let mut again = b.clone();
    for l in untracked().iter().skip(1) {
        assert!(!again.apply(l));
    }
    assert_eq!(again, b);
}

#[test]
fn a_completed_pickup_moves_a_contract_to_carrying() {
    let mut b = live(&untracked());
    // One pickup objective per drop-off: the second has no marker.
    for n in 0..2 {
        assert!(b.apply(&upsert(
            "2026-06-28T18:10:00.000Z",
            M1,
            &format!("pickup_{G1}_{n}"),
            "COMPLETED"
        )));
    }
    let c = card(&b, M1);
    assert_eq!(c.stage, route::Stage::Carrying);
    assert_eq!((c.pickups_done, c.pickups_total), (2, 2));
    // In progress never undoes a completed pickup.
    b.apply(&upsert(
        "2026-06-28T18:11:00.000Z",
        M1,
        &format!("pickup_{G1}_0"),
        "INPROGRESS",
    ));
    assert_eq!(card(&b, M1).pickups_done, 2);
    // A contract with delivery lines but no pickup is not carrying.
    let fresh = live(&hauling());
    assert_eq!(card(&fresh, M1).stage, route::Stage::Accepted);
}

#[test]
fn a_contract_with_no_delivery_lines_finishes_stop_by_stop() {
    let mut b = live(&untracked());
    b.apply(&upsert(
        "2026-06-28T18:10:00.000Z",
        M1,
        &format!("pickup_{G1}_0"),
        "COMPLETED",
    ));
    b.apply(&upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &format!("dropoff_{G1}_0"),
        "COMPLETED",
    ));
    let c = card(&b, M1);
    assert_eq!(c.stage, route::Stage::PartlyDelivered);
    assert_eq!((c.stops_done, c.stops_total), (1, 2));
    assert_eq!(b.missions[M1].outcome(), None);
    b.apply(&upsert(
        "2026-06-28T18:30:00.000Z",
        M1,
        &format!("dropoff_{G1}_1"),
        "COMPLETED",
    ));
    assert_eq!(b.missions[M1].outcome(), Some(Outcome::Completed));
    assert_eq!(card(&b, M1).stage, route::Stage::Done);
}

#[test]
fn a_delivery_line_fills_in_a_stop_the_markers_listed() {
    let mut b = live(&untracked());
    b.apply(&deliver(
        "2026-06-28T18:02:00.000Z",
        M1,
        G1,
        0,
        75,
        "Waste",
        FD,
    ));
    let m = &b.missions[M1];
    assert_eq!(m.parcels.len(), 2);
    let p = &m.parcels[&key(G1)];
    assert_eq!((p.scu_need, p.station.as_deref()), (75, Some(FD)));
    // The other stop still has no amount; the contract is not done when
    // only the counted stop is.
    b.apply(&upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &key(G1),
        "COMPLETED",
    ));
    assert_eq!(b.missions[M1].outcome(), None);
    assert_eq!(card(&b, M1).stage, route::Stage::PartlyDelivered);
}

// Resync reads today's log before the old ones (2026-12-16).

#[test]
fn a_resync_ends_the_same_whichever_file_is_read_first() {
    // Two open contracts: one from an earlier launch, one from today.
    let mut board = live(&hauling());
    board.apply(&start("2026-06-29T18:00:00.000Z"));
    for l in untracked().iter().skip(1) {
        board.apply(&stop_marker_for(l, M2));
    }
    let old = [
        start(T0),
        deliver("2026-06-28T19:00:00.000Z", M1, G1, 3, 7, "Iron", FD),
        upsert(
            "2026-06-28T19:05:00.000Z",
            M1,
            &format!("pickup_{G1}_0"),
            "COMPLETED",
        ),
        // A contract the board never had stays off it.
        accept(
            "2026-06-28T19:06:00.000Z",
            M3,
            "Junior | Small Haul | from X",
        ),
    ];
    let today = [
        start("2026-06-29T18:00:00.000Z"),
        deliver("2026-06-29T18:10:00.000Z", M1, G1, 5, 7, "Iron", FD),
        upsert(
            "2026-06-29T18:20:00.000Z",
            M2,
            &format!("pickup_{G1}_0"),
            "COMPLETED",
        ),
        upsert(
            "2026-06-29T18:30:00.000Z",
            M2,
            &format!("dropoff_{G1}_0"),
            "COMPLETED",
        ),
        upsert("2026-06-29T18:40:00.000Z", M1, &key(G1), "COMPLETED"),
        end("2026-06-29T18:41:00.000Z", M1, "Complete"),
    ];
    let run = |files: [&[ParsedLine]; 2]| {
        let mut b = board.clone();
        for l in files.into_iter().flatten() {
            b.apply_from(l, Source::Archive);
        }
        b
    };
    let old_first = run([&old, &today]);
    let today_first = run([&today, &old]);
    // Open contracts match in every detail, and every contract in how it
    // ended. A finished contract ignores lines read after its end line, so
    // its leftover detail (here an old pickup) may differ; nothing shows it.
    let open = |b: &Board| -> Vec<_> {
        let open = b.missions.values().filter(|m| m.outcome().is_none());
        open.cloned().collect()
    };
    let ends = |b: &Board| -> Vec<_> {
        let all = b.missions.values();
        all.map(|m| (m.mission_id.clone(), m.outcome())).collect()
    };
    assert_eq!(open(&today_first), open(&old_first));
    assert_eq!(ends(&today_first), ends(&old_first));
    assert_eq!(today_first.diagnostics, old_first.diagnostics);
    assert_eq!(old_first.missions[M1].outcome(), Some(Outcome::Completed));
    assert_eq!(card(&old_first, M2).stage, route::Stage::PartlyDelivered);
    assert!(!old_first.missions.contains_key(M3));
    // Today's log alone already gives today's picture.
    let mut quick = board.clone();
    for l in &today {
        quick.apply_from(l, Source::Archive);
    }
    assert_eq!(card(&quick, M2), card(&old_first, M2));
}

/// The same marker or accept line, for another mission.
fn stop_marker_for(l: &ParsedLine, mission: &str) -> ParsedLine {
    gc_parse::parse_line(&l.raw.replace(M1, mission)).expect("parses")
}

#[test]
fn the_observer_reports_resync_progress() {
    use gc_core::LineObserver;
    let h = handle();
    let mut o = h.observer();
    assert!(o.replay_live_first());
    let now = Instant::now();
    assert_eq!(h.health(now).resync_files, None);
    o.on_replay_start();
    assert!(h.health(now).resyncing);
    assert_eq!(h.health(now).resync_files, None);
    o.on_replay_progress(3, 10);
    assert_eq!(h.health(now).resync_files, Some((3, 10)));
    o.on_replay_end();
    assert!(!h.health(now).resyncing);
    assert_eq!(h.health(now).resync_files, None);
}

// Resync reads only the logs that can matter (H1, 2026-12-16).

#[test]
fn a_resync_skips_logs_older_than_the_oldest_open_contract() {
    use gc_core::LineObserver;
    let h = CargoHandle::in_memory();
    let mut o = h.observer();
    // Nothing open: today's log only.
    assert_eq!(o.replay_since_ms(), Some(f64::MAX));
    // Two open contracts: back to the older accept, less the margin.
    h.apply_lines(&hauling());
    h.apply_lines(&[accept(
        "2026-06-28T19:00:00.000Z",
        M2,
        "Junior | Small Haul | from X",
    )]);
    let accept_ms = crate::board::log_ms("2026-06-28T18:01:00.000Z").unwrap();
    assert_eq!(accept_ms, 1_782_669_660_000.0);
    let margin = crate::RESYNC_MARGIN.as_secs_f64() * 1000.0;
    assert_eq!(o.replay_since_ms(), Some(accept_ms - margin));
    // Once the older one is finished, only the newer one counts.
    h.apply_lines(&[end("2026-06-28T19:30:00.000Z", M1, "Complete")]);
    let newer = crate::board::log_ms("2026-06-28T19:00:00.000Z").unwrap();
    assert_eq!(o.replay_since_ms(), Some(newer - margin));
    // "Full resync" reads everything, once.
    h.full_resync_next();
    assert_eq!(o.replay_since_ms(), None);
    o.on_replay_start();
    o.on_replay_end();
    assert_eq!(o.replay_since_ms(), Some(newer - margin));
}

#[test]
fn an_open_contract_with_no_time_makes_the_resync_read_everything() {
    let mut b = live(&hauling());
    use crate::board::OldestOpen;
    assert!(matches!(b.oldest_open(), OldestOpen::At(_)));
    b.missions.get_mut(M1).unwrap().first_seen = None;
    assert_eq!(b.oldest_open(), OldestOpen::Unknown);
    assert_eq!(Board::default().oldest_open(), OldestOpen::NoneOpen);
}
