//! Port of `tests/unit/shardTracker.test.js` (feat/shard-capture). Line
//! shapes use the JS test's placeholders: TEST-NET addresses (RFC 5737),
//! a placeholder handle and placeholder ids; no real log data.

use gc_insights::shards::signals::{match_signal, parse_shard_id, Kind, ShardId};
use gc_insights::shards::store::ShardStore;
use gc_insights::shards::tracker::{Endpoint, Handoff, Join, ShardEvent, ShardTracker, Stamp};

const BUILD: &str = r#"<2026-09-28T06:35:10.000Z> BackupNameAttachment=" Build(12660092) 27 Sep 26 (16 21 45)"  -- used by backup system"#;
const LOGIN: &str = "<2026-09-28T06:35:12.000Z> [Notice] <Legacy login response> [CIG-net] User Login Success - Handle[TestPilot] - Time[900000001] [Team_GameServices][Login]";
const CHANGE_START: &str = "<2026-09-28T06:35:20.617Z> [Notice] <Change Server Start> IsShardPersisted[1] IsServer[0] IsMultiplayer[0] [Team_Network][Network][Loading]";
const SEED: &str = "<2026-09-28T06:35:20.730Z> [Notice] <ShardSeeding Success> ShardId[local_shard], ShardName[], ShardStatus[3], MegaMap[MegaMap.Frontend], GameMode[SC_Frontend] [Team_OnlineTech][EntityGraph][Seeding][Services]";
const JOIN: &str = "<2026-09-28T06:35:38.985Z> [Notice] <Join PU> address[203.0.113.10] port[64348] shard[pub_use1b_12660092_010] locationId[-5551234] [Team_GameServices][GIM][Matchmaking]";
const REP1: &str = r#"<2026-09-28T06:35:39.008Z> [Notice] <ContextEstablisher Model Change State> The Model is changing state meaning views must update their model state. oldState=0 newState=0 localState=0 remoteState=0 modelState=0 ViewName="Replicant 203.0.113.10:64348" connection={3, 0} node_id=00000000-0000-0000-0000-000000000001 playerGEID=900000000001 sessionId="00000000000000000000000000000000" [Team_Network][Network][Replication]"#;
const LOCAL_REP: &str = r#"<2026-09-28T06:35:39.100Z> [Notice] <ContextEstablisher Model Change State> The Model is changing state. ViewName="Replicant <local>:16" connection={1, 0} node_id=00000000-0000-0000-0000-000000000001 [Team_Network][Network][Replication]"#;
const KIOSK: &str = "<2026-09-28T07:03:29.500Z> [Notice] <RequestLocationInventory> Player[TestPilot] requested inventory for Location[RR_P5_L2] [Inventory]";
const QT: &str = "<2026-09-28T07:30:46.223Z> [Notice] <Player Selected Quantum Target - Local> [ItemNavigation][CL][41552] | NOT AUTH | ANVL_Asgard_900000000002[900000000002]|CSCItemNavigation::OnPlayerSelectedQuantumTarget|Player has selected point NavPoint_Dynamic_900000000003 as their destination, routing locally [Team_CGP4][QuantumTravel]";
const ROUTE: &str = "<2026-09-28T07:30:46.223Z> [Notice] <Calculate Route> [ItemNavigation][CL][41552] | NOT AUTH | ANVL_Asgard_900000000002[900000000002]|CSCItemNavigation::CalculateRoute|Projected Start Location is Gaslight for route to destination NavPoint_Dynamic_900000000003 [Team_CGP4][QuantumTravel]";
const REP2: &str = r#"<2026-09-28T08:43:26.144Z> [Notice] <Recv Bind Batch End Player> Bind Batch End enabled player in batch 7806 ViewName="Replicant 203.0.113.20:64295" connection={3, 0} node_id=00000000-0000-0000-0000-000000000001 playerGEID=900000000001 sessionId="00000000000000000000000000000000"  entityId=900000000001, className="Player" [Team_Network][Network][Replication]"#;
const AUTHORITY: &str = "<2026-09-28T08:43:27.000Z> [Notice] <ActorAction_ResetActionState> Resetting action state due to time inconsistency or non-contiguous data. Player: TestPilot [900000000001], Reason: Lost authority, Frame start time: 900000001, Other time 0: 0, Other time 1: 0. [Team_ActorFeatures][Actor]";
const UI_AUTHORITY: &str = "<2026-09-28T08:43:27.100Z> [Notice] <ActorAction_ResetActionState> Resetting action state due to time inconsistency or non-contiguous data. Player: ui_entity_0000 (comms_user) [9467], Reason: Lost authority, Frame start time: 900000001, Other time 0: 0, Other time 1: 0. [Team_ActorFeatures][Actor]";
const CHANGE_END: &str = "<2026-09-28T08:50:00.000Z> [Notice] <Change Server End> IsShardPersisted[0] IsServer[1] IsMultiplayer[1] IsOnline[1] IsPersistedInEnvironment[1] IsPersistedInGameMode[0] [Team_Network][Network][Loading]";

const SHARD: &str = "pub_use1b_12660092_010";

fn feed_all(t: &mut ShardTracker, lines: &[&str]) -> Vec<ShardEvent> {
    lines.iter().flat_map(|l| t.feed(l)).collect()
}

fn kinds(ev: &[ShardEvent]) -> Vec<&'static str> {
    ev.iter().map(ShardEvent::kind).collect()
}

fn ep(address: &str, port: i64, since: Option<&str>) -> Endpoint {
    Endpoint {
        address: address.into(),
        port,
        since: since.map(Into::into),
    }
}

fn kind(line: &str) -> Kind {
    match_signal(line).expect("signal").kind
}

#[test]
fn parse_shard_id_reads_the_grammar_never_guesses() {
    assert_eq!(
        parse_shard_id(SHARD),
        Some(ShardId {
            id: SHARD.into(),
            env: Some("pub".into()),
            region: Some("use1b".into()),
            build: Some("12660092".into()),
            index: Some("010".into()),
        })
    );
    assert_eq!(
        parse_shard_id("local_shard"),
        Some(ShardId {
            id: "local_shard".into(),
            env: None,
            region: None,
            build: None,
            index: None,
        })
    );
    assert_eq!(parse_shard_id("a/b"), None);
    assert_eq!(parse_shard_id(""), None);
}

#[test]
fn every_signature_matches_its_line_and_ignores_near_misses() {
    match kind(JOIN) {
        Kind::JoinPu {
            port,
            shard,
            address,
            ..
        } => {
            assert_eq!(port, 64348);
            assert_eq!(shard.region.as_deref(), Some("use1b"));
            assert_eq!(address, "203.0.113.10");
        }
        k => panic!("{k:?}"),
    }
    assert_eq!(kind(JOIN).signal(), "join_pu");
    assert_eq!(
        kind(REP1),
        Kind::Replicant {
            address: "203.0.113.10".into(),
            port: 64348
        }
    );
    assert_eq!(
        match_signal(LOCAL_REP),
        None,
        "the <local> replicant is not an endpoint"
    );
    assert_eq!(kind(AUTHORITY).signal(), "lost_authority");
    assert!(matches!(kind(CHANGE_START), Kind::ChangeServer { ref phase, .. } if phase == "start"));
    assert!(matches!(
        kind(CHANGE_END),
        Kind::ChangeServer { server: true, .. }
    ));
    assert_eq!(
        kind(SEED),
        Kind::ShardSeed {
            shard_id: "local_shard".into()
        }
    );
    assert_eq!(
        kind(KIOSK),
        Kind::PlaceLocation {
            place: "RR_P5_L2".into()
        }
    );
    assert_eq!(
        kind(QT),
        Kind::PlaceQuantum {
            place: "NavPoint_Dynamic_900000000003".into()
        }
    );
    assert!(matches!(kind(ROUTE), Kind::PlaceRoute { ref place, .. } if place == "Gaslight"));
    assert_eq!(
        match_signal(&AUTHORITY.replace("Lost authority", "Lost control")),
        None
    );
    assert_eq!(
        match_signal("<2026-09-28T06:35:38.985Z> [Notice] <Join PU> something else entirely"),
        None
    );
    assert_eq!(kind(BUILD).signal(), "session_build");
    assert_eq!(kind(LOGIN).signal(), "login_handle");
}

#[test]
fn tracker_join_handoff_authority_and_ui_entities_ignored() {
    let mut t = ShardTracker::new(Some("Game.log".into()));
    let ev = feed_all(
        &mut t,
        &[
            BUILD,
            LOGIN,
            CHANGE_START,
            SEED,
            JOIN,
            REP1,
            LOCAL_REP,
            KIOSK,
            QT,
            ROUTE,
            REP2,
            AUTHORITY,
            UI_AUTHORITY,
            CHANGE_END,
        ],
    );
    assert_eq!(
        kinds(&ev),
        [
            "changeServer",
            "join",
            "handoff",
            "authority",
            "changeServer"
        ]
    );
    let ShardEvent::Join(join) = &ev[1] else {
        panic!()
    };
    assert_eq!(join.stamp.shard_id.as_deref(), Some(SHARD));
    assert_eq!(join.stamp.region.as_deref(), Some("use1b"));
    assert_eq!(join.stamp.build.as_deref(), Some("12660092"));
    assert_eq!(join.address, "203.0.113.10");
    let ShardEvent::Handoff(hand) = &ev[2] else {
        panic!()
    };
    assert_eq!(
        hand.from,
        ep("203.0.113.10", 64348, Some("2026-09-28T06:35:39.008Z"))
    );
    assert_eq!(hand.to, ep("203.0.113.20", 64295, None));
    assert_eq!(
        hand.stamp.place.as_deref(),
        Some("Gaslight"),
        "the latest place wins"
    );
    assert_eq!(hand.stamp.place_kind.as_deref(), Some("route-start"));
    assert_eq!(
        hand.stamp.place_at.as_deref(),
        Some("2026-09-28T07:30:46.223Z")
    );
    assert_eq!(hand.stamp.shard_id.as_deref(), Some(SHARD));
    let ShardEvent::Authority(auth) = &ev[3] else {
        panic!()
    };
    assert_eq!(auth.replicant, Some(ep("203.0.113.20", 64295, None)));
    assert_eq!(auth.stamp.place.as_deref(), Some("Gaslight"));
    assert_eq!(
        t.current().shard.as_ref().map(|s| s.id.as_str()),
        Some(SHARD)
    );

    // Nothing identifying reaches the stored records.
    let mut s = ShardStore::memory();
    for e in &ev {
        s.add_event(e);
    }
    let json = format!(
        "{}{}{}",
        serde_json::to_string(&s.joins).unwrap(),
        serde_json::to_string(&s.handoffs).unwrap(),
        serde_json::to_string(&s.authority).unwrap()
    );
    for bad in ["TestPilot", "900000000001", "sessionId", "node_id"] {
        assert!(!json.contains(bad), "{bad} leaked: {json}");
    }
}

#[test]
fn tracker_new_log_header_resets_state() {
    let mut t = ShardTracker::new(None);
    feed_all(&mut t, &[BUILD, JOIN, REP1]);
    assert!(t.current().shard.is_some());
    t.feed(BUILD);
    assert!(t.current().shard.is_none());
    assert!(t.current().replicant.is_none());
    // A fresh join after the reset is a join, not a handoff.
    let ev = feed_all(&mut t, &[JOIN, REP1]);
    assert_eq!(kinds(&ev), ["join"]);
}

#[test]
fn store_idempotent_add_summary_and_csv() {
    let mut s = ShardStore::memory();
    let mut t = ShardTracker::new(Some("Game.log".into()));
    let ev = feed_all(&mut t, &[BUILD, JOIN, REP1, KIOSK, REP2, AUTHORITY]);
    for e in &ev {
        assert!(s.add_event(e));
    }
    for e in &ev {
        assert!(!s.add_event(e), "same event again is a no-op");
    }
    let sum = s.summary();
    assert_eq!((sum.joins, sum.handoffs, sum.authority), (1, 1, 1));
    assert_eq!(sum.shards.len(), 1);
    assert_eq!(sum.shards[0].endpoints, 2);
    assert_eq!(sum.regions, vec![("use1b".to_string(), 1)]);
    assert_eq!(sum.handoffs_by_place, vec![("RR_P5_L2".to_string(), 1)]);
    let csv = s.to_csv();
    assert!(csv
        .lines()
        .next()
        .unwrap()
        .starts_with("kind,at,shardId,region"));
    assert_eq!(csv.trim().lines().count(), 4);
    assert!(
        csv.contains(
            "handoff,2026-09-28T08:43:26.144Z,pub_use1b_12660092_010,use1b,12660092,RR_P5_L2,kiosk"
        ),
        "{csv}"
    );
}

#[test]
fn invalid_or_prototype_ids_yield_no_join() {
    for id in [
        "__proto__",
        "constructor",
        "a b",
        &"x".repeat(65),
        "pub.use",
    ] {
        let line = JOIN.replace(SHARD, id);
        assert_eq!(match_signal(&line), None, "{id}");
        let mut t = ShardTracker::new(Some("Game.log".into()));
        assert!(t.feed(&line).is_empty(), "{id}");
    }
}

fn handoff(id: &str, shard: Option<&str>, place: &str, from_port: i64) -> Handoff {
    Handoff {
        id: id.into(),
        at: Some("2026-09-28T06:37:00.000Z".into()),
        from: ep("203.0.113.10", from_port, None),
        to: ep("203.0.113.20", 2, None),
        log_file: None,
        stamp: Stamp {
            shard_id: shard.map(Into::into),
            place: Some(place.into()),
            ..Stamp::default()
        },
    }
}

#[test]
fn prototype_names_cannot_break_summary() {
    let mut s = ShardStore::memory();
    let join = |id: &str, at: &str, shard: &str, region: Option<&str>, port| Join {
        id: id.into(),
        at: Some(at.into()),
        address: "203.0.113.10".into(),
        port,
        location_id: None,
        log_file: None,
        stamp: Stamp {
            shard_id: Some(shard.into()),
            region: region.map(Into::into),
            ..Stamp::default()
        },
    };
    // add_event refuses these ids; a stored file could still hold them, so
    // push them directly as the JS test does.
    assert!(!s.add_event(&ShardEvent::Join(join(
        "j0",
        "2026-09-28T06:35:00.000Z",
        "constructor",
        None,
        1
    ))));
    s.joins.push(join(
        "j1",
        "2026-09-28T06:35:38.985Z",
        "constructor",
        Some("__proto__"),
        1,
    ));
    s.joins
        .push(join("j2", "2026-09-28T06:36:38.985Z", "__proto__", None, 2));
    s.handoffs
        .push(handoff("h1", Some("constructor"), "__proto__", 1));
    let sum = s.summary();
    assert_eq!(sum.shards.len(), 2);
    assert_eq!(sum.handoffs_by_place[0].0, "__proto__");
}

#[test]
fn add_event_drops_invalid_ids_and_nulls_long_places() {
    let mut s = ShardStore::memory();
    let mk = |id: &str, shard: Option<&str>, place: &str| {
        ShardEvent::Handoff(handoff(id, shard, place, 1))
    };
    assert!(!s.add_event(&mk("h1", Some("bad id!"), "Gaslight")));
    assert!(
        s.add_event(&mk("h2", None, "Gaslight")),
        "no shard id is allowed"
    );
    assert!(s.add_event(&mk("h3", Some(SHARD), &"x".repeat(201))));
    assert!(s.add_event(&mk("h4", Some(SHARD), &"x".repeat(200))));
    assert_eq!(s.handoffs.len(), 3);
    assert_eq!(
        s.handoffs
            .iter()
            .filter(|r| r.stamp.place.is_none())
            .count(),
        1
    );
}

#[test]
fn csv_prefixes_formula_text_not_numbers() {
    let mut s = ShardStore::memory();
    let places = ["=1+1", "+SUM(A1)", "-2", "@x", "\tTab", "\rCR", "ok", "a,b"];
    for (i, p) in places.iter().enumerate() {
        s.handoffs
            .push(handoff(&format!("h{i}"), Some(SHARD), p, -5));
    }
    let csv = s.to_csv();
    for p in ["=1+1", "+SUM(A1)", "-2", "@x"] {
        assert!(csv.contains(&format!(",'{p},")), "{p}");
    }
    assert!(
        csv.contains(",\"'\rCR\","),
        "CR-leading cell is prefixed and quoted"
    );
    assert!(csv.contains(",ok,") && csv.contains(",\"a,b\","));
    assert!(
        csv.contains(",203.0.113.10,-5,"),
        "numeric cells are not prefixed"
    );
}

#[test]
fn store_file_round_trip_and_compaction() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = ShardTracker::new(Some("Game.log".into()));
    let ev = feed_all(&mut t, &[BUILD, JOIN, REP1, KIOSK, REP2, AUTHORITY]);
    let mut s = ShardStore::open(dir.path());
    assert!(!s.on_disk());
    for e in &ev {
        s.add_saved(e);
    }
    for e in &ev {
        assert!(!s.add_saved(e));
    }
    assert!(s.on_disk());
    let again = ShardStore::open(dir.path());
    assert_eq!(again.len(), 3);
    assert_eq!(again.to_csv(), s.to_csv());
}
