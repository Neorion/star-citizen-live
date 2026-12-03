//! Test helpers: peers, a signal pump that round-trips every signal through
//! JSON (the sidecar wire), and polling with a deadline.
#![allow(dead_code)]

use gc_voice::{Mesh, PeerInfo, PeerLink, Signal};
use gc_voice_rtc::{MeshConfig, RtcMesh};
use std::time::{Duration, Instant};

pub fn peer(n: char, joined_at: u64) -> PeerInfo {
    PeerInfo {
        webrtc_peer_id: format!("gv-{}", n.to_string().repeat(64)),
        joined_at,
        pubkey: String::new(),
    }
}

pub fn mesh() -> RtcMesh {
    RtcMesh::new(MeshConfig::loopback())
}

/// Serialize to the sidecar JSON and back, as the Hub relay would.
pub fn wire(signal: &Signal) -> Signal {
    let json = serde_json::to_string(signal).expect("serialize");
    let v: serde_json::Value = serde_json::from_str(&json).expect("json");
    assert!(v["type"] == "sdp" || v["type"] == "ice", "{json}");
    serde_json::from_str(&json).expect("deserialize")
}

/// A named node in a test room.
pub struct Node {
    pub info: PeerInfo,
    pub mesh: RtcMesh,
}

impl Node {
    pub fn new(n: char, joined_at: u64) -> Self {
        Self {
            info: peer(n, joined_at),
            mesh: mesh(),
        }
    }
    pub fn id(&self) -> &str {
        &self.info.webrtc_peer_id
    }
    pub fn link_to(&self, other: &Node) -> Option<PeerLink> {
        self.mesh
            .peers()
            .into_iter()
            .find(|p| p.webrtc_peer_id == other.id())
            .map(|p| p.link)
    }
}

/// Deliver every outgoing signal (through JSON) to its target node, once.
/// Returns how many were delivered.
pub fn pump(nodes: &mut [Node]) -> usize {
    let mut moved = Vec::new();
    for n in nodes.iter_mut() {
        let from = n.id().to_string();
        for (to, s) in n.mesh.take_outgoing() {
            moved.push((from.clone(), to, wire(&s)));
        }
    }
    let count = moved.len();
    for (from, to, s) in moved {
        if let Some(t) = nodes.iter_mut().find(|n| n.id() == to) {
            t.mesh.handle_signal(&from, s);
        }
    }
    count
}

/// Pump signals until `done` is true or the deadline passes.
pub fn pump_until(nodes: &mut [Node], secs: u64, mut done: impl FnMut(&[Node]) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        pump(nodes);
        if done(nodes) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// Every node sees every other node as connected.
pub fn all_connected(nodes: &[Node]) -> bool {
    nodes.iter().all(|a| {
        nodes
            .iter()
            .filter(|b| b.id() != a.id())
            .all(|b| a.link_to(b) == Some(PeerLink::Connected))
    })
}

/// Have every pair link up the way the session does: each side adds the
/// other with the Electron offer rule.
pub fn join_all(nodes: &mut [Node]) {
    let infos: Vec<PeerInfo> = nodes.iter().map(|n| n.info.clone()).collect();
    for n in nodes.iter_mut() {
        for other in &infos {
            if other.webrtc_peer_id != n.info.webrtc_peer_id {
                let offer = gc_voice::should_offer(&n.info, other);
                n.mesh.add_peer(other.clone(), offer);
            }
        }
    }
}

pub fn wait_for(secs: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}
