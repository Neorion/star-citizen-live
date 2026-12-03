//! Whole voice flows through `VoiceSession` with a fake sidecar, mesh and
//! audio (no network, no microphone).

use gc_model::ApiError;
use gc_voice::client::{RequestKind, VoiceError, VoiceRequest};
use gc_voice::session::{
    AudioStart, AudioUse, LocalVoice, MediaFactory, Phase, VoiceCommand, VoiceSession,
    MIC_TEST_TICK_MS, ROSTER_POLL_MS, SIGNAL_DRAIN_MS, SIGNAL_PEER_GRACE_MS,
};
use gc_voice::settings::{TalkMode, VoiceSettings};
use gc_voice::testing::{FakeAudio, FakeMesh, FakeVoiceApi};
use gc_voice::{OpusPacket, PeerLink, RemotePacket, SessionDescription, Signal, ROOM_CAP};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const GROUP: &str = "g-wing";

fn id(c: &str) -> String {
    format!("gv-{}", c.repeat(32))
}

/// A `GroupVoice` answer. `members`: (hex pair, handle, joinedAt, speaking).
fn voice(joined: bool, members: &[(&str, Option<&str>, u64, bool)], settings: Value) -> Value {
    let members: Vec<Value> = members
        .iter()
        .map(|(c, h, at, sp)| {
            json!({"pubkey": format!("02{}", c.repeat(32)), "webrtcPeerId": id(c),
                   "handle": h, "joinedAt": at, "speaking": sp})
        })
        .collect();
    json!({"type": "GroupVoice", "data": {
        "joined": joined,
        "groupId": if joined { json!(GROUP) } else { Value::Null },
        "groupName": if joined { json!("Voice Wing") } else { Value::Null },
        "webrtcPeerId": if joined { json!(id("bb")) } else { Value::Null },
        "joinedAt": if joined { 2_000 } else { 0 },
        "memberCount": members.len(), "cap": 8,
        "members": members, "settings": settings
    }})
}

fn me_only() -> Value {
    voice(true, &[("bb", Some("TestPilot"), 2_000, false)], json!({}))
}

fn room_of_three() -> Value {
    voice(
        true,
        &[
            ("aa", Some("TestPilotTwo"), 1_000, true),
            ("bb", Some("TestPilot"), 2_000, false),
            ("cc", Some("Outlaw-Joe"), 3_000, false),
        ],
        json!({}),
    )
}

struct Rig {
    s: VoiceSession,
    api: FakeVoiceApi,
    mesh: FakeMesh,
    audio: FakeAudio,
    made: Arc<Mutex<Vec<LocalVoice>>>,
}

fn rig() -> Rig {
    let api = FakeVoiceApi::new();
    let mesh = FakeMesh::new();
    let audio = FakeAudio::new();
    let made = Arc::new(Mutex::new(Vec::new()));
    let (m, a, mk) = (mesh.clone(), audio.clone(), Arc::clone(&made));
    let s = VoiceSession::new(
        Box::new(api.clone()),
        MediaFactory::new(
            move |local: &LocalVoice| {
                mk.lock().unwrap().push(local.clone());
                Box::new(m.clone())
            },
            move |_s: &VoiceSettings, _u: AudioUse| Ok(AudioStart::new(Box::new(a.clone()))),
        ),
        VoiceSettings::default(),
    );
    Rig {
        s,
        api,
        mesh,
        audio,
        made,
    }
}

fn join_cmd() -> VoiceCommand {
    VoiceCommand::Join {
        group_id: GROUP.into(),
        pubkey: None,
        handle: None,
    }
}

/// Join at t=0 with the room answering `join`, then the roster `room`.
fn joined_rig(join: Value, room: Value) -> Rig {
    let mut r = rig();
    r.api.push(RequestKind::Join, Ok(join));
    r.api.set_default(RequestKind::Fetch, Ok(room));
    r.s.command(join_cmd());
    r.s.tick(0);
    assert_eq!(r.s.snapshot().phase, Phase::Joined);
    r
}

/// Tick every 20 ms from `from` to `to` inclusive.
fn run(s: &mut VoiceSession, from: u64, to: u64) {
    let mut t = from;
    while t <= to {
        s.tick(t);
        t += 20;
    }
}

fn pkt(n: u8) -> OpusPacket {
    OpusPacket { data: vec![n] }
}

fn speaking_posts(api: &FakeVoiceApi) -> Vec<bool> {
    api.of(RequestKind::Speaking)
        .into_iter()
        .map(|r| match r {
            VoiceRequest::Speaking { speaking, .. } => speaking,
            _ => unreachable!(),
        })
        .collect()
}

#[test]
fn intervals_match_the_electron_panel() {
    assert_eq!(ROSTER_POLL_MS, 1_000);
    assert_eq!(SIGNAL_DRAIN_MS, 300);
}

#[test]
fn nothing_runs_when_not_in_voice() {
    let mut r = rig();
    run(&mut r.s, 0, 10_000);
    assert!(r.api.requests().is_empty());
    assert!(r.made.lock().unwrap().is_empty());
    assert_eq!(r.s.next_tick_ms(), None);
    assert!(!r.s.is_active());
    let snap = r.s.snapshot();
    assert_eq!(snap.phase, Phase::Idle);
    assert!(!snap.joined);
    assert!(snap.members.is_empty());
    assert_eq!(snap.ptt_label, "Shift+Tab");
}

#[test]
fn join_creates_media_for_the_local_member_and_two_peers_arrive() {
    let mut r = joined_rig(me_only(), room_of_three());
    // Join request as groupVoiceClient.joinVoice sends it.
    assert_eq!(
        r.api.of(RequestKind::Join)[0].path(),
        "/services/star-citizen/groups/g-wing/voice/join"
    );
    {
        let made = r.made.lock().unwrap();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].group_id, GROUP);
        assert_eq!(made[0].peer.webrtc_peer_id, id("bb"));
        assert_eq!(made[0].peer.joined_at, 2_000);
    }
    assert!(r.mesh.with(|m| m.added.is_empty()));
    // First roster poll one interval after the join.
    run(&mut r.s, 20, 980);
    assert_eq!(r.api.count(RequestKind::Fetch), 0);
    run(&mut r.s, 1_000, 1_020);
    assert_eq!(r.api.count(RequestKind::Fetch), 1);
    let added: Vec<(String, bool)> = r.mesh.with(|m| {
        m.added
            .iter()
            .map(|(p, o)| (p.webrtc_peer_id.clone(), *o))
            .collect()
    });
    // The earlier joiner (aa) offers to us; we offer to the later one (cc).
    assert_eq!(added, vec![(id("aa"), false), (id("cc"), true)]);
    // Polling again does not add them twice.
    run(&mut r.s, 1_040, 3_100);
    assert_eq!(r.mesh.with(|m| m.added.len()), 2);
}

#[test]
fn polls_roster_every_second_and_drains_signals_every_300_ms_while_joined() {
    let mut r = joined_rig(me_only(), me_only());
    run(&mut r.s, 20, 3_000);
    assert_eq!(r.api.count(RequestKind::Fetch), 3);
    // Drain at 0 (first tick after the join), then 300, 600, ... 3000.
    let drains = r.api.count(RequestKind::DrainSignals);
    assert!((10..=11).contains(&drains), "drains {drains}");
    assert_eq!(r.s.next_tick_ms(), Some(20));
}

#[test]
fn signals_flow_both_ways() {
    let mut r = joined_rig(me_only(), room_of_three());
    let offer = Signal::Sdp {
        sdp: SessionDescription {
            kind: "offer".into(),
            sdp: "v=0\r\n".into(),
        },
    };
    r.api.push(
        RequestKind::DrainSignals,
        Ok(json!({"type": "GroupVoiceSignals", "data": [
            {"fromPeerId": id("aa"), "toPeerId": id("bb"), "signal": serde_json::to_value(&offer).unwrap()},
            {"fromPeerId": id("bb"), "signal": serde_json::to_value(&offer).unwrap()}
        ]})),
    );
    // The drain at 300 gets them; its answer lands on the next tick.
    run(&mut r.s, 20, 320);
    let handled = r.mesh.with(|m| m.handled.clone());
    // Our own echo is skipped.
    assert_eq!(handled, vec![(id("aa"), offer.clone())]);
    // The mesh answers; the session posts it to the sidecar.
    let answer = Signal::Sdp {
        sdp: SessionDescription {
            kind: "answer".into(),
            sdp: "v=0\r\n".into(),
        },
    };
    r.mesh.with(|m| m.outgoing.push((id("aa"), answer.clone())));
    r.s.tick(340);
    let sent = r.api.of(RequestKind::Signal);
    assert_eq!(
        sent,
        vec![VoiceRequest::Signal {
            group_id: GROUP.into(),
            to_peer_id: id("aa"),
            signal: answer
        }]
    );
}

#[test]
fn push_to_talk_sends_audio_only_while_held() {
    let mut r = joined_rig(me_only(), me_only());
    r.audio.with(|a| a.encoded = vec![pkt(1), pkt(2)]);
    r.s.tick(20);
    // Not held: frames are taken (meter keeps working) and dropped.
    assert!(r.audio.with(|a| a.encoded.is_empty()));
    assert!(r.mesh.with(|m| m.sent_audio.is_empty()));

    r.s.command(VoiceCommand::SetPtt(true));
    r.audio.with(|a| a.encoded = vec![pkt(3), pkt(4)]);
    r.s.tick(40);
    assert_eq!(r.mesh.with(|m| m.sent_audio.clone()), vec![pkt(3), pkt(4)]);
    assert!(r.s.snapshot().transmitting);
    assert!(r.s.snapshot().ptt_held);

    r.s.command(VoiceCommand::SetPtt(false));
    r.audio.with(|a| a.encoded = vec![pkt(5)]);
    r.s.tick(60);
    assert_eq!(r.mesh.with(|m| m.sent_audio.len()), 2);
    assert_eq!(speaking_posts(&r.api), vec![true, false]);
    assert_eq!(
        r.api.of(RequestKind::Speaking)[0].path(),
        "/services/star-citizen/groups/g-wing/voice/speaking"
    );
}

#[test]
fn holding_the_key_refreshes_speaking_before_the_sidecar_forgets_it() {
    let mut r = joined_rig(me_only(), me_only());
    r.s.command(VoiceCommand::SetPtt(true));
    run(&mut r.s, 20, 2_000);
    // The sidecar keeps speaking 800 ms per publish; refresh every 600 ms.
    let posts = speaking_posts(&r.api);
    assert!(posts.len() >= 4, "{posts:?}");
    assert!(posts.iter().all(|p| *p));
}

#[test]
fn vad_opens_on_voice_and_holds_220_ms() {
    let vad = json!({"mode": "vad", "vadSensitivity": 0.2});
    let mut r = joined_rig(
        voice(true, &[("bb", None, 2_000, false)], vad.clone()),
        voice(true, &[("bb", None, 2_000, false)], vad),
    );
    assert_eq!(r.s.snapshot().mode, TalkMode::Vad);
    r.audio.with(|a| a.level = 0.5);
    r.audio.with(|a| a.encoded = vec![pkt(1)]);
    r.s.tick(1_000);
    assert_eq!(r.mesh.with(|m| m.sent_audio.len()), 1);
    r.audio.with(|a| a.level = 0.0);
    // Within the hangover frames still go.
    for t in [1_050, 1_100, 1_150, 1_200] {
        r.audio.with(|a| a.encoded = vec![pkt(2)]);
        r.s.tick(t);
    }
    assert_eq!(r.mesh.with(|m| m.sent_audio.len()), 5);
    r.audio.with(|a| a.encoded = vec![pkt(3)]);
    r.s.tick(1_250);
    assert_eq!(r.mesh.with(|m| m.sent_audio.len()), 5);
    assert_eq!(speaking_posts(&r.api), vec![true, false]);
    // The push-to-talk key does nothing in VAD mode.
    r.s.command(VoiceCommand::SetPtt(true));
    r.audio.with(|a| a.encoded = vec![pkt(4)]);
    r.s.tick(1_300);
    assert_eq!(r.mesh.with(|m| m.sent_audio.len()), 5);
}

#[test]
fn deafen_silences_both_ways() {
    let mut r = joined_rig(me_only(), me_only());
    r.s.command(VoiceCommand::SetPtt(true));
    r.s.command(VoiceCommand::SetDeafened(true));
    assert!(r.audio.with(|a| a.deafened));
    r.audio.with(|a| a.encoded = vec![pkt(1)]);
    r.mesh.with(|m| {
        m.received.push(RemotePacket {
            from_peer_id: id("aa"),
            seq: 1,
            packet: pkt(9),
        })
    });
    r.s.tick(20);
    assert!(r.mesh.with(|m| m.sent_audio.is_empty()));
    assert!(r.audio.with(|a| a.played.is_empty()));
    assert!(r.mesh.with(|m| m.received.is_empty()));
    let snap = r.s.snapshot();
    assert!(snap.deafened && !snap.transmitting && !snap.ptt_held);

    r.s.command(VoiceCommand::SetDeafened(false));
    assert!(!r.audio.with(|a| a.deafened));
    r.mesh.with(|m| {
        m.received.push(RemotePacket {
            from_peer_id: id("aa"),
            seq: 2,
            packet: pkt(8),
        })
    });
    r.s.tick(40);
    assert_eq!(r.audio.with(|a| a.played.len()), 1);
}

#[test]
fn mute_drops_frames_but_hears() {
    let mut r = joined_rig(me_only(), me_only());
    r.s.command(VoiceCommand::SetMuted(true));
    r.s.command(VoiceCommand::SetPtt(true));
    r.audio.with(|a| a.encoded = vec![pkt(1)]);
    r.mesh.with(|m| {
        m.received.push(RemotePacket {
            from_peer_id: id("aa"),
            seq: 1,
            packet: pkt(9),
        })
    });
    r.s.tick(20);
    assert!(r.mesh.with(|m| m.sent_audio.is_empty()));
    assert_eq!(r.audio.with(|a| a.played.len()), 1);
    assert!(speaking_posts(&r.api).is_empty());
}

#[test]
fn a_peer_that_leaves_is_removed_from_mesh_and_audio() {
    let mut r = joined_rig(me_only(), room_of_three());
    run(&mut r.s, 20, 1_020);
    assert_eq!(r.mesh.with(|m| m.added.len()), 2);
    r.api.set_default(
        RequestKind::Fetch,
        Ok(voice(
            true,
            &[
                ("aa", Some("TestPilotTwo"), 1_000, false),
                ("bb", Some("TestPilot"), 2_000, false),
            ],
            json!({}),
        )),
    );
    run(&mut r.s, 1_040, 2_020);
    assert_eq!(r.mesh.with(|m| m.removed.clone()), vec![id("cc")]);
    assert_eq!(r.audio.with(|a| a.removed.clone()), vec![id("cc")]);
    assert_eq!(r.s.snapshot().members.len(), 2);
}

#[test]
fn a_peer_that_signals_before_the_roster_shows_it_gets_a_grace_period() {
    let mut r = joined_rig(me_only(), me_only());
    r.api.push(
        RequestKind::DrainSignals,
        Ok(json!({"data": [{"fromPeerId": id("dd"), "signal": {"type": "ice", "candidate": {"candidate": "c"}}}]})),
    );
    run(&mut r.s, 20, 320);
    assert_eq!(r.mesh.with(|m| m.handled.len()), 1);
    // Roster without dd within the grace period: kept.
    run(&mut r.s, 340, SIGNAL_PEER_GRACE_MS - 100);
    assert!(r.mesh.with(|m| m.removed.is_empty()));
    // Still absent after it: dropped.
    run(
        &mut r.s,
        SIGNAL_PEER_GRACE_MS - 80,
        SIGNAL_PEER_GRACE_MS + 1_100,
    );
    assert_eq!(r.mesh.with(|m| m.removed.clone()), vec![id("dd")]);
}

#[test]
fn a_late_signal_from_a_peer_that_left_leaves_no_dead_link() {
    let mut r = joined_rig(me_only(), room_of_three());
    run(&mut r.s, 20, 1_020);
    // cc leaves the room.
    let two = voice(
        true,
        &[
            ("aa", Some("TestPilotTwo"), 1_000, false),
            ("bb", Some("TestPilot"), 2_000, false),
        ],
        json!({}),
    );
    r.api.set_default(RequestKind::Fetch, Ok(two));
    run(&mut r.s, 1_040, 2_020);
    assert_eq!(r.mesh.with(|m| m.removed.clone()), vec![id("cc")]);
    // Then its last ICE candidate arrives: the mesh makes a link for it.
    r.api.push(
        RequestKind::DrainSignals,
        Ok(json!({"data": [{"fromPeerId": id("cc"), "signal": {"type": "ice", "candidate": {"candidate": "c"}}}]})),
    );
    run(&mut r.s, 2_040, 2_400);
    assert!(r.mesh.with(|m| m.links.contains_key(&id("cc"))));
    // After the grace window the roster still lacks cc: the link is gone
    // from the mesh and the audio, and the member list never showed it.
    run(
        &mut r.s,
        2_420,
        2_400 + SIGNAL_PEER_GRACE_MS + ROSTER_POLL_MS + 100,
    );
    assert!(!r.mesh.with(|m| m.links.contains_key(&id("cc"))));
    assert_eq!(r.mesh.with(|m| m.removed.clone()), vec![id("cc"), id("cc")]);
    assert_eq!(
        r.audio.with(|a| a.removed.clone()),
        vec![id("cc"), id("cc")]
    );
    assert!(r
        .s
        .snapshot()
        .members
        .iter()
        .all(|m| m.webrtc_peer_id != id("cc")));
}

#[test]
fn leave_stops_everything_and_polling_ends() {
    let mut r = joined_rig(me_only(), room_of_three());
    run(&mut r.s, 20, 1_100);
    r.s.command(VoiceCommand::Leave);
    assert!(r.mesh.with(|m| m.closed));
    assert!(r.audio.with(|a| a.stopped));
    assert_eq!(
        r.api.of(RequestKind::Leave),
        vec![VoiceRequest::Leave { group_id: None }]
    );
    r.s.tick(1_120);
    assert_eq!(r.s.snapshot().phase, Phase::Idle);
    r.api.clear_log();
    run(&mut r.s, 1_140, 10_000);
    assert!(r.api.requests().is_empty());
    assert_eq!(r.s.next_tick_ms(), None);
    assert!(!r.s.snapshot().joined);
}

#[test]
fn join_errors_say_what_to_do_and_start_nothing() {
    let cases = [
        (
            ApiError::new(401, "Unlock your identity"),
            VoiceError::IdentityLocked,
        ),
        (
            ApiError::new(403, "forbidden: members only"),
            VoiceError::NotMember,
        ),
        (
            ApiError::new(409, "voice room is full"),
            VoiceError::RoomFull,
        ),
    ];
    for (err, want) in cases {
        let mut r = rig();
        r.api.push(RequestKind::Join, Err(err));
        r.s.command(join_cmd());
        assert_eq!(r.s.snapshot().phase, Phase::Joining);
        r.s.tick(0);
        let snap = r.s.snapshot();
        assert_eq!(snap.phase, Phase::Idle);
        assert_eq!(snap.last_error, Some(want));
        assert!(r.made.lock().unwrap().is_empty());
        assert_eq!(r.s.next_tick_ms(), None);
    }
}

#[test]
fn sidecar_down_on_join_and_while_joined() {
    let mut s = VoiceSession::new(
        Box::new(gc_voice::client::RemoteVoiceApi::new(
            gc_screen::Remote::offline(),
        )),
        MediaFactory::new(
            |_: &LocalVoice| Box::new(FakeMesh::new()),
            |_: &VoiceSettings, _: AudioUse| Err("unused".into()),
        ),
        VoiceSettings::default(),
    );
    s.command(join_cmd());
    s.tick(0);
    assert!(matches!(
        s.snapshot().last_error,
        Some(VoiceError::SidecarDown(_))
    ));

    // While joined, a failed roster poll keeps the call up and says so.
    let mut r = joined_rig(me_only(), me_only());
    r.api.set_default(
        RequestKind::Fetch,
        Err(ApiError::new(503, "sidecar not running")),
    );
    run(&mut r.s, 20, 1_100);
    let snap = r.s.snapshot();
    assert_eq!(snap.phase, Phase::Joined);
    assert!(matches!(snap.last_error, Some(VoiceError::SidecarDown(_))));
    // Back: the error clears.
    r.api.set_default(RequestKind::Fetch, Ok(me_only()));
    run(&mut r.s, 1_120, 2_100);
    assert_eq!(r.s.snapshot().last_error, None);
}

#[test]
fn the_sidecar_dropping_us_ends_the_call() {
    let mut r = joined_rig(me_only(), voice(false, &[], json!({})));
    run(&mut r.s, 20, 1_100);
    let snap = r.s.snapshot();
    assert_eq!(snap.phase, Phase::Idle);
    assert_eq!(snap.last_error, Some(VoiceError::Dropped));
    assert!(r.mesh.with(|m| m.closed));
    assert!(r.audio.with(|a| a.stopped));
}

/// Electron stays joined (silent) when the microphone cannot open; so does
/// the session: the room stays joined, the mesh still links, the panel says
/// why.
#[test]
fn audio_that_cannot_start_stays_joined_and_says_why() {
    let api = FakeVoiceApi::new();
    api.push(RequestKind::Join, Ok(me_only()));
    api.set_default(RequestKind::Fetch, Ok(room_of_three()));
    let mesh = FakeMesh::new();
    let m = mesh.clone();
    let mut s = VoiceSession::new(
        Box::new(api.clone()),
        MediaFactory::new(
            move |_: &LocalVoice| Box::new(m.clone()),
            |_: &VoiceSettings, _: AudioUse| Err("no microphone".into()),
        ),
        VoiceSettings::default(),
    );
    s.command(join_cmd());
    s.tick(0);
    run(&mut s, 20, ROSTER_POLL_MS + 40);
    let snap = s.snapshot();
    assert_eq!(snap.phase, Phase::Joined);
    assert!(snap.joined);
    assert_eq!(api.count(RequestKind::Leave), 0);
    let err = snap.media_error.expect("the panel says why");
    assert!(err.contains("no microphone"), "{err}");
    // Still in the room with the others: links are made.
    assert_eq!(mesh.with(|m| m.added.len()), 2);
    // Leaving clears it.
    s.command(VoiceCommand::Leave);
    run(&mut s, ROSTER_POLL_MS + 60, ROSTER_POLL_MS + 100);
    assert_eq!(s.snapshot().media_error, None);
}

/// A microphone that cannot open while the speakers do: a listen-only
/// call, with the warning shown.
#[test]
fn a_listen_only_start_keeps_the_call_and_shows_the_warning() {
    let api = FakeVoiceApi::new();
    api.push(RequestKind::Join, Ok(me_only()));
    api.set_default(RequestKind::Fetch, Ok(me_only()));
    let audio = FakeAudio::new();
    let a = audio.clone();
    let mut s = VoiceSession::new(
        Box::new(api.clone()),
        MediaFactory::new(
            |_: &LocalVoice| Box::new(FakeMesh::new()),
            move |_: &VoiceSettings, _: AudioUse| {
                Ok(AudioStart::new(Box::new(a.clone()))
                    .with_warning("microphone could not open; listening only"))
            },
        ),
        VoiceSettings::default(),
    );
    s.command(join_cmd());
    s.tick(0);
    let snap = s.snapshot();
    assert!(snap.joined);
    assert_eq!(
        snap.media_error.as_deref(),
        Some("microphone could not open; listening only")
    );
    assert_eq!(api.count(RequestKind::Leave), 0);
}

#[test]
fn leave_while_joining_leaves_once_the_join_lands() {
    let mut r = rig();
    r.api.hold(true);
    r.api.push(RequestKind::Join, Ok(me_only()));
    r.s.command(join_cmd());
    r.s.command(VoiceCommand::Leave);
    r.s.tick(0);
    assert_eq!(r.api.count(RequestKind::Leave), 0);
    r.api.release();
    r.api.hold(false);
    r.s.tick(20);
    assert_eq!(r.api.count(RequestKind::Leave), 1);
    assert!(r.made.lock().unwrap().is_empty());
    r.s.tick(40);
    assert_eq!(r.s.snapshot().phase, Phase::Idle);
}

#[test]
fn quit_leaves_the_room() {
    let mut r = joined_rig(me_only(), me_only());
    let call = r.s.quit();
    assert!(call.is_some());
    assert_eq!(r.api.count(RequestKind::Leave), 1);
    assert!(r.mesh.with(|m| m.closed));
    assert!(r.audio.with(|a| a.stopped));
    // Not in voice: nothing to do.
    let mut idle = rig();
    assert!(idle.s.quit().is_none());
    assert!(idle.api.requests().is_empty());
}

#[test]
fn snapshot_shows_the_room_for_the_ui() {
    let mut r = joined_rig(me_only(), room_of_three());
    run(&mut r.s, 20, 1_020);
    r.audio.with(|a| a.speaking = vec![id("cc")]);
    r.mesh
        .with(|m| m.links.insert(id("aa"), PeerLink::Connected));
    r.s.command(VoiceCommand::SetPtt(true));
    r.s.tick(1_040);
    let snap = r.s.snapshot();
    assert!(snap.joined);
    assert_eq!(snap.group_id.as_deref(), Some(GROUP));
    assert_eq!(snap.group_name.as_deref(), Some("Voice Wing"));
    assert_eq!(snap.cap, ROOM_CAP);
    assert_eq!(snap.local_peer_id, Some(id("bb")));
    let rows: Vec<(String, bool, bool, Option<PeerLink>)> = snap
        .members
        .iter()
        .map(|m| (m.label.clone(), m.is_local, m.speaking, m.link))
        .collect();
    assert_eq!(
        rows,
        vec![
            // Speaking from the roster.
            (
                "TestPilotTwo".into(),
                false,
                true,
                Some(PeerLink::Connected)
            ),
            // Local: speaking while transmitting.
            ("TestPilot".into(), true, true, None),
            // Speaking from decoded audio.
            ("Outlaw-Joe".into(), false, true, Some(PeerLink::Connecting)),
        ]
    );
    assert!(snap.transmitting);
    assert_eq!(snap.mode, TalkMode::Ptt);
}

#[test]
fn input_level_and_peer_volume_reach_audio() {
    let mut r = joined_rig(me_only(), me_only());
    r.audio.with(|a| a.level = 0.25);
    r.s.tick(20);
    assert_eq!(r.s.snapshot().input_level, 0.25);
    r.s.command(VoiceCommand::SetPeerVolume {
        peer_id: id("aa"),
        volume: 0.5,
    });
    assert_eq!(
        r.audio.with(|a| a.volumes.get(&id("aa")).copied()),
        Some(0.5)
    );
}

#[test]
fn saving_settings_persists_and_applies_them() {
    let mut r = joined_rig(me_only(), me_only());
    let vad = VoiceSettings {
        mode: TalkMode::Vad,
        vad_sensitivity: 0.3,
        ..VoiceSettings::default()
    };
    r.s.command(VoiceCommand::SaveSettings(vad.clone()));
    assert_eq!(
        r.api.of(RequestKind::SaveSettings),
        vec![VoiceRequest::SaveSettings(vad.clone())]
    );
    assert_eq!(r.s.snapshot().mode, TalkMode::Vad);
    assert_eq!(r.s.settings(), &vad);
}

#[test]
fn settings_from_the_sidecar_are_followed() {
    let mut r = joined_rig(
        me_only(),
        voice(
            true,
            &[("bb", None, 2_000, false)],
            json!({"mode": "ptt", "pttKey": "ctrl+v"}),
        ),
    );
    run(&mut r.s, 20, 1_020);
    assert_eq!(r.s.snapshot().ptt_label, "Ctrl+V");
}

#[test]
fn refresh_reads_settings_when_not_joined_and_resumes_a_live_room() {
    let mut r = rig();
    r.api.push(
        RequestKind::Fetch,
        Ok(voice(false, &[], json!({"mode": "vad"}))),
    );
    r.s.command(VoiceCommand::Refresh);
    r.s.tick(0);
    assert_eq!(r.s.snapshot().mode, TalkMode::Vad);
    assert_eq!(r.s.snapshot().phase, Phase::Idle);
    assert!(r.made.lock().unwrap().is_empty());

    // The sidecar is still in a room (the window reopened): resume media,
    // as the Electron panel does on its first poll.
    r.api.push(RequestKind::Fetch, Ok(room_of_three()));
    r.s.command(VoiceCommand::Refresh);
    r.s.tick(20);
    assert_eq!(r.s.snapshot().phase, Phase::Joined);
    assert_eq!(r.made.lock().unwrap().len(), 1);
    assert_eq!(r.mesh.with(|m| m.added.len()), 2);
}

#[test]
fn the_session_can_run_on_its_own_thread() {
    fn assert_send<T: Send>() {}
    assert_send::<VoiceSession>();
}

/// A session whose audio maker records each start (settings and use) and
/// hands out a fresh fake each time.
struct Restarts {
    s: VoiceSession,
    api: FakeVoiceApi,
    mesh: FakeMesh,
    meshes_made: Arc<Mutex<usize>>,
    audios: Arc<Mutex<Vec<(VoiceSettings, AudioUse, FakeAudio)>>>,
}

fn restarts_rig() -> Restarts {
    let api = FakeVoiceApi::new();
    let mesh = FakeMesh::new();
    let meshes_made = Arc::new(Mutex::new(0));
    let audios: Arc<Mutex<Vec<(VoiceSettings, AudioUse, FakeAudio)>>> = Arc::default();
    let (m, mm, au) = (mesh.clone(), Arc::clone(&meshes_made), Arc::clone(&audios));
    let s = VoiceSession::new(
        Box::new(api.clone()),
        MediaFactory::new(
            move |_: &LocalVoice| {
                *mm.lock().unwrap() += 1;
                Box::new(m.clone())
            },
            move |s: &VoiceSettings, u: AudioUse| {
                let a = FakeAudio::new();
                au.lock().unwrap().push((s.clone(), u, a.clone()));
                Ok(AudioStart::new(Box::new(a)))
            },
        ),
        VoiceSettings::default(),
    );
    Restarts {
        s,
        api,
        mesh,
        meshes_made,
        audios,
    }
}

impl Restarts {
    fn audio(&self, i: usize) -> FakeAudio {
        self.audios.lock().unwrap()[i].2.clone()
    }
    fn starts(&self) -> usize {
        self.audios.lock().unwrap().len()
    }
}

#[test]
fn a_device_change_in_a_call_restarts_only_the_audio() {
    let mut r = restarts_rig();
    r.api.push(RequestKind::Join, Ok(me_only()));
    r.api.set_default(RequestKind::Fetch, Ok(room_of_three()));
    r.s.command(join_cmd());
    r.s.tick(0);
    run(&mut r.s, 20, ROSTER_POLL_MS + 40);
    assert_eq!(r.starts(), 1);
    assert_eq!(r.mesh.with(|m| m.added.len()), 2);
    r.s.command(VoiceCommand::SetPeerVolume {
        peer_id: id("aa"),
        volume: 1.5,
    });
    r.s.command(VoiceCommand::SetDeafened(true));

    // A change that is not a device: no restart.
    let vad = VoiceSettings {
        mode: TalkMode::Vad,
        ..VoiceSettings::default()
    };
    r.s.command(VoiceCommand::SaveSettings(vad.clone()));
    assert_eq!(r.starts(), 1);

    // A new microphone: the audio restarts on it at once.
    let mic = VoiceSettings {
        input_device_id: Some("Headset Mic".into()),
        ..vad.clone()
    };
    r.s.command(VoiceCommand::SaveSettings(mic.clone()));
    assert_eq!(r.starts(), 2);
    let (settings, use_, _) = r.audios.lock().unwrap()[1].clone();
    assert_eq!(settings.input_device_id.as_deref(), Some("Headset Mic"));
    assert_eq!(use_, AudioUse::Call);
    assert!(r.audio(0).with(|a| a.stopped), "the old devices close");
    // The links stay: no new mesh, nothing closed or removed.
    assert_eq!(*r.meshes_made.lock().unwrap(), 1);
    assert!(!r.mesh.with(|m| m.closed));
    assert!(r.mesh.with(|m| m.removed.is_empty()));
    // The new audio has the call's state.
    let new = r.audio(1);
    assert_eq!(new.with(|a| a.volumes.get(&id("aa")).copied()), Some(1.5));
    assert!(new.with(|a| a.deafened));
    // And the call goes on through it.
    r.s.command(VoiceCommand::SetDeafened(false));
    r.mesh.with(|m| {
        m.received.push(RemotePacket {
            from_peer_id: id("aa"),
            seq: 1,
            packet: pkt(7),
        })
    });
    r.s.tick(ROSTER_POLL_MS + 60);
    assert_eq!(new.with(|a| a.played.len()), 1);
    assert!(r.audio(0).with(|a| a.played.is_empty()));
    assert!(r.s.snapshot().joined);

    // New speakers: restarts again; the same devices again: no restart.
    let spk = VoiceSettings {
        output_device_id: Some("Desk Speakers".into()),
        ..mic
    };
    r.s.command(VoiceCommand::SaveSettings(spk.clone()));
    assert_eq!(r.starts(), 3);
    r.s.command(VoiceCommand::SaveSettings(spk));
    assert_eq!(r.starts(), 3);
}

#[test]
fn a_device_change_out_of_voice_opens_nothing() {
    let mut r = restarts_rig();
    r.s.command(VoiceCommand::SaveSettings(VoiceSettings {
        input_device_id: Some("Headset Mic".into()),
        ..VoiceSettings::default()
    }));
    r.s.tick(0);
    assert_eq!(r.starts(), 0);
}

#[test]
fn a_device_change_that_fixes_a_failed_audio_clears_the_warning() {
    let api = FakeVoiceApi::new();
    api.push(RequestKind::Join, Ok(me_only()));
    api.set_default(RequestKind::Fetch, Ok(me_only()));
    let mut s = VoiceSession::new(
        Box::new(api.clone()),
        MediaFactory::new(
            |_: &LocalVoice| Box::new(FakeMesh::new()),
            |s: &VoiceSettings, _: AudioUse| match s.input_device_id.as_deref() {
                Some("Headset Mic") => Ok(AudioStart::new(Box::new(FakeAudio::new()))),
                _ => Err("no microphone".into()),
            },
        ),
        VoiceSettings::default(),
    );
    s.command(join_cmd());
    s.tick(0);
    assert!(s.snapshot().media_error.is_some());
    s.command(VoiceCommand::SaveSettings(VoiceSettings {
        input_device_id: Some("Headset Mic".into()),
        ..VoiceSettings::default()
    }));
    assert_eq!(s.snapshot().media_error, None);
    assert!(s.snapshot().joined);
}

#[test]
fn the_microphone_test_opens_only_the_mic_and_shows_its_level() {
    let mut r = restarts_rig();
    assert_eq!(r.s.next_tick_ms(), None);
    r.s.command(VoiceCommand::SetMicTest(true));
    assert_eq!(r.starts(), 1);
    let (settings, use_, mic) = r.audios.lock().unwrap()[0].clone();
    assert_eq!(use_, AudioUse::MicTest);
    assert_eq!(settings, VoiceSettings::default());
    let snap = r.s.snapshot();
    assert!(snap.mic_test && !snap.joined);
    assert_eq!(snap.phase, Phase::Idle);
    // It ticks (slowly) to read the level; frames are dropped, nothing is
    // sent to the sidecar.
    assert_eq!(r.s.next_tick_ms(), Some(MIC_TEST_TICK_MS));
    mic.with(|a| {
        a.level = 0.3;
        a.encoded = vec![pkt(1), pkt(2)];
    });
    r.s.tick(0);
    assert_eq!(r.s.snapshot().input_level, 0.3);
    assert!(mic.with(|a| a.encoded.is_empty()), "frames are drained");
    assert!(r.api.requests().is_empty());
    // A second "on" opens nothing more.
    r.s.command(VoiceCommand::SetMicTest(true));
    assert_eq!(r.starts(), 1);
    // Another microphone while testing: the test moves to it.
    r.s.command(VoiceCommand::SaveSettings(VoiceSettings {
        input_device_id: Some("Headset Mic".into()),
        ..VoiceSettings::default()
    }));
    assert_eq!(r.starts(), 2);
    assert!(mic.with(|a| a.stopped));
    let (settings, use_, mic2) = r.audios.lock().unwrap()[1].clone();
    assert_eq!(settings.input_device_id.as_deref(), Some("Headset Mic"));
    assert_eq!(use_, AudioUse::MicTest);
    // Off: closed, and nothing runs any more.
    r.s.command(VoiceCommand::SetMicTest(false));
    r.s.tick(50);
    assert!(mic2.with(|a| a.stopped));
    let snap = r.s.snapshot();
    assert!(!snap.mic_test);
    assert_eq!(snap.input_level, 0.0);
    assert_eq!(r.s.next_tick_ms(), None);
}

#[test]
fn joining_voice_closes_the_microphone_test() {
    let mut r = restarts_rig();
    r.s.command(VoiceCommand::SetMicTest(true));
    let mic = r.audio(0);
    r.api.push(RequestKind::Join, Ok(me_only()));
    r.api.set_default(RequestKind::Fetch, Ok(me_only()));
    r.s.command(join_cmd());
    assert!(
        mic.with(|a| a.stopped),
        "closed before the call opens its own"
    );
    r.s.tick(0);
    let snap = r.s.snapshot();
    assert!(snap.joined && !snap.mic_test);
    assert_eq!(r.starts(), 2);
    assert_eq!(r.audios.lock().unwrap()[1].1, AudioUse::Call);
    // In a call the test cannot be turned on (the call's meter is live).
    r.s.command(VoiceCommand::SetMicTest(true));
    assert_eq!(r.starts(), 2);
    assert!(!r.s.snapshot().mic_test);
}

#[test]
fn a_microphone_test_that_cannot_open_says_why() {
    let mut s = VoiceSession::new(
        Box::new(FakeVoiceApi::new()),
        MediaFactory::new(
            |_: &LocalVoice| Box::new(FakeMesh::new()),
            |_: &VoiceSettings, _: AudioUse| Err("no microphone".into()),
        ),
        VoiceSettings::default(),
    );
    s.command(VoiceCommand::SetMicTest(true));
    let snap = s.snapshot();
    assert!(!snap.mic_test);
    assert!(snap.media_error.unwrap().contains("no microphone"));
    assert_eq!(s.next_tick_ms(), None);
    s.command(VoiceCommand::SetMicTest(false));
    assert_eq!(s.snapshot().media_error, None);
}

#[test]
fn a_peer_volume_holds_when_the_peer_leaves_and_comes_back_and_across_calls() {
    let mut r = restarts_rig();
    r.api.push(RequestKind::Join, Ok(me_only()));
    r.api.set_default(RequestKind::Fetch, Ok(room_of_three()));
    r.s.command(join_cmd());
    r.s.tick(0);
    run(&mut r.s, 20, ROSTER_POLL_MS + 40);
    r.s.command(VoiceCommand::SetPeerVolume {
        peer_id: id("aa"),
        volume: 0.4,
    });
    let call = r.audio(0);
    // TestPilotTwo leaves (the audio forgets them) and comes back.
    r.api.set_default(RequestKind::Fetch, Ok(me_only()));
    run(&mut r.s, ROSTER_POLL_MS + 60, 2 * ROSTER_POLL_MS + 100);
    assert!(call.with(|a| a.removed.contains(&id("aa"))));
    call.with(|a| a.volumes.clear());
    r.api.set_default(RequestKind::Fetch, Ok(room_of_three()));
    run(&mut r.s, 2 * ROSTER_POLL_MS + 120, 3 * ROSTER_POLL_MS + 160);
    assert_eq!(call.with(|a| a.volumes.get(&id("aa")).copied()), Some(0.4));
    // Leave and join again: the new call's audio gets it at once.
    r.s.command(VoiceCommand::Leave);
    run(&mut r.s, 3 * ROSTER_POLL_MS + 180, 3 * ROSTER_POLL_MS + 220);
    r.api.push(RequestKind::Join, Ok(me_only()));
    r.s.command(join_cmd());
    r.s.tick(3 * ROSTER_POLL_MS + 240);
    assert!(r.s.snapshot().joined);
    let second = r.audio(r.starts() - 1);
    assert_eq!(
        second.with(|a| a.volumes.get(&id("aa")).copied()),
        Some(0.4)
    );
}
