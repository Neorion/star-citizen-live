//! The sidecar's group-voice routes, as `functions/groupVoiceClient.js`
//! calls them, over the app's non-blocking [`Remote`].
//!
//! A [`VoiceApi`] starts a request and hands back a [`VoiceCall`] to poll;
//! nothing blocks. [`RemoteVoiceApi`] is the real one; the scripted fake is
//! `testing::FakeVoiceApi`.

use crate::api::Signal;
use crate::settings::{VoiceSettings, SETTINGS_PATH};
use gc_model::{ApiError, ApiResult};
use gc_screen::remote::{Method, Pending, Remote};
use serde_json::{json, Map, Value};
use std::fmt;
use std::time::Duration;

/// Route prefix (`groupVoiceClient.js` `BASE`).
pub const BASE: &str = "/services/star-citizen";

/// `encodeURIComponent`.
pub fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What a request is, for scripting and bookkeeping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RequestKind {
    Fetch,
    Join,
    Leave,
    Signal,
    DrainSignals,
    Speaking,
    SaveSettings,
}

/// One call to the sidecar.
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceRequest {
    /// `GET /voice`: the `GroupVoice` snapshot (`fetchVoice`).
    Fetch,
    /// `POST /groups/:id/voice/join` (`joinVoice`). `pubkey` is the
    /// claimed member key (the unlocked wallet), `handle` the display name.
    Join {
        group_id: String,
        pubkey: Option<String>,
        handle: Option<String>,
    },
    /// `POST /voice/leave`, or `/groups/:id/voice/leave` (`leaveVoice`).
    Leave { group_id: Option<String> },
    /// `POST /groups/:id/voice/signal` (`sendVoiceSignal`).
    Signal {
        group_id: String,
        to_peer_id: String,
        signal: Signal,
    },
    /// `GET /voice/signals` (`fetchVoiceSignals`).
    DrainSignals,
    /// `POST /groups/:id/voice/speaking` (`publishSpeaking`).
    Speaking { group_id: String, speaking: bool },
    /// `PUT /settings/voice {value}` (Settings screen `putVoice`).
    SaveSettings(VoiceSettings),
}

impl VoiceRequest {
    pub fn kind(&self) -> RequestKind {
        match self {
            VoiceRequest::Fetch => RequestKind::Fetch,
            VoiceRequest::Join { .. } => RequestKind::Join,
            VoiceRequest::Leave { .. } => RequestKind::Leave,
            VoiceRequest::Signal { .. } => RequestKind::Signal,
            VoiceRequest::DrainSignals => RequestKind::DrainSignals,
            VoiceRequest::Speaking { .. } => RequestKind::Speaking,
            VoiceRequest::SaveSettings(_) => RequestKind::SaveSettings,
        }
    }

    pub fn method(&self) -> Method {
        match self {
            VoiceRequest::Fetch | VoiceRequest::DrainSignals => Method::Get,
            VoiceRequest::SaveSettings(_) => Method::Put,
            _ => Method::Post,
        }
    }

    pub fn path(&self) -> String {
        let group = |id: &str, action: &str| {
            format!("{BASE}/groups/{}/voice/{action}", encode_component(id))
        };
        match self {
            VoiceRequest::Fetch => format!("{BASE}/voice"),
            VoiceRequest::Join { group_id, .. } => group(group_id, "join"),
            VoiceRequest::Leave { group_id: None } => format!("{BASE}/voice/leave"),
            VoiceRequest::Leave { group_id: Some(id) } => group(id, "leave"),
            VoiceRequest::Signal { group_id, .. } => group(group_id, "signal"),
            VoiceRequest::DrainSignals => format!("{BASE}/voice/signals"),
            VoiceRequest::Speaking { group_id, .. } => group(group_id, "speaking"),
            VoiceRequest::SaveSettings(_) => SETTINGS_PATH.to_string(),
        }
    }

    pub fn body(&self) -> Option<Value> {
        match self {
            VoiceRequest::Fetch | VoiceRequest::DrainSignals => None,
            VoiceRequest::Join { pubkey, handle, .. } => {
                let mut m = Map::new();
                if let Some(h) = handle {
                    m.insert("handle".into(), json!(h));
                }
                if let Some(p) = pubkey {
                    m.insert("pubkey".into(), json!(p));
                }
                Some(Value::Object(m))
            }
            VoiceRequest::Leave { .. } => Some(json!({})),
            VoiceRequest::Signal {
                to_peer_id, signal, ..
            } => Some(json!({ "toPeerId": to_peer_id, "signal": signal })),
            VoiceRequest::Speaking { speaking, .. } => Some(json!({ "speaking": speaking })),
            VoiceRequest::SaveSettings(s) => Some(s.persist_request().1),
        }
    }
}

/// A request in flight.
pub trait VoiceCall: Send {
    /// The answer once it has arrived (then `None` again).
    fn take(&mut self) -> Option<ApiResult>;
    /// Wait up to `timeout` (never from the UI thread; app quit only).
    fn wait(&mut self, _timeout: Duration) -> Option<ApiResult> {
        self.take()
    }
}

/// Starts voice requests.
pub trait VoiceApi: Send {
    fn start(&mut self, req: &VoiceRequest) -> Box<dyn VoiceCall>;
}

/// The voice API over the app's [`Remote`] (worker threads; answers wake
/// the UI through the remote's repaint callback).
#[derive(Clone)]
pub struct RemoteVoiceApi {
    remote: Remote,
}

impl RemoteVoiceApi {
    pub fn new(remote: Remote) -> Self {
        RemoteVoiceApi { remote }
    }
}

struct RemoteCall(Pending);

impl VoiceCall for RemoteCall {
    fn take(&mut self) -> Option<ApiResult> {
        self.0.take()
    }
    fn wait(&mut self, timeout: Duration) -> Option<ApiResult> {
        self.0.wait(timeout);
        self.0.take()
    }
}

impl VoiceApi for RemoteVoiceApi {
    fn start(&mut self, req: &VoiceRequest) -> Box<dyn VoiceCall> {
        let body = req.body();
        Box::new(RemoteCall(self.remote.request(
            req.method(),
            &req.path(),
            body.as_ref(),
        )))
    }
}

/// Why a voice request failed, in the terms the operator acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceError {
    /// 401: no identity unlocked.
    IdentityLocked,
    /// 403: not a member of the group.
    NotMember,
    /// 409 "voice room is full".
    RoomFull,
    /// 404: the group is unknown to the sidecar.
    GroupNotFound,
    /// The sidecar is not running or not reachable.
    SidecarDown(String),
    /// Another 409 (e.g. "joined to a different room").
    Conflict(String),
    /// Microphone, speakers or the WebRTC (Web Real-Time Communication)
    /// stack could not start.
    Media(String),
    /// The sidecar no longer lists this app in the room.
    Dropped,
    Other {
        status: u16,
        message: String,
    },
}

fn error_message(e: &ApiError) -> String {
    e.body
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

impl VoiceError {
    pub fn from_api(e: &ApiError) -> VoiceError {
        let msg = error_message(e);
        match e.status {
            401 => VoiceError::IdentityLocked,
            403 => VoiceError::NotMember,
            409 if msg.contains("full") => VoiceError::RoomFull,
            409 => VoiceError::Conflict(msg),
            404 if msg.contains("Group not found") => VoiceError::GroupNotFound,
            503 if !msg.contains("Group system") => VoiceError::SidecarDown(msg),
            status => VoiceError::Other {
                status,
                message: if msg.is_empty() {
                    format!("HTTP {status}")
                } else {
                    msg
                },
            },
        }
    }
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VoiceError::IdentityLocked => f.write_str("Unlock your identity to use voice"),
            VoiceError::NotMember => {
                f.write_str("Only members of this group can join its voice room")
            }
            VoiceError::RoomFull => write!(f, "Voice room is full ({} max)", crate::api::ROOM_CAP),
            VoiceError::GroupNotFound => f.write_str("Group not found"),
            VoiceError::SidecarDown(_) => {
                f.write_str("The sidecar is not running; voice is unavailable")
            }
            VoiceError::Conflict(m) => f.write_str(m),
            VoiceError::Media(m) => write!(f, "Voice could not start: {m}"),
            VoiceError::Dropped => {
                f.write_str("Voice ended: the sidecar no longer lists you in the room")
            }
            VoiceError::Other { message, .. } => f.write_str(message),
        }
    }
}

impl std::error::Error for VoiceError {}
