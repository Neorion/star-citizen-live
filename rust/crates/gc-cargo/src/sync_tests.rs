//! Keeping the board in step with the game: one test per way it could
//! drift (Neo, 2026-12-14). Placeholder ids and times only.

use crate::board::{Board, Manual, Outcome, Source};
use crate::route;
use crate::tests::{accept, deliver, dropoff, end, start, upsert, G1, G2, G3, M1, M2, M3};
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

// Board by location and typed-in SCU (H2 and H4, 2026-12-16). Positions
// are made up; the line shape is the game's.

use crate::known::{letters, NameFrom, PlaceBook};
use crate::location::{self, NameSource, Place};

/// A hauling marker line at a position, under any `zoneHostId`.
fn marker_at(mission: &str, objective: &str, at: [f64; 3], zone: u32) -> ParsedLine {
    let l = gc_parse::parse_line(&format!(
        "<2026-06-28T18:01:00.000Z> [Notice] <CLocalMissionPhaseMarker::CreateMarker> Creating objective marker: missionId [{mission}], generator name [RedWind_Hauling], contract [{WASTE2}], contractDefinitionId[{G3}], objectiveId [{objective}], markerEntityId [1], zoneHostId [{zone}], position [x: {:.6}, y: {:.6}, z: {:.6}] [Team_MissionFeatures][Missions]",
        at[0], at[1], at[2]
    ))
    .expect("parses");
    assert_eq!(l.kind, "mission:marker");
    l
}

const RUIN: [f64; 3] = [9000.0, 0.0, 0.0];
const NEAR: [f64; 3] = [100.0, 0.0, 0.0];
const FAR: [f64; 3] = [5000.0, 0.0, 0.0];
const HAUL: &str = "Member | Stellar Medium Haul | from Ruin Station";

/// Two contracts from one pickup: both drop at one place, one also at a
/// second. No delivery lines, so no amounts and no drop-off names.
fn two_contracts() -> Vec<ParsedLine> {
    vec![
        start(T0),
        marker_at(M1, &format!("dropoff_{G1}_0"), NEAR, 7),
        marker_at(M1, &format!("dropoff_{G1}_1"), FAR, 7),
        marker_at(M1, &format!("pickup_{G1}_0"), RUIN, 7),
        accept("2026-06-28T18:01:00.000Z", M1, HAUL),
        // The same place a little off, under another zone host id.
        marker_at(M2, &format!("dropoff_{G2}_0"), [100.6, 0.4, -1.2], 99),
        marker_at(M2, &format!("pickup_{G2}_0"), RUIN, 99),
        accept("2026-06-28T18:01:00.000Z", M2, HAUL),
    ]
}

fn at<'a>(places: &'a [Place], label: &str) -> &'a Place {
    places
        .iter()
        .find(|p| p.label == label)
        .unwrap_or_else(|| panic!("no place {label}: {:?}", labels(places)))
}

fn labels(places: &[Place]) -> Vec<&str> {
    places.iter().map(|p| p.label.as_str()).collect()
}

fn by_place(h: &CargoHandle) -> Vec<Place> {
    location::by_place(&h.board(), &h.places())
}

#[test]
fn stops_at_one_position_are_one_place_whatever_the_zone_host_id() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    let places = by_place(&h);
    // The pickup is named by the titles; the drop-offs have no name.
    assert_eq!(
        labels(&places),
        ["Ruin Station", "Unnamed stop A", "Unnamed stop B"]
    );
    let ruin = at(&places, "Ruin Station");
    assert_eq!(ruin.source, NameSource::Title);
    assert_eq!(ruin.body.as_deref(), Some("Pyro"));
    assert_eq!((ruin.pickups.len(), ruin.dropoffs.len()), (2, 0));
    assert_eq!(ruin.pickups[0].progress, Some((0, 1)));
    let a = at(&places, "Unnamed stop A");
    assert_eq!(a.source, NameSource::Unnamed);
    let who: Vec<&str> = a.dropoffs.iter().map(|r| r.mission_id.as_str()).collect();
    assert_eq!(who, [M1, M2]);
    assert_eq!(a.dropoffs[0].commodity.as_deref(), Some("Waste"));
    assert_eq!(
        a.dropoff_totals().text(),
        "2 stop(s) with no amount in the log"
    );
    assert_eq!(at(&places, "Unnamed stop B").dropoffs.len(), 1);
    // A delivered stop is ticked and leaves the totals; a place with
    // nothing left sinks to the end.
    h.apply_lines(&[upsert(
        "2026-06-28T18:20:00.000Z",
        M1,
        &format!("dropoff_{G1}_1"),
        "COMPLETED",
    )]);
    let places = by_place(&h);
    assert_eq!(labels(&places).last(), Some(&"Unnamed stop B"));
    let b = at(&places, "Unnamed stop B");
    assert!(b.dropoffs[0].done && !b.open());
    assert_eq!(b.dropoff_totals().text(), "all done");
    // A finished contract leaves the view.
    h.apply_lines(&[end("2026-06-28T18:30:00.000Z", M2, "Complete")]);
    assert_eq!(at(&by_place(&h), "Unnamed stop A").dropoffs.len(), 1);
}

#[test]
fn an_unnamed_place_keeps_its_label() {
    let dir = tempfile::tempdir().unwrap();
    let h = CargoHandle::open(dir.path());
    h.apply_lines(&two_contracts());
    assert_eq!(at(&by_place(&h), "Unnamed stop B").pos, Some([5000, 0, 0]));
    drop(h);
    // Next week, another contract to the second place only: still "B".
    let h = CargoHandle::open(dir.path());
    h.clear_carried_over();
    h.apply_lines(&[
        start("2026-07-05T18:00:00.000Z"),
        marker_at(M3, &format!("dropoff_{G3}_0"), FAR, 3),
    ]);
    let places = by_place(&h);
    let m3: Vec<&Place> = places
        .iter()
        .filter(|p| p.dropoffs.iter().any(|r| r.mission_id == M3))
        .collect();
    assert_eq!(m3.len(), 1);
    assert_eq!(m3[0].label, "Unnamed stop B");
    assert_eq!(
        [
            letters(0),
            letters(25),
            letters(26),
            letters(27),
            letters(701),
            letters(702)
        ],
        ["A", "Z", "AA", "AB", "ZZ", "AAA"]
    );
}

#[test]
fn a_delivery_line_names_the_place_for_every_contract_there() {
    let dir = tempfile::tempdir().unwrap();
    let h = CargoHandle::open(dir.path());
    let spot = [-250_000.45, 310_000.06, -120_000.86];
    h.apply_lines(&[
        start(T0),
        marker_at(M1, &key(G1), spot, 7),
        deliver("2026-06-28T18:02:00.000Z", M1, G1, 0, 7, "Iron", FD),
        // No delivery line for this one: the game writes them for some.
        marker_at(M2, &key(G2), spot, 8),
    ]);
    let places = by_place(&h);
    assert_eq!(labels(&places), [FD]);
    let p = &places[0];
    assert_eq!(p.source, NameSource::Delivery);
    assert_eq!(p.body.as_deref(), Some("Hurston"));
    assert_eq!(p.dropoffs.len(), 2);
    assert_eq!(
        p.dropoff_totals().text(),
        "7 SCU + 1 stop(s) with no amount in the log"
    );
    assert_eq!(p.dropoffs[0].amount_text(), "7 SCU (from the log)");
    assert_eq!(p.dropoffs[1].amount_text(), "SCU not in the log");
    // The name is saved beside the board, with no mission id in it.
    let saved = std::fs::read_to_string(dir.path().join(crate::known::FILE_NAME)).unwrap();
    assert!(saved.contains(FD));
    for id in [M1, M2, G1, G2] {
        assert!(!saved.contains(id));
    }
    drop(h);
    // A later launch: a contract there with no delivery line is named.
    let h = CargoHandle::open(dir.path());
    assert_eq!(h.places().named(), 1);
    h.clear_carried_over();
    h.apply_lines(&[
        start("2026-07-05T18:00:00.000Z"),
        marker_at(M3, &key(G3), spot, 55),
    ]);
    assert_eq!(labels(&by_place(&h)), [FD]);
}

#[test]
fn the_marker_may_come_after_the_delivery_line() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&[
        start(T0),
        deliver("2026-06-28T18:02:00.000Z", M1, G1, 0, 7, "Iron", FD),
    ]);
    h.apply_lines(&[marker_at(M1, &key(G1), NEAR, 7)]);
    assert_eq!(
        h.places().name(&[100, 0, 0]),
        Some((FD, NameFrom::Delivery))
    );
    // A new launch forgets the ids: a delivery line from before names
    // nothing in it.
    let h = CargoHandle::in_memory();
    h.apply_lines(&[
        start(T0),
        deliver("2026-06-28T18:02:00.000Z", M1, G1, 0, 7, "Iron", FD),
        start("2026-06-29T18:00:00.000Z"),
        marker_at(M1, &key(G1), NEAR, 7),
    ]);
    assert_eq!(h.places().named(), 0);
}

#[test]
fn a_title_names_a_side_with_one_position_and_a_delivery_line_beats_it() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&[
        start(T0),
        marker_at(M1, &format!("pickup_{G1}_0"), RUIN, 7),
        accept("2026-06-28T18:01:00.000Z", M1, HAUL),
        // "to X" with two drop-off positions names neither.
        accept(
            "2026-06-28T18:01:00.000Z",
            M2,
            "Member | Small Haul | to Checkmate",
        ),
        marker_at(M2, &format!("dropoff_{G2}_0"), NEAR, 7),
        marker_at(M2, &format!("dropoff_{G2}_1"), FAR, 7),
    ]);
    let book = h.places();
    assert_eq!(
        book.name(&[9000, 0, 0]),
        Some(("Ruin Station", NameFrom::Title))
    );
    assert_eq!(book.named(), 1);
    // A delivery line carries the marker's ids, so it confirms the title's
    // name. The game uses a long and a short form for one place (both seen
    // on Neo's logs): the short one is kept.
    h.apply_lines(&[
        marker_at(M3, &key(G3), RUIN, 7),
        deliver(
            "2026-06-28T18:05:00.000Z",
            M3,
            G3,
            0,
            4,
            "Tin",
            "Ruin Station above Pyro VI",
        ),
    ]);
    let name = Some(("Ruin Station", NameFrom::Delivery));
    assert_eq!(h.places().name(&[9000, 0, 0]), name);
    // After that it stays: no other name, from either kind of line.
    let mut book = h.places();
    assert!(!book.learn([9001, 0, 0], "Elsewhere", NameFrom::Delivery));
    assert!(!book.learn([9000, 0, 0], "Elsewhere", NameFrom::Title));
    assert!(!book.learn(
        [9000, 0, 0],
        "Ruin Station above Pyro VI",
        NameFrom::Delivery
    ));
    assert_eq!(book.name(&[9000, 0, 0]), name);
    // A title's wrong name is corrected by a delivery line; a long form
    // held first gives way to the short one.
    let mut book = PlaceBook::default();
    assert!(book.learn([5, 5, 5], "Wrong Place", NameFrom::Title));
    assert!(book.learn(
        [5, 5, 5],
        "Megumi Refueling at the L5 Lagrange of Pyro VI",
        NameFrom::Delivery
    ));
    assert!(book.learn([5, 5, 5], "Megumi Refueling", NameFrom::Title));
    assert_eq!(
        book.name(&[5, 5, 5]),
        Some(("Megumi Refueling", NameFrom::Delivery))
    );
    let mut book = PlaceBook::default();
    assert!(book.learn([1, 1, 1], "Checkmate", NameFrom::Title));
    assert!(book.learn(
        [1, 1, 1],
        "Checkmate at the L4 Lagrange of Pyro II",
        NameFrom::Delivery
    ));
    assert_eq!(
        book.name(&[1, 1, 1]),
        Some(("Checkmate", NameFrom::Delivery))
    );
    // A placeholder the game wrote where a name should be is not a name.
    for junk in ["Destinationname", "~mission(Destination)", "@loc_x", " "] {
        assert!(!book.learn([7, 7, 7], junk, NameFrom::Delivery), "{junk}");
    }
    assert_eq!(book.named(), 1);
    assert_eq!(book.name(&[7, 7, 7]), None);
}

#[test]
fn names_are_learned_from_old_logs_and_system_names_never() {
    let h = CargoHandle::in_memory();
    // An old log: nothing joins the board, the place name is kept.
    let old = [
        start(T0),
        marker_at(M3, &key(G1), NEAR, 7),
        deliver("2026-06-28T18:02:00.000Z", M3, G1, 0, 7, "Iron", FD),
        marker_at(M3, &key(G2), FAR, 7),
        deliver(
            "2026-06-28T18:02:00.000Z",
            M3,
            G2,
            0,
            7,
            "Iron",
            "Pyro System",
        ),
    ];
    assert!(!h.apply_from(&old, Source::Archive, Instant::now()));
    assert!(h.board().missions.is_empty());
    let book = h.places();
    assert_eq!(book.name(&[100, 0, 0]), Some((FD, NameFrom::Delivery)));
    assert_eq!(book.name(&[5000, 0, 0]), None);
    assert_eq!(book.named(), 1);
    assert!(!PlaceBook::default()
        .clone()
        .learn([1, 1, 1], "Stanton System", NameFrom::Title));
}

#[test]
fn a_board_saved_before_positions_fills_them_in_from_a_resync() {
    // Format 4: stops from markers, no position, no typed amount.
    let k0 = format!("dropoff_{G1}_0");
    let old = format!(
        r#"{{"version":4,"session":1,"missions":{{"{M1}":{{"missionId":"{M1}","session":1,"commodity":"Waste","stopsKnown":true,"pickups":{{"pickup_{G1}_0":false}},"parcels":{{"{k0}":{{"dropKey":"{k0}","commodity":"Waste"}}}}}}}}}}"#
    );
    let mut b: Board = serde_json::from_str(&old).unwrap();
    let p = &b.missions[M1].parcels[&k0];
    assert_eq!((p.pos, p.scu_typed, p.amount()), (None, None, None));
    let mut book = PlaceBook::default();
    let places = location::by_place(&b, &book);
    assert_eq!(labels(&places), ["Place not in the log"]);
    assert_eq!(places[0].source, NameSource::NotInLog);
    assert_eq!((places[0].pickups.len(), places[0].dropoffs.len()), (1, 1));
    // Resync re-reads the markers of contracts on the board.
    assert!(b.apply_from(&marker_at(M1, &k0, NEAR, 7), Source::Archive));
    assert!(b.apply_from(
        &marker_at(M1, &format!("pickup_{G1}_0"), RUIN, 7),
        Source::Archive
    ));
    assert_eq!(b.missions[M1].parcels[&k0].pos, Some([100, 0, 0]));
    assert!(book.tag([100, 0, 0]) && book.tag([9000, 0, 0]));
    assert!(!book.tag([100, 0, 0]));
    assert_eq!(
        labels(&location::by_place(&b, &book)),
        ["Unnamed stop A", "Unnamed stop B"]
    );
}

#[test]
fn a_typed_in_amount_is_kept_apart_and_the_log_replaces_it() {
    use crate::board::AmountFrom;
    let dir = tempfile::tempdir().unwrap();
    let h = CargoHandle::open(dir.path());
    h.apply_lines(&two_contracts());
    let k0 = format!("dropoff_{G1}_0");
    assert!(h.set_scu(M1, &k0, Some(75)));
    assert!(!h.set_scu(M1, &k0, Some(75)), "no change, no edit");
    assert!(!h.set_scu(M1, "dropoff_unknown_0", Some(5)));
    let p = h.board().missions[M1].parcels[&k0].clone();
    assert_eq!((p.scu_need, p.scu_typed), (0, Some(75)));
    assert_eq!(p.amount(), Some((75, AmountFrom::Typed)));
    // Typed amounts never count as progress or finish a contract.
    assert_eq!((p.remaining(), p.done()), (0, false));
    let c = card(&h.board(), M1);
    assert_eq!(
        (c.scu_typed, c.scu_total, c.stage),
        (75, 0, route::Stage::Accepted)
    );
    assert_eq!(c.stops[0].amount, Some((75, AmountFrom::Typed)));
    assert_eq!(c.stops[1].amount, None);
    // By location: the drop-off place and the pickup both show it as typed.
    let places = by_place(&h);
    let a = at(&places, "Unnamed stop A");
    assert_eq!(a.dropoffs[0].amount_text(), "75 SCU (typed in)");
    assert_eq!(
        a.dropoff_totals().text(),
        "75 SCU (75 typed in) + 1 stop(s) with no amount in the log"
    );
    let ruin = at(&places, "Ruin Station");
    assert_eq!(
        ruin.pickups[0].amount_text(),
        "75 SCU (typed in) + 1 stop(s) with no amount"
    );
    // It is saved with the board.
    drop(h);
    let h = CargoHandle::open(dir.path());
    assert_eq!(h.board().version, 10);
    assert_eq!(h.board().missions[M1].parcels[&k0].scu_typed, Some(75));
    // Undo and clear.
    assert!(h.set_scu(M1, &k0, Some(80)));
    assert_eq!(h.undo(), Some("typed SCU"));
    assert_eq!(h.board().missions[M1].parcels[&k0].scu_typed, Some(75));
    assert!(h.set_scu(M1, &k0, Some(0)));
    assert_eq!(h.board().missions[M1].parcels[&k0].scu_typed, None);
    assert!(h.set_scu(M1, &k0, Some(75)));
    // The log names the amount: it wins, and typing is refused after.
    h.apply_lines(&[deliver(
        "2026-06-28T18:02:00.000Z",
        M1,
        G1,
        0,
        60,
        "Waste",
        FD,
    )]);
    let p = h.board().missions[M1].parcels[&k0].clone();
    assert_eq!(p.amount(), Some((60, AmountFrom::Log)));
    assert_eq!((p.scu_typed, p.pos), (None, Some([100, 0, 0])));
    assert!(!h.set_scu(M1, &k0, Some(75)));
    let places = by_place(&h);
    assert_eq!(
        at(&places, FD).dropoffs[0].amount_text(),
        "60 SCU (from the log)"
    );
}

// Naming a place by hand, typed-in SCU in the route, and tracking a stop
// the log gives no amount for (H8, H9, 2026-12-17).

#[test]
fn a_place_can_be_named_by_hand_and_a_delivery_line_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let h = CargoHandle::open(dir.path());
    h.apply_lines(&two_contracts());
    let spot = [100, 0, 0];
    assert!(h.name_place(spot, Some("  My drop  ")));
    assert!(!h.name_place(spot, Some("My drop")), "no change, no edit");
    let places = by_place(&h);
    let p = at(&places, "My drop");
    assert_eq!(p.source, NameSource::Hand);
    // Every contract stopping there is under the name.
    assert_eq!(p.dropoffs.len(), 2);
    assert_eq!(h.places().name(&spot), Some(("My drop", NameFrom::Hand)));
    // Saved with the learned places; a contract title never changes it.
    drop(h);
    let h = CargoHandle::open(dir.path());
    let mut book = h.places();
    assert_eq!(book.name(&spot), Some(("My drop", NameFrom::Hand)));
    assert!(!book.learn(spot, "Elsewhere", NameFrom::Title));
    assert!(!book.learn(spot, "My", NameFrom::Title));
    // Rename, undo, clear: cleared, it is "Unnamed stop A" again.
    assert!(h.name_place(spot, Some("Checkmate")));
    assert_eq!(at(&by_place(&h), "Checkmate").body.as_deref(), Some("Pyro"));
    assert_eq!(h.undo(), Some("place name"));
    assert_eq!(h.places().name(&spot), Some(("My drop", NameFrom::Hand)));
    assert!(h.name_place(spot, None));
    assert!(!h.name_place(spot, Some(" ")));
    assert_eq!(h.places().name(&spot), None);
    assert_eq!(at(&by_place(&h), "Unnamed stop A").pos, Some(spot));
    // The log names the place: its name replaces a hand name, and the
    // place can no longer be renamed.
    assert!(h.name_place(spot, Some("My drop")));
    h.apply_lines(&[
        start("2026-06-29T18:00:00.000Z"),
        marker_at(M1, &key(G1), NEAR, 7),
        deliver("2026-06-29T18:02:00.000Z", M1, G1, 0, 60, "Waste", FD),
    ]);
    assert_eq!(h.places().name(&spot), Some((FD, NameFrom::Delivery)));
    assert!(!h.name_place(spot, Some("My drop")));
    // A hand name the log agrees with keeps its spelling.
    let mut book = PlaceBook::default();
    assert!(book.name_by_hand([1, 1, 1], Some("checkmate")));
    assert!(book.learn(
        [1, 1, 1],
        "Checkmate at the L4 Lagrange of Pyro II",
        NameFrom::Delivery
    ));
    assert_eq!(
        book.name(&[1, 1, 1]),
        Some(("checkmate", NameFrom::Delivery))
    );
}

#[test]
fn a_typed_in_amount_counts_in_the_route_the_hold_and_the_stops() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    let route = |h: &CargoHandle| route::build_named(&h.board(), Some(50), Some(&h.places()));
    // No amounts yet: nothing to move, and the only stop is the pickup.
    let r = route(&h);
    assert_eq!((r.total_scu, r.typed_scu, r.awaiting), (0, 0, 2));
    assert_eq!(route::stops(&r).len(), 1);
    let k0 = format!("dropoff_{G1}_0");
    assert!(h.set_scu(M1, &k0, Some(75)));
    let r = route(&h);
    assert_eq!((r.total_scu, r.typed_scu, r.awaiting), (75, 75, 1));
    assert_eq!(route::carrying_scu(&r), 75);
    assert!(r
        .notes
        .iter()
        .any(|n| n.contains("75 SCU, more than your 50 SCU hold")));
    let leg = &r.hubs[0].legs.iter().find(|l| l.typed).unwrap();
    assert_eq!(leg.dropoff.as_deref(), Some("Unnamed stop A"));
    assert_eq!(
        (leg.scu, leg.commodity.as_deref()),
        (Some(75), Some("Waste"))
    );
    // The stop is in the Fly view's list under its label, marked typed in.
    let stops = route::stops(&r);
    let s = stops
        .iter()
        .find(|s| s.kind == route::StopKind::Dropoff)
        .unwrap();
    assert_eq!(s.place, "Unnamed stop A");
    assert_eq!(s.items, ["75 SCU Waste (typed in)"]);
    assert_eq!(s.parcels, [(M1.to_string(), k0.clone())]);
    // A hand name carries over to the route.
    h.name_place([100, 0, 0], Some("Checkmate"));
    assert_eq!(route::stops(&route(&h)).last().unwrap().place, "Checkmate");
    // The plain route (no place table) leaves the stop unnamed.
    let plain = route::build(&h.board(), None);
    assert_eq!(plain.total_scu, 75);
    assert_eq!(
        plain.hubs[0].legs.iter().find(|l| l.typed).unwrap().dropoff,
        None
    );
    // Marked delivered by hand, or completed by the game, it is no longer
    // cargo to move.
    assert_eq!(h.mark_delivered(&s.parcels), 1);
    assert_eq!(route(&h).total_scu, 0);
    assert_eq!(h.undo(), Some("mark delivered"));
    assert_eq!(route(&h).total_scu, 75);
    h.apply_lines(&[upsert("2026-06-28T18:20:00.000Z", M1, &k0, "COMPLETED")]);
    assert_eq!(route(&h).total_scu, 0);
}

#[test]
fn the_game_tracking_a_stop_with_no_amount_marks_it() {
    // Failed before 2026-12-17: only stops with an amount were tracked.
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    let k1 = format!("dropoff_{G1}_1");
    h.apply_lines(&[upsert("2026-06-28T18:10:00.000Z", M1, &k1, "INPROGRESS")]);
    let t = h.board().tracked.unwrap();
    assert_eq!(
        (t.mission_id.as_deref(), t.drop_key.as_deref(), t.place),
        (Some(M1), Some(k1.as_str()), None)
    );
    assert_eq!(t.text, "Deliver Waste to a stop the log does not name");
    let places = by_place(&h);
    assert!(at(&places, "Unnamed stop B").dropoffs[0].tracked);
    assert!(at(&places, "Unnamed stop A")
        .dropoffs
        .iter()
        .all(|r| !r.tracked));
    // Done: no longer tracked.
    h.apply_lines(&[upsert("2026-06-28T18:20:00.000Z", M1, &k1, "COMPLETED")]);
    assert_eq!(h.board().tracked, None);
}

// Contract details from screenshots (cargo planner Phase 3, first slice,
// 2026-12-17). The text lines are shaped like the Windows text reader's
// output on a contract screen, slips included.

use crate::board::AmountFrom;
use crate::reader::{self, Seen, TextReader};
use crate::shot::{self, Found, Read, Shot, ShotStop};

const CHECKMATE: &str = "Checkmate at the L4 Lagrange of Pyro II";
const STARLIGHT: &str = "Starlight Service Station at the L1 Lagrange of Pyro III";

fn screen(objectives: &[&str], accepted: bool) -> Vec<String> {
    let mut l = vec!["OFFERS", "ACCEPTED (2/10)", "Reward", "Contracted By"];
    l.extend(["PRIMARY OBJECTIVES", "745.250", "DETAILS"]);
    l.extend(objectives);
    l.push(if accepted { "ABANDON" } else { "ACCEPT OFFER" });
    l.into_iter().map(str::to_string).collect()
}

fn stop(scu: u32, place: &str) -> ShotStop {
    ShotStop {
        scu,
        commodity: "Waste".into(),
        place: place.into(),
    }
}

fn shot_of(stops: &[(u32, &str)]) -> Shot {
    Shot {
        pickup: Some("Ruin Station".into()),
        stops: stops.iter().map(|(n, p)| stop(*n, p)).collect(),
        files: 1,
        ..Shot::default()
    }
}

#[test]
fn a_contract_screen_is_read_wrapped_lines_and_slips_included() {
    let lines = screen(
        &[
            "O Deliver 0/95 SCU of Waste to Endgame at the L3",
            "Lagrange of Pyro VI.",
            "o Collect Waste from Ruin Station.",
            "O Deliver O/SB SCU of Waste to Rod's Fuel 'N Supplies at",
            "the L4 Lagrange of Pyro V.",
            "O Collect Waste from Ruin Station.",
            "Deliver 23/93 SCU of Waste to Megumi Refueling at the LS",
            "Lagrange of Pyro Ill.",
            "o Collect Waste from Ruin Station.",
        ],
        true,
    );
    let Read::Contract(s) = shot::read(&lines) else {
        panic!("not read as a contract: {:?}", shot::read(&lines));
    };
    assert_eq!(s.pickup.as_deref(), Some("Ruin Station"));
    assert_eq!(
        s.stops,
        [
            stop(95, "Endgame at the L3 Lagrange of Pyro VI"),
            stop(58, "Rod's Fuel 'N Supplies at the L4 Lagrange of Pyro V"),
            // The total counts, not the part delivered.
            stop(93, "Megumi Refueling at the L5 Lagrange of Pyro III"),
        ]
    );
    assert!(!s.offer);
    // An offer (no Abandon button) is read too, and marked as one; one
    // that cannot be read is passed over.
    let offer = screen(&["Deliver 0/5 SCU of Waste to Checkmate."], false);
    let Read::Contract(o) = shot::read(&offer) else {
        panic!("not read as an offer: {:?}", shot::read(&offer));
    };
    assert!(o.offer);
    assert_eq!(o.stops, [stop(5, "Checkmate")]);
    let bad_offer = screen(&["Deliver 0/?? SCU of Waste to Checkmate."], false);
    assert_eq!(shot::read(&bad_offer), Read::Offer);
    // Another screen, an unreadable amount.
    let hud: Vec<String> = vec!["Deliver 0/5 SCU of Waste to Checkmate.".into()];
    assert_eq!(shot::read(&hud), Read::Other);
    let bad = screen(&["Deliver 0/?? SCU of Waste to Checkmate."], true);
    assert_eq!(shot::read(&bad), Read::Unclear);
    // The game's own blank: a placeholder is no name.
    let blank = screen(&["Deliver 0/90 SCU of Waste to Destination1Address."], true);
    let Read::Contract(b) = shot::read(&blank) else {
        panic!()
    };
    assert_eq!(b.stops[0].scu, 90);
    // Look-alike letters do not make two places.
    assert!(shot::same_name(
        "HDPC-CassilIo on Hurston",
        "HDPC-Cassillo on Hurston"
    ));
    assert!(shot::same_name(
        "Ruin Station",
        "Ruin Station above Pyro VI"
    ));
    assert!(!shot::same_name("Ruin Station", "Rat's Nest"));
}

#[test]
fn screenshots_of_one_contract_are_one_draft() {
    let mut a = shot_of(&[(95, CHECKMATE), (58, STARLIGHT)]);
    a.taken_ms = Some(1000.0);
    a.sources = vec!["a".into()];
    // Mid-haul, stops listed the other way round: the same contract.
    let mut b = shot_of(&[(58, STARLIGHT), (95, CHECKMATE)]);
    b.taken_ms = Some(5000.0);
    b.sources = vec!["b".into()];
    let other = shot_of(&[(95, CHECKMATE), (60, STARLIGHT)]);
    let merged = shot::merge(vec![a, other.clone(), b]);
    assert_eq!(merged.len(), 2);
    assert_eq!((merged[0].files, merged[0].taken_ms), (2, Some(5000.0)));
    assert_eq!(merged[0].sources, ["a", "b"]);
    assert_eq!(merged[1], other);
}

#[test]
fn a_screenshot_fills_a_contract_on_the_board_and_never_adds_one() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    let before = h.board();
    // Five stops: no contract on the board has five. Nothing is added.
    let five = shot_of(&[
        (1, "A place"),
        (2, "B place"),
        (3, "C place"),
        (4, "D place"),
        (5, "E place"),
    ]);
    assert_eq!(h.find_shot(&five), Found::None);
    assert!(!h.fill_from_shot(M1, &five));
    assert_eq!(h.board(), before);
    // Taken before the contract was accepted: another contract's.
    let mut early = shot_of(&[(75, CHECKMATE), (40, STARLIGHT)]);
    early.taken_ms = crate::board::log_ms("2026-06-28T17:00:00.000Z");
    assert_eq!(h.find_shot(&early), Found::None);
    // Two stops: only the first contract has two. Neither stop has a name
    // yet, so both are kept with the contract.
    let two = shot_of(&[(75, CHECKMATE), (40, STARLIGHT)]);
    let Found::One(fit) = h.find_shot(&two) else {
        panic!("{:?}", h.find_shot(&two));
    };
    assert_eq!(
        (fit.mission_id.as_str(), fit.pairs.len(), fit.adds),
        (M1, 0, 2)
    );
    assert!(h.fill_from_shot(M1, &two));
    assert_eq!(h.board().missions.len(), 2);
    assert_eq!(card(&h.board(), M1).loose.len(), 2);
    // The pickup has one place: the screen names it.
    assert_eq!(
        h.places().name(&[9000, 0, 0]),
        Some(("Ruin Station", NameFrom::Shot))
    );
    // The same screenshot again adds nothing.
    assert!(matches!(h.find_shot(&two), Found::One(f) if f.adds == 0));
    assert!(!h.fill_from_shot(M1, &two));
    // Naming one stop places both: that one by its name, the other as the
    // one left.
    assert!(h.name_place([100, 0, 0], Some("Checkmate")));
    let b = h.board();
    let m = &b.missions[M1];
    assert!(m.shot_loose.is_empty());
    let p0 = &m.parcels[&format!("dropoff_{G1}_0")];
    let p1 = &m.parcels[&format!("dropoff_{G1}_1")];
    assert_eq!(p0.amount(), Some((75, AmountFrom::Shot)));
    assert_eq!(p1.amount(), Some((40, AmountFrom::Shot)));
    let book = h.places();
    assert_eq!(book.name(&[100, 0, 0]), Some(("Checkmate", NameFrom::Hand)));
    assert_eq!(book.name(&[5000, 0, 0]), Some((STARLIGHT, NameFrom::Shot)));
    let places = by_place(&h);
    assert_eq!(at(&places, STARLIGHT).source, NameSource::Shot);
    assert_eq!(
        at(&places, STARLIGHT).dropoffs[0].amount_text(),
        "40 SCU (from screenshot)"
    );
    let r = route::build_named(&h.board(), None, Some(&h.places()));
    assert_eq!((r.total_scu, r.typed_scu, r.shot_scu), (115, 115, 115));
    // The one-stop contract: a hand name may be a nickname, so the stop
    // is taken as the only one left.
    let one = shot_of(&[(60, CHECKMATE)]);
    let Found::One(fit) = h.find_shot(&one) else {
        panic!("{:?}", h.find_shot(&one));
    };
    assert_eq!((fit.mission_id.as_str(), fit.pairs.len()), (M2, 1));
    assert!(h.fill_from_shot(M2, &one));
    // Undo takes the fill back, names included.
    assert_eq!(h.undo(), Some("screenshot fill"));
    assert_eq!(
        h.board().missions[M2]
            .parcels
            .values()
            .next()
            .unwrap()
            .amount(),
        None
    );
    // An amount from the log replaces a screenshot's; typing over one
    // makes it "typed in".
    h.apply_lines(&[deliver(
        "2026-06-28T18:05:00.000Z",
        M1,
        G1,
        0,
        80,
        "Waste",
        "Checkmate",
    )]);
    let b = h.board();
    let p0 = &b.missions[M1].parcels[&format!("dropoff_{G1}_0")];
    assert_eq!(p0.amount(), Some((80, AmountFrom::Log)));
    assert!(h.set_scu(M1, &format!("dropoff_{G1}_1"), Some(41)));
    let b = h.board();
    let p1 = &b.missions[M1].parcels[&format!("dropoff_{G1}_1")];
    assert_eq!(p1.amount(), Some((41, AmountFrom::Typed)));
    assert_eq!(h.undo(), Some("typed SCU"));
    let b = h.board();
    let p1 = &b.missions[M1].parcels[&format!("dropoff_{G1}_1")];
    assert_eq!(p1.amount(), Some((40, AmountFrom::Shot)));
}

#[test]
fn a_screenshot_never_replaces_an_amount_typed_in() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    let k = format!("dropoff_{G2}_0");
    assert!(h.set_scu(M2, &k, Some(55)));
    let one = shot_of(&[(60, CHECKMATE)]);
    let Found::One(fit) = h.find_shot(&one) else {
        panic!("{:?}", h.find_shot(&one));
    };
    assert_eq!(fit.mission_id, M2);
    assert!(h.fill_from_shot(M2, &one));
    // The typed amount stays; the screenshot's is kept to show beside it.
    let b = h.board();
    let p = &b.missions[M2].parcels[&k];
    assert_eq!(p.amount(), Some((55, AmountFrom::Typed)));
    assert_eq!(p.shot_differs(), Some(60));
    assert_eq!(card(&b, M2).stops[0].seen, Some(60));
    let places = by_place(&h);
    let rows = &at(&places, CHECKMATE).dropoffs;
    let row = rows.iter().find(|r| r.mission_id == M2).unwrap();
    assert_eq!(
        (row.scu_seen, row.amount_text().as_str()),
        (Some(60), "55 SCU (typed in)")
    );
    // The note was the news; the same screenshot again adds nothing.
    assert!(matches!(h.find_shot(&one), Found::One(f) if f.adds == 0));
    assert!(!h.fill_from_shot(M2, &one));
    // "Use screenshot amount" takes it, as a screenshot amount; Undo puts
    // the typed one back, with its note.
    assert!(h.use_shot_scu(M2, &k));
    let p = h.board().missions[M2].parcels[&k].clone();
    assert_eq!(
        (p.amount(), p.shot_differs()),
        (Some((60, AmountFrom::Shot)), None)
    );
    assert!(!h.use_shot_scu(M2, &k), "nothing left to use");
    assert_eq!(h.undo(), Some("screenshot amount"));
    let p = h.board().missions[M2].parcels[&k].clone();
    assert_eq!(
        (p.amount(), p.shot_differs()),
        (Some((55, AmountFrom::Typed)), Some(60))
    );
    // A typed amount that matches the screenshot has no note and stays
    // "typed in", also when the screenshot is filled in again.
    assert!(h.set_scu(M2, &k, Some(60)));
    let p = h.board().missions[M2].parcels[&k].clone();
    assert_eq!(
        (p.amount(), p.shot_differs()),
        (Some((60, AmountFrom::Typed)), None)
    );
    assert!(matches!(h.find_shot(&one), Found::One(f) if f.adds == 0));
    h.fill_from_shot(M2, &one);
    let p = h.board().missions[M2].parcels[&k].clone();
    assert_eq!(
        (p.amount(), p.shot_differs(), p.scu_seen),
        (Some((60, AmountFrom::Typed)), None, None)
    );
    // An amount from the log wins over both.
    h.apply_lines(&[deliver(
        "2026-06-28T18:05:00.000Z",
        M2,
        G2,
        0,
        70,
        "Waste",
        "Checkmate",
    )]);
    let p = h.board().missions[M2].parcels[&k].clone();
    assert_eq!(
        (p.amount(), p.shot_differs()),
        (Some((70, AmountFrom::Log)), None)
    );
}

#[test]
fn cargo_a_screenshot_fills_in_is_marked() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    let k = format!("dropoff_{G2}_0");
    // A contract the log gives no cargo for.
    let mut b = h.board();
    let m = b.missions.get_mut(M2).unwrap();
    m.commodity = None;
    m.parcels.get_mut(&k).unwrap().commodity.clear();
    let mut book = h.places();
    let one = shot_of(&[(60, CHECKMATE)]);
    let fit = crate::shot::fit(m, &book, &one).expect("fits");
    assert!(crate::shot::fill(m, &mut book, &fit, &one));
    let p = &m.parcels[&k];
    assert_eq!((p.commodity.as_str(), p.cargo_shot), ("Waste", true));
    let c = card(&b, M2);
    assert_eq!(
        (c.commodity.as_deref(), c.cargo_shot),
        (Some("Waste"), true)
    );
    // Cargo the log gives is never marked.
    let c = card(&h.board(), M2);
    assert!(!c.cargo_shot);
}

#[test]
fn a_screenshot_is_matched_by_the_names_and_amounts_the_log_has() {
    let h = CargoHandle::in_memory();
    // Two one-stop contracts from the same pickup, at different places.
    h.apply_lines(&[
        start(T0),
        marker_at(M1, &format!("dropoff_{G1}_0"), NEAR, 7),
        marker_at(M1, &format!("pickup_{G1}_0"), RUIN, 7),
        accept("2026-06-28T18:01:00.000Z", M1, HAUL),
        marker_at(M2, &format!("dropoff_{G2}_0"), FAR, 7),
        marker_at(M2, &format!("pickup_{G2}_0"), RUIN, 7),
        accept("2026-06-28T18:01:00.000Z", M2, HAUL),
    ]);
    // Nothing tells them apart: the player picks.
    let s = shot_of(&[(60, CHECKMATE)]);
    let Found::Many(fits) = h.find_shot(&s) else {
        panic!("{:?}", h.find_shot(&s));
    };
    assert_eq!(fits.len(), 2);
    // The log names one contract's stop: the screenshot goes there.
    h.apply_lines(&[deliver(
        "2026-06-28T18:02:00.000Z",
        M2,
        G2,
        0,
        60,
        "Waste",
        "Checkmate",
    )]);
    assert!(matches!(h.find_shot(&s), Found::One(f) if f.mission_id == M2 && f.adds == 0));
    // Another amount at that place is another contract. It is not the
    // first either: the log put Checkmate where the second contract
    // stops, and one name is one position.
    let other = shot_of(&[(61, CHECKMATE)]);
    assert_eq!(h.find_shot(&other), Found::None);
    // A screenshot naming another place cannot be the named contract.
    let third = shot_of(&[(60, STARLIGHT)]);
    assert!(matches!(h.find_shot(&third), Found::One(f) if f.mission_id == M1));
    assert!(h.fill_from_shot(M1, &third));
    assert_eq!(
        h.places().name(&[100, 0, 0]),
        Some((STARLIGHT, NameFrom::Shot))
    );
    // A delivery line then names the place in the log's words.
    h.apply_lines(&[deliver(
        "2026-06-28T18:03:00.000Z",
        M1,
        G1,
        0,
        60,
        "Waste",
        "Starlight Service Station",
    )]);
    assert_eq!(
        h.places().name(&[100, 0, 0]),
        Some(("Starlight Service Station", NameFrom::Delivery))
    );
    // A finished contract takes nothing.
    h.mark(M1, Some(Manual::Done));
    assert_eq!(h.find_shot(&third), Found::None);
}

struct FakeReader;

impl TextReader for FakeReader {
    fn read(&self, file: &std::path::Path) -> Result<Vec<String>, String> {
        let name = file.file_name().unwrap().to_string_lossy();
        Ok(match name.as_ref() {
            "a.png" | "b.PNG" => screen(&["Deliver 0/60 SCU of Waste to Checkmate."], true),
            "offer.png" => screen(&["Deliver 0/60 SCU of Waste to Checkmate."], false),
            "bad.jpg" => return Err("broken".into()),
            _ => vec!["FPS 60".into()],
        })
    }
}

#[test]
fn a_folder_is_read_once_and_only_its_new_screenshots() {
    let dir = tempfile::tempdir().unwrap();
    let now = std::time::SystemTime::now();
    let old = now - Duration::from_secs(3 * 60 * 60);
    for (name, when) in [
        ("a.png", now),
        ("b.PNG", now),
        ("offer.png", now),
        ("flight.png", now),
        ("bad.jpg", now),
        ("notes.txt", now),
        ("old.png", old),
    ] {
        let f = dir.path().join(name);
        std::fs::write(&f, b"x").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(when)
            .unwrap();
    }
    let ms = |t: std::time::SystemTime| {
        t.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64
    };
    let since = Some(ms(now) - 60.0 * 60.0 * 1000.0);
    let mut seen = Seen::default();
    let scan = reader::scan(dir.path(), since, &seen, &FakeReader);
    // The text file and the old screenshot are not read.
    assert_eq!((scan.read, scan.skipped, scan.unclear), (5, 0, 0));
    // Two screenshots of one accepted contract are one draft; the offer
    // of the same contract is kept apart from it.
    assert_eq!(scan.shots.len(), 2);
    let accepted = scan.shots.iter().find(|s| !s.offer).unwrap();
    let offer = scan.shots.iter().find(|s| s.offer).unwrap();
    assert_eq!((accepted.files, accepted.sources.len()), (2, 2));
    assert_eq!((offer.files, offer.sources.len()), (1, 1));
    assert!(accepted.taken_ms.is_some() && offer.taken_ms.is_some());
    // The stand-in reader gives no word boxes: no picture.
    assert_eq!((&accepted.panel, &offer.panel), (&None, &None));
    assert_eq!(scan.others.len(), 1, "the flight screenshot");
    assert!(scan.error.as_deref().unwrap().contains("broken"));
    // The next press skips what was dealt with.
    assert!(seen.add(&scan.others));
    assert!(seen.add(&accepted.sources));
    assert!(seen.add(&offer.sources));
    assert!(!seen.add(&scan.others));
    let again = reader::scan(dir.path(), since, &seen, &FakeReader);
    assert_eq!((again.read, again.skipped, again.shots.len()), (1, 4, 0));
    // A missing folder says so.
    let none = reader::scan(&dir.path().join("nope"), None, &seen, &FakeReader);
    assert!(none.error.unwrap().contains("screenshot folder"));
    // The list is kept with the board, by name, size and time only.
    let h = CargoHandle::open(dir.path());
    h.mark_shots_seen(&scan.others);
    drop(h);
    let kept = CargoHandle::open(dir.path()).seen_shots();
    assert_eq!(kept.files.len(), 1);
    assert!(kept.files.iter().all(|k| !k.contains(['/', '\\'])));
}

// Telling look-alike contracts apart, offers, and the picture of the
// contract panel (second slice, 2026-12-17). Made-up contracts, times
// and positions.

use crate::reader::{Page, Rect, Word};
use crate::shot::Panel;

const THIRD: [f64; 3] = [3000.0, 0.0, 0.0];
const M4: &str = "44444444-4444-4444-8444-444444444444";
const G4: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";

/// A hauling marker line at a time and a position.
fn marker_when(t: &str, mission: &str, objective: &str, at: [f64; 3]) -> ParsedLine {
    let l = marker_at(mission, objective, at, 7);
    assert!(l.raw.contains("2026-06-28T18:01:00.000Z"));
    gc_parse::parse_line(&l.raw.replace("2026-06-28T18:01:00.000Z", t)).expect("parses")
}

/// A one-stop contract from Ruin Station accepted at `t`, its stop at `at`.
fn one_stop(t: &str, mission: &str, guid: &str, at: [f64; 3]) -> Vec<ParsedLine> {
    vec![
        marker_when(t, mission, &format!("dropoff_{guid}_0"), at),
        marker_when(t, mission, &format!("pickup_{guid}_0"), RUIN),
        accept(t, mission, HAUL),
    ]
}

/// Two one-stop contracts from one pickup that nothing in the log tells
/// apart: no amounts, no drop-off names.
fn look_alikes(first: [f64; 3], second: [f64; 3]) -> CargoHandle {
    let h = CargoHandle::in_memory();
    let t = "2026-06-28T18:01:00.000Z";
    let mut lines = vec![start(T0)];
    lines.extend(one_stop(t, M1, G1, first));
    lines.extend(one_stop(t, M2, G2, second));
    h.apply_lines(&lines);
    h
}

fn ids(f: &Found) -> Vec<&str> {
    match f {
        Found::None => Vec::new(),
        Found::One(f) => vec![f.mission_id.as_str()],
        Found::Many(fs) => fs.iter().map(|f| f.mission_id.as_str()).collect(),
    }
}

#[test]
fn a_certain_screenshot_places_the_other_by_elimination() {
    let h = CargoHandle::in_memory();
    // The first contract's accept line was missed, so the log has no
    // pickup name for it; the second is from Ruin Station.
    let t = "2026-06-28T18:01:00.000Z";
    let mut lines = vec![
        start(T0),
        marker_at(M1, &format!("dropoff_{G1}_0"), NEAR, 7),
        marker_at(M1, &format!("pickup_{G1}_0"), [7000.0, 0.0, 0.0], 7),
    ];
    lines.extend(one_stop(t, M2, G2, FAR));
    h.apply_lines(&lines);
    let before = (h.board(), h.places());
    // One screenshot names another pickup: it can only be the first.
    let mut pinned = shot_of(&[(60, CHECKMATE)]);
    pinned.pickup = Some("Orbituary".into());
    // The other's pickup line was not read: alone it fits both.
    let mut open = shot_of(&[(61, STARLIGHT)]);
    open.pickup = None;
    assert_eq!(ids(&h.find_shot(&pinned)), [M1]);
    assert_eq!(ids(&h.find_shot(&open)), [M1, M2]);
    // Together, the second contract is the only one left for it,
    // whichever comes first in the list.
    let found = h.find_shots(&[open.clone(), pinned.clone()]);
    assert!(matches!(&found[0], Found::One(f) if f.mission_id == M2 && f.adds > 0));
    assert!(matches!(&found[1], Found::One(f) if f.mission_id == M1 && f.adds > 0));
    let found = h.find_shots(&[pinned.clone(), open.clone()]);
    assert_eq!((ids(&found[0]), ids(&found[1])), (vec![M1], vec![M2]));
    // Matching changes nothing.
    assert_eq!((h.board(), h.places()), before);
    // Two different screenshots certain of the same contract: neither
    // loses it, and neither is used against the other.
    let mut rival = shot_of(&[(62, STARLIGHT)]);
    rival.pickup = Some("Orbituary".into());
    let found = h.find_shots(&[pinned, rival, open]);
    assert_eq!((ids(&found[0]), ids(&found[1])), (vec![M1], vec![M1]));
    assert_eq!(ids(&found[2]), [M1, M2]);
    assert_eq!(h.find_shots(&[]), []);
}

#[test]
fn look_alikes_stay_open_until_one_is_filled() {
    let h = look_alikes(NEAR, FAR);
    // The screen left both place names blank: only the amounts differ.
    let (a, b) = (shot_of(&[(60, "")]), shot_of(&[(61, "")]));
    let found = h.find_shots(&[a.clone(), b.clone()]);
    assert_eq!(
        (ids(&found[0]), ids(&found[1])),
        (vec![M1, M2], vec![M1, M2])
    );
    // The player picks one: the other is then the only one left.
    assert!(h.fill_from_shot(M1, &a));
    let found = h.find_shots(&[a.clone(), b.clone()]);
    assert!(matches!(&found[0], Found::One(f) if f.mission_id == M1 && f.adds == 0));
    assert!(matches!(&found[1], Found::One(f) if f.mission_id == M2 && f.adds == 1));
    // Alone too: a contract filled with 60 SCU is not the one with 61.
    assert_eq!(ids(&h.find_shot(&b)), [M2]);
    assert!(!h.fill_from_shot(M1, &b));
    // Undo opens both again.
    assert_eq!(h.undo(), Some("screenshot fill"));
    assert_eq!(ids(&h.find_shot(&b)), [M1, M2]);
    // The same with stops kept loose: a two-stop contract filled from one
    // screenshot is not a candidate for a screenshot of other stops.
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    let two = shot_of(&[(75, CHECKMATE), (40, STARLIGHT)]);
    let other = shot_of(&[(70, "Rat's Nest"), (30, "Endgame")]);
    assert_eq!(ids(&h.find_shot(&other)), [M1]);
    assert!(h.fill_from_shot(M1, &two));
    assert_eq!(h.find_shot(&other), Found::None);
    assert!(matches!(h.find_shot(&two), Found::One(f) if f.adds == 0));
}

#[test]
fn identical_contracts_are_each_filled_from_their_one_draft() {
    // Same pickup, same stop: the two contracts' screens are the same.
    let h = look_alikes(NEAR, NEAR);
    let mut twice = shot_of(&[(60, CHECKMATE)]);
    twice.files = 2;
    let found = h.find_shots(std::slice::from_ref(&twice));
    assert_eq!(ids(&found[0]), [M1, M2]);
    assert!(h.fill_from_shot(M1, &twice));
    // The second screenshot is of the look-alike still to fill, not of
    // the contract just filled.
    let found = h.find_shots(std::slice::from_ref(&twice));
    assert!(
        matches!(&found[0], Found::One(f) if f.mission_id == M2 && f.adds > 0),
        "{found:?}"
    );
    // One screenshot is accounted for by the contract it filled.
    let once = shot_of(&[(60, CHECKMATE)]);
    assert!(matches!(h.find_shot(&once), Found::One(f) if f.mission_id == M1 && f.adds == 0));
    assert!(h.fill_from_shot(M2, &twice));
    let b = h.board();
    let amounts: Vec<_> = [M1, M2]
        .iter()
        .map(|m| b.missions[*m].parcels.values().next().unwrap().amount())
        .collect();
    assert_eq!(amounts, [Some((60, AmountFrom::Shot)); 2]);
    // Both filled: nothing left to add anywhere.
    let found = h.find_shots(std::slice::from_ref(&twice));
    let Found::Many(fits) = &found[0] else {
        panic!("{found:?}");
    };
    assert!(fits.len() == 2 && fits.iter().all(|f| f.adds == 0));
}

#[test]
fn one_place_name_is_one_position() {
    let h = look_alikes(NEAR, FAR);
    let (board, book) = (h.board(), h.places());
    let s = shot_of(&[(60, CHECKMATE)]);
    assert_eq!(ids(&shot::find(&board, &book, &s)), [M1, M2]);
    // The table has Checkmate somewhere neither contract goes: the
    // screenshot is of another contract.
    let mut elsewhere = book.clone();
    assert!(elsewhere.learn([3000, 0, 0], "Checkmate", NameFrom::Delivery));
    assert_eq!(shot::find(&board, &elsewhere, &s), Found::None);
    // A name the player typed may be a nickname: not held against it.
    let mut typed = book.clone();
    assert!(typed.name_by_hand([3000, 0, 0], Some("Checkmate")));
    assert_eq!(ids(&shot::find(&board, &typed, &s)), [M1, M2]);
    // The table has it where the second contract stops.
    let mut there = book.clone();
    assert!(there.learn([5000, 0, 0], "Checkmate", NameFrom::Shot));
    assert_eq!(ids(&shot::find(&board, &there, &s)), [M2]);

    // Two contracts' stops at one position get one name. The log sizes
    // the first contract's stop (60 SCU, no place name); the second stops
    // at the same place, the third somewhere else.
    let h = CargoHandle::in_memory();
    let t = "2026-06-28T18:01:00.000Z";
    let mut lines = vec![start(T0)];
    lines.extend(one_stop(t, M1, G1, NEAR));
    lines.extend(one_stop(t, M2, G2, NEAR));
    lines.extend(one_stop(t, M3, G3, FAR));
    lines.push(deliver(t, M1, G1, 0, 60, "Waste", "Pyro System"));
    h.apply_lines(&lines);
    assert_eq!(h.places().name(&[100, 0, 0]), None);
    let sized = shot_of(&[(60, CHECKMATE)]);
    let same_place = shot_of(&[(61, CHECKMATE)]);
    let other_place = shot_of(&[(62, STARLIGHT)]);
    assert_eq!(ids(&h.find_shot(&sized)), [M1]);
    assert_eq!(ids(&h.find_shot(&same_place)), [M2, M3]);
    assert_eq!(ids(&h.find_shot(&other_place)), [M2, M3]);
    // The first screenshot says the place is Checkmate, so the second is
    // the contract that stops there and the third the one that does not.
    let found = h.find_shots(&[other_place, same_place, sized]);
    let all: Vec<_> = found.iter().map(ids).collect();
    assert_eq!(all, [[M3], [M2], [M1]]);
    assert!(found
        .iter()
        .all(|f| matches!(f, Found::One(f) if f.adds > 0)));
}

#[test]
fn an_offer_is_the_contract_accepted_just_after_it() {
    let h = CargoHandle::in_memory();
    let mut lines = vec![start("2026-06-28T17:00:00.000Z")];
    // Accepted before the offer was looked at, just after it, a little
    // later still, and ten minutes later. Look-alikes, all four.
    lines.extend(one_stop("2026-06-28T17:50:00.000Z", M1, G1, NEAR));
    lines.extend(one_stop("2026-06-28T18:01:00.000Z", M2, G2, FAR));
    lines.extend(one_stop("2026-06-28T18:01:20.000Z", M3, G3, THIRD));
    lines.extend(one_stop("2026-06-28T18:10:30.000Z", M4, G4, RUIN));
    h.apply_lines(&lines);
    assert_eq!(h.board().missions.len(), 4);
    let at = |t: &str, offer: bool| Shot {
        taken_ms: crate::board::log_ms(t),
        offer,
        ..shot_of(&[(60, CHECKMATE)])
    };
    // Of the two accepted within two minutes, the first.
    let offer = at("2026-06-28T18:00:30.000Z", true);
    let Found::One(fit) = h.find_shot(&offer) else {
        panic!("{:?}", h.find_shot(&offer));
    };
    assert_eq!(fit.mission_id, M2);
    assert!(fit.score >= shot::OFFER_SCORE && fit.adds > 0);
    // Taken after that accept: the next one.
    let later = at("2026-06-28T18:01:10.000Z", true);
    assert_eq!(ids(&h.find_shot(&later)), [M3]);
    // No accept within two minutes, or no time: no contract.
    let stale = at("2026-06-28T18:05:00.000Z", true);
    assert_eq!(h.find_shot(&stale), Found::None);
    let mut timeless = offer.clone();
    timeless.taken_ms = None;
    assert_eq!(h.find_shot(&timeless), Found::None);
    // An accepted contract's screenshot of the same moment keeps the old
    // rule: any contract not accepted well after it.
    let accepted = at("2026-06-28T18:00:30.000Z", false);
    assert_eq!(ids(&h.find_shot(&accepted)), [M1, M2, M3]);
    // The offer settles its contract; the accepted screenshot of another
    // stop is then not of that one.
    let mut other = at("2026-06-28T18:00:40.000Z", false);
    other.stops = vec![stop(61, STARLIGHT)];
    assert_eq!(ids(&h.find_shot(&other)), [M1, M2, M3]);
    let found = h.find_shots(&[other, offer.clone()]);
    assert_eq!((ids(&found[0]), ids(&found[1])), (vec![M1, M3], vec![M2]));
    assert!(h.fill_from_shot(M2, &offer));
    // An offer's screenshot and an accepted contract's stay two drafts;
    // offers fold only when taken close together.
    let merged = shot::merge(vec![offer.clone(), accepted, later, stale]);
    assert_eq!(merged.len(), 3);
    assert_eq!((merged[0].offer, merged[0].files), (true, 2));
    assert_eq!(
        merged[0].taken_ms,
        at("2026-06-28T18:01:10.000Z", true).taken_ms
    );
    assert_eq!((merged[1].offer, merged[2].offer), (false, true));
}

fn word(text: &str, x: f32, y: f32, w: f32) -> Word {
    Word {
        text: text.into(),
        x,
        y,
        w,
        h: 18.0,
    }
}

/// The words of an accepted contract's screen where the Windows reader
/// put them on a 5120x1440 screenshot (checked 2026-12-17), with made-up
/// chat beside the panel.
fn contract_page() -> Page {
    Page {
        lines: Vec::new(),
        words: vec![
            word("OFFERS", 2183.0, 148.0, 87.0),
            word("ACCEPTED", 2350.0, 148.0, 120.0),
            word("(2/10)", 2480.0, 148.0, 60.0),
            word("HISTORY", 2633.0, 148.0, 100.0),
            word("BEACONS", 2812.0, 148.0, 105.0),
            word("REWARD", 3022.0, 262.0, 95.0),
            word("DETAILS", 2199.0, 419.0, 90.0),
            word("PRIMARY", 2950.0, 416.0, 110.0),
            word("OBJECTIVES", 3077.0, 416.0, 150.0),
            word("ABANDON", 2172.0, 1138.0, 118.0),
            word("SHARE", 3411.0, 1132.0, 75.0),
            word("TRACK", 3564.0, 1131.0, 82.0),
            // Chat, far right and far left.
            word("TRACK", 4700.0, 300.0, 82.0),
            word("OFFERS", 200.0, 900.0, 87.0),
            word("hello", 4700.0, 1132.0, 60.0),
        ],
        width: 5120,
        height: 1440,
    }
}

#[test]
fn the_contract_panel_is_found_from_its_own_words() {
    let page = contract_page();
    let rect = reader::panel_rect(&page).unwrap();
    assert_eq!(
        rect,
        Rect {
            x: 2118,
            y: 112,
            w: 1582,
            h: 1080
        }
    );
    // A tracked contract's button says UNTRACK, a little wider.
    let mut tracked = page.clone();
    tracked.words[11] = word("UNTRACK", 3534.0, 1131.0, 116.0);
    let rect = reader::panel_rect(&tracked).unwrap();
    assert_eq!((rect.x, rect.x + rect.w), (2118, 3704));
    // Anything missing or off: no picture. No tab row, no Track button,
    // no objectives inside, no word boxes, no image size.
    let without = |texts: &[&str]| {
        let mut p = contract_page();
        p.words.retain(|w| !texts.contains(&w.text.as_str()));
        p
    };
    assert_eq!(reader::panel_rect(&without(&["OFFERS"])), None);
    assert_eq!(
        reader::panel_rect(&without(&["ACCEPTED", "HISTORY", "BEACONS"])),
        None
    );
    // The reader sometimes drops the word TRACK: the right edge is then
    // estimated from SHARE, a few pixels short of the real one (3704).
    let rect = reader::panel_rect(&without(&["TRACK"])).unwrap();
    assert_eq!(
        (rect.x, rect.x + rect.w, rect.y, rect.h),
        (2118, 3693, 112, 1080)
    );
    // Neither button read beside Abandon: no picture.
    assert_eq!(reader::panel_rect(&without(&["TRACK", "SHARE"])), None);
    assert_eq!(reader::panel_rect(&without(&["OBJECTIVES"])), None);
    assert_eq!(
        reader::panel_rect(&without(&["ABANDON", "SHARE", "TRACK"])),
        None
    );
    assert_eq!(reader::panel_rect(&Page::default()), None);
    let mut sizeless = contract_page();
    sizeless.width = 0;
    assert_eq!(reader::panel_rect(&sizeless), None);
    // A panel too flat to be the contract screen.
    let mut flat = contract_page();
    for w in flat.words.iter_mut().filter(|w| w.y > 1000.0) {
        w.y -= 600.0;
    }
    assert_eq!(reader::panel_rect(&flat), None);
    // An offer has no Abandon button. Where its accept button is has not
    // been checked on a real screenshot; this layout is made up.
    let mut offer = without(&["ABANDON", "TRACK"]);
    offer.words.push(word("ACCEPT", 3480.0, 1132.0, 100.0));
    offer.words.push(word("OFFER", 3590.0, 1132.0, 80.0));
    let rect = reader::panel_rect(&offer).unwrap();
    assert_eq!((rect.x, rect.x + rect.w), (2129, 3724));
    assert_eq!((rect.y, rect.y + rect.h), (112, 1186));
}

/// Stands in for the Windows text reader with word boxes.
struct PageReader;

impl TextReader for PageReader {
    fn read(&self, _: &std::path::Path) -> Result<Vec<String>, String> {
        Ok(screen(&["Deliver 0/60 SCU of Waste to Checkmate."], true))
    }

    fn read_page(&self, file: &std::path::Path) -> Result<Page, String> {
        Ok(Page {
            lines: self.read(file)?,
            ..contract_page()
        })
    }
}

#[test]
fn a_scan_keeps_where_the_panel_is_and_the_newest_wins() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.png");
    std::fs::write(&file, b"x").unwrap();
    let scan = reader::scan(dir.path(), None, &Seen::default(), &PageReader);
    assert_eq!(scan.shots.len(), 1);
    let panel = scan.shots[0].panel.clone().unwrap();
    assert_eq!((panel.file, panel.rect.w, panel.rect.h), (file, 1582, 1080));
    // Folding screenshots of one contract keeps the newest one's panel.
    let at = |ms: f64, name: Option<&str>| Shot {
        taken_ms: Some(ms),
        panel: name.map(|n| Panel {
            file: n.into(),
            rect: Rect::default(),
        }),
        ..shot_of(&[(60, CHECKMATE)])
    };
    let file_of = |shots: Vec<Shot>| {
        let merged = shot::merge(shots);
        assert_eq!(merged.len(), 1);
        merged[0].panel.as_ref().map(|p| p.file.clone())
    };
    let name = |n: &str| Some(std::path::PathBuf::from(n));
    assert_eq!(
        file_of(vec![at(1.0, Some("old")), at(2.0, Some("new"))]),
        name("new")
    );
    assert_eq!(
        file_of(vec![at(2.0, Some("new")), at(1.0, Some("old"))]),
        name("new")
    );
    assert_eq!(
        file_of(vec![at(2.0, None), at(1.0, Some("old"))]),
        name("old")
    );
    assert_eq!(file_of(vec![at(1.0, None), at(2.0, None)]), None);
}

/// Writes a made-up screenshot: grey with a red block where the panel is.
fn picture(file: &std::path::Path, width: u32, height: u32, block: Rect) {
    let img = image::RgbImage::from_fn(width, height, |x, y| {
        let inside = x >= block.x && x < block.x + block.w && y >= block.y && y < block.y + block.h;
        if inside {
            image::Rgb([200, 30, 30])
        } else {
            image::Rgb([90, 90, 90])
        }
    });
    img.save(file).unwrap();
}

#[test]
fn the_panel_is_cut_out_scaled_and_saved_as_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("shot.png");
    let block = Rect {
        x: 100,
        y: 50,
        w: 200,
        h: 100,
    };
    picture(&src, 400, 200, block);
    let before = std::fs::read(&src).unwrap();
    let dst = dir.path().join("out.jpg");
    reader::crop_panel(&src, block, &dst).unwrap();
    let out = image::open(&dst).unwrap().to_rgb8();
    assert_eq!((out.width(), out.height()), (200, 100));
    // Only the block: red all over, the grey around it left out.
    for (x, y) in [(2, 2), (100, 50), (197, 97)] {
        let p = out.get_pixel(x, y);
        assert!(p[0] > 150 && p[1] < 90, "{p:?} at {x},{y}");
    }
    // The screenshot is only read, and nothing else is written.
    assert_eq!(std::fs::read(&src).unwrap(), before);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    // A rectangle running off the image is cut at its edge.
    let off = Rect {
        x: 300,
        y: 150,
        w: 500,
        h: 500,
    };
    reader::crop_panel(&src, off, &dst).unwrap();
    let out = image::open(&dst).unwrap();
    assert_eq!((out.width(), out.height()), (100, 50));
    // A wide one is scaled down, keeping its shape.
    let wide = dir.path().join("wide.png");
    picture(&wide, 2400, 600, block);
    let all = Rect {
        x: 0,
        y: 0,
        w: 2400,
        h: 600,
    };
    reader::crop_panel(&wide, all, &dst).unwrap();
    let out = image::open(&dst).unwrap();
    assert_eq!((out.width(), out.height()), (reader::PANEL_MAX_WIDTH, 400));
    // Nothing to cut, or no screenshot: an error, and no file.
    let gone = dir.path().join("gone.jpg");
    let outside = Rect {
        x: 9000,
        y: 0,
        w: 10,
        h: 10,
    };
    assert!(reader::crop_panel(&src, outside, &gone).is_err());
    assert!(reader::crop_panel(&dir.path().join("none.png"), block, &gone).is_err());
    assert!(!gone.exists());
}

#[test]
fn the_panel_is_cut_out_in_memory_without_writing_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("shot.png");
    let block = Rect {
        x: 100,
        y: 50,
        w: 200,
        h: 100,
    };
    picture(&src, 400, 200, block);
    let before = std::fs::read(&src).unwrap();
    let out = reader::crop_image(&src, block).unwrap();
    assert_eq!((out.width(), out.height()), (200, 100));
    for (x, y) in [(2, 2), (100, 50), (197, 97)] {
        let p = out.get_pixel(x, y);
        assert!(p[0] > 150 && p[1] < 90 && p[3] == 255, "{p:?} at {x},{y}");
    }
    // Nothing is written, and the screenshot is unchanged.
    assert_eq!(std::fs::read(&src).unwrap(), before);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    // Cut at the image's edge; a wide one scaled down, keeping its shape.
    let off = Rect {
        x: 300,
        y: 150,
        w: 500,
        h: 500,
    };
    let out = reader::crop_image(&src, off).unwrap();
    assert_eq!((out.width(), out.height()), (100, 50));
    let wide = dir.path().join("wide.png");
    picture(&wide, 2400, 600, block);
    let all = Rect {
        x: 0,
        y: 0,
        w: 2400,
        h: 600,
    };
    let out = reader::crop_image(&wide, all).unwrap();
    assert_eq!((out.width(), out.height()), (reader::PANEL_MAX_WIDTH, 400));
    // Nothing to cut, or no screenshot: an error.
    let outside = Rect {
        x: 9000,
        y: 0,
        w: 10,
        h: 10,
    };
    assert!(reader::crop_image(&src, outside).is_err());
    assert!(reader::crop_image(&dir.path().join("none.png"), block).is_err());
}

#[test]
fn the_whole_screenshot_is_scaled_down_when_wide() {
    let dir = tempfile::tempdir().unwrap();
    let small = dir.path().join("small.png");
    picture(&small, 300, 200, Rect::default());
    let out = reader::whole_image(&small).unwrap();
    assert_eq!((out.width(), out.height()), (300, 200));
    let wide = dir.path().join("wide.png");
    picture(&wide, 5120, 1440, Rect::default());
    let out = reader::whole_image(&wide).unwrap();
    assert_eq!((out.width(), out.height()), (reader::WHOLE_MAX_WIDTH, 720));
    // Not a picture, or no file: an error.
    let bad = dir.path().join("bad.png");
    std::fs::write(&bad, b"x").unwrap();
    assert!(reader::whole_image(&bad).is_err());
    assert!(reader::whole_image(&dir.path().join("none.png")).is_err());
}

#[test]
fn a_fill_keeps_a_picture_of_the_contract_panel() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("cargo");
    let src = dir.path().join("shot.png");
    let rect = Rect {
        x: 10,
        y: 10,
        w: 120,
        h: 80,
    };
    picture(&src, 300, 200, rect);
    let h = CargoHandle::open(&data);
    h.apply_lines(&two_contracts());
    let mut one = shot_of(&[(60, CHECKMATE)]);
    one.panel = Some(Panel {
        file: src.clone(),
        rect,
    });
    assert_eq!(h.shot_image_path(M2), None);
    assert!(h.fill_from_shot(M2, &one));
    let name = format!("{M2}.jpg");
    let file = data.join(crate::SHOTS_FOLDER).join(&name);
    assert_eq!(h.shot_image_path(M2), Some(file.clone()));
    assert_eq!(h.board().missions[M2].shot_image, Some(name));
    let out = image::open(&file).unwrap();
    assert_eq!((out.width(), out.height()), (120, 80));
    assert_eq!(h.last_error(), None);
    // Undo takes the picture off the contract; the file is left.
    assert_eq!(h.undo(), Some("screenshot fill"));
    assert_eq!(h.board().missions[M2].shot_image, None);
    assert_eq!(h.shot_image_path(M2), None);
    assert!(file.is_file());
    assert!(h.fill_from_shot(M2, &one));
    // A screenshot that has gone since: the fill stands, with no picture.
    let mut two = shot_of(&[(75, CHECKMATE), (40, STARLIGHT)]);
    two.panel = Some(Panel {
        file: dir.path().join("gone.png"),
        rect,
    });
    assert!(h.fill_from_shot(M1, &two));
    assert_eq!(h.shot_image_path(M1), None);
    assert_eq!(h.board().missions[M1].shot_image, None);
    // A removed contract keeps its picture.
    assert!(h.remove(M2));
    assert_eq!(h.shot_image_path(M2), Some(file.clone()));
    drop(h);
    // Opening again keeps it, and clears pictures no contract refers to:
    // only .jpg files, only in that folder.
    let shots = data.join(crate::SHOTS_FOLDER);
    let orphan = shots.join(format!("{M3}.jpg"));
    let notes = shots.join("notes.txt");
    let beside = data.join("beside.jpg");
    for f in [&orphan, &notes, &beside] {
        std::fs::write(f, b"x").unwrap();
    }
    let again = CargoHandle::open(&data);
    assert_eq!(again.shot_image_path(M2), Some(file.clone()));
    assert!(file.is_file() && notes.is_file() && beside.is_file());
    assert!(!orphan.exists());
    assert!(src.is_file());
    // A board kept in memory has nowhere to keep a picture.
    let mem = CargoHandle::in_memory();
    mem.apply_lines(&two_contracts());
    assert!(mem.fill_from_shot(M2, &one));
    assert_eq!(mem.shot_image_path(M2), None);
}

#[test]
fn a_version_6_file_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let k = key(G1);
    let v6 = format!(
        r#"{{"version":6,"session":1,"sessionKey":"{T0}","missions":{{"{M1}":{{"missionId":"{M1}","session":1,"stopsKnown":true,"shotLoose":[{{"scu":40,"commodity":"Waste","place":"Checkmate"}}],"parcels":{{"{k}":{{"dropKey":"{k}","commodity":"Waste","scuTyped":75,"scuShot":true,"shot":true}}}}}}}},"stations":{{}}}}"#
    );
    std::fs::write(dir.path().join(crate::FILE_NAME), v6).unwrap();
    let h = CargoHandle::open(dir.path());
    assert_eq!(h.last_error(), None);
    let b = h.board();
    assert_eq!(b.version, 10);
    let m = &b.missions[M1];
    assert_eq!((m.shot_image.as_deref(), m.shot_loose.len()), (None, 1));
    assert_eq!(m.parcels[&k].amount(), Some((75, AmountFrom::Shot)));
    assert_eq!(h.shot_image_path(M1), None);
}

#[test]
fn a_fill_keeps_where_its_screenshot_is_and_saves_it() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("cargo");
    let h = CargoHandle::open(&data);
    h.apply_lines(&two_contracts());
    // A screenshot whose panel was found: its file is the source.
    let mut one = shot_of(&[(60, CHECKMATE)]);
    let with_panel = dir.path().join("with-panel.png");
    one.panel = Some(Panel {
        file: with_panel.clone(),
        rect: Rect::default(),
    });
    one.newest = Some(with_panel.clone());
    assert_eq!(h.shot_source(M2), None);
    assert!(h.fill_from_shot(M2, &one));
    assert_eq!(h.shot_source(M2), Some(with_panel.clone()));
    // Undo takes it off again.
    assert_eq!(h.undo(), Some("screenshot fill"));
    assert_eq!(h.shot_source(M2), None);
    assert!(h.fill_from_shot(M2, &one));
    // One with no panel: the newest screenshot of it is the source.
    let mut two = shot_of(&[(75, CHECKMATE), (40, STARLIGHT)]);
    let no_panel = dir.path().join("no-panel.png");
    two.newest = Some(no_panel.clone());
    assert!(h.fill_from_shot(M1, &two));
    assert_eq!(h.shot_source(M1), Some(no_panel.clone()));
    drop(h);
    // Saved with the board and read back.
    let again = CargoHandle::open(&data);
    assert_eq!(again.board().version, 10);
    assert_eq!(again.shot_source(M2), Some(with_panel));
    assert_eq!(again.shot_source(M1), Some(no_panel));
}

#[test]
fn a_version_7_file_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let k = key(G1);
    let v7 = format!(
        r#"{{"version":7,"session":1,"sessionKey":"{T0}","missions":{{"{M1}":{{"missionId":"{M1}","session":1,"stopsKnown":true,"shotImage":"{M1}.jpg","parcels":{{"{k}":{{"dropKey":"{k}","commodity":"Waste","scuTyped":75,"scuShot":true,"shot":true}}}}}}}},"stations":{{}}}}"#
    );
    std::fs::write(dir.path().join(crate::FILE_NAME), v7).unwrap();
    let h = CargoHandle::open(dir.path());
    assert_eq!(h.last_error(), None);
    let b = h.board();
    assert_eq!(b.version, 10);
    let m = &b.missions[M1];
    assert_eq!(m.shot_image.as_deref(), Some(format!("{M1}.jpg").as_str()));
    assert_eq!(m.shot_source, None);
    assert_eq!(m.parcels[&k].amount(), Some((75, AmountFrom::Shot)));
    assert_eq!(h.shot_source(M1), None);
}

#[test]
fn a_version_8_file_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let k = key(G1);
    let v8 = format!(
        r#"{{"version":8,"session":1,"sessionKey":"{T0}","missions":{{"{M1}":{{"missionId":"{M1}","session":1,"title":"Experienced | <EM3>DIRECT</EM3> Stellar Large Haul | A > B","stopsKnown":true,"shotSource":"x.png","parcels":{{"{k}":{{"dropKey":"{k}","commodity":"Waste","scuTyped":75,"scuShot":true,"shot":true}}}}}}}},"stations":{{}}}}"#
    );
    std::fs::write(dir.path().join(crate::FILE_NAME), v8).unwrap();
    let h = CargoHandle::open(dir.path());
    assert_eq!(h.last_error(), None);
    let b = h.board();
    assert_eq!(b.version, 10);
    let m = &b.missions[M1];
    assert_eq!((m.pickup.as_deref(), m.pickup_shot), (None, false));
    assert!(m.shot_pickups.is_empty());
    // A title saved with the game's emphasis tags shows without them.
    assert_eq!(m.contract_type(), "DIRECT Stellar Large Haul");
    assert_eq!(m.rank().as_deref(), Some("Experienced"));
}

// The pickup from a contract screenshot (Neo, 2026-12-18: "the log entry
// from location does not update"). Made-up places and positions.

const TO_STATION: &str = "Member | Stellar Medium Haul | to Placeholder Station";
const YARD: &str = "Placeholder Yard";
const DOCK: &str = "Placeholder Dock";

/// A "to" contract: the log names no pickup. One drop-off, and one pickup
/// marker per place in `pickups`.
fn to_contract(pickups: &[[f64; 3]]) -> Vec<ParsedLine> {
    let mut l = vec![start(T0), marker_at(M1, &key(G1), NEAR, 7)];
    for (n, at) in pickups.iter().enumerate() {
        l.push(marker_at(M1, &format!("pickup_{G1}_{n}"), *at, 7));
    }
    l.push(accept("2026-06-28T18:01:00.000Z", M1, TO_STATION));
    l
}

fn shot_from(pickups: &[&str], scu: u32) -> Shot {
    Shot {
        pickup: pickups.first().map(|p| p.to_string()),
        pickups: pickups.iter().map(|p| p.to_string()).collect(),
        ..shot_of(&[(scu, "Placeholder Station")])
    }
}

#[test]
fn a_screenshot_gives_the_pickup_the_log_does_not_and_undo_takes_it_back() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&to_contract(&[RUIN]));
    assert_eq!(h.board().missions[M1].pickup, None);
    let s = shot_from(&[YARD], 75);
    // Naming the pickup counts as something to fill in.
    let Found::One(fit) = h.find_shot(&s) else {
        panic!("{:?}", h.find_shot(&s));
    };
    assert!(fit.adds >= 2, "{fit:?}");
    assert!(h.fill_from_shot(M1, &s));
    let b = h.board();
    let m = &b.missions[M1];
    assert_eq!((m.pickup.as_deref(), m.pickup_shot), (Some(YARD), true));
    // Shown wherever the pickup shows, marked as from a screenshot.
    let c = card(&b, M1);
    assert_eq!((c.pickup.as_deref(), c.pickup_shot), (Some(YARD), true));
    let r = route::build_named(&b, None, Some(&h.places()));
    assert_eq!(r.hubs[0].pickup.as_deref(), Some(YARD));
    assert!(r.hubs[0].pickup_shot);
    assert!(!r
        .notes
        .iter()
        .any(|n| n.contains("do not log their pickup")));
    let places = by_place(&h);
    assert_eq!(at(&places, YARD).source, NameSource::Shot);
    assert_eq!(at(&places, YARD).pickups.len(), 1);
    // The same screenshot again adds nothing.
    assert!(matches!(h.find_shot(&s), Found::One(f) if f.adds == 0));
    // Undo puts the contract back as it was.
    assert_eq!(h.undo(), Some("screenshot fill"));
    let m = &h.board().missions[M1];
    assert_eq!((m.pickup.as_deref(), m.pickup_shot), (None, false));
    // A pickup the log names later replaces the screenshot's.
    assert!(h.fill_from_shot(M1, &s));
    h.apply_lines(&[accept(
        "2026-06-28T18:03:00.000Z",
        M1,
        "Member | Stellar Medium Haul | from Placeholder Depot",
    )]);
    let m = &h.board().missions[M1];
    assert_eq!(
        (m.pickup.as_deref(), m.pickup_shot),
        (Some("Placeholder Depot"), false)
    );
}

#[test]
fn a_screenshot_never_changes_a_pickup_the_log_gives() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&two_contracts());
    // Another pickup on the screen: not this contract.
    let s = shot_from(&[YARD], 60);
    let b = h.board();
    let mut book = h.places();
    assert_eq!(shot::fit(&b.missions[M2], &book, &s), None);
    // Even made to fit, the log's pickup stays.
    let same = shot_from(&["Ruin Station"], 60);
    let mut m = b.missions[M2].clone();
    let fit = shot::fit(&m, &book, &same).expect("fits");
    shot::fill(&mut m, &mut book, &fit, &s);
    assert_eq!(
        (m.pickup.as_deref(), m.pickup_shot),
        (Some("Ruin Station"), false)
    );
    assert!(m.shot_pickups.is_empty());
}

#[test]
fn a_contract_screen_with_several_pickups_lists_them() {
    let lines = screen(
        &[
            "O Deliver 0/141 SCU of Waste to Placeholder Station above",
            "Pyro VI.",
            "o Collect Waste from Placeholder Yard.",
            "O Collect Waste from Placeholder Dock.",
            "o Collect Waste from Placeholder Yard.",
        ],
        true,
    );
    let Read::Contract(s) = shot::read(&lines) else {
        panic!("not read: {:?}", shot::read(&lines));
    };
    assert_eq!(s.stops, [stop(141, "Placeholder Station above Pyro VI")]);
    // Each place once, in screen order; the first is the pickup.
    assert_eq!(s.pickups, [YARD, DOCK]);
    assert_eq!(s.pickup.as_deref(), Some(YARD));
    assert!(!s.pickups_cut);
    // A "Collect" line cut short or misread: the list may miss a place.
    for bad in ["Collect W", "O Collect Waste f Gd's Place."] {
        let mut cut = lines.clone();
        cut.insert(cut.len() - 1, bad.to_string());
        let Read::Contract(c) = shot::read(&cut) else {
            panic!()
        };
        assert!(c.pickups_cut, "{bad}");
        assert_eq!(c.pickups, [YARD, DOCK]);
    }
    // Two screenshots of it fold into one, keeping the list read in full.
    let mut part = (*s).clone();
    part.pickups = vec![YARD.to_string()];
    part.pickups_cut = true;
    let merged = shot::merge(vec![part, (*s).clone()]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].pickups, [YARD, DOCK]);
    assert!(!merged[0].pickups_cut);
}

#[test]
fn several_pickups_are_listed_and_named_once_they_can_be_told_apart() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&to_contract(&[RUIN, THIRD]));
    // A screenshot that missed a pickup line: one name for two places.
    // Nothing is said about the pickups.
    assert!(h.fill_from_shot(M1, &shot_from(&[YARD], 141)));
    let m = &h.board().missions[M1];
    assert_eq!(m.pickup, None);
    assert!(m.shot_pickups.is_empty());
    assert_eq!(h.places().name(&[9000, 0, 0]), None);
    h.undo();
    // A cut line: the list may be short, so it is not kept.
    let mut cut = shot_from(&[YARD, DOCK], 141);
    cut.pickups_cut = true;
    assert!(h.fill_from_shot(M1, &cut));
    assert!(h.board().missions[M1].shot_pickups.is_empty());
    h.undo();
    // Both read: the contract lists them, its pickup stays empty, and
    // neither place can be told from the other yet.
    let s = shot_from(&[YARD, DOCK], 141);
    assert!(h.fill_from_shot(M1, &s));
    let b = h.board();
    let m = &b.missions[M1];
    assert_eq!((m.pickup.as_deref(), m.pickup_shot), (None, false));
    assert_eq!(m.shot_pickups, [YARD, DOCK]);
    let c = card(&b, M1);
    assert_eq!((c.shot_pickups.len(), c.pickup_places), (2, 2));
    let r = route::build_named(&b, None, Some(&h.places()));
    assert_eq!(r.hubs[0].shot_pickups, [YARD, DOCK]);
    assert!(!r
        .notes
        .iter()
        .any(|n| n.contains("do not log their pickup")));
    assert_eq!(h.places().name(&[9000, 0, 0]), None);
    assert_eq!(h.places().name(&[3000, 0, 0]), None);
    // A screenshot listing other places is another contract's.
    assert_eq!(
        shot::fit(
            &b.missions[M1],
            &h.places(),
            &shot_from(&[YARD, "Placeholder Pier"], 141)
        ),
        None
    );
    // One of them gets its name: the other is the name left.
    assert!(h.name_place([3000, 0, 0], Some(DOCK)));
    assert_eq!(h.places().name(&[9000, 0, 0]), Some((YARD, NameFrom::Shot)));
}

#[test]
fn several_pickups_are_not_named_against_the_place_table() {
    // The table names a pickup place the screenshot does not list: the
    // list is not taken for this contract's places.
    let h = CargoHandle::in_memory();
    let mut lines = to_contract(&[RUIN, THIRD]);
    lines.push(marker_at(M2, &key(G2), [3000.0, 0.0, 0.0], 7));
    lines.push(deliver(
        "2026-06-28T18:02:00.000Z",
        M2,
        G2,
        0,
        5,
        "Waste",
        "Placeholder Pier",
    ));
    h.apply_lines(&lines);
    assert_eq!(
        h.places().name(&[3000, 0, 0]),
        Some(("Placeholder Pier", NameFrom::Delivery))
    );
    assert!(h.fill_from_shot(M1, &shot_from(&[YARD, DOCK], 141)));
    assert_eq!(h.places().name(&[9000, 0, 0]), None);
}

#[test]
fn a_title_names_every_stop_the_log_does_not_but_teaches_no_place() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&[
        start(T0),
        marker_at(M1, &format!("dropoff_{G1}_0"), NEAR, 7),
        marker_at(M1, &format!("dropoff_{G1}_1"), FAR, 7),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Master | DIRECT Bulk Haul | Placeholder Yard > Placeholder Station",
        ),
    ]);
    let places = by_place(&h);
    let drops: Vec<&Place> = places.iter().filter(|p| !p.dropoffs.is_empty()).collect();
    assert_eq!(drops.len(), 2, "two positions stay two places");
    for p in &drops {
        assert_eq!(p.label, "Placeholder Station");
        assert_eq!(p.source, NameSource::Title);
    }
    // One of the two may be elsewhere, so nothing is remembered...
    assert_eq!(h.places().name(&[100, 0, 0]), None);
    assert_eq!(h.places().name(&[5000, 0, 0]), None);
    // ...and a name given by hand wins.
    assert!(h.name_place([5000, 0, 0], Some("Placeholder Dock")));
    assert_eq!(
        at(&by_place(&h), "Placeholder Dock").source,
        NameSource::Hand
    );
}

#[test]
fn an_a_to_b_title_names_both_ends() {
    let h = CargoHandle::in_memory();
    h.apply_lines(&[
        start(T0),
        marker_at(M1, &format!("pickup_{G1}_0"), RUIN, 7),
        marker_at(M1, &key(G1), NEAR, 7),
        accept(
            "2026-06-28T18:01:00.000Z",
            M1,
            "Experienced | <EM3>DIRECT</EM3> Stellar Large Haul | Placeholder Yard > Placeholder Station",
        ),
    ]);
    let b = h.board();
    let m = &b.missions[M1];
    assert_eq!(m.pickup.as_deref(), Some(YARD));
    assert!(!m.pickup_shot);
    assert_eq!(m.title_dropoff.as_deref(), Some("Placeholder Station"));
    assert_eq!(m.contract_type(), "DIRECT Stellar Large Haul");
    let c = card(&b, M1);
    assert_eq!(c.dropoffs, ["Placeholder Station"]);
    let book = h.places();
    assert_eq!(book.name(&[9000, 0, 0]), Some((YARD, NameFrom::Title)));
    assert_eq!(
        book.name(&[100, 0, 0]),
        Some(("Placeholder Station", NameFrom::Title))
    );
}
