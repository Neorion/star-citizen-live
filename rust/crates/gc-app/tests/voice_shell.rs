//! Group voice in the window: Join voice on a group's page, the active
//! panel while in voice, the Voice settings section, and leaving on quit.
//! The voice session runs on its runtime thread against a scripted sidecar
//! and fake media (no network, no devices).

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_app::settings::AppSettings;
use gc_app::voice::runtime::{PttHandle, PttStarter};
use gc_app::voice::{VoiceRuntime, VoiceUi};
use gc_app::{AppEvent, HostCmd, Shell, ShellParts, SidecarPhase, TrayCmd};
use gc_screen::testing::{FakeLocal, FakeTransport};
use gc_screen::{Action, Cx, PageFactory, Prefs, Registry, Screen};
use gc_voice::client::{RequestKind, VoiceRequest};
use gc_voice::session::{AudioStart, AudioUse, LocalVoice, MediaFactory};
use gc_voice::settings::{TalkMode, VoiceSettings};
use gc_voice::testing::{FakeAudio, FakeMesh, FakeVoiceApi};
use serde_json::{json, Value};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PUBKEY: &str = "02bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// A tab that opens the group page once.
struct Groups {
    opened: bool,
    route: &'static str,
}
impl Screen for Groups {
    fn id(&self) -> &str {
        "groups"
    }
    fn title(&self) -> &str {
        "Groups"
    }
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        ui.label("screen:groups");
        if !self.opened {
            self.opened = true;
            cx.actions.push(Action::Navigate(self.route.into()));
        }
    }
}

/// The group page; opened by the slug `voice-wing`, it knows (as the real
/// page does once loaded) that the group's id is `g-wing`.
struct GroupPage {
    id: Option<String>,
}
impl Screen for GroupPage {
    fn id(&self) -> &str {
        "/groups"
    }
    fn title(&self) -> &str {
        "Group"
    }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Cx<'_>) {
        ui.label("page:group");
    }
    fn record_id(&self) -> Option<String> {
        self.id.clone()
    }
}
struct GroupPages;
impl PageFactory for GroupPages {
    fn prefix(&self) -> &str {
        "/groups/"
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let id = (route == "/groups/voice-wing").then(|| "g-wing".to_string());
        Some(Box::new(GroupPage { id }))
    }
}

fn pid(c: &str) -> String {
    format!("gv-{}", c.repeat(32))
}

fn room() -> Value {
    json!({"type": "GroupVoice", "data": {
        "joined": true, "groupId": "g-wing", "groupName": "Voice Wing",
        "webrtcPeerId": pid("bb"), "joinedAt": 2_000, "memberCount": 2, "cap": 8,
        "members": [
            {"pubkey": format!("02{}", "aa".repeat(32)), "webrtcPeerId": pid("aa"),
             "handle": "TestPilotTwo", "joinedAt": 1_000, "speaking": false},
            {"pubkey": PUBKEY, "webrtcPeerId": pid("bb"),
             "handle": "TestPilot", "joinedAt": 2_000, "speaking": false}
        ],
        "settings": {}
    }})
}

struct NoWatch;
impl PttHandle for NoWatch {
    fn stop(&mut self) {}
}

struct Env {
    h: Harness<'static, Shell>,
    api: FakeVoiceApi,
    tray: Sender<TrayCmd>,
    /// Every audio the session opened, with what for.
    audios: Arc<Mutex<Vec<(AudioUse, FakeAudio)>>>,
    mesh: FakeMesh,
    host: Receiver<HostCmd>,
}

impl Env {
    fn new() -> Env {
        Env::with(AppSettings::default())
    }

    fn with(settings: AppSettings) -> Env {
        Env::build(settings, "/groups/g-wing", FakeVoiceApi::new())
    }

    fn build(settings: AppSettings, route: &'static str, api: FakeVoiceApi) -> Env {
        let mut r = Registry::default();
        r.tab(
            0,
            Groups {
                opened: false,
                route,
            },
        );
        r.page(GroupPages);
        let (ev_tx, ev_rx) = mpsc::channel();
        let (host_tx, host_rx) = mpsc::channel();
        let mut shell = Shell::new(ShellParts {
            registry: r,
            local: FakeLocal::new(),
            remote: FakeTransport::new().remote(),
            prefs: Prefs::default(),
            settings,
            data_dir: std::env::temp_dir().join("gc-app-voice-test"),
            events: ev_rx,
            host: host_tx,
            sidecar: SidecarPhase::Running,
            overlay: None,
        });
        let audios: Arc<Mutex<Vec<(AudioUse, FakeAudio)>>> = Arc::default();
        let mesh = FakeMesh::new();
        let (m, a, au) = (mesh.clone(), FakeAudio::new(), Arc::clone(&audios));
        let starter: PttStarter = Box::new(|_b, _cb| Ok(Box::new(NoWatch) as Box<dyn PttHandle>));
        let rt = VoiceRuntime::start(
            Box::new(api.clone()),
            MediaFactory::new(
                move |_l: &LocalVoice| Box::new(m.clone()),
                move |_s: &VoiceSettings, u: AudioUse| {
                    // The call shares one fake; each microphone test gets
                    // its own.
                    let a = match u {
                        AudioUse::Call => a.clone(),
                        AudioUse::MicTest => FakeAudio::new(),
                    };
                    au.lock().unwrap().push((u, a.clone()));
                    Ok(AudioStart::new(Box::new(a)))
                },
            ),
            VoiceSettings::default(),
            starter,
            Arc::new(|| {}),
        );
        // A fixed device list: tests never touch the real audio driver.
        let devices: gc_app::voice::view::DeviceLister = Arc::new(|| gc_audio::DeviceList {
            inputs: vec!["Test Mic".into()],
            outputs: vec!["Test Speakers".into()],
            ..Default::default()
        });
        shell.attach_voice(VoiceUi::with_device_lister(rt, devices));
        let (tray_tx, tray_rx) = mpsc::channel();
        shell.attach_tray(tray_rx);
        ev_tx.send(AppEvent::Health(true)).unwrap();
        ev_tx
            .send(AppEvent::Unlocked {
                pubkey: PUBKEY.into(),
                nickname: Some("TestPilot".into()),
            })
            .unwrap();
        // Keep the sender alive for the harness's lifetime.
        std::mem::forget(ev_tx);
        let mut h = Harness::builder()
            .with_size(vec2(1100.0, 760.0))
            .build_ui_state(
                |ui, s: &mut Shell| {
                    let ctx = ui.ctx().clone();
                    s.logic(&ctx);
                    s.ui(ui);
                },
                shell,
            );
        h.run_steps(4);
        Env {
            h,
            api,
            tray: tray_tx,
            audios,
            mesh,
            host: host_rx,
        }
    }

    fn joined(&self) -> bool {
        self.h
            .state()
            .voice()
            .unwrap()
            .runtime()
            .state()
            .session
            .joined
    }

    /// Step frames until `f` holds (the voice thread answers on its own).
    fn step_until(&mut self, mut f: impl FnMut(&Self) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            self.h.run_steps(1);
            if f(self) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    fn join(&mut self) {
        self.api.push(RequestKind::Join, Ok(room()));
        self.api.set_default(RequestKind::Fetch, Ok(room()));
        assert!(self.step_until(|e| e.h.query_by_label("page:group").is_some()));
        self.h.get_by_label("Join voice").click();
        assert!(self.step_until(|e| e.joined()));
        self.h.run_steps(3);
    }
}

#[test]
fn the_group_page_joins_voice_and_shows_the_panel() {
    let mut e = Env::new();
    // Not in voice: no panel.
    assert!(e.step_until(|e| e.h.query_by_label("page:group").is_some()));
    assert!(e.h.query_by_label("Mute microphone").is_none());
    e.join();
    // The join claimed the unlocked identity.
    assert!(e.api.of(RequestKind::Join).contains(&VoiceRequest::Join {
        group_id: "g-wing".into(),
        pubkey: Some(PUBKEY.into()),
        handle: Some("TestPilot".into()),
    }));
    // The active panel: members, mute, the page's button now says Leave.
    assert!(e.step_until(|e| e.h.query_by_label("Mute microphone").is_some()));
    // The other member's link is still connecting on the fake mesh.
    assert!(e.h.query_by_label("TestPilotTwo").is_some());
    assert!(e.h.query_by_label("connecting").is_some());
    assert!(e.h.query_all_by_label("Leave voice").count() >= 2);
    e.h.query_all_by_label("Leave voice")
        .next()
        .unwrap()
        .click();
    assert!(e.step_until(|e| !e.joined()));
    assert!(e.step_until(|e| e.h.query_by_label("Mute microphone").is_none()));
    assert_eq!(e.api.count(RequestKind::Leave), 1);
}

#[test]
fn voice_settings_save_through_the_sidecar() {
    let mut e = Env::new();
    // The saved settings are read once the sidecar is up and unlocked.
    assert!(e.step_until(|e| e.api.count(RequestKind::Fetch) >= 1));
    e.h.get_by_label("Settings").click();
    e.h.run();
    e.h.get_by_label("Voice").click();
    e.h.run();
    e.h.get_by_label("Push-to-talk").click();
    assert!(e.step_until(|e| e.api.count(RequestKind::SaveSettings) == 1));
    match &e.api.of(RequestKind::SaveSettings)[0] {
        VoiceRequest::SaveSettings(s) => assert_eq!(s.mode, TalkMode::Vad),
        other => panic!("{other:?}"),
    }
}

#[test]
fn tray_quit_leaves_the_voice_room() {
    let mut e = Env::new();
    e.join();
    e.tray.send(TrayCmd::Quit).unwrap();
    e.h.run_steps(1);
    assert!(e.h.state().quitting());
    assert_eq!(e.api.count(RequestKind::Leave), 1);
    assert!(!e.h.state().voice().unwrap().runtime().is_running());
}

#[test]
fn the_microphone_test_runs_only_while_on_and_the_section_is_open() {
    let mut e = Env::new();
    assert!(e.step_until(|e| e.api.count(RequestKind::Fetch) >= 1));
    e.h.get_by_label("Settings").click();
    e.h.run();
    e.h.get_by_label("Voice").click();
    e.h.run();
    assert!(
        e.audios.lock().unwrap().is_empty(),
        "nothing opens by itself"
    );
    e.h.get_by_label("Test microphone").click();
    let mic_test = |e: &Env| e.h.state().voice().unwrap().state().session.mic_test;
    assert!(e.step_until(|e| mic_test(e)));
    let mic = {
        let a = e.audios.lock().unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].0, AudioUse::MicTest);
        a[0].1.clone()
    };
    // The meter is live: the level reaches the window.
    mic.with(|a| a.level = 0.2);
    assert!(e.step_until(|e| { e.h.state().voice().unwrap().state().session.input_level > 0.19 }));
    // Toggled off: closed.
    e.h.get_by_label("Test microphone").click();
    assert!(e.step_until(|e| !mic_test(e)));
    assert!(mic.with(|a| a.stopped));
    // On again, then leave the section: closed.
    e.h.get_by_label("Test microphone").click();
    assert!(e.step_until(|e| mic_test(e)));
    let mic2 = e.audios.lock().unwrap()[1].1.clone();
    e.h.get_by_label("Close").click();
    assert!(e.step_until(|e| !mic_test(e)));
    assert!(mic2.with(|a| a.stopped));
    assert_eq!(e.audios.lock().unwrap().len(), 2);
    assert!(e.api.of(RequestKind::Join).is_empty());
}

#[test]
fn per_peer_volume_is_saved_by_pubkey_and_comes_back_next_session() {
    // Saved last session for TestPilotTwo (keyed by the x-only pubkey).
    let aa = "aa".repeat(32);
    let mut settings = AppSettings::default();
    settings.voice.peer_volumes.insert(aa.clone(), 0.5);
    let mut e = Env::with(settings);
    e.join();
    // The saved volume reaches the call's audio for that member's peer.
    let call = e.audios.lock().unwrap()[0].1.clone();
    assert!(e.step_until(|_| call.with(|a| a.volumes.get(&pid("aa")).copied()) == Some(0.5)));
    // Changing it saves it, still keyed by pubkey (not the peer id), and
    // not to the sidecar.
    e.mesh
        .with(|m| m.links.insert(pid("aa"), gc_voice::PeerLink::Connected));
    assert!(e.step_until(|e| e.h.query_by_label("Volume TestPilotTwo").is_some()));
    while e.host.try_recv().is_ok() {}
    e.h.get_by_label("Volume TestPilotTwo").focus();
    e.h.run();
    e.h.key_press(egui::Key::ArrowRight);
    assert!(e.step_until(|_| call
        .with(|a| a.volumes.get(&pid("aa")).copied())
        .is_some_and(|v| v > 0.5)));
    let saved = e
        .host
        .try_iter()
        .filter_map(|c| match c {
            HostCmd::SaveSettings(s) => Some(s.voice.peer_volumes.clone()),
            _ => None,
        })
        .last()
        .expect("app settings saved");
    let v = saved[&aa];
    assert!(v > 0.5 && v <= 2.0, "{v}");
    assert_eq!(saved.len(), 1);
    assert_eq!(e.api.count(RequestKind::SaveSettings), 0);
}

/// In a room the app resumed (or joined from the id's page), the group's
/// page opened by its slug shows Leave, not Join: the button compares by
/// the group's id however the page was opened.
#[test]
fn a_group_page_opened_by_slug_shows_leave_for_the_room_we_are_in() {
    // The sidecar still has us in g-wing: the app resumes the room.
    let api = FakeVoiceApi::new();
    api.set_default(RequestKind::Fetch, Ok(room()));
    let mut e = Env::build(AppSettings::default(), "/groups/voice-wing", api);
    assert!(e.step_until(|e| e.joined()));
    assert!(e.step_until(|e| e.h.query_by_label("page:group").is_some()));
    e.h.run_steps(3);
    // The page's button and the panel's both say Leave.
    assert!(e.h.query_by_label("Join voice").is_none());
    assert_eq!(e.h.query_all_by_label("Leave voice").count(), 2);
}

/// Joining from the slug's page joins the group by its id.
#[test]
fn joining_from_a_slug_page_uses_the_group_id() {
    let mut e = Env::build(
        AppSettings::default(),
        "/groups/voice-wing",
        FakeVoiceApi::new(),
    );
    e.join();
    assert_eq!(
        e.api.of(RequestKind::Join),
        vec![VoiceRequest::Join {
            group_id: "g-wing".into(),
            pubkey: Some(PUBKEY.into()),
            handle: Some("TestPilot".into()),
        }]
    );
    assert!(e.h.query_by_label("Join voice").is_none());
}
