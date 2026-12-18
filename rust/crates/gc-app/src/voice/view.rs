//! Between the voice session and the voice widgets: [`voice_view`] maps
//! the runtime's [`VoiceState`] (plus the app's own bits: per-peer volume,
//! devices, bind capture) into a [`VoiceView`], and [`VoiceUi::apply`] maps
//! each [`VoiceAction`] back to a session command or a settings save.

use super::runtime::{PttStatus, VoiceRuntime, VoiceState};
use gc_audio::DeviceList;
use gc_overlay::VoiceLine;
use gc_ptt::egui_keys::InWindowPtt;
use gc_screens_voice::model::{
    Device, LinkState, MeView, TalkMode as ViewMode, VoiceAction, VoiceMember as ViewMember,
    VoiceView,
};
use gc_voice::session::{Phase, SessionSnapshot, VoiceCommand};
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
        mic_test: s.mic_test,
        error: s
            .last_error
            .as_ref()
            .map(ToString::to_string)
            .or_else(|| s.media_error.clone()),
        members,
        me: MeView {
            mode: match settings.mode {
                TalkMode::Ptt => ViewMode::Ptt,
                TalkMode::Vad => ViewMode::Vad,
            },
            bind: settings.ptt_key.clone(),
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

/// The key a member's saved volume is kept under: their x-only pubkey (64
/// lower-case hex), so `02`/`03`-prefixed and x-only forms of one key share
/// a volume. From the member's pubkey, else from their WebRTC peer id
/// (`gv-` + x-only pubkey, Electron `webrtcPeerIdFor`).
pub fn volume_key(pubkey: &str, webrtc_peer_id: &str) -> Option<String> {
    let x_only = |k: &str| gc_voice::webrtc_peer_id_for(k).map(|id| id["gv-".len()..].to_string());
    x_only(pubkey).or_else(|| x_only(webrtc_peer_id.strip_prefix("gv-")?))
}

/// The group key of a group page route (`/groups/<id or slug>[/...]`),
/// percent-decoded.
pub fn group_from_route(route: &str) -> Option<String> {
    let rest = route.strip_prefix("/groups/")?;
    let key = rest.split(['/', '?', '#']).next().unwrap_or("");
    let bytes = key.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let key = String::from_utf8_lossy(&out).trim().to_string();
    (!key.is_empty()).then_some(key)
}

/// The overlay's voice line from the session while in a room (Electron
/// overlay `renderVoice`): `In voice · Wing · 2/8`, then the talk mode and
/// who is talking. `None` when not in a room.
pub fn overlay_line(s: &SessionSnapshot) -> Option<VoiceLine> {
    if !s.joined {
        return None;
    }
    let name = s
        .group_name
        .clone()
        .or_else(|| s.group_id.clone())
        .unwrap_or_else(|| "group".into());
    let mode = match s.mode {
        TalkMode::Vad => "Voice activity".to_string(),
        TalkMode::Ptt => format!("PTT {}", s.ptt_label),
    };
    let talking: Vec<&str> = s
        .members
        .iter()
        .filter(|m| m.speaking)
        .take(4)
        .map(|m| m.label.as_str())
        .collect();
    let detail = if talking.is_empty() {
        mode
    } else {
        format!("{mode} \u{b7} talking: {}", talking.join(", "))
    };
    Some(VoiceLine {
        joined: true,
        title: format!(
            "In voice \u{b7} {name} \u{b7} {}/{}",
            s.members.len(),
            s.cap
        ),
        detail: Some(detail),
    })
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
    /// Lists the audio devices (the system's by default; tests pass a
    /// fixed list so no real audio driver is touched).
    list_devices: DeviceLister,
    meter: bool,
    /// The group key (id or slug) the last join was asked with.
    join_key: Option<String>,
    /// The microphone test was asked for (closed when the section closes).
    mic_test_asked: bool,
    /// Per-member volume kept between sessions, by x-only pubkey (the
    /// app settings' `voice.peerVolumes`).
    saved_volumes: BTreeMap<String, f32>,
    saved_volumes_changed: bool,
}

/// How the Voice settings section lists audio devices.
pub type DeviceLister = Arc<dyn Fn() -> DeviceList + Send + Sync>;

/// The system's devices. Listings are serialized: two at once in one
/// process is not something every audio driver copes with.
pub fn system_devices() -> DeviceLister {
    static LISTING: Mutex<()> = Mutex::new(());
    Arc::new(|| {
        let _one_at_a_time = LISTING.lock().unwrap_or_else(|e| e.into_inner());
        gc_audio::list_devices().unwrap_or_default()
    })
}

impl VoiceUi {
    pub fn new(runtime: VoiceRuntime) -> Self {
        Self::with_device_lister(runtime, system_devices())
    }

    /// As [`VoiceUi::new`], listing devices with `list_devices`.
    pub fn with_device_lister(runtime: VoiceRuntime, list_devices: DeviceLister) -> Self {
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
            list_devices,
            meter: false,
            join_key: None,
            mic_test_asked: false,
            saved_volumes: BTreeMap::new(),
            saved_volumes_changed: false,
        }
    }

    /// The per-member volumes saved last time (by x-only pubkey).
    pub fn set_saved_volumes(&mut self, volumes: BTreeMap<String, f32>) {
        self.saved_volumes = volumes;
    }

    /// The saved volumes, once after each change (for the app settings).
    pub fn take_saved_volumes_change(&mut self) -> Option<BTreeMap<String, f32>> {
        std::mem::take(&mut self.saved_volumes_changed).then(|| self.saved_volumes.clone())
    }

    /// Give members in the call the volume saved for their pubkey.
    fn apply_saved_volumes(&mut self) {
        if !self.state.session.joined {
            return;
        }
        for m in &self.state.session.members {
            if m.is_local {
                continue;
            }
            let Some(v) =
                volume_key(&m.pubkey, &m.webrtc_peer_id).and_then(|k| self.saved_volumes.get(&k))
            else {
                continue;
            };
            if self.local.volumes.get(&m.webrtc_peer_id) != Some(v) {
                self.local.volumes.insert(m.webrtc_peer_id.clone(), *v);
                self.runtime.command(VoiceCommand::SetPeerVolume {
                    peer_id: m.webrtc_peer_id.clone(),
                    volume: *v,
                });
            }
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

    /// Take the latest state only (a hidden window's frame).
    pub fn sync(&mut self) {
        self.state = self.runtime.state();
    }

    /// The group id to give the join button on the page of `key` (an id
    /// or a slug). `page_id` is the group's id as the page knows it once
    /// loaded ([`gc_screen::Screen::record_id`]); the button then compares
    /// by id however the page was opened, and Join joins by id. Before the
    /// page loads: the room's id when we joined through this key, else the
    /// key.
    pub fn button_group_for(&self, key: &str, page_id: Option<&str>) -> String {
        if let Some(id) = page_id.filter(|id| !id.is_empty()) {
            return id.to_string();
        }
        let s = &self.state.session;
        match (&s.group_id, &self.join_key) {
            (Some(id), Some(k)) if (s.joined || s.phase != Phase::Idle) && k == key => id.clone(),
            _ => key.to_string(),
        }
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
        self.apply_saved_volumes();
        if let Some(t) = self.pending_since {
            let rest = now.saturating_duration_since(t);
            if rest >= SAVE_DEBOUNCE {
                self.flush();
            } else {
                ctx.request_repaint_after(SAVE_DEBOUNCE.saturating_sub(rest));
            }
        }
        // The microphone test lives only while the Voice section is open.
        if !voice_settings_open && (self.mic_test_asked || self.state.session.mic_test) {
            self.mic_test_asked = false;
            self.runtime.command(VoiceCommand::SetMicTest(false));
        }
        let meter = voice_settings_open && (self.joined() || self.state.session.mic_test);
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
            let bind = self.state.session.settings.ptt_key.clone();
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
        let list_devices = Arc::clone(&self.list_devices);
        // Listing can take a moment on some hosts; never on the UI thread.
        let _ = std::thread::Builder::new()
            .name("gc-voice-devices".into())
            .spawn(move || {
                let list = list_devices();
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
            VoiceAction::Join(group_id) => {
                self.join_key = Some(group_id.clone());
                self.runtime.command(VoiceCommand::Join {
                    group_id,
                    pubkey,
                    handle,
                });
            }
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
                let pubkey = s
                    .members
                    .iter()
                    .find(|m| m.webrtc_peer_id == peer_id)
                    .map(|m| m.pubkey.as_str())
                    .unwrap_or("");
                if let Some(key) = volume_key(pubkey, &peer_id) {
                    if (volume - 1.0).abs() < 1e-3 {
                        self.saved_volumes.remove(&key);
                    } else {
                        self.saved_volumes.insert(key, volume);
                    }
                    self.saved_volumes_changed = true;
                }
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
                n.ptt_key = b;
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
            VoiceAction::SetMicTest(on) => {
                self.mic_test_asked = on;
                self.runtime.command(VoiceCommand::SetMicTest(on));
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

#[cfg(test)]
mod tests {
    use super::*;
    use gc_voice::session::MemberView;

    fn joined() -> SessionSnapshot {
        SessionSnapshot {
            phase: Phase::Joined,
            joined: true,
            group_id: Some("g-wing".into()),
            group_name: Some("Voice Wing".into()),
            cap: 8,
            local_peer_id: Some("gv-b".into()),
            members: vec![
                MemberView {
                    webrtc_peer_id: "gv-a".into(),
                    pubkey: String::new(),
                    label: "TestPilotTwo".into(),
                    is_local: false,
                    speaking: true,
                    link: Some(PeerLink::Connected),
                },
                MemberView {
                    webrtc_peer_id: "gv-b".into(),
                    pubkey: String::new(),
                    label: "TestPilot".into(),
                    is_local: true,
                    speaking: false,
                    link: None,
                },
            ],
            mode: TalkMode::Ptt,
            ptt_label: "Shift+Tab".into(),
            ptt_held: false,
            transmitting: false,
            input_level: 0.0,
            muted: false,
            deafened: false,
            settings: VoiceSettings::default(),
            last_error: None,
            media_error: None,
            mic_test: false,
        }
    }

    #[test]
    fn volume_keys_are_the_x_only_pubkey() {
        let x = "ab".repeat(32);
        let y = "cd".repeat(32);
        // The pubkey wins, in either form.
        assert_eq!(volume_key(&format!("02{x}"), "gv-other"), Some(x.clone()));
        assert_eq!(
            volume_key(&x.to_uppercase(), &format!("gv-{y}")),
            Some(x.clone())
        );
        // No pubkey: from the peer id.
        assert_eq!(volume_key("", &format!("gv-{y}")), Some(y.clone()));
        assert_eq!(volume_key("", "gv-short"), None);
        assert_eq!(volume_key("", &y), None);
    }

    #[test]
    fn group_key_from_a_page_route() {
        assert_eq!(
            group_from_route("/groups/g-wing").as_deref(),
            Some("g-wing")
        );
        assert_eq!(
            group_from_route("/groups/demo%20wing/share").as_deref(),
            Some("demo wing")
        );
        assert_eq!(group_from_route("/groups/").as_deref(), None);
        assert_eq!(group_from_route("/missions/m-1").as_deref(), None);
    }

    #[test]
    fn overlay_line_follows_the_session() {
        let line = overlay_line(&joined()).unwrap();
        assert!(line.joined);
        assert_eq!(line.title, "In voice \u{b7} Voice Wing \u{b7} 2/8");
        assert_eq!(
            line.detail.as_deref(),
            Some("PTT Shift+Tab \u{b7} talking: TestPilotTwo")
        );
        let mut idle = joined();
        idle.joined = false;
        assert_eq!(overlay_line(&idle), None);
    }

    #[test]
    fn the_panel_shows_why_the_audio_is_off_while_still_joined() {
        let mut session = joined();
        session.media_error = Some("The microphone could not open.".into());
        let state = VoiceState {
            session,
            ptt: PttStatus::Off,
        };
        let v = voice_view(&state, &Local::default());
        assert!(v.joined);
        assert_eq!(v.error.as_deref(), Some("The microphone could not open."));
    }

    #[test]
    fn view_maps_members_links_volumes_and_settings() {
        let state = VoiceState {
            session: joined(),
            ptt: PttStatus::InWindow("no X display".into()),
        };
        let mut local = Local::default();
        local.volumes.insert("gv-a".into(), 1.5);
        let v = voice_view(&state, &local);
        assert!(v.joined && !v.busy);
        assert_eq!(v.room_label(), "Voice Wing \u{b7} 2/8");
        assert_eq!(v.members[0].volume, 1.5);
        assert_eq!(v.members[0].link, LinkState::Connected);
        assert_eq!(v.members[1].volume, 1.0);
        assert!(v.members[1].is_me);
        assert_eq!(v.me.mode, ViewMode::Ptt);
        assert_eq!(v.me.bind, gc_ptt::PttBind::default());
        assert!(v
            .me
            .ptt_note
            .unwrap()
            .contains("only while this window has focus"));
        // A change not saved yet shows already.
        local.pending = Some(VoiceSettings {
            mode: TalkMode::Vad,
            vad_sensitivity: 0.2,
            ..VoiceSettings::default()
        });
        let v = voice_view(&state, &local);
        assert_eq!(v.me.mode, ViewMode::Vad);
        assert!((v.me.vad_sensitivity - 0.2).abs() < 1e-6);
    }
}
