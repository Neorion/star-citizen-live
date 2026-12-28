//! The reader against CIG's own mock game server (sc-telemetry-mock).
//! Every name here is a placeholder.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gc_telemetry::{ActionOutcome, AlertKind, Passphrase, Reader, ReaderConfig, Status, Waker};
use sc_telemetry_mock::{sample_frames, MockServer};
use sc_telemetry_proto::v1::vehicle_annunciator::AnnunciatorState;
use sc_telemetry_proto::v1::{
    ActorFrame, ActorLocation, ActorState, FrameHeader, GameFrame, GameState, LocationName,
    TelemetryStreamResponse, TriggerGameActionStatus, VehicleAnnunciator, VehicleFlight,
    VehicleFlightInstruments, VehicleFrame, VehicleShields, VehicleState,
};

const PASS: &str = "placeholder-passphrase";

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn frames(n: usize) -> Vec<TelemetryStreamResponse> {
    (0..n)
        .map(|i| TelemetryStreamResponse {
            header: Some(FrameHeader {
                sequence: i as u64 + 1,
                game_time_unix_ms: 0,
            }),
            game: Some(GameFrame {
                state: GameState::InGame as i32,
                ..Default::default()
            }),
            actor: Some(ActorFrame {
                state: Some(ActorState {
                    player_name: "Placeholder_Pilot".into(),
                    uec_balance: 987_654,
                    location: Some(ActorLocation {
                        hierarchy: vec![LocationName {
                            id: "p1".into(),
                            display_name: "Placeholder Moon".into(),
                        }],
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        })
        .collect()
}

fn waker() -> (Waker, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let m = Arc::clone(&n);
    (
        Arc::new(move || {
            m.fetch_add(1, Ordering::Relaxed);
        }),
        n,
    )
}

fn wait_for(r: &Reader, what: &str, f: impl Fn(&Status) -> bool) -> Status {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let s = r.status();
        if f(&s) {
            return s;
        }
        assert!(
            Instant::now() < end,
            "timed out waiting for {what}; last {s:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn on(port: u16) -> ReaderConfig {
    ReaderConfig {
        enabled: true,
        port,
    }
}

fn pass(p: &str) -> Option<Passphrase> {
    Passphrase::parse(p).unwrap()
}

#[test]
fn off_by_default_dials_nothing() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(sample_frames(5))
            .passphrase(PASS)
            .start(),
    );
    let (w, _) = waker();
    let r = Reader::start(
        ReaderConfig {
            enabled: false,
            port: server.addr().port(),
        },
        pass(PASS),
        w,
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(r.status(), Status::Off);
    assert_eq!(server.counters().stream_opens, 0);
    assert!(server.counters().list_actions_calls.is_empty());
}

#[test]
fn connects_streams_and_never_triggers_an_action() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(frames(400))
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .actions([("placeholder_action", "placeholder")])
            .start(),
    );
    let (w, wakes) = waker();
    let r = Reader::start(on(server.addr().port()), pass(PASS), w).unwrap();
    wait_for(&r, "connected", Status::is_connected);
    // The snapshot fills in, without the handle or the balance.
    let end = Instant::now() + Duration::from_secs(10);
    let snap = loop {
        if let Some(s) = r.snapshot() {
            break s;
        }
        assert!(Instant::now() < end, "no snapshot");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(snap.place_line().as_deref(), Some("Placeholder Moon"));
    assert_eq!(snap.game_state, "In the universe");
    let dbg = format!("{snap:?}");
    assert!(!dbg.contains("Placeholder_Pilot"));
    assert!(!dbg.contains("987654"));
    // About 50 frames a second from the mock; the count settles after ~1 s.
    let s = wait_for(
        &r,
        "a frame rate",
        |s| matches!(s, Status::Connected { frames_per_second } if *frames_per_second > 5),
    );
    assert!(s.line().starts_with("Connected, "));
    // Reading alone: not one TriggerGameAction call reached the game.
    assert!(server.counters().trigger_calls.is_empty());
    // The app was woken for status changes, not per frame.
    let w = wakes.load(Ordering::Relaxed);
    assert!(w <= 6, "woken {w} times");
    // Turning it off stops the stream.
    r.set_config(ReaderConfig {
        enabled: false,
        port: server.addr().port(),
    });
    wait_for(&r, "off", |s| *s == Status::Off);
    assert!(r.snapshot().is_none());
}

#[test]
fn a_wrong_passphrase_stops_until_a_new_one() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(frames(400))
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .start(),
    );
    let r = Reader::start(
        on(server.addr().port()),
        pass("not-the-passphrase"),
        waker().0,
    )
    .unwrap();
    wait_for(&r, "wrong passphrase", |s| *s == Status::WrongPassphrase);
    let opens = server.counters().stream_opens;
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        server.counters().stream_opens,
        opens,
        "no retries with a refused passphrase"
    );
    r.set_passphrase(pass(PASS));
    wait_for(&r, "connected", Status::is_connected);
}

#[test]
fn no_passphrase_asks_for_one() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(frames(10))
            .passphrase(PASS)
            .start(),
    );
    let r = Reader::start(on(server.addr().port()), None, waker().0).unwrap();
    wait_for(&r, "needs passphrase", |s| *s == Status::NeedsPassphrase);
}

#[test]
fn nothing_listening_reads_as_game_not_running() {
    // A port nobody listens on: bind, read it, let go.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let r = Reader::start(on(port), pass(PASS), waker().0).unwrap();
    wait_for(&r, "game not running", |s| *s == Status::GameNotRunning);
    // Dropping the reader stops its thread promptly.
    let t = Instant::now();
    drop(r);
    assert!(t.elapsed() < Duration::from_secs(2));
}

/// In a ship: the first frames are calm, then the incoming-missile light
/// comes on and stays on.
fn ship_frames(n: usize, missile_from: usize) -> Vec<TelemetryStreamResponse> {
    let mut v = frames(n);
    for (i, f) in v.iter_mut().enumerate() {
        let misl = if i >= missile_from {
            AnnunciatorState::MajorFlashing
        } else {
            AnnunciatorState::Nominal
        };
        f.vehicle = Some(VehicleFrame {
            state: Some(VehicleState {
                name: "Placeholder Ship".into(),
                class_name: "PLACEHOLDER_Ship".into(),
                manufacturer: "Placeholder Works".into(),
                annunciators: Some(VehicleAnnunciator {
                    misl: misl as i32,
                    ..Default::default()
                }),
                flight: Some(VehicleFlight {
                    instruments: Some(VehicleFlightInstruments {
                        speed: 210.0,
                        hydrogen_fuel: 0.8,
                        radar_altitude: 4000.0,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                shields: Some(VehicleShields {
                    level: 0.7,
                    faces: vec![0.9, 0.5, 0.7, 0.7],
                }),
                health: Some(0.95),
                ..Default::default()
            }),
        });
    }
    v
}

#[test]
fn an_incoming_missile_raises_one_alert_and_nothing_reaches_the_game() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(ship_frames(600, 60))
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .actions([("placeholder_action", "placeholder")])
            .start(),
    );
    let (w, _) = waker();
    let r = Reader::start(on(server.addr().port()), pass(PASS), w).unwrap();
    wait_for(&r, "connected", Status::is_connected);
    let end = Instant::now() + Duration::from_secs(15);
    let mut started = Vec::new();
    while !started
        .iter()
        .any(|a: &gc_telemetry::Alert| a.kind == AlertKind::IncomingMissile)
    {
        assert!(Instant::now() < end, "no missile alert; got {started:?}");
        std::thread::sleep(Duration::from_millis(50));
        started.extend(r.take_alerts());
    }
    assert!(r.active_alerts().contains(&AlertKind::IncomingMissile));
    // It holds, and does not start again while the light stays on.
    std::thread::sleep(Duration::from_millis(800));
    assert!(r
        .take_alerts()
        .iter()
        .all(|a| a.kind != AlertKind::IncomingMissile));
    // The cockpit numbers came through.
    let snap = r.snapshot().unwrap();
    let ship = snap.ship.unwrap();
    assert_eq!(ship.shield_faces.len(), 4);
    assert_eq!(ship.health, Some(0.95));
    assert_eq!(ship.speed, Some(210.0));
    assert!(ship.light("MISL").is_major());
    // Alerts only show: not one action call reached the game.
    assert!(server.counters().trigger_calls.is_empty());
}

#[test]
fn a_switched_off_alert_stays_quiet_against_the_mock() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(ship_frames(400, 0))
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .start(),
    );
    let r = Reader::start(on(server.addr().port()), pass(PASS), waker().0).unwrap();
    r.set_alerts_off([AlertKind::IncomingMissile].into_iter().collect());
    wait_for(&r, "connected", Status::is_connected);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(r.take_alerts().is_empty());
    assert!(r.active_alerts().is_empty());
}

#[test]
fn leaving_the_pilot_seat_reaches_the_app_without_a_window() {
    use gc_telemetry::Moment;
    use sc_telemetry_proto::v1::{ActorCrewRole, ActorLocomotionState};
    let rt = runtime();
    let mut v = ship_frames(600, usize::MAX);
    for (i, f) in v.iter_mut().enumerate() {
        let seated = i < 60;
        let s = f.actor.as_mut().unwrap().state.as_mut().unwrap();
        if seated {
            s.locomotion = ActorLocomotionState::Seated as i32;
            s.crew_role = ActorCrewRole::Pilot as i32;
        } else {
            s.locomotion = ActorLocomotionState::OnFoot as i32;
            f.vehicle = None;
        }
    }
    let server = rt.block_on(
        MockServer::builder()
            .frames(v)
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .start(),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let r = Reader::start_with(
        on(server.addr().port()),
        pass(PASS),
        waker().0,
        Arc::new(move |m| {
            let _ = tx.lock().unwrap().send(m);
        }),
    )
    .unwrap();
    let mut left = None;
    while left.is_none() {
        if let Moment::LeftShip(l) = rx.recv_timeout(Duration::from_secs(20)).expect("a moment") {
            left = Some(l);
        }
    }
    let l = left.unwrap();
    assert_eq!(l.vehicle.class_name, "PLACEHOLDER_Ship");
    // "Placeholder Moon" is where the frames put the player.
    assert_eq!(l.places, vec!["Placeholder Moon".to_string()]);
    // Turning it off clears the place.
    r.set_config(ReaderConfig {
        enabled: false,
        port: server.addr().port(),
    });
    loop {
        if rx.recv_timeout(Duration::from_secs(20)).expect("cleared") == Moment::Place(Vec::new()) {
            break;
        }
    }
    assert!(server.counters().trigger_calls.is_empty());
}

fn outcome(rx: std::sync::mpsc::Receiver<ActionOutcome>) -> ActionOutcome {
    rx.recv_timeout(Duration::from_secs(10)).expect("an answer")
}

#[test]
fn one_press_reaches_the_game_once_and_only_when_switched_on() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(frames(2000))
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .actions([("v_lights", "lights_controller"), ("v_menu", "x")])
            .trigger_status_for("v_menu", TriggerGameActionStatus::Filtered)
            .start(),
    );
    let r = Reader::start(on(server.addr().port()), pass(PASS), waker().0).unwrap();
    wait_for(&r, "connected", Status::is_connected);
    assert_eq!(r.offered_actions().to_vec(), ["v_lights", "v_menu"]);
    // Off by default, and refused in the reader, not just hidden.
    assert_eq!(
        outcome(r.press_action("v_lights")),
        ActionOutcome::SwitchedOff
    );
    r.set_actions_on(true);
    // An action the game doesn't list never goes out.
    assert_eq!(
        outcome(r.press_action("v_other")),
        ActionOutcome::NotOffered
    );
    assert!(server.counters().trigger_calls.is_empty());

    assert_eq!(outcome(r.press_action("v_lights")), ActionOutcome::Done);
    assert_eq!(outcome(r.press_action("v_menu")), ActionOutcome::Blocked);
    assert_eq!(server.counters().trigger_calls, ["v_lights", "v_menu"]);
    r.set_actions_on(false);
    assert_eq!(
        outcome(r.press_action("v_lights")),
        ActionOutcome::SwitchedOff
    );
    // Turned off: nothing is offered any more.
    r.set_config(ReaderConfig {
        enabled: false,
        port: server.addr().port(),
    });
    wait_for(&r, "off", |s| *s == Status::Off);
    assert!(r.offered_actions().is_empty());
}

#[test]
fn a_press_while_disconnected_is_refused_and_never_sent_later() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(frames(400))
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .actions([("v_lights", "lights_controller")])
            .start(),
    );
    let port = server.addr().port();
    let r = Reader::start(
        ReaderConfig {
            enabled: false,
            port,
        },
        pass(PASS),
        waker().0,
    )
    .unwrap();
    r.set_actions_on(true);
    assert_eq!(
        outcome(r.press_action("v_lights")),
        ActionOutcome::NotConnected
    );
    r.set_config(on(port));
    wait_for(&r, "connected", Status::is_connected);
    std::thread::sleep(Duration::from_millis(300));
    assert!(server.counters().trigger_calls.is_empty());
}

#[test]
fn the_games_own_switch_being_off_is_named() {
    let rt = runtime();
    let server = rt.block_on(
        MockServer::builder()
            .frames(frames(400))
            .interval(Duration::from_millis(20))
            .passphrase(PASS)
            .actions([("v_lights", "lights_controller")])
            .fail_trigger(tonic::Code::PermissionDenied, "off")
            .start(),
    );
    let r = Reader::start(on(server.addr().port()), pass(PASS), waker().0).unwrap();
    r.set_actions_on(true);
    wait_for(&r, "connected", Status::is_connected);
    assert_eq!(
        outcome(r.press_action("v_lights")),
        ActionOutcome::GameSwitchOff
    );
}
