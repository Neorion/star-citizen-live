//! Between the voice session and the voice widgets: [`voice_view`] maps
//! the runtime's [`VoiceState`] (plus the app's own bits: per-peer volume,
//! devices, bind capture) into a [`VoiceView`], and [`VoiceUi::apply`] maps
//! each [`VoiceAction`] back to a session command or a settings save.

use super::runtime::{from_ptt_bind, to_ptt_bind, PttStatus, VoiceRuntime, VoiceState};
use gc_audio::DeviceList;
use gc_ptt::egui_keys::InWindowPtt;
use gc_screens_voice::model::{
    Device, LinkState, MeView, TalkMode as ViewMode, VoiceAction, VoiceMember as ViewMember,
    VoiceView,
};
use gc_voice::session::{Phase, VoiceCommand};
use gc_voice::settings::{TalkMode, VoiceSettings};
use gc_voice::PeerLink;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A slider drag saves once it rests this long (not one save per frame).
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

/// The bits of the view the app keeps itself.
#[derive(Debug, Clone, Default)]
pub struct Local {
    /// Per-peer volume, 0..=2 (1 = as received).
    pub volumes: BTreeMap<String, f32>,
    pub devices: Option<DeviceList>,
    pub capturing_bind: bool,
    /// A settings change not saved yet (shown already).
    pub pending: Option<VoiceSettings>,
}

fn link(l: Option<PeerLink>, is_me: bool) -> LinkState {
    if is_me {
        return LinkState::Connected;
    }
    match l {
        Some(PeerLink::Connected) => LinkState::Connected,
        Some(PeerLink::Failed) => LinkState::Failed,
        Some(PeerLink::Closed) => LinkState::Closed,
        Some(PeerLink::Connecting) | None => LinkState::Connecting,
    }
}

fn devices(names: &[String]) -> Vec<Device> {
    names
        .iter()
        .map(|n| Device {
            id: n.clone(),
            label: n.clone(),
        })
        .collect()
}

/// The note under the bind: where push-to-talk is read.
pub fn ptt_note(status: &PttStatus) -> Option<String> {
    match status {
        PttStatus::InWindow(why) => Some(format!(
            "Push-to-talk works only while this window has focus ({why})."
        )),
        PttStatus::Global if gc_ptt::input_monitoring_allowed() == Some(false) => Some(
            "macOS needs Input Monitoring for push-to-talk in the game: System Settings, \
             Privacy & Security, Input Monitoring."
                .into(),
        ),
        _ => None,
    }
}

/// The widgets' view of the session.
pub fn voice_view(state: &VoiceState, local: &Local) -> VoiceView {
    let s = &state.session;
    let settings = local.pending.as_ref().unwrap_or(&s.settings);
    let members = s
        .members
        .iter()
        .map(|m| ViewMember {
            id: m.webrtc_peer_id.clone(),
            label: m.label.clone(),
            speaking: m.speaking,
            link: link(m.link, m.is_local),
            volume: local.volumes.get(&m.webrtc_peer_id).copied().unwrap_or(1.0),
            is_me: m.is_local,
        })
        .collect();
    let list = local.devices.clone().unwrap_or_default();
    VoiceView {
        group_id: s.group_id.clone(),
        room_name: s
            .group_name
            .clone()
            .or_else(|| s.group_id.clone())
            .unwrap_or_default(),
        joined: s.joined,
        busy: matches!(s.phase, Phase::Joining | Phase::Leaving),
        error: s.last_error.as_ref().map(ToString::to_string),
        members,
        me: MeView {
            mode: match settings.mode {
                TalkMode::Ptt => ViewMode::Ptt,
                TalkMode::Vad => ViewMode::Vad,
            },
            bind: to_ptt_bind(&settings.ptt_key),
            ptt_held: s.ptt_held,
            transmitting: s.transmitting,
            input_level: s.input_level,
            muted: s.muted,
            deafened: s.deafened,
            input_devices: devices(&list.inputs),
            output_devices: devices(&list.outputs),
            input_device: settings.input_device_id.clone(),
            output_device: settings.output_device_id.clone(),
            vad_sensitivity: settings.vad_sensitivity as f32,
            capturing_bind: local.capturing_bind,
            ptt_note: ptt_note(&state.ptt),
        },
    }
}

/// What an action needs from the shell.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    None,
    /// Open this route (the room's group page).
    Navigate(String),
}

/// The app's voice glue: the runtime handle, the local view bits, the
/// in-window push-to-talk fallback and the device list.
pub struct VoiceUi {
    runtime: VoiceRuntime,
    state: VoiceState,
    pub local: Local,
    pending_since: Option<Instant>,
    in_window: InWindowPtt,
    hold_button: bool,
    sent_ui_ptt: bool,
    devices_loading: Option<Arc<Mutex<Option<DeviceList>>>>,
    meter: bool,
}

impl VoiceUi {
    pub fn new(runtime: VoiceRuntime) -> Self {
        let state = runtime.state();
        VoiceUi {
            runtime,
            state,
            local: Local::default(),
            pending_since: None,
            in_window: InWindowPtt::default(),
            hold_button: false,
            sent_ui_ptt: false,
            devices_loading: None,
            meter: false,
        }
    }

    pub fn runtime(&self) -> &VoiceRuntime {
        &self.runtime
    }
    pub fn runtime_mut(&mut self) -> &mut VoiceRuntime {
        &mut self.runtime
    }

    /// The state as of the last [`VoiceUi::frame`].
    pub fn state(&self) -> &VoiceState {
        &self.state
    }

    pub fn view(&self) -> VoiceView {
        voice_view(&self.state, &self.local)
    }

    pub fn joined(&self) -> bool {
        self.state.session.joined
    }

    /// Ask the sidecar for the saved settings (and a room it still has us
    /// in). Sent when the sidecar comes up.
    pub fn refresh(&self) {
        self.runtime.command(VoiceCommand::Refresh);
    }

    /// Once per main-window frame: take the latest state, save a rested
    /// settings change, run the in-window push-to-talk, and keep the level
    /// meter live only while the Voice settings are on screen.
    pub fn frame(&mut self, ctx: &egui::Context, now: Instant, voice_settings_open: bool) {
        self.state = self.runtime.state();
        if let Some(t) = self.pending_since {
            let rest = now.saturating_duration_since(t);
            if rest >= SAVE_DEBOUNCE {
                self.flush();
            } else {
                ctx.request_repaint_after(SAVE_DEBOUNCE - rest);
            }
        }
        let meter = voice_settings_open && self.joined();
        if meter != self.meter {
            self.meter = meter;
            self.runtime.set_meter(meter);
        }
        if voice_settings_open && self.local.devices.is_none() {
            self.load_devices(ctx);
        }
        let loaded = self
            .devices_loading
            .as_ref()
            .and_then(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()).take());
        if let Some(list) = loaded {
            self.local.devices = Some(list);
            self.devices_loading = None;
        }
        let in_window = matches!(self.state.ptt, PttStatus::InWindow(_))
            && self.joined()
            && self.state.session.mode == TalkMode::Ptt
            && !self.local.capturing_bind;
        if in_window {
            let bind = to_ptt_bind(&self.state.session.settings.ptt_key);
            let (events, mods) = ctx.input(|i| (i.events.clone(), i.modifiers));
            self.in_window.update(&bind, &events, mods);
        } else {
            self.in_window.reset();
        }
        self.send_ui_ptt();
    }

    /// Forget the device list so the next open of the section lists again.
    pub fn forget_devices(&mut self) {
        if self.devices_loading.is_none() {
            self.local.devices = None;
        }
    }

    fn load_devices(&mut self, ctx: &egui::Context) {
        if self.devices_loading.is_some() {
            return;
        }
        let slot: Arc<Mutex<Option<DeviceList>>> = Arc::new(Mutex::new(None));
        self.devices_loading = Some(Arc::clone(&slot));
        let ctx = ctx.clone();
        // Listing can take a moment on some hosts; never on the UI thread.
        let _ = std::thread::Builder::new()
            .name("gc-voice-devices".into())
            .spawn(move || {
                let list = gc_audio::list_devices().unwrap_or_default();
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(list);
                ctx.request_repaint();
            });
    }

    fn send_ui_ptt(&mut self) {
        let held = self.hold_button || self.in_window.held();
        if held != self.sent_ui_ptt {
            self.sent_ui_ptt = held;
            self.runtime.set_ui_ptt(held);
        }
    }

    fn settings_now(&self) -> VoiceSettings {
        self.local
            .pending
            .clone()
            .unwrap_or_else(|| self.state.session.settings.clone())
    }

    fn save(&mut self, s: VoiceSettings, debounce: bool) {
        self.local.pending = Some(s);
        if debounce {
            self.pending_since = Some(Instant::now());
        } else {
            self.flush();
        }
    }

    fn flush(&mut self) {
        self.pending_since = None;
        if let Some(s) = self.local.pending.take() {
            self.state.session.settings = s.clone();
            self.runtime.command(VoiceCommand::SaveSettings(s));
        }
    }

    /// Carry out one widget action. `pubkey` and `handle` are the unlocked
    /// identity's, claimed on join.
    pub fn apply(
        &mut self,
        action: VoiceAction,
        pubkey: Option<String>,
        handle: Option<String>,
    ) -> Outcome {
        let s = &self.state.session;
        match action {
            VoiceAction::Join(group_id) => self.runtime.command(VoiceCommand::Join {
                group_id,
                pubkey,
                handle,
            }),
            VoiceAction::Leave => {
                self.hold_button = false;
                self.in_window.reset();
                self.send_ui_ptt();
                self.runtime.command(VoiceCommand::Leave);
            }
            VoiceAction::ToggleMute => self.runtime.command(VoiceCommand::SetMuted(!s.muted)),
            VoiceAction::ToggleDeafen => {
                self.runtime.command(VoiceCommand::SetDeafened(!s.deafened))
            }
            VoiceAction::SetPeerVolume { peer_id, volume } => {
                let volume = volume.clamp(0.0, gc_screens_voice::model::VOLUME_MAX);
                self.local.volumes.insert(peer_id.clone(), volume);
                self.runtime
                    .command(VoiceCommand::SetPeerVolume { peer_id, volume });
            }
            VoiceAction::SetMode(m) => {
                let mut n = self.settings_now();
                n.mode = match m {
                    ViewMode::Ptt => TalkMode::Ptt,
                    ViewMode::Vad => TalkMode::Vad,
                };
                self.save(n, false);
            }
            VoiceAction::SetVadSensitivity(v) => {
                let mut n = self.settings_now();
                n.vad_sensitivity = f64::from(v);
                self.save(n, true);
            }
            VoiceAction::BeginBindCapture => self.local.capturing_bind = true,
            VoiceAction::CancelBindCapture => self.local.capturing_bind = false,
            VoiceAction::SetBind(b) => {
                self.local.capturing_bind = false;
                let mut n = self.settings_now();
                n.ptt_key = from_ptt_bind(&b);
                self.save(n, false);
            }
            VoiceAction::SetInputDevice(d) => {
                let mut n = self.settings_now();
                n.input_device_id = d;
                self.save(n, false);
            }
            VoiceAction::SetOutputDevice(d) => {
                let mut n = self.settings_now();
                n.output_device_id = d;
                self.save(n, false);
            }
            VoiceAction::HoldToTalk(down) => {
                self.hold_button = down;
                self.send_ui_ptt();
            }
            VoiceAction::OpenGroup => {
                if let Some(g) = &s.group_id {
                    return Outcome::Navigate(format!(
                        "/groups/{}",
                        gc_voice::client::encode_component(g)
                    ));
                }
            }
        }
        Outcome::None
    }

    /// Leave on app quit.
    pub fn quit(&mut self) {
        self.runtime
            .quit(super::runtime::QUIT_LEAVE_WAIT + Duration::from_millis(500));
    }
}
