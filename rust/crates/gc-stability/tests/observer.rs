//! The `stability` observer fed by hand (no gc-core): rollups per build and
//! per ship, verified versus inferred, persistence across a restart, a
//! resumed read and replay idempotence. Placeholder data only.

use gc_core::{LineObserver, ObservedBatch};
use gc_model::{LogRole, ParsedLine};
use gc_parse::stability::Category;
use gc_stability::{Basis, Snapshot, StabilityHandle, UNKNOWN_BUILD};
use std::path::{Path, PathBuf};

const BUILD: &str = "4.8.184.9000001";

fn fixture() -> Vec<String> {
    let p =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/rust-fixtures/stability.log");
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

fn parse(lines: &[String]) -> Vec<ParsedLine> {
    lines
        .iter()
        .map(|l| gc_parse::parse_line(l).unwrap())
        .collect()
}

fn feed(h: &StabilityHandle, source: &str, live: bool, replay: bool, lines: &[String]) {
    let parsed = parse(lines);
    let mut o = h.observer();
    o.on_lines(&ObservedBatch {
        source,
        role: LogRole::Live,
        live,
        lines: &parsed,
        replay,
        end_of_file: false,
    });
}

/// A short session with no disconnect line at all (looks like a crash, or a
/// file cut short: inferred).
fn silent_session(day: &str, build: &str) -> Vec<String> {
    vec![
        format!("<2026-10-{day}T10:00:00.000Z> Log started on Fri Oct  {day} 10:00:00 2026"),
        format!("<2026-10-{day}T10:00:00.100Z> FileVersion: {build}"),
        format!("<2026-10-{day}T10:40:00.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [900000000001] releasing control token for 'ANVL_Arrow_900000000011' [900000000011] [Team_CGP4][Vehicle]"),
        format!("<2026-10-{day}T10:50:00.000Z> [Notice] <Something> last line"),
    ]
}

fn open(dir: &Path) -> StabilityHandle {
    StabilityHandle::open(dir, dir)
}

fn row<'a>(s: &'a Snapshot, build: &str) -> &'a gc_stability::BuildRow {
    s.builds
        .iter()
        .find(|b| b.build == build)
        .unwrap_or_else(|| panic!("no row for {build}: {:?}", s.builds))
}

#[test]
fn one_session_rolls_up_per_build_with_crash_cause_and_categories() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    feed(&h, "/logs/logbackups/a.log", false, false, &fixture());
    let s = h.snapshot();
    assert_eq!(s.builds.len(), 1);
    let b = row(&s, BUILD);
    assert_eq!(b.sessions, 1);
    assert_eq!(b.crashes_verified, 1, "one cause=30013 line");
    assert_eq!(b.crashes_inferred, 0, "the session has disconnect lines");
    // Replicant lines only: the GameClient echo is not counted.
    assert_eq!(b.by_category.get(&Category::Teardown), Some(&1));
    assert_eq!(b.by_category.get(&Category::Idle), Some(&1));
    assert_eq!(b.by_category.get(&Category::Crash), Some(&1));
    assert_eq!(b.by_category.get(&Category::Other), Some(&1));
    assert_eq!(
        b.disconnects, 3,
        "routine teardown and shutdown not counted"
    );
    let avg = b.avg_session_minutes.unwrap();
    assert!((avg - 150.0).abs() < 0.01, "18:00 to 20:30: {avg}");
    assert_eq!(s.crashes.len(), 1);
    assert_eq!(s.crashes[0].build, BUILD);
    assert_eq!(s.crashes[0].crash_uptime_secs, Some(149 * 60 + 50));
    assert_eq!(
        s.crashes[0].signal.as_deref(),
        Some("SEGV_MAPERR: Address not mapped to object")
    );
}

#[test]
fn every_number_carries_its_basis() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    let s = h.snapshot();
    let basis = |k: &str| {
        s.labels
            .iter()
            .find(|l| l.metric == k)
            .unwrap_or_else(|| panic!("no label {k}"))
            .basis
    };
    assert_eq!(basis("crashesVerified"), Basis::Verified);
    assert_eq!(basis("disconnects"), Basis::Verified);
    assert_eq!(basis("sessions"), Basis::Verified);
    assert_eq!(basis("crashesInferred"), Basis::Inferred);
    assert_eq!(basis("avgSessionMinutes"), Basis::Inferred);
    assert_eq!(basis("shipHours"), Basis::Inferred);
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(json["labels"][0]["basis"], "verified");
}

/// A later release in an hour already written is not a new row, but it
/// still moves "last flown" (one line per batch, as a live tail reads).
#[test]
fn a_later_release_in_a_known_hour_still_moves_last_flown() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    for line in fixture() {
        feed(&h, "/logs/Game.log", false, false, &[line]);
    }
    let s = h.snapshot();
    let cutlass = s.ships.iter().find(|r| r.ship == "Cutlass Black").unwrap();
    assert_eq!(cutlass.hours, 2);
    assert_eq!(
        cutlass.last_flown.as_deref(),
        Some("2026-10-01T19:15:00.000Z")
    );
    drop(h);
    let s = open(d.path()).snapshot();
    let cutlass = s.ships.iter().find(|r| r.ship == "Cutlass Black").unwrap();
    assert_eq!(
        cutlass.last_flown.as_deref(),
        Some("2026-10-01T19:15:00.000Z"),
        "kept across a restart"
    );
}

#[test]
fn ship_usage_counts_hour_buckets_per_ship() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    feed(&h, "/logs/logbackups/a.log", false, false, &fixture());
    feed(
        &h,
        "/logs/logbackups/b.log",
        false,
        false,
        &silent_session("02", BUILD),
    );
    let s = h.snapshot();
    let names: Vec<_> = s.ships.iter().map(|r| r.ship.as_str()).collect();
    assert_eq!(
        names,
        ["Arrow", "Cutlass Black"],
        "most hours, then by name"
    );
    // Arrow: one hour in each of two sessions.
    assert_eq!(s.ships[0].hours, 2);
    assert_eq!(s.ships[0].sessions, 2);
    // Cutlass: releases at 18:20, 19:10 and 19:15 -> hours 18 and 19.
    assert_eq!(s.ships[1].hours, 2);
    assert_eq!(s.ships[1].sessions, 1);
    assert_eq!(
        s.ships[1].last_flown.as_deref(),
        Some("2026-10-01T19:15:00.000Z")
    );
}

#[test]
fn a_finished_session_with_no_disconnect_line_is_an_inferred_crash() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    feed(
        &h,
        "/logs/logbackups/b.log",
        false,
        false,
        &silent_session("02", "4.9.0.1"),
    );
    let s = h.snapshot();
    let b = row(&s, "4.9.0.1");
    assert_eq!(b.sessions, 1);
    assert_eq!(b.crashes_inferred, 1);
    assert_eq!(b.crashes_verified, 0);
    assert_eq!(b.disconnects, 0);
    assert_eq!(s.in_progress, 0);
}

#[test]
fn the_live_logs_current_session_is_not_judged_yet() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    feed(
        &h,
        "/live/Game.log",
        true,
        false,
        &silent_session("03", "4.9.0.1"),
    );
    let s = h.snapshot();
    let b = row(&s, "4.9.0.1");
    assert_eq!(b.sessions, 1);
    assert_eq!(b.crashes_inferred, 0, "still running, or not yet replaced");
    assert_eq!(s.in_progress, 1);
    // The game starts a new log: the old session is now finished.
    feed(
        &h,
        "/live/Game.log",
        true,
        false,
        &silent_session("04", "4.9.0.1"),
    );
    let s = h.snapshot();
    let b = row(&s, "4.9.0.1");
    assert_eq!(b.sessions, 2);
    assert_eq!(b.crashes_inferred, 1);
    assert_eq!(s.in_progress, 1);
}

#[test]
fn builds_fall_back_to_branch_and_changelist_then_unknown() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    feed(
        &h,
        "/a.log",
        false,
        false,
        &[
            "<2026-10-05T10:00:00.000Z> Log started on x".to_string(),
            "<2026-10-05T10:00:00.100Z> Branch: sc-alpha-4.7.0".to_string(),
            "<2026-10-05T10:00:00.200Z> Changelist: 9000002".to_string(),
        ],
    );
    feed(
        &h,
        "/b.log",
        false,
        false,
        &["<2026-10-06T10:00:00.000Z> Log started on y".to_string()],
    );
    let s = h.snapshot();
    row(&s, "sc-alpha-4.7.0 (9000002)");
    row(&s, UNKNOWN_BUILD);
}

#[test]
fn a_replay_adds_nothing_twice() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    feed(&h, "/logs/logbackups/a.log", false, false, &fixture());
    feed(
        &h,
        "/live/Game.log",
        true,
        false,
        &silent_session("02", BUILD),
    );
    let before = h.snapshot();
    let mut o = h.observer();
    o.on_replay_start();
    assert!(h.snapshot().replaying);
    // A replay reads every file again, under its own path (the live log
    // may have moved into logbackups since).
    feed(&h, "/logs/logbackups/a.log", false, true, &fixture());
    feed(
        &h,
        "/logs/logbackups/moved.log",
        false,
        true,
        &silent_session("02", BUILD),
    );
    o.on_replay_end();
    let after = h.snapshot();
    assert!(!after.replaying);
    assert_eq!(after.builds, before.builds);
    assert_eq!(after.ships, before.ships);
    assert_eq!(after.crashes, before.crashes);
    assert_eq!(after.in_progress, 1, "the live session is still current");
}

#[test]
fn data_survives_a_restart_and_a_resumed_read() {
    let d = tempfile::tempdir().unwrap();
    let lines = fixture();
    let whole = {
        let d2 = tempfile::tempdir().unwrap();
        let h = open(d2.path());
        feed(&h, "/live/Game.log", true, false, &lines);
        h.snapshot()
    };
    // First half, then the app closes.
    {
        let h = open(d.path());
        feed(&h, "/live/Game.log", true, false, &lines[..9]);
    }
    // The core resumes at its cursor: the rest of the same file only.
    let h = open(d.path());
    feed(&h, "/live/Game.log", true, false, &lines[9..]);
    let s = h.snapshot();
    assert_eq!(s.builds, whole.builds, "header seen before the restart");
    assert_eq!(s.ships, whole.ships);
    assert_eq!(s.crashes, whole.crashes);
    drop(h);
    let again = open(d.path()).snapshot();
    assert_eq!(again.builds, whole.builds);
}

#[test]
fn nothing_personal_is_stored() {
    let d = tempfile::tempdir().unwrap();
    let h = open(d.path());
    let src = d.path().join("StarCitizen/LIVE/Game.log");
    feed(&h, src.to_str().unwrap(), true, false, &fixture());
    h.flush();
    drop(h);
    let mut bytes = Vec::new();
    for e in std::fs::read_dir(d.path().join(gc_stability::FOLDER)).unwrap() {
        bytes.extend(std::fs::read(e.unwrap().path()).unwrap());
    }
    let text = String::from_utf8_lossy(&bytes);
    for bad in [
        "TestPilot",
        "900000000001",
        "192.0.2.",
        "00000000000000000000000000000001",
        d.path().to_str().unwrap(),
    ] {
        assert!(!text.contains(bad), "{bad} stored");
    }
}

#[test]
fn a_new_store_asks_for_one_replay_only_when_the_core_already_read_logs() {
    // First run of the whole app: the core's own backfill feeds us.
    let d = tempfile::tempdir().unwrap();
    assert!(!open(d.path()).needs_replay());

    // An existing install (the core's history exists) gaining this module.
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(gc_core::DB_FILE), b"").unwrap();
    let h = open(d.path());
    assert!(h.needs_replay());
    drop(h);
    let h = open(d.path());
    assert!(h.needs_replay(), "still owed after a restart");
    let mut o = h.observer();
    o.on_replay_start();
    assert!(!h.needs_replay(), "not while it runs");
    o.on_replay_end();
    assert!(!h.needs_replay());
    drop((o, h));
    assert!(!open(d.path()).needs_replay(), "remembered");
}
