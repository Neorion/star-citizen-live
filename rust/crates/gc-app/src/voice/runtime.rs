//! [`VoiceRuntime`]: the voice session on its own thread.
//!
//! The UI sends [`VoiceCommand`]s (and push-to-talk from the window) over a
//! channel and reads the latest [`VoiceState`] from a shared slot. The
//! thread:
//!
//! - blocks on the channel while the session has nothing to do
//!   ([`VoiceSession::next_tick_ms`] is `None`): no timers, no wakeups;
//! - ticks the session about every 20 ms while joined (50 ms while a join,
//!   leave or settings request is in flight);
//! - starts the global push-to-talk watcher only while joined in
//!   push-to-talk mode, and stops it on leave or a mode change (macOS asks
//!   for Input Monitoring only then); when the system has no global key
//!   state the state says so and the window's own keys drive push-to-talk;
//! - wakes the UI only when what it shows changed (the input level counts
//!   only while the level meter is on screen).

use gc_voice::client::VoiceApi;
use gc_voice::session::{MediaFactory, SessionSnapshot, VoiceCommand, VoiceSession};
use gc_voice::settings::{PttBind, TalkMode, VoiceSettings};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Wakes the UI.
pub type Repaint = Arc<dyn Fn() + Send + Sync>;

/// Longest the quit waits for the sidecar to hear the leave.
pub const QUIT_LEAVE_WAIT: Duration = Duration::from_millis(1_500);

/// A running push-to-talk watcher.
pub trait PttHandle: Send {
    fn stop(&mut self);
}

impl PttHandle for gc_ptt::PttWatcher {
    fn stop(&mut self) {
        gc_ptt::PttWatcher::stop(self);
    }
}

/// Starts a watcher for a bind; the callback gets every down/up edge.
pub type PttStarter = Box<
    dyn FnMut(
            &gc_ptt::PttBind,
            Box<dyn FnMut(bool) + Send>,
        ) -> Result<Box<dyn PttHandle>, gc_ptt::PttError>
        + Send,
>;

/// The system's global key watcher (`gc_ptt::PttWatcher`).
pub fn os_ptt_starter() -> PttStarter {
    Box::new(|bind, on_change| {
        gc_ptt::PttWatcher::start_notify(bind, on_change).map(|w| Box::new(w) as Box<dyn PttHandle>)
    })
}

/// The stored bind (gc-voice) as the watcher's bind (gc-ptt), through the
/// shared Electron JSON shape `{code, shift, alt, ctrl, meta}`.
pub fn to_ptt_bind(b: &PttBind) -> gc_ptt::PttBind {
    gc_ptt::PttBind::sanitize(&serde_json::to_value(b).unwrap_or_default())
}

/// The widgets' bind back to the stored one.
pub fn from_ptt_bind(b: &gc_ptt::PttBind) -> PttBind {
    PttBind::from_value(&serde_json::to_value(b).unwrap_or_default())
}

/// Where push-to-talk comes from right now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PttStatus {
    /// Not joined, or voice activity mode.
    #[default]
    Off,
    /// The global watcher reads the bind (also while the game has focus).
    Global,
    /// No global key state here (Linux without X11, Wayland, or the key
    /// cannot be watched): only keys pressed in this window count.
    InWindow(String),
}

/// What the UI draws.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceState {
    pub session: SessionSnapshot,
    pub ptt: PttStatus,
}

/// Counters for tests and the measurement mode.
#[derive(Debug, Default)]
pub struct RuntimeStats {
    /// Times the thread woke (a message or a tick deadline).
    pub wakeups: AtomicU64,
    /// Session ticks.
    pub ticks: AtomicU64,
    /// UI wakeups sent.
    pub repaints: AtomicU64,
}

enum Msg {
    Cmd(VoiceCommand),
    /// Push-to-talk from the window (in-window keys or the hold button).
    UiPtt(bool),
    /// Push-to-talk from the watcher with this generation.
    KeyPtt(u64, bool),
    /// Publish again (the meter switched).
    Wake,
    Quit(Sender<()>),
}

/// The voice session's thread, its command channel and the shared state.
pub struct VoiceRuntime {
    tx: Sender<Msg>,
    state: Arc<Mutex<VoiceState>>,
    meter: Arc<AtomicBool>,
    stats: Arc<RuntimeStats>,
    thread: Option<JoinHandle<()>>,
}

impl VoiceRuntime {
    /// Start the thread with the session's sidecar API and media factory.
    pub fn start(
        api: Box<dyn VoiceApi>,
        factory: MediaFactory,
        settings: VoiceSettings,
        ptt: PttStarter,
        repaint: Repaint,
    ) -> VoiceRuntime {
        let session = VoiceSession::new(api, factory, settings);
        let state = Arc::new(Mutex::new(VoiceState {
            session: session.snapshot(),
            ptt: PttStatus::Off,
        }));
        let (tx, rx) = mpsc::channel();
        let meter = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(RuntimeStats::default());
        let worker = Worker {
            session,
            rx,
            tx: tx.clone(),
            state: Arc::clone(&state),
            meter: Arc::clone(&meter),
            stats: Arc::clone(&stats),
            repaint,
            ptt_start: ptt,
            watcher: None,
            watcher_bind: None,
            watcher_gen: 0,
            ptt_status: PttStatus::Off,
            ui_ptt: false,
            key_ptt: false,
            sent_ptt: false,
            published: None,
        };
        let thread = std::thread::Builder::new()
            .name("gc-voice".into())
            .spawn(move || worker.run())
            .expect("spawn the voice thread");
        VoiceRuntime {
            tx,
            state,
            meter,
            stats,
            thread: Some(thread),
        }
    }

    pub fn command(&self, cmd: VoiceCommand) {
        let _ = self.tx.send(Msg::Cmd(cmd));
    }

    /// Push-to-talk held or released in the window.
    pub fn set_ui_ptt(&self, held: bool) {
        let _ = self.tx.send(Msg::UiPtt(held));
    }

    /// Count the input level as a change (the level meter is on screen).
    pub fn set_meter(&self, on: bool) {
        if self.meter.swap(on, Ordering::SeqCst) != on {
            // Publish the level (or its reset) now.
            let _ = self.tx.send(Msg::Wake);
        }
    }

    pub fn state(&self) -> VoiceState {
        lock(&self.state).clone()
    }

    pub fn stats(&self) -> &RuntimeStats {
        &self.stats
    }

    /// True while the thread runs.
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Leave the room (if in one), stop the watcher and end the thread.
    /// Waits at most `budget` (the leave itself waits up to
    /// [`QUIT_LEAVE_WAIT`] for the sidecar).
    pub fn quit(&mut self, budget: Duration) {
        let Some(t) = self.thread.take() else {
            return;
        };
        let (done_tx, done_rx) = mpsc::channel();
        if self.tx.send(Msg::Quit(done_tx)).is_ok() && done_rx.recv_timeout(budget).is_ok() {
            let _ = t.join();
        }
    }
}

impl Drop for VoiceRuntime {
    fn drop(&mut self) {
        self.quit(QUIT_LEAVE_WAIT + Duration::from_millis(500));
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Worker {
    session: VoiceSession,
    rx: Receiver<Msg>,
    /// For the watcher's callback.
    tx: Sender<Msg>,
    state: Arc<Mutex<VoiceState>>,
    meter: Arc<AtomicBool>,
    stats: Arc<RuntimeStats>,
    repaint: Repaint,
    ptt_start: PttStarter,
    watcher: Option<Box<dyn PttHandle>>,
    /// The bind the watcher was started (or tried) for.
    watcher_bind: Option<gc_ptt::PttBind>,
    watcher_gen: u64,
    ptt_status: PttStatus,
    ui_ptt: bool,
    key_ptt: bool,
    sent_ptt: bool,
    published: Option<VoiceState>,
}

impl Worker {
    fn run(mut self) {
        let start = Instant::now();
        let now_ms = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut next_tick: Option<Instant> = None;
        loop {
            let msg = match next_tick {
                None => match self.rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
                Some(at) => {
                    let wait = at.saturating_duration_since(Instant::now());
                    match self.rx.recv_timeout(wait) {
                        Ok(m) => Some(m),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            };
            self.stats.wakeups.fetch_add(1, Ordering::Relaxed);
            let mut tick_now = next_tick.is_some_and(|at| Instant::now() >= at);
            if let Some(m) = msg {
                let mut quit = None;
                for m in std::iter::once(m).chain(self.rx.try_iter()) {
                    match m {
                        Msg::Cmd(c) => {
                            self.session.command(c);
                            tick_now = true;
                        }
                        Msg::UiPtt(h) => self.ui_ptt = h,
                        Msg::KeyPtt(g, h) if g == self.watcher_gen => self.key_ptt = h,
                        Msg::KeyPtt(..) | Msg::Wake => {}
                        Msg::Quit(done) => quit = Some(done),
                    }
                }
                if let Some(done) = quit {
                    self.quit();
                    let _ = done.send(());
                    return;
                }
                self.forward_ptt();
            }
            if tick_now {
                self.session.tick(now_ms());
                self.stats.ticks.fetch_add(1, Ordering::Relaxed);
                next_tick = self
                    .session
                    .next_tick_ms()
                    .map(|ms| Instant::now() + Duration::from_millis(ms));
            }
            let snap = self.session.snapshot();
            self.manage_watcher(&snap);
            if !snap.joined {
                self.key_ptt = false;
                self.sent_ptt = false;
            }
            self.forward_ptt();
            self.publish(snap);
        }
        self.quit();
    }

    /// Push-to-talk is held when the window or the watcher says so.
    fn forward_ptt(&mut self) {
        let held = self.ui_ptt || self.key_ptt;
        if held != self.sent_ptt {
            self.sent_ptt = held;
            self.session.command(VoiceCommand::SetPtt(held));
        }
    }

    fn manage_watcher(&mut self, snap: &SessionSnapshot) {
        let want = snap.joined && snap.mode == TalkMode::Ptt;
        if !want {
            self.stop_watcher();
            self.watcher_bind = None;
            self.ptt_status = PttStatus::Off;
            return;
        }
        let bind = to_ptt_bind(&snap.settings.ptt_key);
        if self.watcher_bind.as_ref() == Some(&bind) {
            return;
        }
        // New bind (or first time): restart, once per bind.
        self.stop_watcher();
        self.watcher_gen += 1;
        let gen = self.watcher_gen;
        let tx = self.tx.clone();
        let cb: Box<dyn FnMut(bool) + Send> = Box::new(move |held| {
            let _ = tx.send(Msg::KeyPtt(gen, held));
        });
        self.ptt_status = match (self.ptt_start)(&bind, cb) {
            Ok(h) => {
                self.watcher = Some(h);
                PttStatus::Global
            }
            Err(e) => PttStatus::InWindow(e.to_string()),
        };
        self.watcher_bind = Some(bind);
    }

    fn stop_watcher(&mut self) {
        if let Some(mut w) = self.watcher.take() {
            w.stop();
        }
        self.key_ptt = false;
        // Edges still queued from the stopped watcher are ignored.
        self.watcher_gen += 1;
    }

    fn publish(&mut self, mut snap: SessionSnapshot) {
        if !self.meter.load(Ordering::SeqCst) {
            snap.input_level = 0.0;
        }
        let next = VoiceState {
            session: snap,
            ptt: self.ptt_status.clone(),
        };
        if self.published.as_ref() == Some(&next) {
            return;
        }
        *lock(&self.state) = next.clone();
        self.published = Some(next);
        self.stats.repaints.fetch_add(1, Ordering::Relaxed);
        (self.repaint)();
    }

    fn quit(&mut self) {
        self.stop_watcher();
        self.ptt_status = PttStatus::Off;
        if let Some(mut call) = self.session.quit() {
            let _ = call.wait(QUIT_LEAVE_WAIT);
        }
        let snap = self.session.snapshot();
        self.publish(snap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_voice::client::RequestKind;
    use gc_voice::session::{AudioStart, AudioUse, LocalVoice, MediaFactory};
    use gc_voice::testing::{FakeAudio, FakeMesh, FakeVoiceApi};
    use serde_json::{json, Value};

    fn pid(c: &str) -> String {
        format!("gv-{}", c.repeat(32))
    }

    fn room(mode: &str) -> Value {
        json!({"type": "GroupVoice", "data": {
            "joined": true, "groupId": "g-wing", "groupName": "Voice Wing",
            "webrtcPeerId": pid("bb"), "joinedAt": 2_000, "memberCount": 2, "cap": 8,
            "members": [
                {"pubkey": format!("02{}", "aa".repeat(32)), "webrtcPeerId": pid("aa"),
                 "handle": "TestPilotTwo", "joinedAt": 1_000, "speaking": false},
                {"pubkey": format!("02{}", "bb".repeat(32)), "webrtcPeerId": pid("bb"),
                 "handle": "TestPilot", "joinedAt": 2_000, "speaking": false}
            ],
            "settings": {"mode": mode}
        }})
    }

    #[derive(Default)]
    struct Watchers {
        started: usize,
        stopped: usize,
        unsupported: bool,
        cb: Option<Box<dyn FnMut(bool) + Send>>,
    }

    struct FakeWatch(Arc<Mutex<Watchers>>);
    impl PttHandle for FakeWatch {
        fn stop(&mut self) {
            lock(&self.0).stopped += 1;
        }
    }

    struct Rig {
        rt: VoiceRuntime,
        api: FakeVoiceApi,
        audio: FakeAudio,
        watchers: Arc<Mutex<Watchers>>,
        repaints: Arc<AtomicU64>,
    }

    fn rig(unsupported: bool) -> Rig {
        let api = FakeVoiceApi::new();
        let audio = FakeAudio::new();
        let (m, a) = (FakeMesh::new(), audio.clone());
        let watchers = Arc::new(Mutex::new(Watchers {
            unsupported,
            ..Default::default()
        }));
        let w = Arc::clone(&watchers);
        let starter: PttStarter = Box::new(move |_bind, cb| {
            let mut g = lock(&w);
            if g.unsupported {
                return Err(gc_ptt::PttError::Unsupported("no X display".into()));
            }
            g.started += 1;
            g.cb = Some(cb);
            Ok(Box::new(FakeWatch(Arc::clone(&w))) as Box<dyn PttHandle>)
        });
        let repaints = Arc::new(AtomicU64::new(0));
        let r = Arc::clone(&repaints);
        let rt = VoiceRuntime::start(
            Box::new(api.clone()),
            MediaFactory::new(
                move |_l: &LocalVoice| Box::new(m.clone()),
                move |_s: &VoiceSettings, _u: AudioUse| Ok(AudioStart::new(Box::new(a.clone()))),
            ),
            VoiceSettings::default(),
            starter,
            Arc::new(move || {
                r.fetch_add(1, Ordering::SeqCst);
            }),
        );
        Rig {
            rt,
            api,
            audio,
            watchers,
            repaints,
        }
    }

    fn wait_until(mut f: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn join(r: &Rig, mode: &str) {
        r.api.push(RequestKind::Join, Ok(room(mode)));
        r.api.set_default(RequestKind::Fetch, Ok(room(mode)));
        r.rt.command(VoiceCommand::Join {
            group_id: "g-wing".into(),
            pubkey: None,
            handle: None,
        });
        assert!(wait_until(|| r.rt.state().session.joined));
    }

    #[test]
    fn not_joined_the_thread_does_no_work() {
        let r = rig(false);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(r.rt.stats().wakeups.load(Ordering::SeqCst), 0);
        assert_eq!(r.rt.stats().ticks.load(Ordering::SeqCst), 0);
        // A refresh while out of voice ticks until its answer, then stops.
        r.rt.command(VoiceCommand::Refresh);
        assert!(wait_until(|| r.api.count(RequestKind::Fetch) == 1));
        std::thread::sleep(Duration::from_millis(150));
        let w = r.rt.stats().wakeups.load(Ordering::SeqCst);
        let t = r.rt.stats().ticks.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(r.rt.stats().wakeups.load(Ordering::SeqCst), w);
        assert_eq!(r.rt.stats().ticks.load(Ordering::SeqCst), t);
        assert!(t <= 3, "{t} ticks");
        assert_eq!(r.api.count(RequestKind::Fetch), 1);
    }

    #[test]
    fn ticks_while_joined_but_wakes_the_ui_only_on_change() {
        let r = rig(false);
        join(&r, "ptt");
        // Settle (the roster and signal answers land in the first ticks).
        std::thread::sleep(Duration::from_millis(1_300));
        let t0 = r.rt.stats().ticks.load(Ordering::SeqCst);
        let p0 = r.repaints.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(400));
        let ticks = r.rt.stats().ticks.load(Ordering::SeqCst) - t0;
        assert!(ticks >= 10, "{ticks} ticks in 400 ms");
        assert_eq!(r.repaints.load(Ordering::SeqCst), p0, "nothing changed");
        // The input level is not a change while the meter is off...
        r.audio.with(|a| a.level = 0.3);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(r.repaints.load(Ordering::SeqCst), p0);
        assert_eq!(r.rt.state().session.input_level, 0.0);
        // ...and is while it is on.
        r.rt.set_meter(true);
        assert!(wait_until(|| r.rt.state().session.input_level > 0.29));
        assert!(r.repaints.load(Ordering::SeqCst) > p0);
        let p1 = r.repaints.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(r.repaints.load(Ordering::SeqCst), p1, "same level, no wake");
        r.rt.set_meter(false);
    }

    #[test]
    fn quit_leaves_the_room_and_ends_the_thread() {
        let mut r = rig(false);
        join(&r, "ptt");
        assert_eq!(lock(&r.watchers).started, 1);
        r.rt.quit(Duration::from_secs(3));
        assert!(!r.rt.is_running());
        assert_eq!(r.api.count(RequestKind::Leave), 1);
        assert!(!r.rt.state().session.joined);
        assert_eq!(lock(&r.watchers).stopped, 1);
        assert_eq!(r.rt.state().ptt, PttStatus::Off);
        // Quitting again is a no-op.
        r.rt.quit(Duration::from_secs(1));
        assert_eq!(r.api.count(RequestKind::Leave), 1);
    }

    #[test]
    fn quit_when_not_in_voice_sends_nothing() {
        let mut r = rig(false);
        r.rt.quit(Duration::from_secs(3));
        assert!(!r.rt.is_running());
        assert!(r.api.requests().is_empty());
    }

    #[test]
    fn the_watcher_runs_only_while_joined_in_push_to_talk() {
        let r = rig(false);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(lock(&r.watchers).started, 0, "not before joining");
        join(&r, "ptt");
        assert!(wait_until(|| r.rt.state().ptt == PttStatus::Global));
        assert_eq!(lock(&r.watchers).started, 1);
        // The key goes down: the session holds push-to-talk.
        (lock(&r.watchers).cb.as_mut().unwrap())(true);
        assert!(wait_until(|| r.rt.state().session.ptt_held));
        (lock(&r.watchers).cb.as_mut().unwrap())(false);
        assert!(wait_until(|| !r.rt.state().session.ptt_held));
        // Voice activity: the watcher stops.
        let vad = VoiceSettings {
            mode: TalkMode::Vad,
            ..VoiceSettings::default()
        };
        r.api.set_default(RequestKind::Fetch, Ok(room("vad")));
        r.rt.command(VoiceCommand::SaveSettings(vad));
        assert!(wait_until(|| r.rt.state().ptt == PttStatus::Off));
        assert_eq!(lock(&r.watchers).stopped, 1);
        // Back to push-to-talk: it starts again; leaving stops it.
        r.api.set_default(RequestKind::Fetch, Ok(room("ptt")));
        r.rt.command(VoiceCommand::SaveSettings(VoiceSettings::default()));
        assert!(wait_until(|| lock(&r.watchers).started == 2));
        r.rt.command(VoiceCommand::Leave);
        assert!(wait_until(|| !r.rt.state().session.joined));
        assert!(wait_until(|| lock(&r.watchers).stopped == 2));
        assert_eq!(r.rt.state().ptt, PttStatus::Off);
    }

    #[test]
    fn without_global_keys_push_to_talk_falls_back_to_the_window() {
        let r = rig(true);
        join(&r, "ptt");
        assert!(wait_until(|| matches!(
            r.rt.state().ptt,
            PttStatus::InWindow(_)
        )));
        r.rt.set_ui_ptt(true);
        assert!(wait_until(|| r.rt.state().session.ptt_held));
        r.rt.set_ui_ptt(false);
        assert!(wait_until(|| !r.rt.state().session.ptt_held));
    }

    #[test]
    fn binds_convert_through_the_electron_shape() {
        let stored = PttBind {
            shift: false,
            alt: true,
            ctrl: true,
            meta: false,
            code: "KeyV".into(),
        };
        let ptt = to_ptt_bind(&stored);
        assert_eq!(ptt.code, "KeyV");
        assert!(ptt.ctrl && ptt.alt && !ptt.shift && !ptt.meta);
        assert_eq!(from_ptt_bind(&ptt), stored);
        assert_eq!(to_ptt_bind(&PttBind::default()), gc_ptt::PttBind::default());
    }
}
