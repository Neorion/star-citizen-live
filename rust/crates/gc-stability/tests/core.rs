//! The stability module on a real gc-core: archive backfill, the live
//! tail, a restart (the core resumes from its cursors and never re-reads
//! the archive), and a replay. Placeholder logs in a temp folder.

use gc_core::{Core, CoreConfig, Observers, Tuning};
use gc_stability::{StabilityHandle, NAME};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);
const BUILD: &str = "4.8.184.9000001";

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn fixture() -> String {
    let p =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/rust-fixtures/stability.log");
    std::fs::read_to_string(p).unwrap()
}

/// A session of build 4.9 that ends with no disconnect line.
fn silent(day: &str) -> String {
    format!(
        "<2026-10-{day}T10:00:00.000Z> Log started on x\n\
         <2026-10-{day}T10:00:00.100Z> FileVersion: 4.9.0.1\n\
         <2026-10-{day}T10:40:00.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [900000000001] releasing control token for 'ANVL_Arrow_900000000011' [900000000011] [Team_CGP4][Vehicle]\n"
    )
}

fn start(data: &Path, live: &Path) -> (Core, StabilityHandle) {
    let mut observers = Observers::default();
    let h = gc_stability::install(data, data, &mut observers);
    let cfg = CoreConfig {
        data_dir: data.to_path_buf(),
        log_path: Some(live.to_path_buf()),
        utc_offset_minutes: Some(0),
        backfill: true,
        observers,
        ..Default::default()
    };
    let tuning = Tuning {
        poll_interval: Duration::from_millis(50),
        flush_interval: Duration::from_millis(50),
        scan_install_roots: false,
        ..Tuning::default()
    };
    let core = Core::start_with(cfg, tuning).unwrap();
    let api = core.api();
    wait_for("archive sync", || {
        api.monitor(Some(10)).unwrap()["historySync"]["status"] == "done"
    });
    (core, h)
}

#[test]
fn backfill_live_restart_and_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(backups.join("Game Build(0) 00.log"), fixture()).unwrap();
    let live = live_dir.join("Game.log");
    std::fs::write(&live, silent("02")).unwrap();
    let data = tmp.path().join("data");

    let (core, h) = start(&data, &live);
    assert!(!h.needs_replay(), "first run: the core's backfill fed us");
    wait_for("both sessions", || h.snapshot().totals.sessions == 2);
    let s = h.snapshot();
    let b = s.builds.iter().find(|b| b.build == BUILD).unwrap();
    assert_eq!(b.crashes_verified, 1);
    assert_eq!(s.in_progress, 1, "the live log's session");
    assert_eq!(s.totals.crashes_inferred, 0);

    // A live crash line arrives.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&live)
        .unwrap();
    writeln!(
        f,
        "<2026-10-02T11:00:00.000Z> [Notice] <Channel Process Disconnection> cause=30013 reason=\"Remote Disconnect - Signal raised with GeneralSignal after 60 minutes and 0 seconds, si_code = 1 (SEGV_MAPERR: Address not mapped to object)\" frame=9 isRemote=1 map=\"megamap\" gamerules=\"SC_Default\" hostType=\"Replicant\" remoteAddr=192.0.2.10:1 localAddr=192.0.2.20:1 connection={{3, 0}} session=00000000000000000000000000000001 node_id=x nickname=\"TestPilot\" playerGEID=900000000001 uptime_secs=10.0 [Team_Network][Network][Gateway][Disconnection]"
    )
    .unwrap();
    drop(f);
    wait_for("the live crash", || {
        h.snapshot().totals.crashes_verified == 2
    });
    let before = h.snapshot();
    core.shutdown();
    drop(h);

    // Restart: the core resumes at its cursors; nothing is read twice.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&live)
        .unwrap();
    writeln!(
        f,
        "<2026-10-02T11:30:00.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [900000000001] releasing control token for 'DRAK_Cutlass_Black_900000000010' [900000000010] [Team_CGP4][Vehicle]"
    )
    .unwrap();
    drop(f);
    let (core, h) = start(&data, &live);
    assert!(!h.needs_replay());
    wait_for("the new live line", || {
        h.snapshot()
            .ships
            .iter()
            .any(|r| r.ship == "Cutlass Black" && r.hours == 3)
    });
    let after = h.snapshot();
    assert_eq!(after.builds.len(), before.builds.len());
    assert_eq!(after.totals.sessions, 2, "no session counted twice");
    assert_eq!(after.totals.crashes_verified, 2);
    let b49 = after.builds.iter().find(|b| b.build == "4.9.0.1").unwrap();
    assert_eq!(b49.crashes_verified, 1, "the live session kept its build");

    // A replay re-reads every file: nothing duplicates.
    let v0 = h.version();
    assert!(core.replay(NAME));
    wait_for("the replay to start and end", || {
        h.version() >= v0 + 2 && !h.snapshot().replaying
    });
    let replayed = h.snapshot();
    assert_eq!(replayed.builds, after.builds);
    assert_eq!(replayed.ships, after.ships);
    assert_eq!(replayed.crashes, after.crashes);
    core.shutdown();
}

#[test]
fn an_existing_install_owes_one_replay_and_it_covers_old_logs() {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(backups.join("Game Build(0) 00.log"), fixture()).unwrap();
    let live = live_dir.join("Game.log");
    std::fs::write(&live, silent("02")).unwrap();
    let data = tmp.path().join("data");

    // The app ran before this module existed: the core read everything.
    {
        let cfg = CoreConfig {
            data_dir: data.clone(),
            log_path: Some(live.clone()),
            utc_offset_minutes: Some(0),
            backfill: true,
            ..Default::default()
        };
        let tuning = Tuning {
            poll_interval: Duration::from_millis(50),
            flush_interval: Duration::from_millis(50),
            scan_install_roots: false,
            ..Tuning::default()
        };
        let core = Core::start_with(cfg, tuning).unwrap();
        let api = core.api();
        wait_for("archive sync", || {
            api.monitor(Some(10)).unwrap()["historySync"]["status"] == "done"
        });
        core.shutdown();
    }
    let (core, h) = start(&data, &live);
    assert!(h.needs_replay());
    assert_eq!(
        h.snapshot().totals.sessions,
        0,
        "nothing read twice by the core"
    );
    assert!(core.replay(NAME));
    wait_for("the replay", || {
        let s = h.snapshot();
        !s.replaying && !s.needs_replay && s.totals.sessions == 2
    });
    let s = h.snapshot();
    assert_eq!(s.totals.crashes_verified, 1);
    assert_eq!(s.in_progress, 0, "a replay never marks the live session");
    core.shutdown();
}
