//! `VoiceSession`: one operator's group-voice call, driven by `tick`.
//!
//! Ports the loop of Electron's `components/ActiveVoicePanel.js` (roster
//! poll every 1000 ms, signal drain every 300 ms, only while joined) and
//! the glue the renderer's `VoiceMesh` did around the peer connections:
//! roster changes add and remove peers on the [`Mesh`] (offer rule
//! [`should_offer`](crate::api::should_offer)), drained signals go into the
//! mesh, the mesh's signals go out through the sidecar, microphone frames
//! go to the mesh only while the [`TalkGate`] transmits, received frames go
//! to [`AudioIo`], and speaking is published on gate edges.
//!
//! The mesh and audio are made by a factory when the call starts and
//! dropped when it ends, so nothing runs out of voice; then `tick` does no
//! work and [`VoiceSession::next_tick_ms`] is `None`. While joined the
//! caller should tick about every [`TICK_MS`] (audio moves on ticks).

use crate::api::{AudioIo, Mesh, PeerInfo, PeerLink};
use crate::client::{VoiceApi, VoiceCall, VoiceError, VoiceRequest};
use crate::gate::TalkGate;
use crate::roster::{diff_roster, parse_signals, VoiceMember, VoiceSnapshot};
use crate::settings::{TalkMode, VoiceSettings};
use gc_model::ApiResult;
use std::collections::{BTreeMap, BTreeSet};

/// Roster poll while joined (`ActiveVoicePanel` `refresh`).
pub const ROSTER_POLL_MS: u64 = 1_000;
/// Signal drain while joined (`ActiveVoicePanel` `drainSignals`).
pub const SIGNAL_DRAIN_MS: u64 = 300;
/// Re-publish speaking this often while transmitting: the sidecar forgets
/// a publish after 800 ms (`SPEAKING_TTL_MS`).
pub const SPEAKING_REFRESH_MS: u64 = 600;
/// A peer that signalled before the roster lists it is kept this long.
pub const SIGNAL_PEER_GRACE_MS: u64 = 5_000;
/// Suggested tick period while in voice (one Opus frame).
pub const TICK_MS: u64 = crate::api::FRAME_MS as u64;
/// Suggested tick period while a join or leave is in flight.
pub const BUSY_TICK_MS: u64 = 50;
/// Tick period while the microphone test runs out of voice (the level
/// meter's pace; the audio itself runs on the device's own thread).
pub const MIC_TEST_TICK_MS: u64 = 50;

/// Who we are in the room, for the media factory.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalVoice {
    pub group_id: String,
    pub group_name: Option<String>,
    pub peer: PeerInfo,
    pub settings: VoiceSettings,
}

/// The call's media: the WebRTC mesh and the audio device side.
pub struct Media {
    pub mesh: Box<dyn Mesh>,
    pub audio: Box<dyn AudioIo>,
}

/// What the audio is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioUse {
    /// A call: microphone and speakers.
    Call,
    /// The microphone test out of voice: the microphone only.
    MicTest,
}

/// Audio that started, with a note when only part of it did (for example
/// the microphone could not open, so the call is listen-only).
pub struct AudioStart {
    pub audio: Box<dyn AudioIo>,
    pub warning: Option<String>,
}

impl AudioStart {
    pub fn new(audio: Box<dyn AudioIo>) -> Self {
        AudioStart {
            audio,
            warning: None,
        }
    }

    pub fn with_warning(mut self, warning: impl Into<String>) -> Self {
        self.warning = Some(warning.into());
        self
    }
}

/// Makes the mesh when a call starts.
pub type MeshMaker = Box<dyn FnMut(&LocalVoice) -> Box<dyn Mesh> + Send>;
/// Opens audio on the settings' devices. An error in a call keeps the room
/// joined without audio (Electron stays joined when the microphone fails).
pub type AudioMaker = Box<dyn FnMut(&VoiceSettings, AudioUse) -> Result<AudioStart, String> + Send>;

/// Makes the call's media. The mesh and the audio are made apart, so a
/// device change restarts only the audio (the WebRTC links stay up), and
/// audio that cannot open leaves the call listen-only or silent instead of
/// leaving the room.
pub struct MediaFactory {
    mesh: MeshMaker,
    audio: AudioMaker,
}

impl MediaFactory {
    pub fn new(
        mesh: impl FnMut(&LocalVoice) -> Box<dyn Mesh> + Send + 'static,
        audio: impl FnMut(&VoiceSettings, AudioUse) -> Result<AudioStart, String> + Send + 'static,
    ) -> Self {
        MediaFactory {
            mesh: Box::new(mesh),
            audio: Box::new(audio),
        }
    }
}

/// Audio that does nothing: a call whose devices could not open.
struct NoAudio;

impl AudioIo for NoAudio {
    fn take_encoded(&mut self) -> Vec<crate::api::OpusPacket> {
        Vec::new()
    }
    fn input_level(&self) -> f32 {
        0.0
    }
    fn play(&mut self, _packet: crate::api::RemotePacket) {}
    fn set_peer_volume(&mut self, _webrtc_peer_id: &str, _volume: f32) {}
    fn set_deafened(&mut self, _on: bool) {}
    fn remove_peer(&mut self, _webrtc_peer_id: &str) {}
    fn speaking_peers(&self) -> Vec<String> {
        Vec::new()
    }
    fn stop(&mut self) {}
}

#[derive(Debug, Clone, PartialEq)]
pub enum VoiceCommand {
    /// Join a group's voice room (leaves another room first, sidecar-side).
    /// `pubkey` is the member key to claim (the unlocked wallet), `handle`
    /// the name to show.
    Join {
        group_id: String,
        pubkey: Option<String>,
        handle: Option<String>,
    },
    Leave,
    /// Push-to-talk key or button held/released.
    SetPtt(bool),
    SetMuted(bool),
    SetDeafened(bool),
    SetPeerVolume {
        peer_id: String,
        volume: f32,
    },
    /// Save settings to the sidecar and apply them now.
    SaveSettings(VoiceSettings),
    /// Read the sidecar's voice state once (settings; resumes a room the
    /// sidecar is still in). Does nothing while joined (the poll covers it).
    Refresh,
    /// The microphone test out of voice: open only the microphone and show
    /// its level (to set the VAD sensitivity), or close it. Ignored in a
    /// call (the call's meter is live); joining closes it.
    SetMicTest(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Joining,
    Joined,
    Leaving,
}

/// One room member as the UI shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberView {
    pub webrtc_peer_id: String,
    pub pubkey: String,
    pub label: String,
    pub is_local: bool,
    /// From the roster (published), from decoded audio, or (local) while
    /// transmitting.
    pub speaking: bool,
    /// Link state for remote members the mesh knows.
    pub link: Option<PeerLink>,
}

/// Everything the voice UI draws.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSnapshot {
    pub phase: Phase,
    pub joined: bool,
    pub group_id: Option<String>,
    pub group_name: Option<String>,
    pub cap: usize,
    pub local_peer_id: Option<String>,
    pub members: Vec<MemberView>,
    pub mode: TalkMode,
    pub ptt_label: String,
    pub ptt_held: bool,
    pub transmitting: bool,
    pub input_level: f32,
    pub muted: bool,
    pub deafened: bool,
    pub settings: VoiceSettings,
    pub last_error: Option<VoiceError>,
    /// Why the call's audio is partly or wholly off (the microphone or the
    /// speakers could not open), while still in the room, or why the
    /// microphone test could not start.
    pub media_error: Option<String>,
    /// The microphone test runs (out of voice); `input_level` is its level.
    pub mic_test: bool,
}

struct Link {
    since_ms: u64,
    from_roster: bool,
}

struct Joined {
    group_id: String,
    group_name: Option<String>,
    cap: usize,
    local: PeerInfo,
    media: Media,
    members: Vec<VoiceMember>,
    linked: BTreeMap<String, Link>,
    next_roster_ms: u64,
    /// The poll in flight and the settings generation when it was sent.
    roster_call: Option<(Box<dyn VoiceCall>, u64)>,
    next_drain_ms: u64,
    drain_call: Option<Box<dyn VoiceCall>>,
    /// Signal and speaking posts in flight.
    sends: Vec<Box<dyn VoiceCall>>,
    next_speaking_refresh_ms: u64,
    input_level: f32,
    speaking_peers: Vec<String>,
}

pub struct VoiceSession {
    api: Box<dyn VoiceApi>,
    factory: MediaFactory,
    settings: VoiceSettings,
    /// Bumped on each save, so a poll sent before it does not undo it.
    settings_gen: u64,
    gate: TalkGate,
    phase: Phase,
    join_call: Option<Box<dyn VoiceCall>>,
    leave_after_join: bool,
    leave_call: Option<Box<dyn VoiceCall>>,
    pending_join: Option<VoiceRequest>,
    refresh_call: Option<(Box<dyn VoiceCall>, u64)>,
    save_call: Option<Box<dyn VoiceCall>>,
    joined: Option<Joined>,
    last_error: Option<VoiceError>,
    media_error: Option<String>,
    /// Per-peer volume set this session, kept across audio restarts and
    /// calls (re-applied to new audio and to peers that come back).
    peer_volumes: BTreeMap<String, f32>,
    /// The microphone test's audio (microphone only), out of voice.
    mic_test: Option<Box<dyn AudioIo>>,
    mic_level: f32,
}

impl VoiceSession {
    pub fn new(api: Box<dyn VoiceApi>, factory: MediaFactory, settings: VoiceSettings) -> Self {
        VoiceSession {
            api,
            factory,
            gate: TalkGate::new(&settings),
            settings,
            settings_gen: 0,
            phase: Phase::Idle,
            join_call: None,
            leave_after_join: false,
            leave_call: None,
            pending_join: None,
            refresh_call: None,
            save_call: None,
            joined: None,
            last_error: None,
            media_error: None,
            peer_volumes: BTreeMap::new(),
            mic_test: None,
            mic_level: 0.0,
        }
    }

    pub fn settings(&self) -> &VoiceSettings {
        &self.settings
    }

    /// True while in a call or with a request in flight.
    pub fn is_active(&self) -> bool {
        self.phase != Phase::Idle || self.refresh_call.is_some() || self.save_call.is_some()
    }

    /// How soon `tick` should run again; `None` when there is nothing to do.
    pub fn next_tick_ms(&self) -> Option<u64> {
        match self.phase {
            Phase::Joined => Some(TICK_MS),
            Phase::Joining | Phase::Leaving => Some(BUSY_TICK_MS),
            Phase::Idle if self.is_active() => Some(BUSY_TICK_MS),
            Phase::Idle if self.mic_test.is_some() => Some(MIC_TEST_TICK_MS),
            Phase::Idle => None,
        }
    }

    pub fn command(&mut self, cmd: VoiceCommand) {
        match cmd {
            VoiceCommand::Join {
                group_id,
                pubkey,
                handle,
            } => {
                let req = VoiceRequest::Join {
                    group_id: group_id.clone(),
                    pubkey,
                    handle,
                };
                // The call opens its own microphone.
                self.stop_mic_test();
                match self.phase {
                    Phase::Joined => {
                        if self.joined.as_ref().map(|j| j.group_id.as_str()) == Some(&group_id) {
                            return;
                        }
                        // The sidecar leaves the old room when joining another.
                        self.teardown();
                        self.start_join(req);
                    }
                    Phase::Joining => {}
                    Phase::Leaving => self.pending_join = Some(req),
                    Phase::Idle => self.start_join(req),
                }
            }
            VoiceCommand::Leave => match self.phase {
                Phase::Joined => {
                    self.teardown();
                    self.start_leave();
                }
                Phase::Joining => self.leave_after_join = true,
                Phase::Leaving => self.pending_join = None,
                Phase::Idle => {}
            },
            VoiceCommand::SetPtt(held) => {
                if self.phase == Phase::Joined {
                    self.gate.set_ptt(held);
                }
            }
            VoiceCommand::SetMuted(on) => self.gate.set_muted(on),
            VoiceCommand::SetDeafened(on) => {
                self.gate.set_deafened(on);
                if let Some(j) = self.joined.as_mut() {
                    j.media.audio.set_deafened(on);
                }
            }
            VoiceCommand::SetPeerVolume { peer_id, volume } => {
                if let Some(j) = self.joined.as_mut() {
                    j.media.audio.set_peer_volume(&peer_id, volume);
                }
                self.peer_volumes.insert(peer_id, volume);
            }
            VoiceCommand::SaveSettings(s) => {
                let s = VoiceSettings::from_value(&s.to_value());
                self.settings_gen += 1;
                self.gate.apply_settings(&s);
                self.save_call = Some(self.api.start(&VoiceRequest::SaveSettings(s.clone())));
                let devices = devices_differ(&self.settings, &s);
                self.settings = s;
                if devices {
                    self.restart_audio();
                    self.restart_mic_test();
                }
            }
            VoiceCommand::SetMicTest(true) => self.start_mic_test(),
            VoiceCommand::SetMicTest(false) => self.stop_mic_test(),
            VoiceCommand::Refresh => {
                if self.phase == Phase::Idle && self.refresh_call.is_none() {
                    let call = self.api.start(&VoiceRequest::Fetch);
                    self.refresh_call = Some((call, self.settings_gen));
                }
            }
        }
    }

    /// Leave on app quit: stops the media and sends the leave. The caller
    /// may wait briefly on the returned call so the sidecar hears it.
    pub fn quit(&mut self) -> Option<Box<dyn VoiceCall>> {
        self.stop_mic_test();
        let in_room = matches!(self.phase, Phase::Joined | Phase::Joining);
        self.teardown();
        self.join_call = None;
        self.pending_join = None;
        self.phase = Phase::Idle;
        if in_room {
            Some(self.api.start(&VoiceRequest::Leave { group_id: None }))
        } else {
            None
        }
    }

    pub fn tick(&mut self, now_ms: u64) {
        self.poll_side_calls();
        self.poll_leave();
        self.poll_join(now_ms);
        self.poll_refresh(now_ms);
        if self.joined.is_some() {
            self.tick_joined(now_ms);
        }
        if let Some(m) = self.mic_test.as_mut() {
            self.mic_level = m.input_level();
            // Nothing is sent: drop the encoded frames.
            let _ = m.take_encoded();
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let transmitting = self.joined.is_some() && self.gate.transmitting();
        let mut snap = SessionSnapshot {
            phase: self.phase,
            joined: self.joined.is_some(),
            group_id: None,
            group_name: None,
            cap: crate::api::ROOM_CAP,
            local_peer_id: None,
            members: Vec::new(),
            mode: self.gate.mode(),
            ptt_label: self.settings.ptt_label(),
            ptt_held: self.gate.ptt_held(),
            transmitting,
            input_level: 0.0,
            muted: self.gate.muted(),
            deafened: self.gate.deafened(),
            settings: self.settings.clone(),
            last_error: self.last_error.clone(),
            media_error: self.media_error.clone(),
            mic_test: self.mic_test.is_some(),
        };
        if self.mic_test.is_some() {
            snap.input_level = self.mic_level;
        }
        if let Some(j) = &self.joined {
            let links: BTreeMap<String, PeerLink> = j
                .media
                .mesh
                .peers()
                .into_iter()
                .map(|p| (p.webrtc_peer_id, p.link))
                .collect();
            snap.group_id = Some(j.group_id.clone());
            snap.group_name = j.group_name.clone();
            snap.cap = j.cap;
            snap.local_peer_id = Some(j.local.webrtc_peer_id.clone());
            snap.input_level = j.input_level;
            snap.members = j
                .members
                .iter()
                .map(|m| {
                    let id = m.peer_id();
                    let is_local = id == j.local.webrtc_peer_id;
                    MemberView {
                        speaking: m.speaking
                            || j.speaking_peers.contains(&id)
                            || (is_local && transmitting),
                        link: if is_local {
                            None
                        } else {
                            links.get(&id).copied()
                        },
                        label: m.label(),
                        pubkey: m.pubkey.clone(),
                        is_local,
                        webrtc_peer_id: id,
                    }
                })
                .collect();
        }
        snap
    }

    fn start_join(&mut self, req: VoiceRequest) {
        self.last_error = None;
        self.leave_after_join = false;
        self.join_call = Some(self.api.start(&req));
        self.phase = Phase::Joining;
    }

    fn start_leave(&mut self) {
        self.leave_call = Some(self.api.start(&VoiceRequest::Leave { group_id: None }));
        self.phase = Phase::Leaving;
    }

    /// Open the call's audio on the current devices. When it cannot open,
    /// the call goes on without audio and says why (Electron keeps the
    /// room joined when the microphone fails); a partial start (listen- or
    /// send-only) keeps its warning.
    fn open_call_audio(&mut self) -> Box<dyn AudioIo> {
        match (self.factory.audio)(&self.settings, AudioUse::Call) {
            Ok(a) => {
                self.media_error = a.warning;
                a.audio
            }
            Err(e) => {
                self.media_error = Some(format!(
                    "Audio could not start ({e}). You are still in the room; \
                     pick another device in Settings > Voice."
                ));
                Box::new(NoAudio)
            }
        }
    }

    /// Open the microphone alone for the test (out of voice only).
    fn start_mic_test(&mut self) {
        if self.phase != Phase::Idle || self.joined.is_some() || self.mic_test.is_some() {
            return;
        }
        self.mic_level = 0.0;
        match (self.factory.audio)(&self.settings, AudioUse::MicTest) {
            Ok(a) => {
                self.media_error = a.warning;
                self.mic_test = Some(a.audio);
            }
            Err(e) => {
                self.media_error = Some(format!("The microphone test could not start ({e})."));
            }
        }
    }

    fn stop_mic_test(&mut self) {
        if let Some(mut m) = self.mic_test.take() {
            m.stop();
        }
        self.mic_level = 0.0;
        if self.joined.is_none() {
            self.media_error = None;
        }
    }

    /// The microphone changed while testing: test the new one.
    fn restart_mic_test(&mut self) {
        if self.mic_test.is_some() {
            self.stop_mic_test();
            self.start_mic_test();
        }
    }

    /// Stop and drop the media; forget the room.
    fn teardown(&mut self) {
        if let Some(mut j) = self.joined.take() {
            j.media.mesh.close();
            j.media.audio.stop();
        }
        self.media_error = None;
        // A fresh gate (no stale edges), keeping mute and deafen.
        let (muted, deafened) = (self.gate.muted(), self.gate.deafened());
        self.gate = TalkGate::new(&self.settings);
        self.gate.set_muted(muted);
        self.gate.set_deafened(deafened);
    }

    fn poll_side_calls(&mut self) {
        if let Some(c) = self.save_call.as_mut() {
            if let Some(r) = c.take() {
                self.save_call = None;
                if let Err(e) = r {
                    self.last_error = Some(VoiceError::from_api(&e));
                }
            }
        }
    }

    fn poll_leave(&mut self) {
        let Some(c) = self.leave_call.as_mut() else {
            return;
        };
        let Some(r) = c.take() else { return };
        self.leave_call = None;
        if let Err(e) = r {
            if self.last_error.is_none() {
                self.last_error = Some(VoiceError::from_api(&e));
            }
        }
        self.phase = Phase::Idle;
        if let Some(req) = self.pending_join.take() {
            self.start_join(req);
        }
    }

    fn poll_join(&mut self, now_ms: u64) {
        let Some(c) = self.join_call.as_mut() else {
            return;
        };
        let Some(r) = c.take() else { return };
        self.join_call = None;
        if self.leave_after_join {
            self.leave_after_join = false;
            if r.is_ok() {
                self.start_leave();
            } else {
                self.phase = Phase::Idle;
            }
            return;
        }
        match r
            .map_err(|e| VoiceError::from_api(&e))
            .and_then(snapshot_of)
        {
            Ok(snap) => self.enter_joined(snap, now_ms),
            Err(e) => {
                self.last_error = Some(e);
                self.phase = Phase::Idle;
            }
        }
    }

    fn poll_refresh(&mut self, now_ms: u64) {
        let Some((c, gen)) = self.refresh_call.as_mut() else {
            return;
        };
        let gen = *gen;
        let Some(r) = c.take() else { return };
        self.refresh_call = None;
        match r
            .map_err(|e| VoiceError::from_api(&e))
            .and_then(snapshot_of)
        {
            Ok(snap) => {
                if gen == self.settings_gen && self.save_call.is_none() {
                    self.adopt_settings(&snap.settings);
                }
                if self.phase == Phase::Idle && snap.joined && snap.local_peer().is_some() {
                    self.enter_joined(snap, now_ms);
                }
            }
            Err(e) => self.last_error = Some(e),
        }
    }

    fn adopt_settings(&mut self, s: &VoiceSettings) {
        if *s != self.settings {
            let devices = devices_differ(&self.settings, s);
            self.gate.apply_settings(s);
            self.settings = s.clone();
            if devices {
                self.restart_audio();
                self.restart_mic_test();
            }
        }
    }

    /// A device changed in a call: close the audio and open it again on
    /// the new devices, keeping the WebRTC links, deafen and peer volumes.
    fn restart_audio(&mut self) {
        let Some(mut old) = self
            .joined
            .as_mut()
            .map(|j| std::mem::replace(&mut j.media.audio, Box::new(NoAudio) as Box<dyn AudioIo>))
        else {
            return;
        };
        // Close the old devices before opening the new ones (the same
        // device may be picked again under another name).
        old.stop();
        drop(old);
        let audio = self.open_call_audio();
        self.install_audio(audio);
    }

    /// Make `audio` the call's audio with the call's deafen and volumes.
    fn install_audio(&mut self, mut audio: Box<dyn AudioIo>) {
        audio.set_deafened(self.gate.deafened());
        for (peer, v) in &self.peer_volumes {
            audio.set_peer_volume(peer, *v);
        }
        if let Some(j) = self.joined.as_mut() {
            j.media.audio = audio;
        }
    }

    fn enter_joined(&mut self, snap: VoiceSnapshot, now_ms: u64) {
        self.stop_mic_test();
        let (Some(local), Some(group_id)) = (snap.local_peer(), snap.group_id.clone()) else {
            self.last_error = Some(VoiceError::Other {
                status: 0,
                message: "the sidecar did not confirm the join".into(),
            });
            self.phase = Phase::Idle;
            return;
        };
        self.adopt_settings(&snap.settings);
        if self.settings.muted {
            self.gate.set_muted(true);
        }
        if self.settings.deafened {
            self.gate.set_deafened(true);
        }
        let lv = LocalVoice {
            group_id: group_id.clone(),
            group_name: snap.group_name.clone(),
            peer: local.clone(),
            settings: self.settings.clone(),
        };
        let audio = self.open_call_audio();
        let mut media = Media {
            mesh: (self.factory.mesh)(&lv),
            audio,
        };
        media.audio.set_deafened(self.gate.deafened());
        for (peer, v) in &self.peer_volumes {
            media.audio.set_peer_volume(peer, *v);
        }
        self.joined = Some(Joined {
            group_id,
            group_name: snap.group_name.clone(),
            cap: snap.cap,
            local,
            media,
            members: Vec::new(),
            linked: BTreeMap::new(),
            next_roster_ms: now_ms + ROSTER_POLL_MS,
            roster_call: None,
            next_drain_ms: now_ms,
            drain_call: None,
            sends: Vec::new(),
            next_speaking_refresh_ms: 0,
            input_level: 0.0,
            speaking_peers: Vec::new(),
        });
        self.phase = Phase::Joined;
        self.apply_roster(&snap, now_ms);
    }

    /// Members, mesh links and (unless a save is newer) settings from a
    /// snapshot of our room.
    fn apply_roster(&mut self, snap: &VoiceSnapshot, now_ms: u64) {
        let Some(j) = self.joined.as_mut() else {
            return;
        };
        if snap.group_name.is_some() {
            j.group_name = snap.group_name.clone();
        }
        j.cap = snap.cap;
        j.members = snap.members.clone();
        let linked: BTreeSet<String> = j.linked.keys().cloned().collect();
        let diff = diff_roster(&j.local, &linked, &j.members);
        let in_roster: BTreeSet<String> = j.members.iter().map(VoiceMember::peer_id).collect();
        for (id, link) in j.linked.iter_mut() {
            if in_roster.contains(id) {
                link.from_roster = true;
            }
        }
        for id in diff.remove {
            let keep = j.linked.get(&id).is_some_and(|l| {
                !l.from_roster && now_ms.saturating_sub(l.since_ms) < SIGNAL_PEER_GRACE_MS
            });
            if keep {
                continue;
            }
            j.linked.remove(&id);
            j.media.mesh.remove_peer(&id);
            j.media.audio.remove_peer(&id);
        }
        for (peer, offer) in diff.add {
            j.linked.insert(
                peer.webrtc_peer_id.clone(),
                Link {
                    since_ms: now_ms,
                    from_roster: true,
                },
            );
            // A peer that left and came back gets its volume again (the
            // audio forgets a removed peer's volume).
            if let Some(v) = self.peer_volumes.get(&peer.webrtc_peer_id) {
                j.media.audio.set_peer_volume(&peer.webrtc_peer_id, *v);
            }
            j.media.mesh.add_peer(peer, offer);
        }
    }

    fn tick_joined(&mut self, now_ms: u64) {
        // Roster answer.
        let mut roster: Option<(ApiResult, u64)> = None;
        if let Some(j) = self.joined.as_mut() {
            if let Some((c, gen)) = j.roster_call.as_mut() {
                let gen = *gen;
                if let Some(r) = c.take() {
                    j.roster_call = None;
                    roster = Some((r, gen));
                }
            }
        }
        if let Some((r, gen)) = roster {
            match r
                .map_err(|e| VoiceError::from_api(&e))
                .and_then(snapshot_of)
            {
                Ok(snap) => {
                    let ours = self.joined.as_ref().map(|j| j.group_id.clone());
                    if !snap.joined || snap.group_id != ours {
                        self.teardown();
                        self.phase = Phase::Idle;
                        self.last_error = Some(VoiceError::Dropped);
                        return;
                    }
                    if matches!(self.last_error, Some(VoiceError::SidecarDown(_))) {
                        self.last_error = None;
                    }
                    if gen == self.settings_gen && self.save_call.is_none() {
                        self.adopt_settings(&snap.settings);
                    }
                    self.apply_roster(&snap, now_ms);
                }
                Err(e) => self.last_error = Some(e),
            }
        }

        let gen = self.settings_gen;
        let Some(j) = self.joined.as_mut() else {
            return;
        };
        if j.roster_call.is_none() && now_ms >= j.next_roster_ms {
            j.roster_call = Some((self.api.start(&VoiceRequest::Fetch), gen));
            j.next_roster_ms = now_ms + ROSTER_POLL_MS;
        }

        // Drained signals into the mesh.
        if let Some(c) = j.drain_call.as_mut() {
            if let Some(r) = c.take() {
                j.drain_call = None;
                if let Ok(body) = r {
                    for row in parse_signals(&body) {
                        if row.from_peer_id == j.local.webrtc_peer_id {
                            continue;
                        }
                        j.linked.entry(row.from_peer_id.clone()).or_insert(Link {
                            since_ms: now_ms,
                            from_roster: false,
                        });
                        j.media.mesh.handle_signal(&row.from_peer_id, row.signal);
                    }
                }
            }
        }
        if j.drain_call.is_none() && now_ms >= j.next_drain_ms {
            j.drain_call = Some(self.api.start(&VoiceRequest::DrainSignals));
            j.next_drain_ms = now_ms + SIGNAL_DRAIN_MS;
        }

        // The mesh's signals out.
        for (to, signal) in j.media.mesh.take_outgoing() {
            j.sends.push(self.api.start(&VoiceRequest::Signal {
                group_id: j.group_id.clone(),
                to_peer_id: to,
                signal,
            }));
        }

        // Talk gate and speaking.
        j.input_level = j.media.audio.input_level();
        let edge = self.gate.tick(now_ms, j.input_level);
        let transmitting = self.gate.transmitting();
        let publish = match edge {
            Some(on) => Some(on),
            None if transmitting && now_ms >= j.next_speaking_refresh_ms => Some(true),
            None => None,
        };
        if let Some(on) = publish {
            j.sends.push(self.api.start(&VoiceRequest::Speaking {
                group_id: j.group_id.clone(),
                speaking: on,
            }));
            j.next_speaking_refresh_ms = now_ms + SPEAKING_REFRESH_MS;
        }

        // Audio: microphone out only while transmitting; in unless deafened.
        let frames = j.media.audio.take_encoded();
        if transmitting {
            for f in &frames {
                j.media.mesh.send_audio(f);
            }
        }
        let deafened = self.gate.deafened();
        for p in j.media.mesh.take_received() {
            if !deafened {
                j.media.audio.play(p);
            }
        }
        j.speaking_peers = j.media.audio.speaking_peers();

        // Finished posts; a failure shows until something clears it.
        let mut err = None;
        j.sends.retain_mut(|c| match c.take() {
            None => true,
            Some(Ok(_)) => false,
            Some(Err(e)) => {
                err = Some(VoiceError::from_api(&e));
                false
            }
        });
        if let Some(e) = err {
            self.last_error = Some(e);
        }
    }
}

/// True when the microphone or the speakers differ.
fn devices_differ(a: &VoiceSettings, b: &VoiceSettings) -> bool {
    a.input_device_id != b.input_device_id || a.output_device_id != b.output_device_id
}

fn snapshot_of(body: serde_json::Value) -> Result<VoiceSnapshot, VoiceError> {
    VoiceSnapshot::from_response(&body).map_err(|m| VoiceError::Other {
        status: 0,
        message: m,
    })
}
