//! Group voice end to end, offline: two voice sessions, each with a real
//! WebRTC mesh on loopback (`MeshConfig::loopback()`, no STUN) and a real
//! audio engine on a fake device backend, talking through a fake sidecar
//! that keeps the room and routes signals between them.

use gc_app::voice::media::factory_with;
use gc_audio::fake::FakeBackend;
use gc_audio::AudioEngine;
use gc_model::ApiResult;
use gc_voice::client::{VoiceApi, VoiceCall, VoiceRequest};
use gc_voice::session::{Phase, VoiceCommand, VoiceSession};
use gc_voice::settings::VoiceSettings;
use gc_voice::{
    AudioIo, Mesh, OpusPacket, PeerInfo, PeerLink, PeerState, RemotePacket, Signal, FRAME_SAMPLES,
};
use gc_voice_rtc::{MeshConfig, RtcMesh};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GROUP: &str = "g-wing";

#[derive(Clone)]
struct Member {
    pubkey: String,
    peer: String,
    handle: String,
    joined_at: u64,
}

#[derive(Default)]
struct Room {
    members: Vec<Member>,
    /// Signals waiting for each peer: (from, signal as JSON).
    queues: BTreeMap<String, Vec<(String, Value)>>,
}

/// The sidecar's voice routes for one operator, over a shared room.
struct FakeSidecar {
    me: Member,
    room: Arc<Mutex<Room>>,
}

struct Ready(Option<ApiResult>);
impl VoiceCall for Ready {
    fn take(&mut self) -> Option<ApiResult> {
        self.0.take()
    }
}

impl FakeSidecar {
    fn snapshot(&self, room: &Room) -> Value {
        let joined = room.members.iter().any(|m| m.peer == self.me.peer);
        let members: Vec<Value> = room
            .members
            .iter()
            .map(|m| {
                json!({"pubkey": m.pubkey, "webrtcPeerId": m.peer, "handle": m.handle,
                       "joinedAt": m.joined_at, "speaking": false})
            })
            .collect();
        json!({"type": "GroupVoice", "data": {
            "joined": joined,
            "groupId": if joined { json!(GROUP) } else { Value::Null },
            "groupName": "Voice Wing",
            "webrtcPeerId": if joined { json!(self.me.peer) } else { Value::Null },
            "joinedAt": self.me.joined_at,
            "memberCount": members.len(), "cap": 8,
            "members": if joined { json!(members) } else { json!([]) },
            "settings": {}
        }})
    }
}

impl VoiceApi for FakeSidecar {
    fn start(&mut self, req: &VoiceRequest) -> Box<dyn VoiceCall> {
        let mut room = self.room.lock().unwrap();
        let answer = match req {
            VoiceRequest::Join { .. } => {
                room.members.retain(|m| m.peer != self.me.peer);
                room.members.push(self.me.clone());
                self.snapshot(&room)
            }
            VoiceRequest::Leave { .. } => {
                room.members.retain(|m| m.peer != self.me.peer);
                room.queues.remove(&self.me.peer);
                self.snapshot(&room)
            }
            VoiceRequest::Fetch => self.snapshot(&room),
            VoiceRequest::Signal {
                to_peer_id, signal, ..
            } => {
                // Through JSON, as the Hub relay passes it on.
                let v = serde_json::to_value(signal).unwrap();
                room.queues
                    .entry(to_peer_id.clone())
                    .or_default()
                    .push((self.me.peer.clone(), v));
                json!({"data": {"ok": true}})
            }
            VoiceRequest::DrainSignals => {
                let rows: Vec<Value> = room
                    .queues
                    .remove(&self.me.peer)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(from, s)| json!({"fromPeerId": from, "toPeerId": self.me.peer, "signal": s}))
                    .collect();
                json!({"type": "GroupVoiceSignals", "data": rows})
            }
            VoiceRequest::Speaking { .. } | VoiceRequest::SaveSettings(_) => {
                json!({"data": {"ok": true}})
            }
        };
        Box::new(Ready(Some(Ok(answer))))
    }
}

/// The mesh, shared with the test so it can see the thread stop.
#[derive(Clone)]
struct SharedMesh(Arc<Mutex<RtcMesh>>);

impl Mesh for SharedMesh {
    fn add_peer(&mut self, peer: PeerInfo, we_offer: bool) {
        self.0.lock().unwrap().add_peer(peer, we_offer)
    }
    fn remove_peer(&mut self, id: &str) {
        self.0.lock().unwrap().remove_peer(id)
    }
    fn handle_signal(&mut self, from: &str, signal: Signal) {
        self.0.lock().unwrap().handle_signal(from, signal)
    }
    fn take_outgoing(&mut self) -> Vec<(String, Signal)> {
        self.0.lock().unwrap().take_outgoing()
    }
    fn send_audio(&mut self, packet: &OpusPacket) {
        self.0.lock().unwrap().send_audio(packet)
    }
    fn take_received(&mut self) -> Vec<RemotePacket> {
        self.0.lock().unwrap().take_received()
    }
    fn peers(&self) -> Vec<PeerState> {
        self.0.lock().unwrap().peers()
    }
    fn close(&mut self) {
        self.0.lock().unwrap().close()
    }
}

struct Node {
    session: VoiceSession,
    backend: FakeBackend,
    meshes: Arc<Mutex<Vec<SharedMesh>>>,
}

fn node(c: &str, handle: &str, joined_at: u64, room: &Arc<Mutex<Room>>) -> Node {
    let me = Member {
        pubkey: format!("02{}", c.repeat(32)),
        peer: format!("gv-{}", c.repeat(32)),
        handle: handle.into(),
        joined_at,
    };
    let backend = FakeBackend::simple();
    let meshes: Arc<Mutex<Vec<SharedMesh>>> = Arc::default();
    let (b, ms) = (backend.clone(), Arc::clone(&meshes));
    let factory = factory_with(
        move |cfg| {
            AudioEngine::start_with(&b, cfg)
                .map(|e| Box::new(e) as Box<dyn AudioIo>)
                .map_err(|e| e.to_string())
        },
        move || {
            let m = SharedMesh(Arc::new(Mutex::new(RtcMesh::new(MeshConfig::loopback()))));
            ms.lock().unwrap().push(m.clone());
            Box::new(m)
        },
    );
    let api = FakeSidecar {
        me,
        room: Arc::clone(room),
    };
    Node {
        session: VoiceSession::new(Box::new(api), factory, VoiceSettings::default()),
        backend,
        meshes,
    }
}

fn tone(start: usize, amp: f32) -> Vec<f32> {
    (start..start + FRAME_SAMPLES)
        .map(|i| amp * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin())
        .collect()
}

fn rms(s: &[f32]) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
}

/// Drive both sessions in real time (the meshes run on real clocks) for
/// `ms`: A's microphone plays a tone, B's speakers are pulled each frame.
/// Returns what B played.
fn run(a: &mut Node, b: &mut Node, t0: Instant, ms: u64, sample: &mut usize) -> Vec<f32> {
    let end = Instant::now() + Duration::from_millis(ms);
    let mut out = Vec::new();
    while Instant::now() < end {
        let now = u64::try_from(t0.elapsed().as_millis()).unwrap();
        a.backend.capture(&tone(*sample, 0.3));
        b.backend.capture(&vec![0.0; FRAME_SAMPLES]);
        *sample += FRAME_SAMPLES;
        a.session.tick(now);
        b.session.tick(now);
        if let Some(o) = b.backend.render(FRAME_SAMPLES) {
            out.extend(o);
        }
        let _ = a.backend.render(FRAME_SAMPLES);
        std::thread::sleep(Duration::from_millis(20));
    }
    out
}

fn linked(n: &Node) -> bool {
    let snap = n.session.snapshot();
    snap.members.len() == 2
        && snap
            .members
            .iter()
            .filter(|m| !m.is_local)
            .all(|m| m.link == Some(PeerLink::Connected))
}

#[test]
fn two_sessions_talk_over_a_loopback_mesh_with_push_to_talk() {
    let room: Arc<Mutex<Room>> = Arc::default();
    let mut a = node("aa", "TestPilot", 1_000, &room);
    let mut b = node("bb", "TestPilotTwo", 2_000, &room);
    let t0 = Instant::now();
    let mut sample = 0usize;
    for n in [&mut a, &mut b] {
        n.session.command(VoiceCommand::Join {
            group_id: GROUP.into(),
            pubkey: None,
            handle: None,
        });
    }
    // Both join and the link connects.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !(linked(&a) && linked(&b)) {
        assert!(
            Instant::now() < deadline,
            "no link: {:?}",
            a.session.snapshot()
        );
        run(&mut a, &mut b, t0, 100, &mut sample);
    }
    assert_eq!(a.session.snapshot().phase, Phase::Joined);
    assert!(a.meshes.lock().unwrap()[0].0.lock().unwrap().is_running());

    // Not holding push-to-talk: B hears nothing.
    let quiet = run(&mut a, &mut b, t0, 600, &mut sample);
    assert!(rms(&quiet) < 0.005, "silent before PTT: {}", rms(&quiet));

    // A holds push-to-talk: B's speakers get the tone.
    a.session.command(VoiceCommand::SetPtt(true));
    run(&mut a, &mut b, t0, 400, &mut sample);
    let heard = run(&mut a, &mut b, t0, 800, &mut sample);
    assert!(rms(&heard) > 0.05, "B heard A: {}", rms(&heard));
    assert!(a.session.snapshot().transmitting);

    // Released: silence again once the jitter buffer drains.
    a.session.command(VoiceCommand::SetPtt(false));
    run(&mut a, &mut b, t0, 500, &mut sample);
    let after = run(&mut a, &mut b, t0, 600, &mut sample);
    assert!(rms(&after) < 0.005, "silent after release: {}", rms(&after));

    // Leaving tears the media down: no mesh thread, no device streams.
    for n in [&mut a, &mut b] {
        n.session.command(VoiceCommand::Leave);
    }
    run(&mut a, &mut b, t0, 100, &mut sample);
    for n in [&a, &b] {
        assert!(!n.session.snapshot().joined);
        for m in n.meshes.lock().unwrap().iter() {
            assert!(!m.0.lock().unwrap().is_running(), "mesh thread stopped");
        }
        assert_eq!(n.backend.open_devices(), (None, None), "devices closed");
        assert_eq!(n.session.next_tick_ms(), None);
    }
    assert!(room.lock().unwrap().members.is_empty());
}
