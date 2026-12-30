//! The reader: one background thread that runs the SDK's game task and
//! keeps the latest-frame cell.
//!
//! While off, the thread sleeps on its command channel. While on, it wakes
//! when the SDK's connection state changes and four times a second while
//! frames arrive (to rebuild the snapshot, check alerts and count frames).
//! The 20-a-second frames themselves are never handled one by one here.

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sc_telemetry_client::stream::{self, Dial, GameTask, Receivers};
use sc_telemetry_client::{ConnectionStatus, Passphrase};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::actions::{self, ActionOutcome};
use crate::alerts::{Alert, AlertEngine, AlertKind, AlertsOff};
use crate::events::{Event, EventLog};
use crate::moments::{Moment, MomentSink, MomentTracker};
use crate::{Snapshot, Status};

/// Called (from the reader's thread) when the status changes kind, so the
/// app can repaint. Never called per frame.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// How often the snapshot is rebuilt (and alerts checked) while frames
/// arrive. Four a second keeps an incoming-missile alert within a quarter
/// second of the game's own light.
const REFRESH: Duration = Duration::from_millis(250);
/// Alerts the app has not picked up yet are dropped past this many.
const MAX_PENDING: usize = 16;

/// What the switch and the port box say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReaderConfig {
    pub enabled: bool,
    /// The game's telemetry port on this PC (`127.0.0.1` only).
    pub port: u16,
}

impl Default for ReaderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: crate::DEFAULT_PORT,
        }
    }
}

enum Cmd {
    Config(ReaderConfig),
    Passphrase(Option<Passphrase>),
    Reconnect,
    AlertsOff(AlertsOff),
    ActionsOn(bool),
    Press(String, std::sync::mpsc::Sender<ActionOutcome>),
    Stop,
}

#[derive(Default)]
struct Shared {
    status: Option<Status>,
    snapshot: Option<Snapshot>,
    /// Alerts that started since the app last asked.
    pending: Vec<Alert>,
    /// Alerts on right now, most urgent first.
    active: Vec<AlertKind>,
    /// What just happened, for the Cockpit's event log.
    events: EventLog,
    /// The actions the game offers on this connection.
    offered: Arc<[String]>,
}

/// The app's handle on the reader thread. Dropping it stops the thread.
pub struct Reader {
    tx: mpsc::UnboundedSender<Cmd>,
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Reader {
    /// Start the reader thread. Nothing is dialled until `config.enabled`.
    pub fn start(
        config: ReaderConfig,
        passphrase: Option<Passphrase>,
        waker: Waker,
    ) -> std::io::Result<Reader> {
        Self::start_with(config, passphrase, waker, Arc::new(|_| {}))
    }

    /// [`Self::start`], handing derived moments ([`crate::moments`]) to
    /// `sink` from the reader's thread.
    pub fn start_with(
        config: ReaderConfig,
        passphrase: Option<Passphrase>,
        waker: Waker,
        sink: MomentSink,
    ) -> std::io::Result<Reader> {
        let (tx, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Mutex::new(Shared {
            status: Some(if config.enabled {
                Status::Connecting
            } else {
                Status::Off
            }),
            snapshot: None,
            pending: Vec::new(),
            active: Vec::new(),
            events: EventLog::default(),
            offered: Arc::default(),
        }));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let thread = std::thread::Builder::new()
            .name("gc-telemetry".into())
            .spawn({
                let shared = Arc::clone(&shared);
                move || {
                    runtime.block_on(run(rx, shared, waker, sink, config, passphrase));
                }
            })?;
        Ok(Reader {
            tx,
            shared,
            thread: Some(thread),
        })
    }

    /// Apply the switch and the port.
    pub fn set_config(&self, config: ReaderConfig) {
        let _ = self.tx.send(Cmd::Config(config));
    }
    /// Use a new passphrase (or none). Reconnects at once.
    pub fn set_passphrase(&self, passphrase: Option<Passphrase>) {
        let _ = self.tx.send(Cmd::Passphrase(passphrase));
    }
    /// Try again now instead of waiting out the back-off.
    pub fn reconnect(&self) {
        let _ = self.tx.send(Cmd::Reconnect);
    }
    /// Switch alerts off (the rest stay on).
    pub fn set_alerts_off(&self, off: AlertsOff) {
        let _ = self.tx.send(Cmd::AlertsOff(off));
    }
    /// Allow [`Self::press_action`]. Off until the player turns it on.
    pub fn set_actions_on(&self, on: bool) {
        let _ = self.tx.send(Cmd::ActionsOn(on));
    }
    /// The actions the game offers now; empty while not connected.
    pub fn offered_actions(&self) -> Arc<[String]> {
        Arc::clone(&lock(&self.shared).offered)
    }
    /// Ask the game to do one action, once, because the player pressed a
    /// button for it. The outcome arrives on the returned channel, and the
    /// window is woken for it.
    pub fn press_action(&self, name: &str) -> std::sync::mpsc::Receiver<ActionOutcome> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = self.tx.send(Cmd::Press(name.to_string(), tx));
        rx
    }
    /// The alerts that started since the last call, most urgent first.
    pub fn take_alerts(&self) -> Vec<Alert> {
        std::mem::take(&mut lock(&self.shared).pending)
    }
    /// The alerts on right now, most urgent first.
    pub fn active_alerts(&self) -> Vec<AlertKind> {
        lock(&self.shared).active.clone()
    }
    /// What just happened, newest first.
    pub fn events(&self) -> Vec<Event> {
        lock(&self.shared).events.newest_first()
    }
    pub fn status(&self) -> Status {
        lock(&self.shared).status.clone().unwrap_or(Status::Off)
    }
    /// The latest frame's snapshot, while connected.
    pub fn snapshot(&self) -> Option<Snapshot> {
        lock(&self.shared).snapshot.clone()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// One running SDK game task and its receivers.
struct Live {
    task: GameTask,
    rx: Receivers,
    had_passphrase: bool,
    /// The status channel is still open (its sender lives in the task).
    open: bool,
    last_seq: Option<(u64, Instant)>,
    ticks: u32,
    alerts: AlertEngine,
}

impl Live {
    fn start(port: u16, passphrase: Option<Passphrase>, after_rejection: bool) -> Live {
        let (senders, rx) = stream::channels();
        let had_passphrase = passphrase.is_some();
        let task = stream::spawn(
            Dial {
                // Local only: the reader never dials another machine.
                addr: format!("127.0.0.1:{port}"),
                passphrase,
                after_rejection,
                fast_until: None,
            },
            senders,
        );
        Live {
            task,
            rx,
            had_passphrase,
            open: true,
            last_seq: None,
            ticks: 0,
            alerts: AlertEngine::new(),
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        // Dropping a GameTask doesn't stop it.
        self.task.abort();
    }
}

struct State {
    shared: Arc<Mutex<Shared>>,
    waker: Waker,
    sink: MomentSink,
    moments: Mutex<MomentTracker>,
}

impl State {
    fn track(&self, f: impl FnOnce(&mut MomentTracker) -> Vec<Moment>) {
        let out = f(&mut self.moments.lock().unwrap_or_else(|p| p.into_inner()));
        for m in out {
            (self.sink)(m);
        }
    }
    fn set_status(&self, s: Status) {
        if !s.is_connected() {
            self.track(MomentTracker::reset);
        }
        let mut g = lock(&self.shared);
        let wake = g.status.as_ref().is_none_or(|old| !old.same_kind(&s));
        if !s.is_connected() {
            g.snapshot = None;
            g.active.clear();
            g.events.pause();
            g.offered = Arc::default();
        }
        g.status = Some(s);
        drop(g);
        if wake {
            (self.waker)();
        }
    }
    fn set_fps(&self, fps: u32) {
        let mut g = lock(&self.shared);
        if let Some(Status::Connected { frames_per_second }) = g.status.as_mut() {
            *frames_per_second = fps;
        }
    }
    fn set_offered(&self, offered: Arc<[String]>) {
        lock(&self.shared).offered = offered;
    }
    fn set_snapshot(&self, s: Option<Snapshot>) {
        lock(&self.shared).snapshot = s;
    }
    /// Keep the alerts that just started and wake the window for them.
    fn set_alerts(&self, started: Vec<Alert>, active: Vec<AlertKind>) {
        let mut g = lock(&self.shared);
        let changed = g.active != active;
        g.active = active;
        let wake = !started.is_empty() || changed;
        g.pending.extend(started);
        let n = g.pending.len();
        if n > MAX_PENDING {
            g.pending.drain(..n - MAX_PENDING);
        }
        drop(g);
        if wake {
            (self.waker)();
        }
    }
}

async fn run(
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    shared: Arc<Mutex<Shared>>,
    waker: Waker,
    sink: MomentSink,
    mut config: ReaderConfig,
    mut passphrase: Option<Passphrase>,
) {
    let state = State {
        shared,
        waker,
        sink,
        moments: Mutex::default(),
    };
    let mut live: Option<Live> = None;
    let mut alerts_off = AlertsOff::new();
    let mut actions_on = false;
    let mut after_rejection = false;
    let mut refresh = tokio::time::interval(REFRESH);
    refresh.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        // Bring the task in line with the switch.
        if config.enabled && live.is_none() {
            live = Some(Live::start(
                config.port,
                passphrase.clone(),
                after_rejection,
            ));
            state.set_status(Status::Connecting);
        } else if !config.enabled && live.is_some() {
            live = None;
            state.set_status(Status::Off);
        }

        let cmd = match live.as_mut() {
            None => cmds.recv().await.unwrap_or(Cmd::Stop),
            Some(l) => {
                let connected = matches!(*l.rx.status.borrow(), ConnectionStatus::Connected);
                tokio::select! {
                    c = cmds.recv() => c.unwrap_or(Cmd::Stop),
                    r = l.rx.status.changed(), if l.open => {
                        if r.is_err() {
                            l.open = false;
                        } else {
                            let sdk = l.rx.status.borrow_and_update().clone();
                            let ours = Status::from_sdk(&sdk, l.had_passphrase);
                            after_rejection = matches!(sdk, ConnectionStatus::Unauthenticated);
                            if ours.is_connected() {
                                l.last_seq = None;
                                l.ticks = 0;
                            }
                            l.alerts.reset();
                            if ours.is_connected() {
                                state.set_offered(actions::offered(&l.rx));
                            }
                            state.set_status(ours);
                        }
                        continue;
                    }
                    _ = refresh.tick(), if connected => {
                        tick(l, &state, &alerts_off);
                        continue;
                    }
                }
            }
        };

        match cmd {
            Cmd::Stop => break,
            Cmd::Config(c) => {
                if c.port != config.port {
                    live = None;
                }
                config = c;
            }
            Cmd::Passphrase(p) => {
                passphrase = p;
                // A new task: the SDK stops dialling after a refusal, and
                // a running one holds the old passphrase.
                live = None;
            }
            Cmd::Reconnect => match live.as_ref() {
                Some(l) if l.open && !l.task.is_finished() && !after_rejection => {
                    l.task.reconnect_now()
                }
                _ => live = None,
            },
            Cmd::AlertsOff(off) => alerts_off = off,
            Cmd::ActionsOn(on) => actions_on = on,
            Cmd::Press(name, reply) => actions::press(
                live.as_ref().map(|l| &l.rx),
                actions_on,
                name,
                reply,
                Arc::clone(&state.waker),
            ),
        }
    }
    drop(live);
}

/// Rebuild the snapshot from the newest frame, check the alerts, and the
/// frame rate once a second.
fn tick(l: &mut Live, state: &State, alerts_off: &AlertsOff) {
    let (seq, snap) = {
        let frame = l.rx.frames.borrow();
        let Some(frame) = frame.as_ref() else {
            return;
        };
        let contract = l.rx.contract.borrow();
        (
            frame.header.as_ref().map(|h| h.sequence),
            Snapshot::from_frame(frame, contract.current()),
        )
    };
    let now = Instant::now();
    let started = l.alerts.update(&snap, now, alerts_off);
    lock(&state.shared).events.update(&snap, &started, now);
    state.track(|t| t.update(&snap, now));
    state.set_snapshot(Some(snap));
    state.set_alerts(started, l.alerts.active());
    l.ticks += 1;
    if l.ticks.is_multiple_of(4) {
        if let (Some(seq), Some((prev, at))) = (seq, l.last_seq) {
            let secs = now.duration_since(at).as_secs_f64().max(0.001);
            let fps = (seq.saturating_sub(prev) as f64 / secs).round() as u32;
            state.set_fps(fps);
        }
        if let Some(seq) = seq {
            l.last_seq = Some((seq, now));
        }
    }
}
