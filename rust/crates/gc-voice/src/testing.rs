//! Scripted fakes for tests (`features = ["testing"]`): the voice API,
//! a mesh and audio. Each is a cheap handle over shared state, so a test
//! keeps one clone to script and inspect while the session owns another.

use crate::api::{AudioIo, Mesh, OpusPacket, PeerInfo, PeerLink, PeerState, RemotePacket, Signal};
use crate::client::{RequestKind, VoiceApi, VoiceCall, VoiceRequest};
use gc_model::{ApiError, ApiResult};
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

type Slot = Arc<Mutex<Option<ApiResult>>>;

#[derive(Default)]
struct ApiState {
    log: Vec<VoiceRequest>,
    queued: BTreeMap<RequestKind, VecDeque<ApiResult>>,
    defaults: BTreeMap<RequestKind, ApiResult>,
    held: bool,
    waiting: Vec<(Slot, ApiResult)>,
}

/// A scripted sidecar. Each request takes the next queued answer for its
/// kind, else that kind's default. Built-in defaults: `Fetch` answers
/// "not joined", `Join` 404, `DrainSignals` an empty list, the rest
/// `{ok: true}`. While held, answers wait for [`release`](Self::release).
#[derive(Clone, Default)]
pub struct FakeVoiceApi {
    state: Arc<Mutex<ApiState>>,
}

impl FakeVoiceApi {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue one answer for the next request of `kind`.
    pub fn push(&self, kind: RequestKind, answer: ApiResult) -> &Self {
        self.state
            .lock()
            .unwrap()
            .queued
            .entry(kind)
            .or_default()
            .push_back(answer);
        self
    }

    /// Answer every request of `kind` with `answer` once the queue is empty.
    pub fn set_default(&self, kind: RequestKind, answer: ApiResult) -> &Self {
        self.state.lock().unwrap().defaults.insert(kind, answer);
        self
    }

    /// Hold answers back until [`release`](Self::release).
    pub fn hold(&self, on: bool) {
        self.state.lock().unwrap().held = on;
    }

    /// Deliver every held answer.
    pub fn release(&self) {
        let waiting = std::mem::take(&mut self.state.lock().unwrap().waiting);
        for (slot, answer) in waiting {
            *slot.lock().unwrap() = Some(answer);
        }
    }

    /// Every request so far.
    pub fn requests(&self) -> Vec<VoiceRequest> {
        self.state.lock().unwrap().log.clone()
    }

    /// Requests of one kind so far.
    pub fn of(&self, kind: RequestKind) -> Vec<VoiceRequest> {
        self.requests()
            .into_iter()
            .filter(|r| r.kind() == kind)
            .collect()
    }

    pub fn count(&self, kind: RequestKind) -> usize {
        self.of(kind).len()
    }

    pub fn clear_log(&self) {
        self.state.lock().unwrap().log.clear();
    }
}

fn builtin_default(kind: RequestKind) -> ApiResult {
    match kind {
        RequestKind::Fetch => {
            Ok(json!({"type": "GroupVoice", "data": {"joined": false, "members": []}}))
        }
        RequestKind::Join => Err(ApiError::new(404, "Group not found")),
        RequestKind::DrainSignals => Ok(json!({"type": "GroupVoiceSignals", "data": []})),
        RequestKind::Leave => {
            Ok(json!({"type": "GroupVoice", "data": {"joined": false, "members": []}}))
        }
        _ => Ok(json!({"data": {"ok": true}})),
    }
}

struct FakeCall(Slot);

impl VoiceCall for FakeCall {
    fn take(&mut self) -> Option<ApiResult> {
        self.0.lock().unwrap().take()
    }
}

impl VoiceApi for FakeVoiceApi {
    fn start(&mut self, req: &VoiceRequest) -> Box<dyn VoiceCall> {
        let mut st = self.state.lock().unwrap();
        st.log.push(req.clone());
        let kind = req.kind();
        let answer = st
            .queued
            .get_mut(&kind)
            .and_then(VecDeque::pop_front)
            .or_else(|| st.defaults.get(&kind).cloned())
            .unwrap_or_else(|| builtin_default(kind));
        let slot: Slot = Arc::new(Mutex::new(None));
        if st.held {
            st.waiting.push((Arc::clone(&slot), answer));
        } else {
            *slot.lock().unwrap() = Some(answer);
        }
        Box::new(FakeCall(slot))
    }
}

/// What a [`FakeMesh`] saw.
#[derive(Debug, Default)]
pub struct MeshState {
    /// `add_peer` calls in order: (peer, we_offer).
    pub added: Vec<(PeerInfo, bool)>,
    pub removed: Vec<String>,
    pub handled: Vec<(String, Signal)>,
    pub sent_audio: Vec<OpusPacket>,
    /// Queue here what the mesh "wants to send".
    pub outgoing: Vec<(String, Signal)>,
    /// Queue here what the mesh "received".
    pub received: Vec<RemotePacket>,
    /// Current links (kept in step with add/remove/handle).
    pub links: BTreeMap<String, PeerLink>,
    pub closed: bool,
}

/// A mesh that records calls. A signal from an unknown peer creates a
/// link, as the real mesh does.
#[derive(Clone, Default)]
pub struct FakeMesh {
    pub state: Arc<Mutex<MeshState>>,
}

impl FakeMesh {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut MeshState) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }
}

impl Mesh for FakeMesh {
    fn add_peer(&mut self, peer: PeerInfo, we_offer: bool) {
        self.with(|s| {
            s.links
                .insert(peer.webrtc_peer_id.clone(), PeerLink::Connecting);
            s.added.push((peer, we_offer));
        });
    }
    fn remove_peer(&mut self, id: &str) {
        self.with(|s| {
            s.links.remove(id);
            s.removed.push(id.to_string());
        });
    }
    fn handle_signal(&mut self, from: &str, signal: Signal) {
        self.with(|s| {
            s.links
                .entry(from.to_string())
                .or_insert(PeerLink::Connecting);
            s.handled.push((from.to_string(), signal));
        });
    }
    fn take_outgoing(&mut self) -> Vec<(String, Signal)> {
        self.with(|s| std::mem::take(&mut s.outgoing))
    }
    fn send_audio(&mut self, packet: &OpusPacket) {
        self.with(|s| s.sent_audio.push(packet.clone()));
    }
    fn take_received(&mut self) -> Vec<RemotePacket> {
        self.with(|s| std::mem::take(&mut s.received))
    }
    fn peers(&self) -> Vec<PeerState> {
        self.state
            .lock()
            .unwrap()
            .links
            .iter()
            .map(|(id, link)| PeerState {
                webrtc_peer_id: id.clone(),
                link: *link,
            })
            .collect()
    }
    fn close(&mut self) {
        self.with(|s| {
            s.closed = true;
            s.links.clear();
        });
    }
}

/// What a [`FakeAudio`] saw.
#[derive(Debug, Default)]
pub struct AudioState {
    /// Queue here the "microphone" packets.
    pub encoded: Vec<OpusPacket>,
    pub level: f32,
    pub played: Vec<RemotePacket>,
    pub volumes: BTreeMap<String, f32>,
    pub deafened: bool,
    pub removed: Vec<String>,
    pub speaking: Vec<String>,
    pub stopped: bool,
}

#[derive(Clone, Default)]
pub struct FakeAudio {
    pub state: Arc<Mutex<AudioState>>,
}

impl FakeAudio {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut AudioState) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }
}

impl AudioIo for FakeAudio {
    fn take_encoded(&mut self) -> Vec<OpusPacket> {
        self.with(|s| std::mem::take(&mut s.encoded))
    }
    fn input_level(&self) -> f32 {
        self.state.lock().unwrap().level
    }
    fn play(&mut self, packet: RemotePacket) {
        self.with(|s| s.played.push(packet));
    }
    fn set_peer_volume(&mut self, id: &str, volume: f32) {
        self.with(|s| {
            s.volumes.insert(id.to_string(), volume);
        });
    }
    fn set_deafened(&mut self, on: bool) {
        self.with(|s| s.deafened = on);
    }
    fn remove_peer(&mut self, id: &str) {
        self.with(|s| s.removed.push(id.to_string()));
    }
    fn speaking_peers(&self) -> Vec<String> {
        self.state.lock().unwrap().speaking.clone()
    }
    fn stop(&mut self) {
        self.with(|s| s.stopped = true);
    }
}
