//! The contract every voice crate builds against. Change only with the lead.

use serde::{Deserialize, Serialize};

/// Most peers in one room (Electron `ROOM_CAP`).
pub const ROOM_CAP: usize = 8;
/// Opus frame length used everywhere: 20 ms at 48 kHz mono.
pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME_MS: u32 = 20;
pub const FRAME_SAMPLES: usize = 960;
/// STUN (Session Traversal Utilities for NAT) server the Electron renderer uses.
pub const STUN_URL: &str = "stun:stun.l.google.com:19302";

/// SDP as the browser's `RTCSessionDescription.toJSON()` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionDescription {
    /// "offer" or "answer" (others ignored).
    #[serde(rename = "type")]
    pub kind: String,
    pub sdp: String,
}

/// ICE candidate as the browser's `RTCIceCandidate.toJSON()` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IceCandidate {
    pub candidate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdp_mid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdp_m_line_index: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username_fragment: Option<String>,
}

/// One signal between two peers. Wire shape matches the Electron renderer
/// (`functions/groupVoiceRtc.js`): `{type:"sdp", sdp:{type,sdp}}` or
/// `{type:"ice", candidate:{...}}`. Extra fields the Hub adds are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Signal {
    Sdp { sdp: SessionDescription },
    Ice { candidate: IceCandidate },
}

/// A remote room member as the mesh needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerInfo {
    /// Hub WebRTC peer id, `gv-` + x-only pubkey.
    pub webrtc_peer_id: String,
    /// Milliseconds since the Unix epoch when they joined.
    pub joined_at: u64,
    /// Member pubkey (for labels); may be empty.
    pub pubkey: String,
}

/// Connection state the UI shows per peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerLink {
    Connecting,
    Connected,
    Failed,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerState {
    pub webrtc_peer_id: String,
    pub link: PeerLink,
}

/// One encoded Opus packet (20 ms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpusPacket {
    pub data: Vec<u8>,
}

/// An Opus packet received from a peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePacket {
    pub from_peer_id: String,
    /// RTP sequence number, for the jitter buffer.
    pub seq: u16,
    pub packet: OpusPacket,
}

/// The WebRTC mesh (implemented by `gc-voice-rtc`). All calls are cheap and
/// non-blocking; the implementation owns its own threads/runtime.
pub trait Mesh: Send {
    /// Start a link to `peer`. When `we_offer` is true this side creates the
    /// offer (Electron rule: [`should_offer`]).
    fn add_peer(&mut self, peer: PeerInfo, we_offer: bool);
    fn remove_peer(&mut self, webrtc_peer_id: &str);
    /// Feed a signal that came from `from_peer_id` via the sidecar. A signal
    /// from an unknown peer creates the link as the answering side.
    fn handle_signal(&mut self, from_peer_id: &str, signal: Signal);
    /// Signals to send out, as (to_peer_id, signal).
    fn take_outgoing(&mut self) -> Vec<(String, Signal)>;
    /// Send one packet to every connected peer.
    fn send_audio(&mut self, packet: &OpusPacket);
    /// Packets received since the last call.
    fn take_received(&mut self) -> Vec<RemotePacket>;
    fn peers(&self) -> Vec<PeerState>;
    /// Close every link.
    fn close(&mut self);
}

/// Audio in/out (implemented by `gc-audio`).
pub trait AudioIo: Send {
    /// Encoded microphone frames since the last call (always produced while
    /// running, so the level meter works; the caller drops them when not
    /// transmitting).
    fn take_encoded(&mut self) -> Vec<OpusPacket>;
    /// Input level of the latest frame, 0.0..=1.0, on the same scale as the
    /// Electron renderer's `rmsFromTimeDomain` (so VAD sensitivity matches).
    fn input_level(&self) -> f32;
    /// Queue a received packet for playback.
    fn play(&mut self, packet: RemotePacket);
    fn set_peer_volume(&mut self, webrtc_peer_id: &str, volume: f32);
    fn set_deafened(&mut self, on: bool);
    fn remove_peer(&mut self, webrtc_peer_id: &str);
    /// Peers whose decoded audio was above the speaking threshold recently.
    fn speaking_peers(&self) -> Vec<String>;
    fn stop(&mut self);
}

/// Electron `shouldOffer`: the earlier joiner offers; ties go to the smaller
/// peer id.
pub fn should_offer(local: &PeerInfo, remote: &PeerInfo) -> bool {
    if local.joined_at != remote.joined_at {
        return local.joined_at < remote.joined_at;
    }
    local.webrtc_peer_id < remote.webrtc_peer_id
}

/// Electron `webrtcPeerIdFor`: `gv-` + the x-only (64 hex) pubkey.
pub fn webrtc_peer_id_for(pubkey: &str) -> Option<String> {
    let s = pubkey.trim().to_ascii_lowercase();
    let hex = |t: &str| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit());
    let x = if s.len() == 66 && (s.starts_with("02") || s.starts_with("03")) && hex(&s[2..]) {
        &s[2..]
    } else if hex(&s) {
        &s[..]
    } else {
        return None;
    };
    Some(format!("gv-{x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_wire_shape_matches_the_renderer() {
        let ice: Signal = serde_json::from_str(
            r#"{"type":"ice","candidate":{"candidate":"candidate:1 1 udp 2122260223 192.0.2.10 54321 typ host","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"abcd"},"fabric":{"v":1}}"#,
        )
        .unwrap();
        match &ice {
            Signal::Ice { candidate } => {
                assert_eq!(candidate.sdp_m_line_index, Some(0));
                assert_eq!(candidate.sdp_mid.as_deref(), Some("0"));
            }
            _ => panic!("not ice"),
        }
        let sdp = Signal::Sdp {
            sdp: SessionDescription {
                kind: "offer".into(),
                sdp: "v=0\r\n".into(),
            },
        };
        let v = serde_json::to_value(&sdp).unwrap();
        assert_eq!(v["type"], "sdp");
        assert_eq!(v["sdp"]["type"], "offer");
        assert_eq!(v["sdp"]["sdp"], "v=0\r\n");
    }

    #[test]
    fn offer_rule_matches_electron() {
        let a = PeerInfo {
            webrtc_peer_id: "gv-a".into(),
            joined_at: 10,
            pubkey: String::new(),
        };
        let b = PeerInfo {
            webrtc_peer_id: "gv-b".into(),
            joined_at: 20,
            pubkey: String::new(),
        };
        assert!(should_offer(&a, &b));
        assert!(!should_offer(&b, &a));
        let b2 = PeerInfo { joined_at: 10, ..b };
        assert!(should_offer(&a, &b2));
        assert!(!should_offer(&b2, &a));
    }

    #[test]
    fn peer_id_from_pubkey() {
        let x = "a".repeat(64);
        assert_eq!(
            webrtc_peer_id_for(&format!("02{x}")),
            Some(format!("gv-{x}"))
        );
        assert_eq!(
            webrtc_peer_id_for(&x.to_uppercase()),
            Some(format!("gv-{x}"))
        );
        assert_eq!(webrtc_peer_id_for("nope"), None);
    }
}
