//! The talk gate: whether the microphone goes out right now.
//!
//! Ports the renderer's send rule (`VoiceMesh._wantSend` in
//! `functions/groupVoiceRtc.js`): nothing while muted or deafened; in
//! push-to-talk mode while the key is held; in VAD (voice activity
//! detection) mode while the VAD is open. The VAD samples the input level
//! every 50 ms (`VAD_TICK_MS`); a level at or above the sensitivity keeps it
//! open for 220 ms more (`VAD_HANGOVER_MS`). The sensitivity is the
//! threshold itself, on the `rmsFromTimeDomain` scale, clamped 0.02..1.
//!
//! Pure: time comes in as milliseconds. [`TalkGate::tick`] reports the
//! edges of `transmitting` so the session can publish speaking.

use crate::settings::{TalkMode, VoiceSettings, VAD_MAX, VAD_MIN};

pub const VAD_TICK_MS: u64 = 50;
pub const VAD_HANGOVER_MS: u64 = 220;

#[derive(Debug, Clone)]
pub struct TalkGate {
    mode: TalkMode,
    sensitivity: f64,
    ptt_held: bool,
    muted: bool,
    deafened: bool,
    vad_open: bool,
    /// Last instant the VAD stays open; `None` before any loud sample.
    vad_until: Option<u64>,
    /// When the VAD last sampled; `None` samples on the next tick.
    vad_sampled: Option<u64>,
    /// `transmitting` as last reported by `tick`.
    reported: bool,
}

impl TalkGate {
    pub fn new(settings: &VoiceSettings) -> Self {
        let mut g = TalkGate {
            mode: settings.mode,
            sensitivity: 0.12,
            ptt_held: false,
            muted: settings.muted,
            deafened: settings.deafened,
            vad_open: false,
            vad_until: None,
            vad_sampled: None,
            reported: false,
        };
        g.set_sensitivity(settings.vad_sensitivity);
        g
    }

    /// Take mode and sensitivity from new settings (mute and deafen stay
    /// as the operator toggled them in this session).
    pub fn apply_settings(&mut self, settings: &VoiceSettings) {
        self.set_mode(settings.mode);
        self.set_sensitivity(settings.vad_sensitivity);
    }

    pub fn set_mode(&mut self, mode: TalkMode) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        // `_teardownVad` / `_setupVad`: a fresh, closed VAD either way.
        self.vad_open = false;
        self.vad_until = None;
        self.vad_sampled = None;
        if mode == TalkMode::Vad {
            self.ptt_held = false;
        }
    }

    /// `setVadSensitivity`: ignored unless finite; clamped.
    pub fn set_sensitivity(&mut self, v: f64) {
        if v.is_finite() {
            self.sensitivity = v.clamp(VAD_MIN, VAD_MAX);
        }
    }

    /// The push-to-talk key (or button). Ignored in VAD mode, as Electron
    /// `setPtt` is.
    pub fn set_ptt(&mut self, held: bool) {
        if self.mode == TalkMode::Ptt {
            self.ptt_held = held;
        }
    }

    pub fn set_muted(&mut self, on: bool) {
        self.muted = on;
    }

    /// Deafen also releases the push-to-talk key (Electron `toggleDeafen`).
    pub fn set_deafened(&mut self, on: bool) {
        self.deafened = on;
        if on {
            self.ptt_held = false;
        }
    }

    /// Run the VAD when a sample is due and report a change of
    /// [`transmitting`](Self::transmitting) since the last call:
    /// `Some(true)` started, `Some(false)` stopped.
    pub fn tick(&mut self, now_ms: u64, level: f32) -> Option<bool> {
        if self.mode == TalkMode::Vad
            && self
                .vad_sampled
                .is_none_or(|t| now_ms.saturating_sub(t) >= VAD_TICK_MS)
        {
            self.vad_sampled = Some(now_ms);
            // Compare on the f32 scale the level comes in, so a level equal to
            // the sensitivity opens it (`>=`).
            if level >= self.sensitivity as f32 {
                self.vad_until = Some(now_ms + VAD_HANGOVER_MS);
            }
            self.vad_open = self.vad_until.is_some_and(|u| now_ms <= u);
        }
        let now = self.transmitting();
        if now != self.reported {
            self.reported = now;
            Some(now)
        } else {
            None
        }
    }

    /// Whether microphone audio goes out now.
    pub fn transmitting(&self) -> bool {
        if self.muted || self.deafened {
            return false;
        }
        match self.mode {
            TalkMode::Vad => self.vad_open,
            TalkMode::Ptt => self.ptt_held,
        }
    }

    pub fn mode(&self) -> TalkMode {
        self.mode
    }
    pub fn sensitivity(&self) -> f64 {
        self.sensitivity
    }
    pub fn ptt_held(&self) -> bool {
        self.ptt_held
    }
    pub fn muted(&self) -> bool {
        self.muted
    }
    pub fn deafened(&self) -> bool {
        self.deafened
    }
    pub fn vad_open(&self) -> bool {
        self.vad_open
    }
}
