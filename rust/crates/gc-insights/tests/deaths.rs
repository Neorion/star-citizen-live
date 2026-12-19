//! Ports of the JS unit tests `deathSignatures.test.js`,
//! `deathDetector.test.js` and `deathReport.test.js` (feat/death-report
//! 9eb59e9). The fixture is the scrubbed golden slice already in the repo
//! (`TestPilot`, synthetic `9...` ids, TEST-NET address).

use gc_insights::deaths::detector::{DeathDetector, DeathEvent, DetectorOpts, EventKind};
use gc_insights::deaths::report::{
    build_report, classify_cause, group_items, item_category, to_markdown, vehicle_display_name,
    zone_display_name, ActorDeadAt, CollisionAt, Incident, IncidentStatus, KillAt, Report,
    ReportItem, ReportMeta, VehicleDestroyedAt,
};
use gc_insights::deaths::signals::{
    match_signal, signal_names, split_timestamp, Collision, KillFields, Kind, Vec3,
    VehicleDestroyedFields,
};
use gc_insights::deaths::store::{DeathStore, Entry, Query, Upsert, COMPACT_LINES, MAX_REPORTS};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::PathBuf;

const HANDLE: &str = "TestPilot";
const GEID: &str = "900000000001";
const VEHICLE: &str = "ANVL_Asgard_900000000002";

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../golden/fixtures/death-fatal-collision-pilot.log")
}

fn lines() -> Vec<String> {
    std::fs::read_to_string(fixture_path())
        .unwrap()
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect()
}

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap()
}

/// 1-based number of the first line matching `p` (0 when none).
fn line_no(lines: &[String], p: &str) -> usize {
    let r = re(p);
    lines
        .iter()
        .position(|l| r.is_match(l))
        .map_or(0, |i| i + 1)
}

/// `(atLine, event)`; flush events carry `None`.
fn run_with(lines: &[String], opts: DetectorOpts) -> Vec<(Option<usize>, DeathEvent)> {
    let mut det = DeathDetector::new(opts);
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        for e in det.feed(i as u64 + 1, l) {
            out.push((Some(i + 1), e));
        }
    }
    for e in det.flush() {
        out.push((None, e));
    }
    out
}

fn run(lines: &[String]) -> Vec<(Option<usize>, DeathEvent)> {
    run_with(lines, DetectorOpts::default())
}

fn closed(events: &[(Option<usize>, DeathEvent)]) -> Vec<Report> {
    events
        .iter()
        .filter(|(_, e)| e.kind == EventKind::Closed)
        .map(|(_, e)| e.report.clone())
        .collect()
}

fn kinds(events: &[(Option<usize>, DeathEvent)]) -> Vec<&'static str> {
    events.iter().map(|(_, e)| e.kind.as_str()).collect()
}

// ---------------------------------------------------------------- signatures

/// `(line number, line, signal, timestamp)`.
type Hit = (usize, String, Kind, Option<String>);

fn hits(lines: &[String]) -> BTreeMap<&'static str, Vec<Hit>> {
    let mut by: BTreeMap<&'static str, Vec<_>> = BTreeMap::new();
    for (i, l) in lines.iter().enumerate() {
        if let Some(s) = match_signal(l, None) {
            by.entry(s.kind.signal())
                .or_default()
                .push((i + 1, l.clone(), s.kind, s.ts));
        }
    }
    by
}

#[test]
fn every_signature_matches_the_fixture_the_expected_number_of_times() {
    let h = hits(&lines());
    let expected = [
        ("session_build", 1),
        ("session_start", 1),
        ("login_character", 1),
        ("login_handle", 1),
        ("fatal_collision", 1),
        ("clear_driver", 1),
        ("actor_dead", 1),
        ("incapacitated", 2),
        ("corpse_item", 45),
        ("corpse_marker", 1),
        ("bind_layout", 1),
        ("bind_end", 1),
        ("spawned", 1),
        ("inventory_location", 2),
        ("route", 1),
        ("quantum_target", 1),
        ("no_route", 3),
        ("inventory_closed", 3),
        ("cvar_displayinfo", 1),
    ];
    for (s, n) in expected {
        assert_eq!(h.get(s).map_or(0, Vec::len), n, "{s} count");
    }
    for s in signal_names() {
        assert!(h.contains_key(s), "{s} has a real fixture line");
    }
    assert!(!h.contains_key("actor_death"));
    assert!(!h.contains_key("vehicle_destruction"));
}

#[test]
fn identity_and_collision_fields_come_from_the_log() {
    let h = hits(&lines());
    match &h["login_character"][0].2 {
        Kind::LoginCharacter { geid, name, state } => {
            assert_eq!(
                (geid.as_str(), name.as_str(), state.as_str()),
                (GEID, HANDLE, "STATE_CURRENT")
            );
        }
        k => panic!("{k:?}"),
    }
    assert!(matches!(&h["login_handle"][0].2, Kind::LoginHandle { handle } if handle == HANDLE));
    assert!(
        matches!(&h["session_build"][0].2, Kind::SessionBuild { build } if build == "12660092")
    );
    let (_, _, k, ts) = &h["fatal_collision"][0];
    assert_eq!(ts.as_deref(), Some("2026-09-28T00:52:17.679Z"));
    let Kind::FatalCollision(c) = k else { panic!() };
    assert_eq!(c.vehicle, VEHICLE);
    assert_eq!(c.part, "Tail");
    assert_eq!(c.zone, "pyro4");
    assert!(c.player_pilot);
    assert_eq!(c.collider_id, -1.0);
    assert_eq!(c.collider_entity, "UNKNOWN");
    assert!((c.speed - 17.84).abs() < 0.01, "speed {}", c.speed);
    assert!((c.frame_ms - 25.159901).abs() < 1e-6);
    assert!((c.pos.x - -245156.613818).abs() < 1e-6);
    assert!((c.distance - 24.111731).abs() < 1e-6);
}

#[test]
fn actor_dead_clear_driver_corpse_and_respawn_fields() {
    let h = hits(&lines());
    let Kind::ActorDead {
        actor,
        geid,
        from_zone,
        to_zone,
        reason,
    } = &h["actor_dead"][0].2
    else {
        panic!()
    };
    assert_eq!((actor.as_str(), geid.as_str()), (HANDLE, GEID));
    assert_eq!((from_zone.as_str(), to_zone.as_str()), (VEHICLE, "pyro4"));
    assert!(reason.contains("destroyed vehicle"));
    assert!(
        matches!(&h["clear_driver"][0].2, Kind::ClearDriver { geid, vehicle } if geid == GEID && vehicle == VEHICLE)
    );
    assert!(
        matches!(&h["corpse_marker"][0].2, Kind::CorpseMarker { actor, .. } if actor == HANDLE)
    );
    let items: Vec<_> = h["corpse_item"]
        .iter()
        .map(|r| match &r.2 {
            Kind::CorpseItem(c) => (**c).clone(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(items.iter().filter(|i| i.kept).count(), 7);
    assert!(items[0].is_body);
    assert_eq!(items[0].item_class, "body_01_noMagicPocket");
    assert!(re(r"^\d+$").is_match(items[0].body_id.as_deref().unwrap()));
    assert_eq!(items.iter().filter(|i| i.is_body).count(), 1);
    assert_eq!(items[1].port, "Armor_Undersuit");
    assert!(!items[1].kept);
    assert!(re(r"^[0-9a-f-]{36}$").is_match(&items[1].class_guid));
    assert!(matches!(&h["bind_layout"][0].2, Kind::BindLayout { geid } if geid == GEID));
    assert!(matches!(&h["bind_end"][0].2, Kind::BindEnd { geid } if geid == GEID));
    assert_eq!(
        h["spawned"][0].3.as_deref(),
        Some("2026-09-28T00:53:05.794Z")
    );
    let Kind::InventoryLocation {
        player,
        landing_from,
        landing_to,
    } = &h["inventory_location"][0].2
    else {
        panic!()
    };
    assert_eq!(player, HANDLE);
    assert_eq!(landing_from, "0");
    assert_ne!(landing_to, "0");
    assert!(matches!(&h["route"][0].2, Kind::Route { start, .. } if start == "Gaslight"));
    assert!(
        matches!(&h["cvar_displayinfo"][0].2, Kind::CvarDisplayInfo { value } if *value == 1.0)
    );
}

#[test]
fn each_signature_rejects_a_near_miss_of_its_own_line() {
    let h = hits(&lines());
    let breakers: [(&str, &str, &str); 19] = [
        ("session_build", "Build(", "Bild("),
        ("session_start", "Log started on", "Log stopped on"),
        ("login_character", " geid ", " gid "),
        ("login_handle", "Handle[", "Handel["),
        ("fatal_collision", "PlayerPilot: 1", "PlayerPilot: maybe"),
        (
            "clear_driver",
            "releasing control token",
            "acquiring control token",
        ),
        ("actor_dead", "ejected from zone", "moved from zone"),
        ("incapacitated", "\"Incapacitated:", "\"Recovered:"),
        ("corpse_item", "Port Name '", "Port '"),
        ("corpse_marker", "CorpseMarker_", "QuestMarker_"),
        (
            "bind_layout",
            "className=\"Player\"",
            "className=\"Vehicle\"",
        ),
        ("bind_end", "playerGEID=", "playerName="),
        ("spawned", "Spawned!", "Spawning"),
        (
            "inventory_location",
            "is changing location",
            "kept location",
        ),
        ("route", "Projected Start Location is", "Start is"),
        (
            "quantum_target",
            "OnPlayerSelectedQuantumTarget",
            "OnPlayerClearedQuantumTarget",
        ),
        ("no_route", "No Route loaded!", "Route loaded"),
        ("inventory_closed", "closing inventory", "opening inventory"),
        ("cvar_displayinfo", "r_DisplayInfo = ", "r_DisplayInfo: "),
    ];
    for (sig, from, to) in breakers {
        let real = &h[sig][0].1;
        let broken = real.replacen(from, to, 1);
        assert_ne!(&broken, real, "{sig}: breaker changed the line");
        let res = match_signal(&broken, None);
        assert!(
            res.is_none_or(|r| r.kind.signal() != sig),
            "{sig} must not match its near-miss"
        );
    }
}

#[test]
fn historical_kill_and_vehicle_destruction_lines_use_the_parser_rules() {
    let kill = match_signal("<2025-09-01T10:00:00.000Z> [Notice] <Actor Death> CActor::Kill: 'Victim' [111] in zone 'Zone_1' killed by 'Killer' [222] using 'gun_1' [Class Rifle] with damage type 'Bullet' from direction x: 0.1, y: 0.2, z: 0.3 [Team_ActorTech][Actor]", None).unwrap();
    let Kind::ActorDeath(k) = kill.kind else {
        panic!()
    };
    assert_eq!(k.victim.as_deref(), Some("Victim"));
    assert_eq!(k.killer.as_deref(), Some("Killer"));
    assert_eq!(k.damage_type.as_deref(), Some("Bullet"));
    let vd = match_signal("<2025-09-01T10:00:01.000Z> [Notice] <Vehicle Destruction> CVehicle::OnAdvanceDestroyLevel: Vehicle 'DRAK_Corsair_123456789' [123456789] in zone 'Zone_1' [pos x: 1.0, y: 2.0, z: 3.0 vel x: 0.0, y: 0.0, z: 0.0] driven by 'Victim' [111] advanced from destroy level 1 to 2 caused by 'Killer' [222] with 'Combat' [Team_CGP4][Vehicle]", None).unwrap();
    let Kind::VehicleDestruction(v) = vd.kind else {
        panic!()
    };
    assert_eq!(v.to_level, 2.0);
    assert_eq!(v.driver.as_deref(), Some("Victim"));
}

#[test]
fn unrelated_and_truncated_lines_are_ignored() {
    assert!(match_signal("", None).is_none());
    assert!(match_signal(
        "<2026-09-28T00:52:17.679Z> [Notice] <Something Else> nothing to see",
        None
    )
    .is_none());
    let all = lines();
    let fatal = &all[line_no(&all, "<FatalCollision>") - 1];
    assert!(match_signal(&fatal[..120], None).is_none());
    assert_eq!(
        split_timestamp("no timestamp here"),
        (None, "no timestamp here")
    );
}

// ---------------------------------------------------------------- detector

#[test]
fn fixture_gives_exactly_one_confirmed_incident_with_the_expected_fields() {
    let events = run_with(
        &lines(),
        DetectorOpts {
            log_file: Some("Game.log".into()),
            ..Default::default()
        },
    );
    let reports = closed(&events);
    assert_eq!(reports.len(), 1);
    let r = &reports[0];
    assert_eq!(r.status, "confirmed");
    assert_eq!(r.player, HANDLE);
    assert_eq!(r.cause, "vehicle_collision_pilot");
    assert!(r.modifiers.contains(&"ttd_expired".to_string()));
    assert!(!r.modifiers.contains(&"possible_lag_spike".to_string()));
    assert_eq!(r.trigger_at.as_deref(), Some("2026-09-28T00:52:17.679Z"));
    assert_eq!(
        r.incapacitated_at.as_deref(),
        Some("2026-09-28T00:52:18.252Z")
    );
    assert_eq!(r.incap_source.as_deref(), Some("during-incident"));
    assert_eq!(r.confirmed_at.as_deref(), Some("2026-09-28T00:52:47.810Z"));
    assert_eq!(r.respawned_at.as_deref(), Some("2026-09-28T00:53:05.794Z"));
    assert_eq!(r.zone.as_deref(), Some("pyro4"));
    assert_eq!(r.zone_name.as_deref(), Some("Pyro IV"));
    assert_eq!(r.vehicle.as_deref(), Some(VEHICLE));
    assert_eq!(r.vehicle_name.as_deref(), Some("Anvil Asgard"));
    assert_eq!(r.was_pilot, Some(true));
    assert_eq!(
        r.control_released_at.as_deref(),
        Some("2026-09-28T00:52:17.813Z")
    );
    assert_eq!(r.impact_part.as_deref(), Some("Tail"));
    assert!((r.impact_speed.unwrap() - 17.84).abs() <= 0.01);
    assert_eq!(r.collider_entity.as_deref(), Some("UNKNOWN"));
    assert_eq!(r.collider.as_deref(), Some("terrain"));
    assert!((r.last_frame_ms.unwrap() - 25.16).abs() <= 0.01);
    assert_eq!(r.items.len(), 45);
    assert_eq!(r.items_kept, 7);
    assert_eq!(r.items_lost, 38);
    assert!(re(r"^\d+$").is_match(r.respawn_location_id.as_deref().unwrap()));
    assert_eq!(r.build.as_deref(), Some("12660092"));
    assert_eq!(r.log_file.as_deref(), Some("Game.log"));
    for k in [
        "context",
        "trigger",
        "incapacitated",
        "confirmed",
        "respawn",
    ] {
        assert!(r.timeline.iter().any(|t| t.kind == k), "timeline has {k}");
    }
    assert!(
        re(r"^Crashed Anvil Asgard tail-first into terrain on Pyro IV at 17\.8 m/s \(64 km/h\)")
            .is_match(&r.summary),
        "{}",
        r.summary
    );
    assert!(
        r.summary
            .ends_with("incapacitated, no revive, died after 30 s"),
        "{}",
        r.summary
    );
}

#[test]
fn event_order_is_opened_confirmed_closed() {
    let all = lines();
    let events = run(&all);
    assert_eq!(
        kinds(&events),
        ["death.opened", "death.confirmed", "death.closed"]
    );
    assert_eq!(events[0].0, Some(line_no(&all, "<FatalCollision>")));
    assert_eq!(
        events[1].1.report.items.len(),
        45,
        "confirmed carries the whole manifest"
    );
    assert_eq!(
        events[2].0,
        Some(line_no(&all, r"OnClientSpawned\] Spawned!"))
    );
    assert_eq!(events[1].1.report.id, events[2].1.report.id);
}

#[test]
fn the_replayed_incapacitated_notice_changes_nothing() {
    let all = lines();
    let r1 = re(r#""Incapacitated:"#);
    let replay: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, l)| r1.is_match(l) && l.contains("Added notification"))
        .map(|(i, _)| i + 1)
        .collect();
    assert_eq!(replay.len(), 2, "one real + one replayed notice");
    let events = run(&all);
    assert!(events
        .iter()
        .all(|(at, _)| at.is_none_or(|a| a < replay[1])));
    assert_eq!(
        closed(&events)[0].incapacitated_at.as_deref(),
        Some("2026-09-28T00:52:18.252Z")
    );
}

#[test]
fn attachment_burst_before_the_real_respawn_does_not_close() {
    let all = lines();
    assert!(line_no(&all, "<AttachmentReceived>") < line_no(&all, r"OnClientSpawned\] Spawned!"));
    let upto = &all[..line_no(&all, "<Bind Change Layout Player>") - 1];
    let r = &closed(&run(upto))[0];
    assert_eq!(r.status, "confirmed");
    assert_eq!(
        r.respawned_at, None,
        "dressing the new body is not a respawn"
    );
}

#[test]
fn reports_carry_no_raw_lines_geids_or_instance_ids() {
    let r = &closed(&run(&lines()))[0];
    let json = serde_json::to_string(r).unwrap();
    assert!(!json.contains(GEID), "player GEID is not stored");
    assert!(!json.contains("<FatalCollision>") && !json.contains("[Notice]"));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    for e in v["evidence"].as_array().unwrap() {
        let mut keys: Vec<_> = e.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["at", "line", "signal"]);
    }
    for i in v["items"].as_array().unwrap() {
        assert!(i.get("instance").is_none());
    }
}

#[test]
fn out_of_order_timestamps_inside_the_burst_do_not_split_it() {
    let mut all = lines();
    let first = line_no(&all, "PopulateItemPortForItemRecoveryEntitlement") - 1;
    let mut moved = 0;
    for l in all.iter_mut().skip(first + 5) {
        if moved == 2 {
            break;
        }
        if l.contains("PopulateItemPortForItemRecoveryEntitlement") {
            *l = l.replace("00:52:47.810Z", "00:52:47.809Z");
            moved += 1;
        }
    }
    assert_eq!(moved, 2);
    let r = &closed(&run(&all))[0];
    assert_eq!(r.items.len(), 45);
    assert_eq!(r.confirmed_at.as_deref(), Some("2026-09-28T00:52:47.810Z"));
}

#[test]
fn collision_then_respawn_with_no_corpse_is_unconfirmed() {
    let skip = re("PopulateItemPortForItemRecoveryEntitlement|CorpseMarker_");
    let all: Vec<String> = lines().into_iter().filter(|l| !skip.is_match(l)).collect();
    let reports = closed(&run(&all));
    assert_eq!(reports.len(), 1);
    let r = &reports[0];
    assert_eq!(r.status, "unconfirmed");
    assert_eq!(r.cause, "vehicle_collision_pilot");
    assert_eq!(r.confirmed_at, None);
    assert_eq!(r.respawned_at.as_deref(), Some("2026-09-28T00:53:05.794Z"));
    assert!(r
        .summary
        .contains("no corpse logged (survived, revived, or the body was lost with the ship)"));
    assert_eq!(r.closed_by.as_deref(), Some("respawn"));
}

#[test]
fn an_open_incident_times_out_after_ten_minutes_of_log_time() {
    let all = lines();
    let mut feed: Vec<String> = all[..line_no(&all, "<FatalCollision>")].to_vec();
    feed.push("<2026-09-28T01:02:18.000Z> [Notice] <Something> ten minutes later".into());
    let mut det = DeathDetector::new(DetectorOpts::default());
    let mut ev = Vec::new();
    for (i, l) in feed.iter().enumerate() {
        ev.extend(det.feed(i as u64 + 1, l));
    }
    assert_eq!(
        ev.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
        ["death.opened", "death.closed"]
    );
    assert_eq!(ev[1].report.status, "unconfirmed");
    assert!(det.flush().is_empty());
}

#[test]
fn a_truncated_final_line_is_ignored() {
    let all = lines();
    let n = line_no(&all, "<FatalCollision>");
    let mut cut = all[..n - 1].to_vec();
    cut.push(all[n - 1][..90].to_string());
    assert!(run(&cut).is_empty());
}

#[test]
fn on_foot_death_corpse_alone_opens_and_confirms() {
    let skip = re(r"<FatalCollision>|ClearDriver|<\[ActorState\] Dead>");
    let all: Vec<String> = lines().into_iter().filter(|l| !skip.is_match(l)).collect();
    let reports = closed(&run(&all));
    assert_eq!(reports.len(), 1);
    let r = &reports[0];
    assert_eq!(r.status, "confirmed");
    assert_eq!(r.cause, "unknown");
    assert_eq!(r.items.len(), 45);
    assert_eq!(r.incap_source.as_deref(), Some("preceding-notice"));
    assert!(r.modifiers.contains(&"ttd_expired".to_string()));
    assert!(r.summary.contains("cause not identifiable from log"));
}

#[test]
fn a_corpse_loot_burst_is_not_a_death() {
    let skip =
        re(r"<FatalCollision>|ClearDriver|<\[ActorState\] Dead>|body_01_noMagicPocket_\d+ - Class");
    let all: Vec<String> = lines().into_iter().filter(|l| !skip.is_match(l)).collect();
    assert!(run(&all).is_empty());
}

#[test]
fn same_death_keeps_one_id_when_the_tail_joined_late() {
    let all = lines();
    let full = &closed(&run(&all))[0];
    let late = &closed(&run_with(
        &all[line_no(&all, "<FatalCollision>")..],
        DetectorOpts {
            handle: Some(HANDLE.into()),
            ..Default::default()
        },
    ))[0];
    assert_eq!(late.status, "confirmed");
    assert_eq!(late.id, full.id);
    assert_eq!(late.player, HANDLE, "falls back to the supplied handle");
}

#[test]
fn someone_else_ejected_from_a_wreck_opens_nothing() {
    let all = lines();
    let other = all[line_no(&all, r"<\[ActorState\] Dead>") - 1].replace(
        "Actor 'TestPilot' [900000000001]",
        "Actor 'OtherPilot' [900000009999]",
    );
    let mut feed = all[..line_no(&all, "<FatalCollision>") - 1].to_vec();
    feed.push(other);
    assert!(run(&feed).is_empty());
}

#[test]
fn old_build_kill_line_naming_me_is_trigger_and_confirmation() {
    let feed: Vec<String> = [
        "<2025-09-01T09:59:00.000Z> [Notice] <Legacy login response> [CIG-net] User Login Success - Handle[TestPilot] - Time[1] [Team_GameServices][Login]",
        "<2025-09-01T10:00:00.000Z> [Notice] <Actor Death> CActor::Kill: 'SomeoneElse' [5] in zone 'Zone_1' killed by 'TestPilot' [1] using 'gun_1' [Class Rifle] with damage type 'Bullet' from direction x: 0.1, y: 0.2, z: 0.3 [Team_ActorTech][Actor]",
        "<2025-09-01T10:05:00.000Z> [Notice] <Actor Death> CActor::Kill: 'TestPilot' [1] in zone 'Zone_2' killed by 'OtherPilot' [2] using 'gun_2' [Class Sniper] with damage type 'Bullet' from direction x: 0.1, y: 0.2, z: 0.3 [Team_ActorTech][Actor]",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let events = run(&feed);
    assert_eq!(
        kinds(&events),
        ["death.opened", "death.confirmed", "death.closed"]
    );
    let r = &closed(&events)[0];
    assert_eq!(r.status, "confirmed");
    assert_eq!(r.cause, "killed_by_player");
    assert_eq!(r.killer.as_deref(), Some("OtherPilot"));
    assert_eq!(r.weapon_class.as_deref(), Some("Sniper"));
    assert_eq!(r.zone.as_deref(), Some("Zone_2"));
    assert!(r
        .summary
        .starts_with("Killed by OtherPilot with Sniper (Bullet) in Zone_2"));
}

#[test]
fn a_new_game_session_resets_identity_and_closes_the_incident() {
    let all = lines();
    let mut feed: Vec<String> = all[..line_no(&all, "<FatalCollision>")].to_vec();
    feed.push(r#"<2026-09-29T10:00:00.000Z> BackupNameAttachment=" Build(12660092) 28 Sep 26 (10 00 00)"  -- used by backup system"#.into());
    feed.push("<2026-09-29T10:00:00.000Z> Log started on Tue Sep 29 10:00:00 2026".into());
    let mut det = DeathDetector::new(DetectorOpts::default());
    let mut ev = Vec::new();
    for (i, l) in feed.iter().enumerate() {
        ev.extend(det.feed(i as u64 + 1, l));
    }
    assert_eq!(
        ev.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
        ["death.opened", "death.closed"]
    );
    assert_eq!(det.identity().0, None);
}

#[test]
fn a_confirmed_death_without_respawn_closes_after_ten_minutes() {
    let all = lines();
    let mut feed: Vec<String> = all[..line_no(&all, "<Bind Change Layout Player>") - 1].to_vec();
    feed.push("<2026-09-28T00:58:00.000Z> [Notice] <Something> five minutes on".into());
    let mut det = DeathDetector::new(DetectorOpts::default());
    let mut ev = Vec::new();
    for (i, l) in feed.iter().enumerate() {
        ev.extend(det.feed(i as u64 + 1, l));
    }
    assert_eq!(
        ev.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
        ["death.opened", "death.confirmed"]
    );
    ev.extend(det.feed(
        9999,
        "<2026-09-28T01:03:00.000Z> [Notice] <Something> ten minutes on",
    ));
    assert_eq!(ev[2].kind, EventKind::Closed);
    assert_eq!(ev[2].report.status, "confirmed");
    assert_eq!(ev[2].report.closed_by.as_deref(), Some("timeout"));
    assert_eq!(ev[2].report.respawned_at, None);
}

#[test]
fn a_downed_notice_during_the_respawn_wait_belongs_to_the_next_death() {
    let all = lines();
    let mut feed: Vec<String> = all[..line_no(&all, "<Bind Change Layout Player>") - 1].to_vec();
    feed.push(
        all[line_no(&all, r#"Added notification "Incapacitated:"#) - 1]
            .replace("00:52:18.252Z", "00:58:00.000Z"),
    );
    let body = re(r"noMagicPocket_\d+");
    for l in all
        .iter()
        .filter(|l| l.contains("PopulateItemPortForItemRecoveryEntitlement"))
    {
        let l = l.replace("00:52:47.810Z", "00:58:30.000Z");
        feed.push(body.replace(&l, "noMagicPocket_900000009999").into_owned());
    }
    let reports = closed(&run(&feed));
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].closed_by.as_deref(), Some("superseded"));
    assert_eq!(
        reports[0].incapacitated_at.as_deref(),
        Some("2026-09-28T00:52:18.252Z")
    );
    assert_ne!(
        reports[1].id, reports[0].id,
        "a different body id is a different death"
    );
    assert_eq!(reports[1].cause, "unknown");
    assert_eq!(
        reports[1].incapacitated_at.as_deref(),
        Some("2026-09-28T00:58:00.000Z")
    );
    assert_eq!(reports[1].incap_source.as_deref(), Some("preceding-notice"));
    assert!(reports[1].modifiers.contains(&"ttd_expired".to_string()));
}

#[test]
fn ejected_from_a_destroyed_ship_without_collision_is_not_a_collision() {
    let skip = re("<FatalCollision>");
    let no_collision: Vec<String> = lines().into_iter().filter(|l| !skip.is_match(l)).collect();
    let r = &closed(&run(&no_collision))[0];
    assert_eq!(r.status, "confirmed");
    assert_eq!(r.cause, "vehicle_destroyed_unknown");
    assert_eq!(
        r.was_pilot,
        Some(true),
        "released this ship's controls right before"
    );
    assert_eq!(r.impact_speed, None);
    assert_eq!(r.collider, None);
    assert!(r.summary.starts_with("Ejected from destroyed Anvil Asgard on Pyro IV \u{2014} what destroyed it is not in the log"));
    assert!(!re("(?i)hit|crash|passenger").is_match(&r.summary));
    let no_seat: Vec<String> = no_collision
        .into_iter()
        .filter(|l| !l.contains("ClearDriver"))
        .collect();
    assert_eq!(closed(&run(&no_seat))[0].was_pilot, None);
}

#[test]
fn evidence_and_items_are_capped_and_marked_truncated() {
    let all = lines();
    let collision = all[line_no(&all, "<FatalCollision>") - 1].clone();
    let body = all[line_no(&all, "Item 'body_01_noMagicPocket") - 1].clone();
    let many = vec![collision; 500];
    let r = &closed(&run(&many))[0];
    assert_eq!(r.evidence.len(), 400);
    assert!(r.truncated);
    let burst = vec![body; 701];
    let r = &closed(&run(&burst))[0];
    assert_eq!(r.items.len(), 600);
    assert!(r.truncated);
    assert!(
        !closed(&run(&all))[0].truncated,
        "the real fixture is not truncated"
    );
}

#[test]
fn a_trigger_without_timestamp_closes_after_5000_lines() {
    let all = lines();
    let bare = re(r"^<[^>]*>\s*")
        .replace(&all[line_no(&all, "<FatalCollision>") - 1], "")
        .into_owned();
    assert!(!bare.starts_with('<'));
    let mut det = DeathDetector::new(DetectorOpts::default());
    let mut ev = det.feed(1, &bare);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, EventKind::Opened);
    for i in 2..=5001 {
        ev.extend(det.feed(i, "filler line without a clock"));
    }
    assert_eq!(ev.len(), 1, "not closed within 5000 lines");
    ev.extend(det.feed(5002, "filler line without a clock"));
    let last = ev.last().unwrap();
    assert_eq!(last.kind, EventKind::Closed);
    assert_eq!(last.report.status, "unconfirmed");
    assert!(det.flush().is_empty());
}

// ---------------------------------------------------------------- report

#[test]
fn item_category_maps_ports() {
    let cases = [
        ("Armor_Torso", "armor"),
        ("Armor_Undersuit", "armor"),
        ("wep_stocked_2", "weapon"),
        ("magazine_attach_1", "magazine"),
        ("optics_attach", "attachment"),
        ("barrel_attach", "attachment"),
        ("underbarrel_attach", "attachment"),
        ("module_attach", "attachment"),
        ("grenade_attach_2", "grenade"),
        ("medPen_attach_1", "medical"),
        ("oxyPen_attach_1", "medical"),
        ("utility_attach_1", "utility"),
        ("backpack", "backpack"),
        ("Body_ItemPort", "character"),
        ("helmet_visor", "character"),
        ("mobiglas_attach", "character"),
        ("something_else", "other"),
    ];
    for (p, c) in cases {
        assert_eq!(item_category(p), c, "{p}");
    }
}

#[test]
fn display_names_fall_back_to_the_raw_class() {
    assert_eq!(
        vehicle_display_name(Some("ANVL_Asgard_900000000002")).as_deref(),
        Some("Anvil Asgard")
    );
    assert_eq!(
        vehicle_display_name(Some("DRAK_Corsair_123456789")).as_deref(),
        Some("Drake Corsair")
    );
    assert_eq!(
        vehicle_display_name(Some("ZZZZ_Mystery_123456789")).as_deref(),
        Some("ZZZZ_Mystery")
    );
    assert_eq!(vehicle_display_name(None), None);
    assert_eq!(zone_display_name(Some("pyro4")).as_deref(), Some("Pyro IV"));
    assert_eq!(
        zone_display_name(Some("OOC_Stanton_2b_Daymar")).as_deref(),
        Some("Daymar")
    );
    assert_eq!(
        zone_display_name(Some("SomeUnknownZone_12")).as_deref(),
        Some("SomeUnknownZone_12")
    );
}

fn collision(pilot: bool) -> CollisionAt {
    CollisionAt {
        at: None,
        line: 1,
        c: Collision {
            vehicle: String::new(),
            part: String::new(),
            pos: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            zone: String::new(),
            player_pilot: pilot,
            hit_entity: String::new(),
            distance: 0.0,
            rel_vel: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            speed: 0.0,
            collider_id: 0.0,
            collider_name: String::new(),
            collider_entity: String::new(),
            frame_ms: 0.0,
        },
    }
}

fn kill(victim: &str, killer: &str, dt: Option<&str>) -> Option<KillAt> {
    Some(KillAt {
        k: KillFields {
            victim: Some(victim.into()),
            killer: Some(killer.into()),
            damage_type: dt.map(str::to_string),
            ..Default::default()
        },
        ..Default::default()
    })
}

#[test]
fn classify_cause_first_matching_rule_wins() {
    let dead = || Some(ActorDeadAt::default());
    let c = |i: Incident, p: Option<&str>| classify_cause(&i, p);
    assert_eq!(
        c(
            Incident {
                collision: Some(collision(true)),
                actor_dead: dead(),
                ..Default::default()
            },
            None
        ),
        "vehicle_collision_pilot"
    );
    assert_eq!(
        c(
            Incident {
                collision: Some(collision(false)),
                actor_dead: dead(),
                ..Default::default()
            },
            None
        ),
        "vehicle_collision_passenger"
    );
    assert_eq!(
        c(
            Incident {
                actor_dead: dead(),
                ..Default::default()
            },
            None
        ),
        "vehicle_destroyed_unknown"
    );
    assert_eq!(
        c(
            Incident {
                actor_dead: dead(),
                kill: kill("Me", "OtherPilot", None),
                ..Default::default()
            },
            None
        ),
        "killed_by_player"
    );
    let vd = |causer: &str| {
        Some(VehicleDestroyedAt {
            v: VehicleDestroyedFields {
                causer: Some(causer.into()),
                ..Default::default()
            },
            ..Default::default()
        })
    };
    assert_eq!(
        c(
            Incident {
                vehicle_destroyed: vd("Raider"),
                ..Default::default()
            },
            Some("Me")
        ),
        "vehicle_destroyed_combat"
    );
    assert_eq!(
        c(
            Incident {
                vehicle_destroyed: vd("unknown"),
                ..Default::default()
            },
            Some("Me")
        ),
        "unknown"
    );
    assert_eq!(
        c(
            Incident {
                kill: kill("Me", "Me", Some("Suicide")),
                ..Default::default()
            },
            None
        ),
        "suicide"
    );
    assert_eq!(
        c(
            Incident {
                kill: kill("Me", "unknown", Some("Suffocation")),
                ..Default::default()
            },
            None
        ),
        "environmental"
    );
    assert_eq!(
        c(
            Incident {
                kill: kill("Me", "PU_Human_Enemy_GroundCombat_NPC_1", Some("Bullet")),
                ..Default::default()
            },
            None
        ),
        "killed_by_npc"
    );
    assert_eq!(
        c(
            Incident {
                kill: kill("Me", "OtherPilot", Some("Bullet")),
                ..Default::default()
            },
            None
        ),
        "killed_by_player"
    );
    assert_eq!(
        c(
            Incident {
                confirmed_at: Some("2026-01-01T00:00:00.000Z".into()),
                ..Default::default()
            },
            None
        ),
        "unknown"
    );
}

#[test]
fn a_lag_spike_frame_time_adds_the_modifier() {
    let inc = Incident {
        status: IncidentStatus::Confirmed,
        trigger_at: Some("2026-09-28T00:52:17.679Z".into()),
        confirmed_at: Some("2026-09-28T00:52:20.000Z".into()),
        collision: Some(CollisionAt {
            at: Some("2026-09-28T00:52:17.679Z".into()),
            line: 1,
            c: Collision {
                vehicle: VEHICLE.into(),
                part: "Nose".into(),
                zone: "pyro4".into(),
                player_pilot: true,
                hit_entity: "RSI_Aurora_900000000009".into(),
                pos: Vec3 {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                },
                distance: 3.0,
                rel_vel: Vec3 {
                    x: 3.0,
                    y: 4.0,
                    z: 0.0,
                },
                speed: 5.0,
                collider_id: 12.0,
                collider_name: "hull".into(),
                collider_entity: "RSI_Aurora_900000000009".into(),
                frame_ms: 250.0,
            },
        }),
        ..Default::default()
    };
    let r = build_report(&inc, &ReportMeta::default());
    assert_eq!(r.modifiers, ["possible_lag_spike"]);
    assert_eq!(r.collider.as_deref(), Some("RSI_Aurora_900000000009"));
    assert_eq!(r.summary, "Crashed Anvil Asgard nose-first into RSI_Aurora_900000000009 on Pyro IV at 5.0 m/s (18 km/h)");
}

#[test]
fn group_items_tallies_lost_gear_and_keeps_character_bound_apart() {
    let it = |c: &str, cat: &str, kept: bool| ReportItem {
        item_class: c.into(),
        port: String::new(),
        class_guid: None,
        category: cat.into(),
        kept,
    };
    let groups = group_items(&[
        it("mag_a", "magazine", false),
        it("mag_a", "magazine", false),
        it("core_a", "armor", false),
        it("hair_02", "character", true),
    ]);
    assert_eq!(
        groups
            .iter()
            .map(|g| g.category.as_str())
            .collect::<Vec<_>>(),
        ["armor", "magazine", "character-bound"]
    );
    assert_eq!(groups[1].items, [("mag_a".to_string(), 2)]);
    assert!(groups[2].kept);
    assert!(group_items(&[]).is_empty());
}

#[test]
fn report_carries_truncated_flag() {
    let base = Incident {
        trigger_at: Some("2026-01-01T00:00:00.000Z".into()),
        ..Default::default()
    };
    assert!(!build_report(&base, &ReportMeta::default()).truncated);
    let t = Incident {
        truncated: true,
        ..base
    };
    assert!(build_report(&t, &ReportMeta::default()).truncated);
}

#[test]
fn to_markdown_renders_headline_cause_timeline_and_gear() {
    let r = &closed(&run(&lines()))[0];
    let md = to_markdown(r);
    assert!(md.starts_with("# Death report \u{2014} confirmed"));
    assert!(md.contains(
        "**Crashed Anvil Asgard tail-first into terrain on Pyro IV at 17.8 m/s (64 km/h)"
    ));
    assert!(md.contains("- Cause: vehicle_collision_pilot \u{b7} modifiers: ttd_expired"));
    assert!(md.contains("- Frame time: 25.2 ms (normal \u{2014} no lag spike)"));
    assert!(
        md.contains("`00:52:17.679` **trigger** \u{2014} FatalCollision \u{2014} Tail, zone pyro4")
    );
    assert!(md.contains("## Gear left on corpse (38)"));
    assert!(md.contains("**Character-bound, not lost (7):**"));
    assert!(md.contains("not officer-validated"));
}

// ---------------------------------------------------------------- store

fn stub(id: char, status: &str, at: &str, cause: &str, evidence: usize) -> Report {
    let mut r = build_report(
        &Incident {
            trigger_at: Some(at.into()),
            ..Default::default()
        },
        &ReportMeta::default(),
    );
    r.id = id.to_string().repeat(32);
    r.status = status.into();
    r.cause = cause.into();
    r.evidence = vec![Default::default(); evidence];
    r
}

#[test]
fn store_upsert_is_idempotent_keeps_the_richer_copy_and_lists_newest_first() {
    let mut s = DeathStore::memory();
    let mut a = stub('a', "confirmed", "2026-01-01T00:00:00.000Z", "unknown", 1);
    a.confirmed_at = a.trigger_at.take();
    let b = stub(
        'b',
        "unconfirmed",
        "2026-02-01T00:00:00.000Z",
        "vehicle_collision_pilot",
        1,
    );
    assert_eq!(s.upsert(a.clone()), Upsert::Created);
    assert_eq!(s.upsert(b.clone()), Upsert::Created);
    assert_eq!(s.upsert(a.clone()), Upsert::Skipped);
    let mut richer = a.clone();
    richer.evidence = vec![Default::default(); 3];
    assert_eq!(s.upsert(richer), Upsert::Updated);
    let mut poorer = a.clone();
    poorer.evidence.clear();
    assert_eq!(
        s.upsert(poorer),
        Upsert::Skipped,
        "a poorer copy never overwrites"
    );
    let mut no_id = a.clone();
    no_id.id.clear();
    assert_eq!(s.upsert(no_id), Upsert::Skipped, "no id, no record");
    let (total, rows) = s.list(&Query::default());
    assert_eq!(total, 2);
    assert_eq!(
        rows.iter().map(|r| &r.id[..1]).collect::<Vec<_>>(),
        ["b", "a"]
    );
    assert_eq!(
        s.list(&Query {
            status: Some("confirmed".into()),
            ..Default::default()
        })
        .0,
        1
    );
    assert_eq!(
        s.list(&Query {
            cause: Some("vehicle_collision_pilot".into()),
            ..Default::default()
        })
        .1[0]
            .id,
        b.id
    );
    assert_eq!(
        s.list(&Query {
            limit: Some(1),
            offset: Some(1),
            ..Default::default()
        })
        .1[0]
            .id,
        a.id
    );
    assert!(s.remove(&a.id));
    assert!(!s.remove(&a.id));
    assert!(s.get(&a.id).is_none());
}

#[test]
fn store_round_trips_through_its_file_and_a_second_scan_adds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let report = closed(&run(&lines())).remove(0);
    let mut s = DeathStore::open(dir.path());
    assert!(!s.on_disk());
    assert_eq!(s.upsert_saved(report.clone()), Upsert::Created);
    assert!(s.on_disk());
    let mut loaded = DeathStore::open(dir.path());
    assert_eq!(loaded.reports.len(), 1);
    assert_eq!(
        loaded.reports[0], report,
        "JSON round trip keeps every field"
    );
    assert_eq!(loaded.upsert_saved(report.clone()), Upsert::Skipped);
    assert!(loaded.remove_saved(&report.id));
    assert!(
        DeathStore::open(dir.path()).reports.is_empty(),
        "removal is durable"
    );
    // A broken line (crash mid-append) is skipped, not fatal.
    std::fs::write(
        dir.path().join("death-reports.jsonl"),
        "{\"op\":\"put\",\"rep",
    )
    .unwrap();
    assert!(DeathStore::open(dir.path()).reports.is_empty());
}

/// Report number `n`, `n` seconds into 2026.
fn numbered(n: usize, evidence: usize) -> Report {
    let at = format!(
        "2026-01-{:02}T{:02}:{:02}:{:02}.000Z",
        1 + n / 86_400,
        n / 3600 % 24,
        n / 60 % 60,
        n % 60
    );
    let mut r = stub('x', "unconfirmed", &at, "unknown", evidence);
    r.id = format!("{n:032x}");
    r
}

#[test]
fn store_journal_stays_bounded_and_reloads_the_newest() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = DeathStore::open(dir.path());
    // A long first scan: many deaths, each written again when richer.
    for n in 0..3 * MAX_REPORTS {
        s.upsert_saved(numbered(n, 1));
        s.upsert_saved(numbered(n, 2));
    }
    let file = dir.path().join("death-reports.jsonl");
    let lines = std::fs::read_to_string(&file).unwrap().lines().count();
    assert!(lines <= COMPACT_LINES, "journal has {lines} lines");
    assert_eq!(s.reports.len(), MAX_REPORTS);
    let loaded = DeathStore::open(dir.path());
    assert_eq!(
        loaded.reports, s.reports,
        "the newest reports, oldest first"
    );
    assert_eq!(loaded.reports[0].id, format!("{:032x}", 2 * MAX_REPORTS));
    assert!(loaded.reports.iter().all(|r| r.evidence.len() == 2));
}

#[test]
fn store_open_replays_puts_updates_and_removes_like_upserts() {
    let dir = tempfile::tempdir().unwrap();
    let mut entries: Vec<Entry> = Vec::new();
    let mut expected = DeathStore::memory();
    let put = |r: Report, entries: &mut Vec<Entry>, expected: &mut DeathStore| {
        expected.upsert(r.clone());
        entries.push(Entry::Put {
            report: Box::new(r),
        });
    };
    // Out of time order, with richer and poorer copies, equal times and removals.
    for n in [5usize, 1, 9, 3, 7] {
        put(numbered(n, 1), &mut entries, &mut expected);
    }
    put(numbered(3, 4), &mut entries, &mut expected);
    put(numbered(3, 0), &mut entries, &mut expected);
    let mut twin = numbered(9, 1);
    twin.id = "f".repeat(32);
    put(twin, &mut entries, &mut expected);
    expected.remove(&format!("{:032x}", 7));
    entries.push(Entry::Remove {
        id: format!("{:032x}", 7),
    });
    let mut no_id = numbered(2, 1);
    no_id.id.clear();
    put(no_id, &mut entries, &mut expected);
    let body: String = entries
        .iter()
        .map(|e| serde_json::to_string(e).unwrap() + "\n")
        .collect();
    std::fs::write(dir.path().join("death-reports.jsonl"), body).unwrap();
    let loaded = DeathStore::open(dir.path());
    assert_eq!(loaded.reports, expected.reports);
    // Compacted on load: one line per report.
    let lines = std::fs::read_to_string(dir.path().join("death-reports.jsonl"))
        .unwrap()
        .lines()
        .count();
    assert_eq!(lines, expected.reports.len());
}

#[test]
fn the_fixture_itself_carries_no_real_identifiers() {
    let text = std::fs::read_to_string(fixture_path()).unwrap();
    let ids = re(r"\d{9,}");
    for m in ids.find_iter(&text) {
        let s = m.as_str();
        let b = text.as_bytes();
        let before = m.start().checked_sub(1).map(|i| b[i]);
        let after = b.get(m.end()).copied();
        let bound =
            |c: Option<u8>| c.is_none_or(|c| !(c.is_ascii_hexdigit() || c == b'.' || c == b'-'));
        if bound(before) && bound(after) {
            assert!(
                s.starts_with('9') || s.bytes().all(|c| c == b'0'),
                "unscrubbed id {s}"
            );
        }
    }
    for ip in re(r"\b\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}\b").find_iter(&text) {
        assert_eq!(ip.as_str(), "203.0.113.10");
    }
}

/// `<Vehicle Destroyed>` (the current line, verified on 4.10): shape from
/// real lines, placeholder ids and names.
fn ship_lost(ts: &str, reason: &str, killer: &str) -> String {
    format!("<{ts}> [Notice] <Vehicle Destroyed> Vehicle 'RSI_Aurora_Mk2_900000000301' [900000000301] class 'RSI_Aurora_Mk2' (owner player [{GEID}], driver [0]) destroyed: reason [{reason}] level [0] -> [2] flags [4066] killer '{killer}' [900000000302] authority [0] [Team_CGP4][Vehicle]")
}

fn login_and(lines: &[String]) -> Vec<String> {
    let all = self::lines();
    let mut v = vec![all[6].clone()];
    v.extend(lines.iter().cloned());
    v
}

#[test]
fn the_current_vehicle_destroyed_line_is_a_vehicle_destruction_signal() {
    let s = match_signal(
        &ship_lost("2026-11-13T04:22:29.395Z", "Combat", "TestRaider"),
        None,
    )
    .unwrap();
    let Kind::VehicleDestruction(v) = s.kind else {
        panic!()
    };
    assert!(v.current);
    assert_eq!(v.owner_id.as_deref(), Some(GEID));
    assert_eq!(v.reason.as_deref(), Some("Combat"));
    assert_eq!(v.causer.as_deref(), Some("TestRaider"));
    assert_eq!(v.zone, None);
    assert_eq!(v.to_level, 2.0);
}

#[test]
fn my_ship_lost_without_a_death_opens_no_incident() {
    let l = login_and(&[ship_lost(
        "2026-09-28T00:52:20.000Z",
        "Combat",
        "TestRaider",
    )]);
    assert!(run(&l).is_empty());
}

#[test]
fn my_ship_lost_just_before_my_corpse_joins_that_death() {
    let all = lines();
    let corpse = all[197].clone();
    let l = login_and(&[
        ship_lost("2026-09-28T00:52:20.000Z", "Combat", "TestRaider"),
        corpse.clone(),
    ]);
    let ev = run(&l);
    let r = closed(&ev);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].cause, "vehicle_destroyed_combat");
    // Self-destruct names the ship as killer: not combat.
    let l = login_and(&[
        ship_lost(
            "2026-09-28T00:52:20.000Z",
            "SelfDestruct",
            "RSI_Aurora_Mk2_900000000301",
        ),
        corpse.clone(),
    ]);
    assert_ne!(closed(&run(&l))[0].cause, "vehicle_destroyed_combat");
    // Too long before the corpse: not part of it.
    let l = login_and(&[
        ship_lost("2026-09-28T00:40:00.000Z", "Combat", "TestRaider"),
        corpse,
    ]);
    assert_ne!(closed(&run(&l))[0].cause, "vehicle_destroyed_combat");
}
