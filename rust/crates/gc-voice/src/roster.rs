//! The sidecar's `GroupVoice` snapshot and the roster diff.
//!
//! Shape: `functions/groupVoice.js` `snapshot` plus `settings` from
//! `groupVoiceHttp.js` `snapshotOf`, wrapped as `{type: "GroupVoice",
//! data}` by `GET /services/star-citizen/voice` and the join/leave routes.
//! Drained signals: `{type: "GroupVoiceSignals", data: [{fromPeerId,
//! toPeerId, signal}]}`.

use crate::api::{should_offer, webrtc_peer_id_for, PeerInfo, Signal};
use crate::settings::VoiceSettings;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// A number the sidecar wrote (an integer, maybe as a float); anything else 0.
fn lenient_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(match v {
        Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
            .unwrap_or(0),
        _ => 0,
    })
}

fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        _ => String::new(),
    })
}

fn lenient_opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) if !s.is_empty() => Some(s),
        _ => None,
    })
}

fn lenient_members<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<VoiceMember>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(a) => a
            .into_iter()
            .filter(Value::is_object)
            .filter_map(|m| serde_json::from_value(m).ok())
            .collect(),
        _ => Vec::new(),
    })
}

fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(d)? == Value::Bool(true))
}

/// One room member (`listMembers`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VoiceMember {
    #[serde(deserialize_with = "lenient_string")]
    pub pubkey: String,
    #[serde(deserialize_with = "lenient_string")]
    pub webrtc_peer_id: String,
    #[serde(deserialize_with = "lenient_opt_string")]
    pub handle: Option<String>,
    #[serde(deserialize_with = "lenient_u64")]
    pub joined_at: u64,
    /// Published speaking (sidecar keeps it 800 ms after each publish).
    #[serde(deserialize_with = "lenient_bool")]
    pub speaking: bool,
}

impl VoiceMember {
    /// The member's WebRTC peer id; derived from the pubkey when the row
    /// has none. Empty when neither gives one.
    pub fn peer_id(&self) -> String {
        if !self.webrtc_peer_id.is_empty() {
            return self.webrtc_peer_id.clone();
        }
        webrtc_peer_id_for(&self.pubkey).unwrap_or_default()
    }

    /// ActiveVoicePanel's label: handle, else the first 8 characters of
    /// the pubkey, else "member".
    pub fn label(&self) -> String {
        if let Some(h) = self.handle.as_deref().filter(|h| !h.is_empty()) {
            return h.to_string();
        }
        if !self.pubkey.is_empty() {
            return self.pubkey.chars().take(8).collect();
        }
        "member".into()
    }

    pub fn peer_info(&self) -> PeerInfo {
        PeerInfo {
            webrtc_peer_id: self.peer_id(),
            joined_at: self.joined_at,
            pubkey: self.pubkey.clone(),
        }
    }
}

fn default_cap() -> usize {
    crate::api::ROOM_CAP
}

/// `GroupVoice` data.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VoiceSnapshot {
    #[serde(deserialize_with = "lenient_bool")]
    pub joined: bool,
    #[serde(deserialize_with = "lenient_opt_string")]
    pub group_id: Option<String>,
    #[serde(deserialize_with = "lenient_opt_string")]
    pub group_name: Option<String>,
    /// The local WebRTC peer id while joined.
    #[serde(deserialize_with = "lenient_opt_string")]
    pub webrtc_peer_id: Option<String>,
    #[serde(deserialize_with = "lenient_u64")]
    pub joined_at: u64,
    #[serde(deserialize_with = "lenient_u64")]
    pub member_count: u64,
    #[serde(default = "default_cap")]
    pub cap: usize,
    #[serde(deserialize_with = "lenient_opt_string")]
    pub hub_origin: Option<String>,
    #[serde(deserialize_with = "lenient_members")]
    pub members: Vec<VoiceMember>,
    /// The saved voice settings (sanitized; defaults when absent).
    pub settings: VoiceSettings,
}

impl VoiceSnapshot {
    /// Read a route's answer: `data` when present (Electron
    /// `json.data || json`), else the body itself.
    pub fn from_response(body: &Value) -> Result<VoiceSnapshot, String> {
        let data = match body.get("data") {
            Some(d) if !d.is_null() => d,
            _ => body,
        };
        if !data.is_object() {
            return Err("unexpected voice answer".into());
        }
        let mut s: VoiceSnapshot =
            serde_json::from_value(data.clone()).map_err(|e| e.to_string())?;
        if s.cap == 0 {
            s.cap = crate::api::ROOM_CAP;
        }
        Ok(s)
    }

    /// The local member as the mesh's offer rule needs it, while joined.
    pub fn local_peer(&self) -> Option<PeerInfo> {
        if !self.joined {
            return None;
        }
        let id = self.webrtc_peer_id.clone().filter(|s| !s.is_empty())?;
        let pubkey = self
            .members
            .iter()
            .find(|m| m.peer_id() == id)
            .map(|m| m.pubkey.clone())
            .unwrap_or_default();
        Some(PeerInfo {
            webrtc_peer_id: id,
            joined_at: self.joined_at,
            pubkey,
        })
    }
}

/// One drained signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingSignal {
    pub from_peer_id: String,
    pub signal: Signal,
}

/// Read `GET /voice/signals` (`json.data || []`, or a bare array). Rows
/// without a sender or with a signal this side does not know are skipped.
pub fn parse_signals(body: &Value) -> Vec<IncomingSignal> {
    let rows = match body {
        Value::Array(a) => a.as_slice(),
        _ => match body.get("data") {
            Some(Value::Array(a)) => a.as_slice(),
            _ => &[],
        },
    };
    rows.iter()
        .filter_map(|row| {
            let from = row.get("fromPeerId")?.as_str()?.trim();
            if from.is_empty() {
                return None;
            }
            let signal: Signal = serde_json::from_value(row.get("signal")?.clone()).ok()?;
            Some(IncomingSignal {
                from_peer_id: from.to_string(),
                signal,
            })
        })
        .collect()
}

/// What the mesh must change to match the roster.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RosterDiff {
    /// New remote peers, each with "we offer" from [`should_offer`].
    pub add: Vec<(PeerInfo, bool)>,
    /// Linked peers no longer in the room.
    pub remove: Vec<String>,
}

/// Compare the room's members with the peers already `linked` (Electron
/// `syncMembers`): every remote member not linked is added, every linked
/// peer not in the room is removed. The local member is skipped.
pub fn diff_roster(
    local: &PeerInfo,
    linked: &BTreeSet<String>,
    members: &[VoiceMember],
) -> RosterDiff {
    let mut seen = BTreeSet::new();
    let mut out = RosterDiff::default();
    for m in members {
        let info = m.peer_info();
        let id = info.webrtc_peer_id.clone();
        if id.is_empty() || id == local.webrtc_peer_id || !seen.insert(id.clone()) {
            continue;
        }
        if !linked.contains(&id) {
            let offer = should_offer(local, &info);
            out.add.push((info, offer));
        }
    }
    out.remove = linked
        .iter()
        .filter(|id| !seen.contains(*id))
        .cloned()
        .collect();
    out
}
