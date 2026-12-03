//! The view model the widgets draw and the actions they return. The app
//! fills a [`VoiceView`] from the voice session each frame; the widgets never
//! talk to the session themselves.

use gc_ptt::PttBind;
use std::time::Duration;

/// Most members in a room (Electron `ROOM_CAP`).
pub const ROOM_CAP: usize = 8;
/// Per-peer volume range (1.0 = as received).
pub const VOLUME_MAX: f32 = 2.0;
/// The VAD (voice activity detection) slider range and step, as Electron's
/// settings panel.
pub const VAD_MIN: f32 = 0.04;
pub const VAD_MAX: f32 = 0.4;
pub const VAD_STEP: f32 = 0.02;
/// Input level that fills the meter (on the RMS scale VAD uses).
pub const METER_FULL: f32 = 0.5;
/// Repaint pace while someone is speaking (speaking dots).
pub const SPEAKING_REPAINT: Duration = Duration::from_millis(100);
/// Repaint pace for the live level meter while settings are open.
pub const METER_REPAINT: Duration = Duration::from_millis(50);

/// How the microphone opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TalkMode {
    /// Push-to-talk: hold the bind.
    #[default]
    Ptt,
    /// Voice activity: opens when the level passes the sensitivity.
    Vad,
}

/// A member's connection, as the mesh reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LinkState {
    #[default]
    Connecting,
    Connected,
    Failed,
    Closed,
}

impl LinkState {
    /// Short words for a member row; `None` when connected.
    pub fn note(self) -> Option<&'static str> {
        match self {
            LinkState::Connected => None,
            LinkState::Connecting => Some("connecting"),
            LinkState::Failed => Some("no link"),
            LinkState::Closed => Some("left"),
        }
    }
}

/// One room member (the local user included, with `is_me`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VoiceMember {
    /// Stable id (the WebRTC peer id), passed back in actions.
    pub id: String,
    /// Handle, or a short key when there is none.
    pub label: String,
    pub speaking: bool,
    pub link: LinkState,
    /// 0.0 ..= [`VOLUME_MAX`].
    pub volume: f32,
    pub is_me: bool,
}

/// An audio device the user can pick.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Device {
    pub id: String,
    pub label: String,
}

/// The local user's side.
#[derive(Debug, Clone, PartialEq)]
pub struct MeView {
    pub mode: TalkMode,
    pub bind: PttBind,
    /// Push-to-talk is held (key, or the panel's hold button).
    pub ptt_held: bool,
    /// The microphone is being sent.
    pub transmitting: bool,
    /// Latest input level, 0.0 ..= 1.0 (RMS scale).
    pub input_level: f32,
    pub muted: bool,
    pub deafened: bool,
    pub input_devices: Vec<Device>,
    pub output_devices: Vec<Device>,
    /// `None` = system default.
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub vad_sensitivity: f32,
    /// "Press a key" is waiting for the new bind.
    pub capturing_bind: bool,
    /// A note under the bind, for example that push-to-talk works only
    /// while this window has focus, or that macOS needs Input Monitoring.
    pub ptt_note: Option<String>,
}

impl Default for MeView {
    fn default() -> Self {
        MeView {
            mode: TalkMode::Ptt,
            bind: PttBind::default(),
            ptt_held: false,
            transmitting: false,
            input_level: 0.0,
            muted: false,
            deafened: false,
            input_devices: Vec::new(),
            output_devices: Vec::new(),
            input_device: None,
            output_device: None,
            vad_sensitivity: 0.12,
            capturing_bind: false,
            ptt_note: None,
        }
    }
}

/// Everything the voice widgets show.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VoiceView {
    /// The group whose room we are in (or joining).
    pub group_id: Option<String>,
    pub room_name: String,
    pub joined: bool,
    /// A join or leave is in flight.
    pub busy: bool,
    pub error: Option<String>,
    pub members: Vec<VoiceMember>,
    pub me: MeView,
    /// The microphone test runs (out of voice): `me.input_level` is live.
    pub mic_test: bool,
}

/// What the user asked for. The app performs it and updates the view.
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceAction {
    /// Join the voice room of this group.
    Join(String),
    Leave,
    ToggleMute,
    ToggleDeafen,
    SetPeerVolume {
        peer_id: String,
        volume: f32,
    },
    SetMode(TalkMode),
    SetVadSensitivity(f32),
    BeginBindCapture,
    SetBind(PttBind),
    CancelBindCapture,
    /// `None` = system default.
    SetInputDevice(Option<String>),
    SetOutputDevice(Option<String>),
    /// The panel's hold-to-talk button went down or up.
    HoldToTalk(bool),
    /// Open the voice room's group (the panel's group button).
    OpenGroup,
    /// Settings' "Test microphone" toggle (out of voice only).
    SetMicTest(bool),
}

impl VoiceView {
    /// Whether the user is in this group's room.
    pub fn joined_to(&self, group_id: &str) -> bool {
        self.joined && self.group_id.as_deref() == Some(group_id)
    }

    /// `Demo Wing · 3/8` (Electron's group label).
    pub fn room_label(&self) -> String {
        let name = if self.room_name.trim().is_empty() {
            "Voice"
        } else {
            self.room_name.trim()
        };
        format!("{name} \u{b7} {}/{ROOM_CAP}", self.members.len())
    }

    /// Anyone in the room speaking, the local user (transmitting) included.
    pub fn anyone_speaking(&self) -> bool {
        self.me.transmitting || self.members.iter().any(|m| m.speaking)
    }

    /// When the widgets should ask for the next frame: only while something
    /// on screen is live (someone speaking, or the level meter while the
    /// settings are open and the microphone runs, in a call or the
    /// microphone test). `None` = no repaint; the
    /// app wakes the UI itself when the session changes.
    pub fn repaint_after(&self, settings_open: bool) -> Option<Duration> {
        if !self.joined {
            return (settings_open && self.mic_test).then_some(METER_REPAINT);
        }
        if settings_open {
            return Some(METER_REPAINT);
        }
        self.anyone_speaking().then_some(SPEAKING_REPAINT)
    }
}

impl MeView {
    /// One line on what the microphone does now.
    pub fn status(&self) -> String {
        if self.deafened {
            "Deafened".into()
        } else if self.muted {
            "Muted".into()
        } else if self.transmitting {
            "Talking".into()
        } else if self.mode == TalkMode::Vad {
            "Voice activity".into()
        } else {
            format!("Hold {} to talk", self.bind.label())
        }
    }
}

/// The meter's fill for an input level, 0.0 ..= 1.0.
pub fn meter_fraction(level: f32) -> f32 {
    if level.is_nan() {
        return 0.0;
    }
    (level / METER_FULL).clamp(0.0, 1.0)
}

/// Snap a slider value to Electron's VAD range and step.
pub fn snap_vad(v: f32) -> f32 {
    let v = if v.is_nan() {
        VAD_MIN
    } else {
        v.clamp(VAD_MIN, VAD_MAX)
    };
    let steps = ((v - VAD_MIN) / VAD_STEP).round();
    (VAD_MIN + steps * VAD_STEP).clamp(VAD_MIN, VAD_MAX)
}
