//! The services behind the shell: gc-core, gc-server, the gc-bridge sidecar,
//! snapshots, and the threads that connect them to the UI.
//!
//! Threads (none on the UI thread):
//! - `gc-app-bus`: core bus -> overlay model, sidecar ingest, UI events.
//! - `gc-app-sidecar`: starts the sidecar (can take seconds), then
//!   health-checks it every [`HEALTH_EVERY`] and reports only changes; it
//!   reports "down" after [`HEALTH_MISSES_BEFORE_DOWN`] misses in a row.
//! - `gc-app-host`: carries out the shell's [`HostCmd`]s; anything that may
//!   block (HTTP, dialogs, notifications) gets its own short thread.
//!
//! - `gc-update`: the updater's own low-priority thread (gc-update); it
//!   sleeps until a check is due or the shell asks for one.
//!
//! Shutdown order: updater, snapshotter, overlay, server, sidecar, core.
//! An update the user chose to install is started by `main` after that.

use crate::alerts::{self, Alerts};
use crate::autolock::{self, AutoLockTimer};
use crate::links;
use crate::overlay_view::SharedOverlay;
use crate::settings::{AppSettings, Writer};
use crate::shell::{AppEvent, HostCmd, SidecarPhase};
use gc_bridge::{IdentityKey, IngestHandle, Sidecar, SidecarConfig};
use gc_capture::{CaptureOptions, Snapshotter};
use gc_core::{Core, CoreConfig, Tuning};
use gc_model::{BusMessage, LocalApi};
use gc_screen::{Method, PickKind, Remote, Toast, Transport};
use gc_server::{Server, ServerConfig, ServerHandle};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Least time between two sidecar health checks.
pub const HEALTH_EVERY: Duration = Duration::from_secs(5);
/// Health checks missed in a row before the window hears "down" (and hides
/// the Fabric tabs). Matches gc-bridge's `health_failures_before_restart`.
/// A real exit, which gc-bridge reports itself, counts at once.
pub const HEALTH_MISSES_BEFORE_DOWN: u32 = 3;
/// How long the sidecar gets to stop before it is killed.
pub const SIDECAR_STOP: Duration = Duration::from_millis(1500);
/// The game counts as being played while a live log line arrived within
/// this long; automatic update checks wait meanwhile.
pub const GAME_ACTIVE_WINDOW: Duration = Duration::from_secs(10 * 60);

/// Wakes the UI. `main` repaints the main window, `overlay` the overlay.
#[derive(Clone)]
pub struct Waker {
    pub main: Arc<dyn Fn() + Send + Sync>,
    pub overlay: Arc<dyn Fn() + Send + Sync>,
}

impl Waker {
    pub fn none() -> Waker {
        Waker {
            main: Arc::new(|| {}),
            overlay: Arc::new(|| {}),
        }
    }
}

/// How to treat the sidecar.
#[derive(Debug, Clone)]
pub enum SidecarMode {
    /// Off (tests, or switched off in settings).
    Disabled(String),
    /// Start it if Node and the app files are found.
    Auto(Box<SidecarConfig>),
}

pub struct RuntimeConfig {
    pub data_dir: PathBuf,
    pub core: CoreConfig,
    /// `None`: gc-core defaults.
    pub tuning: Option<Tuning>,
    /// `None`: no local web server.
    pub server: Option<ServerConfig>,
    /// Owner-feature state for the server's routes (from
    /// [`crate::assemble`]); `None` leaves those routes unserved.
    pub feeds: Option<crate::ServerFeeds>,
    pub sidecar: SidecarMode,
    pub settings: AppSettings,
}

/// gc-core's data folder inside the app's data folder.
pub const ENGINE_DIR: &str = "engine";

impl RuntimeConfig {
    /// The app's configuration for `data_dir` and the saved settings.
    pub fn for_app(data_dir: &Path, settings: &AppSettings) -> RuntimeConfig {
        let core = CoreConfig {
            data_dir: data_dir.join(ENGINE_DIR),
            log_path: settings.log_path.as_ref().map(PathBuf::from),
            corpus_dirs: settings.corpus_dirs.iter().map(PathBuf::from).collect(),
            corpus_files: settings.corpus_files.iter().map(PathBuf::from).collect(),
            utc_offset_minutes: None,
            backfill: true,
            // Only once the player said yes in Settings, and only once.
            electron_history: settings
                .electron_import
                .as_ref()
                .filter(|_| !settings.electron_imported)
                .map(PathBuf::from),
            ..Default::default()
        };
        let server = ServerConfig {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), settings.server_port),
            snapshots_dir: Some(AppSettings::snapshots_dir(data_dir)),
            assets_dir: locate_assets_dir(data_dir),
            ..Default::default()
        };
        let sidecar = if settings.sidecar {
            let mut c = SidecarConfig::new(data_dir.join("sidecar"));
            c.stop_timeout = SIDECAR_STOP;
            c.extra_env.push((
                "SC_SIDECAR_STOP_MS".into(),
                SIDECAR_STOP.as_millis().to_string(),
            ));
            SidecarMode::Auto(Box::new(c))
        } else {
            SidecarMode::Disabled("switched off in settings".into())
        };
        RuntimeConfig {
            data_dir: data_dir.to_path_buf(),
            core,
            tuning: None,
            server: Some(server),
            feeds: None,
            sidecar,
            settings: settings.clone(),
        }
    }
}

/// Overrides where the web dashboard's `assets` folder is looked for.
pub const ENV_ASSETS_DIR: &str = "GC_ASSETS_DIR";

/// The JS app's `assets` folder (SPA shell, overlay page, map files) for the
/// local web server: `GC_ASSETS_DIR`, else `assets` in the JS app tree that
/// the sidecar would use. `None` when neither exists; the server then
/// answers with its "UI missing" page.
pub fn locate_assets_dir(data_dir: &Path) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(ENV_ASSETS_DIR).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let probe = SidecarConfig::new(data_dir.join("sidecar"));
    gc_bridge::locate_app_dir(&probe)
        .ok()
        .map(|d| d.join("assets"))
        .filter(|d| d.is_dir())
}

type SidecarSlot = Arc<Mutex<Option<Arc<Sidecar>>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A [`Transport`] over the sidecar that may not be up yet; requests made
/// meanwhile fail fast with 503.
pub struct BridgeTransport {
    slot: SidecarSlot,
}

impl Transport for BridgeTransport {
    fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), String> {
        let client = lock(&self.slot).as_ref().map(|s| s.client());
        match client {
            None => Err("sidecar not running".into()),
            Some(c) => c
                .raw(method.as_str(), path, body)
                .map_err(|e| e.to_string()),
        }
    }
}

/// The parts the shell is built from, besides the registry and prefs.
pub struct Started {
    pub local: Arc<dyn LocalApi>,
    pub remote: Remote,
    pub events: Receiver<AppEvent>,
    pub host: Sender<HostCmd>,
    pub sidecar: SidecarPhase,
    pub overlay: SharedOverlay,
    /// The voice session's own client: its answers wake nobody (the voice
    /// thread polls them while it ticks), so a call does not repaint the
    /// window every 300 ms.
    pub voice_remote: Remote,
}

struct Inner {
    core: Mutex<Option<Core>>,
    server: Mutex<Option<ServerHandle>>,
    sidecar: SidecarSlot,
    ingest: Mutex<Option<IngestHandle>>,
    snapshotter: Mutex<Option<Snapshotter>>,
    /// Disk cap the open snapshot store was made with.
    snap_max: Mutex<u64>,
    data_dir: PathBuf,
    /// Last applied "start with Windows" value (the registry is touched
    /// only when it changes).
    start_with_windows: Mutex<bool>,
    /// The unlocked key, kept (zeroized on drop) until the sidecar takes it.
    pending_key: Mutex<Option<(IdentityKey, Option<String>)>>,
    stopping: AtomicBool,
    /// What the player wants for Offline Mode ([`sync_offline`]).
    offline: AtomicBool,
    /// One [`sync_offline`] at a time, so the last switch wins.
    offline_sync: Mutex<()>,
    /// The unlocked public key, for the pop-ups ([`watch_loop`]).
    me: Mutex<Option<String>>,
    /// Settings > General > "Desktop notifications".
    popups: AtomicBool,
    /// The player is looking at the window.
    focused: AtomicBool,
    /// Last applied "open fabric: links" value.
    fabric_links: Mutex<bool>,
    /// A sidecar is starting or running (an unlock can wait for it).
    sidecar_expected: AtomicBool,
    events: Sender<AppEvent>,
    waker: Waker,
    writer: Writer,
    overlay: SharedOverlay,
    /// When the runtime started (for [`Inner::last_live_ms`]).
    started: Instant,
    /// Milliseconds after `started` of the last live log line (0: none).
    last_live_ms: AtomicU64,
    updater: Mutex<Option<gc_update::Updater>>,
    /// The verified MSI to install once the app has stopped.
    pending_install: Mutex<Option<PathBuf>>,
    /// Locks the identity after idle; told of every unlock and lock.
    autolock: OnceLock<AutoLockTimer>,
    /// The auto-lock minutes last applied (saves of other settings do not
    /// restart the countdown).
    autolock_minutes: Mutex<u32>,
}

impl Inner {
    fn send(&self, ev: AppEvent) {
        match &ev {
            AppEvent::Unlocked { pubkey, .. } => *lock(&self.me) = Some(pubkey.clone()),
            AppEvent::Locked => *lock(&self.me) = None,
            _ => {}
        }
        // Every unlock and lock the window hears of goes through here, so
        // the auto-lock countdown follows the same state.
        if let Some(a) = self.autolock.get() {
            match ev {
                AppEvent::Unlocked { .. } | AppEvent::UnlockPending => a.unlocked(),
                AppEvent::Locked | AppEvent::UnlockFailed(_) => a.locked(),
                _ => {}
            }
        }
        if self.events.send(ev).is_ok() {
            (self.waker.main)();
        }
    }
    fn toast(&self, t: gc_screen::Action) {
        if let gc_screen::Action::Toast(t) = t {
            self.send(AppEvent::Toast(t));
        }
    }
    fn sidecar(&self) -> Option<Arc<Sidecar>> {
        lock(&self.sidecar).clone()
    }
    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }
    fn mark_live(&self) {
        let ms = self.started.elapsed().as_millis().max(1);
        self.last_live_ms
            .store(u64::try_from(ms).unwrap_or(u64::MAX), Ordering::Relaxed);
    }
    /// A live log line arrived within [`GAME_ACTIVE_WINDOW`].
    fn game_active(&self) -> bool {
        let last = self.last_live_ms.load(Ordering::Relaxed);
        if last == 0 {
            return false;
        }
        let now = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        now.saturating_sub(last) < GAME_ACTIVE_WINDOW.as_millis() as u64
    }
}

/// Owns every service. Call [`Runtime::shutdown`] when the window closes.
pub struct Runtime {
    inner: Arc<Inner>,
    stop_tx: Sender<()>,
    host_tx: Sender<HostCmd>,
    host_thread: Option<JoinHandle<()>>,
}

impl Runtime {
    /// Start the core and server now, the sidecar in the background.
    pub fn start(cfg: RuntimeConfig, waker: Waker) -> std::io::Result<(Runtime, Started)> {
        let (ev_tx, ev_rx) = mpsc::channel();
        // A module (deaths, shards, ledger, ...) that panics is switched
        // off by the core; tell the player once (review finding 9). The
        // core keeps the list in the monitor's `historySync.modulesOff`.
        {
            let tx = ev_tx.clone();
            let wake = Arc::clone(&waker.main);
            cfg.core.observers.on_fault(move |f| {
                let text = format!(
                    "The {} module stopped after an internal error and is switched off until restart. \
                     History and the other modules keep saving.",
                    f.name
                );
                if let gc_screen::Action::Toast(t) = Toast::error(text) {
                    if tx.send(AppEvent::Toast(t)).is_ok() {
                        wake();
                    }
                }
            });
        }
        let core = match cfg.tuning.clone() {
            Some(t) => Core::start_with(cfg.core.clone(), t)?,
            None => Core::start(cfg.core.clone())?,
        };
        if let Some(r) = core.electron_import() {
            // The window clears the saved request and tells the player.
            if ev_tx.send(AppEvent::ElectronImport(r.clone())).is_ok() {
                (waker.main)();
            }
        }
        let local = core.api();
        let (host_tx, host_rx) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();

        let server_cfg = cfg.server.clone().map(|mut sc| {
            if let Some(f) = &cfg.feeds {
                sc.features = f.features(core.replayer());
            }
            sc
        });
        let server = match server_cfg {
            Some(sc) => match Server::start(sc, Arc::clone(&local)) {
                Ok(h) => Some(h),
                Err(e) => {
                    eprintln!("gc-app: local web server not started: {e}");
                    None
                }
            },
            None => None,
        };

        let slot: SidecarSlot = Arc::new(Mutex::new(None));
        let (phase, sidecar_cfg) = match &cfg.sidecar {
            SidecarMode::Disabled(why) => (SidecarPhase::Disabled(why.clone()), None),
            SidecarMode::Auto(c) => match (gc_bridge::locate_node(c), gc_bridge::locate_app_dir(c))
            {
                (Ok(_), Ok(_)) => (SidecarPhase::Starting, Some((**c).clone())),
                (Err(e), _) | (_, Err(e)) => (SidecarPhase::Disabled(e.to_string()), None),
            },
        };
        let remote = if sidecar_cfg.is_some() {
            Remote::new(
                Arc::new(BridgeTransport {
                    slot: Arc::clone(&slot),
                }),
                2,
            )
        } else {
            Remote::offline()
        };
        let main = Arc::clone(&waker.main);
        remote.set_repaint(move || main());

        // The overlay's group view gets its own client (one worker) whose
        // answers wake only the overlay, never the often-minimized main
        // window. Same bridge, same token; not the web port.
        let overlay_remote = if sidecar_cfg.is_some() {
            Remote::new(
                Arc::new(BridgeTransport {
                    slot: Arc::clone(&slot),
                }),
                1,
            )
        } else {
            Remote::offline()
        };
        let wake_overlay = Arc::clone(&waker.overlay);
        overlay_remote.set_repaint(move || wake_overlay());
        let overlay = SharedOverlay::with_remote(cfg.settings.overlay.opacity, overlay_remote);
        // Two workers: a slow signal post must not hold up the roster poll.
        let voice_remote = if sidecar_cfg.is_some() {
            Remote::new(
                Arc::new(BridgeTransport {
                    slot: Arc::clone(&slot),
                }),
                2,
            )
        } else {
            Remote::offline()
        };
        let inner = Arc::new(Inner {
            core: Mutex::new(Some(core)),
            server: Mutex::new(server),
            sidecar: slot,
            ingest: Mutex::new(None),
            snapshotter: Mutex::new(None),
            snap_max: Mutex::new(cfg.settings.snapshots.max_bytes()),
            data_dir: cfg.data_dir.clone(),
            start_with_windows: Mutex::new(cfg.settings.start_with_windows),
            pending_key: Mutex::new(None),
            stopping: AtomicBool::new(false),
            offline: AtomicBool::new(
                crate::settings::load_prefs(&cfg.data_dir).get("offlineMode")
                    == Some(&Value::Bool(true)),
            ),
            offline_sync: Mutex::new(()),
            me: Mutex::new(None),
            popups: AtomicBool::new(cfg.settings.notifications),
            focused: AtomicBool::new(false),
            fabric_links: Mutex::new(cfg.settings.fabric_links),
            sidecar_expected: AtomicBool::new(sidecar_cfg.is_some()),
            events: ev_tx,
            waker,
            writer: Writer::spawn(cfg.data_dir.clone()),
            overlay: overlay.clone(),
            started: Instant::now(),
            last_live_ms: AtomicU64::new(0),
            updater: Mutex::new(None),
            pending_install: Mutex::new(None),
            autolock: OnceLock::new(),
            autolock_minutes: Mutex::new(cfg.settings.identity_auto_lock_minutes),
        });
        start_autolock(&inner, cfg.settings.identity_auto_lock_minutes);
        apply_snapshots(&inner, &cfg.settings);
        start_updater(&inner, &cfg.data_dir, &cfg.settings);

        let rx = local.subscribe();
        let i = Arc::clone(&inner);
        let core_api = Arc::clone(&local);
        // Not joined: it notices shutdown within a second on its own.
        spawn("gc-app-bus", move || bus_loop(&i, rx, core_api.as_ref()))?;
        if let Some(c) = sidecar_cfg {
            let i = Arc::clone(&inner);
            // Not joined: `Sidecar::start` may block for its start timeout.
            // If the app exits first the sidecar sees stdin close and stops.
            spawn("gc-app-sidecar", move || sidecar_loop(&i, c, stop_rx))?;
        }
        let i = Arc::clone(&inner);
        // Not joined: it notices shutdown within a second on its own.
        spawn("gc-app-watch", move || watch_loop(&i))?;
        let i = Arc::clone(&inner);
        let l = Arc::clone(&local);
        let host_thread = spawn("gc-app-host", move || host_loop(&i, &l, host_rx))?;

        Ok((
            Runtime {
                inner,
                stop_tx,
                host_tx: host_tx.clone(),
                host_thread: Some(host_thread),
            },
            Started {
                local,
                remote,
                events: ev_rx,
                host: host_tx,
                sidecar: phase,
                overlay,
                voice_remote,
            },
        ))
    }

    /// The local web server's base URL, if it started.
    pub fn server_url(&self) -> Option<String> {
        lock(&self.inner.server).as_ref().map(|s| s.base_url())
    }

    /// The update installer the user asked for ("Restart to install"),
    /// verified and waiting to be started once the app has stopped.
    pub fn take_pending_install(&self) -> Option<PathBuf> {
        lock(&self.inner.pending_install).take()
    }

    /// Stop everything in order: updater, snapshotter, overlay, server,
    /// sidecar, core. Returns when done; the caller bounds the wait.
    pub fn shutdown(mut self) {
        let inner = &self.inner;
        inner.stopping.store(true, Ordering::Release);
        // Not joined: an in-flight download stops at its next chunk.
        lock(&inner.updater).take();
        let _ = self.stop_tx.send(());
        // The host thread saves what the shell queued before this, then ends.
        let _ = self.host_tx.send(HostCmd::Stop);
        if let Some(t) = self.host_thread.take() {
            let _ = t.join();
        }
        lock(&inner.snapshotter).take();
        inner.overlay.lock().visible = false;
        inner.writer.flush(Duration::from_millis(500));
        if let Some(s) = lock(&inner.server).take() {
            s.shutdown();
        }
        lock(&inner.ingest).take();
        if let Some(sc) = lock(&inner.sidecar).take() {
            // If an unlock is in flight its thread holds the last reference
            // and stops the sidecar when it drops it.
            if let Ok(sc) = Arc::try_unwrap(sc) {
                let _ = sc.stop();
            }
        }
        lock(&inner.pending_key).take();
        if let Some(c) = lock(&inner.core).take() {
            c.shutdown();
        }
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(name.into()).spawn(f)
}

/// Most bus messages handled per wake-up of the UI.
const BUS_BATCH: usize = 512;

/// The signed-in player's handle: the newest login the core's monitor has
/// seen (it reads the current Game.log from its start, so this is known
/// even when the login line came before the overlay was shown).
fn session_player(local: &dyn LocalApi) -> Option<String> {
    let v = local.collection("logins")?.ok()?;
    v["data"]
        .as_array()?
        .last()?
        .get("name")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn bus_loop(inner: &Inner, rx: Receiver<BusMessage>, local: &dyn LocalApi) {
    loop {
        // A timeout only so shutdown is noticed while the bus is quiet.
        let first = match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => {
                if inner.stopping() {
                    return;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if inner.stopping() {
            return;
        }
        // Take the rest of a burst too, then wake each window once.
        let mut overlay_dirty = false;
        let mut sent = false;
        let ingest = lock(&inner.ingest).clone();
        for msg in std::iter::once(first).chain(rx.try_iter().take(BUS_BATCH - 1)) {
            if matches!(msg, BusMessage::LiveEvent(_)) {
                inner.mark_live();
            }
            if let Some(h) = &ingest {
                match &msg {
                    BusMessage::LiveEvent(p) => h.push_line(p.raw.clone()),
                    // The log rotated or reappeared: a new game session.
                    BusMessage::LogStatus { open: true, .. } => h.session_restart(),
                    _ => {}
                }
            }
            // A kill of the player is a death on the overlay; the login line
            // may predate the overlay, so ask the core who is playing.
            if matches!(&msg, BusMessage::LiveEvent(p) if p.kind == "kill") {
                if let Some(h) = session_player(local) {
                    inner.overlay.lock().model.set_player(Some(&h));
                }
            }
            overlay_dirty |= inner.overlay.apply(&msg);
            sent |= inner.events.send(AppEvent::Bus(msg)).is_ok();
        }
        if overlay_dirty {
            (inner.waker.overlay)();
        }
        if sent {
            (inner.waker.main)();
        }
    }
}

/// Turns health-check results into the changes the window is told about:
/// "up" on the first answer after "down", "down" only after
/// [`HEALTH_MISSES_BEFORE_DOWN`] misses in a row.
#[derive(Debug, Default)]
pub(crate) struct HealthTracker {
    /// What the window was last told (`false` before the first answer).
    reported_up: bool,
    misses: u32,
}

impl HealthTracker {
    /// The change to report for one check result, if any.
    pub(crate) fn observe(&mut self, ok: bool) -> Option<bool> {
        if ok {
            self.misses = 0;
            if self.reported_up {
                return None;
            }
            self.reported_up = true;
            return Some(true);
        }
        self.misses = self.misses.saturating_add(1);
        if self.reported_up && self.misses >= HEALTH_MISSES_BEFORE_DOWN {
            self.reported_up = false;
            return Some(false);
        }
        None
    }

    /// gc-bridge reported the sidecar not running; the shell already
    /// treats that as down, so the next good answer is reported as "up".
    pub(crate) fn exited(&mut self) {
        self.reported_up = false;
    }
}

/// Make the sidecar's Offline Mode match the player's switch. It stops the
/// Fabric peer, Discord and voice there, and is saved, so a restarted
/// sidecar starts that way. Blocks (HTTP).
fn sync_offline(inner: &Inner, sc: &Sidecar) -> Result<(), String> {
    let _one = lock(&inner.offline_sync);
    let want = inner.offline.load(Ordering::Acquire);
    let client = sc.client();
    let is = |body: &[u8]| {
        serde_json::from_slice::<Value>(body)
            .is_ok_and(|v| v["runtime"]["offlineMode"].as_bool() == Some(true))
    };
    match client.raw("GET", "/settings", None) {
        Ok((200, b)) if is(&b) == want => return Ok(()),
        Ok(_) => {}
        Err(e) => return Err(e.to_string()),
    }
    let body = json!({ "value": want }).to_string();
    match client.raw("PUT", "/settings/offlineMode", Some(body.as_bytes())) {
        Ok((200, b)) if is(&b) == want => Ok(()),
        Ok((status, _)) => Err(format!("the sidecar answered {status}")),
        Err(e) => Err(e.to_string()),
    }
}

/// [`sync_offline`] with a warning when it fails.
fn apply_offline(inner: &Inner, sc: &Sidecar) {
    if let Err(e) = sync_offline(inner, sc) {
        inner.toast(Toast::error(if inner.offline.load(Ordering::Acquire) {
            format!("Offline Mode is not in effect: networking may still be running ({e})")
        } else {
            format!("Offline Mode could not be switched off ({e})")
        }));
    }
}

/// Tell a sidecar that starts mid-game who is playing, in which ship and
/// where. The ingest handle must be set first: a line logged meanwhile is
/// then in this read or follows it.
fn send_context(inner: &Inner) {
    let replayer = lock(&inner.core).as_ref().map(Core::replayer);
    let ingest = lock(&inner.ingest).clone();
    if let (Some(r), Some(h)) = (replayer, ingest) {
        h.push_lines(r.session_context());
    }
}

/// The folder the sidecar keeps its files in, inside its data folder
/// (`STORE_NAME` in `functions/storePaths.js`).
const SIDECAR_STORE: &str = "gooncitizen";

/// Give the sidecar the saved history before it starts: it reads no logs,
/// so what it shares would else begin with this launch.
fn hand_over_history(inner: &Inner, cfg: &mut SidecarConfig) {
    let Some(r) = lock(&inner.core).as_ref().map(Core::replayer) else {
        return;
    };
    match r.write_history(&cfg.data_dir.join(SIDECAR_STORE).join("history.json")) {
        Ok(true) => cfg
            .extra_env
            .push(("SC_SIDECAR_HISTORY".into(), "1".into())),
        Ok(false) => {}
        Err(e) => eprintln!("gc-app: history for the sidecar not written: {e}"),
    }
}

fn sidecar_loop(inner: &Arc<Inner>, mut cfg: SidecarConfig, stop: Receiver<()>) {
    hand_over_history(inner, &mut cfg);
    // Shared with the status callback; events are sent while it is held so
    // the window sees them in the order the tracker decided them.
    let health = Arc::new(Mutex::new(HealthTracker::default()));
    let status = {
        let i = Arc::clone(inner);
        let health = Arc::clone(&health);
        move |m: BusMessage| {
            if i.overlay.apply(&m) {
                (i.waker.overlay)();
            }
            let mut h = lock(&health);
            if matches!(m, BusMessage::SidecarStatus { running: false, .. }) {
                h.exited();
            }
            i.send(AppEvent::Bus(m));
        }
    };
    let sc = match Sidecar::start(cfg, status) {
        Ok(sc) => Arc::new(sc),
        Err(e) => {
            inner.sidecar_expected.store(false, Ordering::Release);
            inner.send(AppEvent::Sidecar(SidecarPhase::Down(e.to_string())));
            if lock(&inner.pending_key).take().is_some() {
                inner.send(AppEvent::UnlockFailed(
                    "the Fabric sidecar did not start".into(),
                ));
            }
            return;
        }
    };
    if inner.stopping() {
        drop(sc);
        return;
    }
    let mut url = sc.base_url();
    let live = gc_server::LivePort::new(sc.live_port());
    set_server_sidecar(inner, &url, sc.token(), &live);
    apply_offline(inner, &sc);
    *lock(&inner.ingest) = Some(sc.ingest());
    send_context(inner);
    *lock(&inner.sidecar) = Some(Arc::clone(&sc));
    drop(sc);
    inner.send(AppEvent::Sidecar(SidecarPhase::Running));
    {
        let mut h = lock(&health);
        if let Some(ok) = h.observe(true) {
            inner.send(AppEvent::Health(ok));
        }
    }
    if let Some((key, nickname)) = lock(&inner.pending_key).take() {
        unlock_now(inner, key, nickname);
    }
    let mut last = Instant::now();
    loop {
        match stop.recv_timeout(HEALTH_EVERY.saturating_sub(last.elapsed())) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if inner.stopping() {
            return;
        }
        last = Instant::now();
        let Some(sc) = inner.sidecar() else { return };
        let client = sc.client();
        let now_url = sc.base_url();
        let token = sc.token().to_string();
        drop(sc);
        let ok = client.health().map(|h| h.ok).unwrap_or(false);
        {
            let mut h = lock(&health);
            if let Some(change) = h.observe(ok) {
                inner.send(AppEvent::Health(change));
            }
        }
        if ok && now_url != url {
            // A new sidecar process: it knows nothing of this session.
            url = now_url;
            send_context(inner);
            set_server_sidecar(inner, &url, &token, &live);
        }
    }
}

/// `live` makes the proxy follow the sidecar's current port per request and
/// send nothing while none is listening (review finding 3).
fn set_server_sidecar(inner: &Inner, url: &str, token: &str, live: &gc_server::LivePort) {
    if let Some(s) = lock(&inner.server).as_ref() {
        let _ = s.set_sidecar(Some(gc_server::SidecarConfig {
            base_url: url.to_string(),
            token: Some(token.to_string()),
            live_port: Some(live.clone()),
        }));
    }
}

/// Hand the key to the sidecar; on a background thread (HTTP).
fn unlock_now(inner: &Arc<Inner>, key: IdentityKey, nickname: Option<String>) {
    let Some(sc) = inner.sidecar() else {
        if inner.sidecar_expected.load(Ordering::Acquire) {
            *lock(&inner.pending_key) = Some((key, nickname));
            inner.send(AppEvent::UnlockPending);
        } else {
            drop(key);
            inner.send(AppEvent::UnlockFailed(
                "the Fabric sidecar is not running".into(),
            ));
        }
        return;
    };
    // Unlocking starts the peer network: never do that against the switch.
    if inner.offline.load(Ordering::Acquire) {
        if let Err(e) = sync_offline(inner, &sc) {
            drop(key);
            inner.send(AppEvent::UnlockFailed(format!(
                "Offline Mode could not be applied, so the identity stays locked ({e})"
            )));
            return;
        }
    }
    match sc.unlock(key) {
        Ok(pubkey) => inner.send(AppEvent::Unlocked { pubkey, nickname }),
        Err(e) => inner.send(AppEvent::UnlockFailed(e.to_string())),
    }
}

/// Pop-ups for what other players send, and `fabric:` links left by a second
/// copy of the app. A thread of its own so both work while the window is
/// hidden to the tray, when no screen polls.
fn watch_loop(inner: &Arc<Inner>) {
    let mut state = (String::new(), Alerts::default());
    let mut next = Instant::now();
    while !inner.stopping() {
        for l in links::take(&inner.data_dir) {
            inner.send(AppEvent::Link(l));
        }
        if Instant::now() >= next {
            next = Instant::now() + alerts::EVERY;
            look_for_alerts(inner, &mut state);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// One look; the state belongs to the identity it was made for.
fn look_for_alerts(inner: &Arc<Inner>, state: &mut (String, Alerts)) {
    if inner.offline.load(Ordering::Acquire) || !inner.popups.load(Ordering::Acquire) {
        // What arrives meanwhile is not announced later.
        state.1 = Alerts::default();
        return;
    }
    let (Some(me), Some(sc)) = (lock(&inner.me).clone(), inner.sidecar()) else {
        return;
    };
    if state.0 != me {
        *state = (me.clone(), Alerts::default());
    }
    let client = sc.client();
    drop(sc);
    let get = |path: &str| match client.raw("GET", path, None) {
        Ok((200, b)) => serde_json::from_slice::<Value>(&b).ok(),
        _ => None,
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    let focused = inner.focused.load(Ordering::Acquire);
    for a in state.1.look(&get, &me, focused, now_ms) {
        // Locked or switched off while asking.
        if inner.stopping() || lock(&inner.me).as_deref() != Some(me.as_str()) {
            return;
        }
        let i = Arc::clone(inner);
        let _ = spawn("gc-app-notify", move || {
            if notify(&a.title, &a.body) {
                i.send(AppEvent::Open(a.route));
            }
        });
    }
}

fn host_loop(inner: &Arc<Inner>, local: &Arc<dyn LocalApi>, rx: Receiver<HostCmd>) {
    while let Ok(cmd) = rx.recv() {
        let saving = matches!(cmd, HostCmd::SavePrefs(_) | HostCmd::SaveSettings(_));
        if matches!(cmd, HostCmd::Stop) {
            return;
        }
        if inner.stopping() && !saving {
            continue;
        }
        match cmd {
            HostCmd::Stop => return,
            HostCmd::SavePrefs(map) => inner.writer.save_prefs(map),
            HostCmd::SaveSettings(s) if inner.stopping() => inner.writer.save_settings(&s),
            HostCmd::SaveSettings(s) => {
                inner.writer.save_settings(&s);
                {
                    let mut m = lock(&inner.autolock_minutes);
                    if *m != s.identity_auto_lock_minutes {
                        *m = s.identity_auto_lock_minutes;
                        if let Some(a) = inner.autolock.get() {
                            a.set_idle(autolock::idle_for(*m));
                        }
                    }
                }
                apply_snapshots(inner, &s);
                inner.popups.store(s.notifications, Ordering::Release);
                {
                    let mut f = lock(&inner.fabric_links);
                    if *f != s.fabric_links {
                        *f = s.fabric_links;
                        links::set_handler(s.fabric_links);
                    }
                }
                inner.overlay.lock().opacity = s.overlay.opacity;
                let mut sw = lock(&inner.start_with_windows);
                if *sw != s.start_with_windows {
                    *sw = s.start_with_windows;
                    set_start_with_windows(s.start_with_windows);
                }
                if let Some(u) = lock(&inner.updater).as_ref() {
                    u.configure(s.updates.enabled, s.updates.feed_url.clone());
                }
            }
            HostCmd::CheckForUpdates => {
                if let Some(u) = lock(&inner.updater).as_ref() {
                    u.check_now();
                }
            }
            HostCmd::InstallUpdate => {
                let i = Arc::clone(inner);
                // Re-hashing the MSI takes a moment: off the host thread.
                let _ = spawn("gc-app-install", move || arm_install(&i));
            }
            HostCmd::Pick { id, kind } => {
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-pick", move || {
                    let paths = pick(kind);
                    i.send(AppEvent::Picked { id, paths });
                });
            }
            HostCmd::Unlock {
                mut xprv,
                account,
                network,
                nickname,
            } => {
                // Move the text out without copying it; `xprv` is wiped.
                let key = IdentityKey::new(std::mem::take(&mut *xprv))
                    .with_account(account)
                    .with_network(network);
                drop(xprv);
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-unlock", move || unlock_now(&i, key, nickname));
            }
            HostCmd::Lock => {
                lock(&inner.pending_key).take();
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-lock", move || lock_identity(&i));
            }
            HostCmd::Activity => {
                if let Some(a) = inner.autolock.get() {
                    a.activity();
                }
            }
            HostCmd::ReloadSidecarSettings => {
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-settings", move || {
                    let Some(sc) = i.sidecar() else { return };
                    let client = sc.client();
                    drop(sc);
                    if let Ok((200, body)) = client.raw("GET", "/settings", None) {
                        if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                            i.send(AppEvent::SidecarSettings(v));
                        }
                    }
                });
            }
            HostCmd::SetOffline(on) => {
                inner.offline.store(on, Ordering::Release);
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-offline", move || {
                    // Not up yet: applied when it starts.
                    if let Some(sc) = i.sidecar() {
                        apply_offline(&i, &sc);
                    }
                });
            }
            HostCmd::Snapshot => snapshot_now(inner),
            HostCmd::Notify { title, body } => {
                let _ = spawn("gc-app-notify", move || {
                    notify(&title, &body);
                });
            }
            HostCmd::Focused(on) => inner.focused.store(on, Ordering::Release),
            HostCmd::CorpusImport { dirs, files } => {
                corpus(inner, local, true, dirs, files);
            }
            HostCmd::CorpusRemove { dirs, files } => {
                corpus(inner, local, false, dirs, files);
            }
            HostCmd::DeleteSnapshots => delete_snapshots(inner),
            HostCmd::Replay(name) => {
                let started = lock(&inner.core).as_ref().is_some_and(|c| c.replay(&name));
                if !started {
                    inner.toast(Toast::info("Already re-reading the logs"));
                }
            }
        }
    }
}

/// Lock the identity: forget a key still waiting for the sidecar, lock the
/// sidecar (gc-bridge also forgets the key it kept for restarts), and tell
/// the window, which then asks for the password again. Blocks (HTTP).
fn lock_identity(inner: &Inner) {
    lock(&inner.pending_key).take();
    if let Some(sc) = inner.sidecar() {
        if let Err(e) = sc.lock() {
            inner.toast(Toast::error(format!("Lock failed: {e}")));
        }
    }
    inner.send(AppEvent::Locked);
}

/// Start the auto-lock thread; it locks through [`lock_identity`]. Holds
/// the runtime weakly, so it never keeps it alive.
fn start_autolock(inner: &Arc<Inner>, minutes: u32) {
    let weak: Weak<Inner> = Arc::downgrade(inner);
    let timer = AutoLockTimer::spawn(autolock::idle_for(minutes), move || {
        let Some(i) = weak.upgrade() else { return };
        if i.stopping() {
            return;
        }
        let m = *lock(&i.autolock_minutes);
        lock_identity(&i);
        i.toast(Toast::info(format!(
            "Identity locked after {} without activity",
            autolock::label(m)
        )));
    });
    match timer {
        Ok(t) => {
            let _ = inner.autolock.set(t);
        }
        Err(e) => eprintln!("gc-app: identity auto-lock not started: {e}"),
    }
}

/// Start the updater thread (it idles until a check is due). Its
/// callbacks hold the runtime weakly, so they never keep it alive.
fn start_updater(inner: &Arc<Inner>, data_dir: &Path, s: &AppSettings) {
    let current = gc_update::parse_version(env!("CARGO_PKG_VERSION"))
        .unwrap_or_else(|| gc_update::Version::new(0, 0, 0));
    let cfg = gc_update::UpdaterConfig::new(
        data_dir.join(gc_update::UPDATES_DIR),
        current,
        s.updates.enabled,
        s.updates.feed_url.clone(),
    );
    let busy_ref: Weak<Inner> = Arc::downgrade(inner);
    let status_ref: Weak<Inner> = Arc::downgrade(inner);
    let started = gc_update::Updater::spawn(
        cfg,
        Box::new(move || busy_ref.upgrade().is_some_and(|i| i.game_active())),
        Box::new(move |st| {
            if let Some(i) = status_ref.upgrade() {
                i.send(AppEvent::Update(st));
            }
        }),
    );
    match started {
        Ok(u) => *lock(&inner.updater) = Some(u),
        Err(e) => eprintln!("gc-app: updater not started: {e}"),
    }
}

/// The user clicked "Restart to install": verify the waiting MSI again,
/// keep its path for `main`, and let the shell close the window.
fn arm_install(inner: &Arc<Inner>) {
    let prepared = match lock(&inner.updater).as_ref() {
        Some(u) => u.prepare_install(),
        None => Err(gc_update::UpdateError::Failed(
            "the updater is not running".into(),
        )),
    };
    let fail = |msg: String| {
        inner.toast(Toast::error(format!("Update not installed: {msg}")));
    };
    match prepared {
        Ok(_) if !cfg!(windows) => {
            let msg = "installing updates works on Windows only".to_string();
            fail(msg.clone());
            inner.send(AppEvent::Update(gc_update::Status::Failed(msg)));
        }
        Ok(msi) => {
            *lock(&inner.pending_install) = Some(msi);
            inner.send(AppEvent::UpdateInstalling);
        }
        Err(e) => {
            fail(e.to_string());
            let st = match e {
                gc_update::UpdateError::Refused(r) => gc_update::Status::Refused(r.to_string()),
                gc_update::UpdateError::Failed(m) => gc_update::Status::Failed(m),
            };
            inner.send(AppEvent::Update(st));
        }
    }
}

fn corpus(
    inner: &Arc<Inner>,
    local: &Arc<dyn LocalApi>,
    import: bool,
    dirs: Vec<String>,
    files: Vec<String>,
) {
    let i = Arc::clone(inner);
    let l = Arc::clone(local);
    let _ = spawn("gc-app-corpus", move || {
        let body = json!({"dirs": dirs, "files": files});
        let r = if import {
            l.corpus_import(&body)
        } else {
            l.corpus_remove(&body)
        };
        match r {
            Ok(_) if import => i.toast(Toast::ok("Archive imported")),
            Ok(_) => i.toast(Toast::info("Archive removed")),
            Err(e) => {
                let msg = e.body["error"].as_str().unwrap_or("failed").to_string();
                i.toast(Toast::error(format!("Archive update failed: {msg}")));
            }
        }
    });
}

/// Open the snapshot store and worker if needed; false when it cannot.
fn ensure_snapshotter(inner: &Inner, g: &mut Option<Snapshotter>) -> bool {
    if g.is_none() {
        let dir = AppSettings::snapshots_dir(&inner.data_dir);
        let max = *lock(&inner.snap_max);
        match Snapshotter::spawn(dir, max, CaptureOptions::default()) {
            Ok(s) => *g = Some(s),
            Err(e) => {
                inner.toast(Toast::error(format!("Snapshots unavailable: {e}")));
                return false;
            }
        }
    }
    true
}

/// Start, stop or reschedule automatic snapshots.
fn apply_snapshots(inner: &Inner, s: &AppSettings) {
    let mut g = lock(&inner.snapshotter);
    {
        let mut max = lock(&inner.snap_max);
        if *max != s.snapshots.max_bytes() {
            // The disk cap is fixed when the store opens: reopen it.
            *max = s.snapshots.max_bytes();
            g.take();
        }
    }
    if s.snapshots.enabled {
        if ensure_snapshotter(inner, &mut g) {
            if let Some(sn) = g.as_ref() {
                sn.set_interval(Some(s.snapshots.interval()));
            }
        }
    } else if let Some(sn) = g.as_ref() {
        sn.set_interval(None);
    }
}

fn delete_snapshots(inner: &Arc<Inner>) {
    let store = {
        let mut g = lock(&inner.snapshotter);
        if !ensure_snapshotter(inner, &mut g) {
            return;
        }
        match g.as_ref() {
            Some(s) => Arc::clone(s.store()),
            None => return,
        }
    };
    let i = Arc::clone(inner);
    let _ = spawn("gc-app-snap-delete", move || match store.delete_all() {
        Ok(n) => i.toast(Toast::info(format!("Deleted {n} snapshots"))),
        Err(e) => i.toast(Toast::error(format!("Delete failed: {e}"))),
    });
}

fn snapshot_now(inner: &Arc<Inner>) {
    let rx = {
        let mut g = lock(&inner.snapshotter);
        if !ensure_snapshotter(inner, &mut g) {
            return;
        }
        match g.as_ref() {
            Some(s) => s.snap(),
            None => return,
        }
    };
    let i = Arc::clone(inner);
    let _ = spawn("gc-app-snap", move || match rx.recv() {
        Ok(Ok(e)) => i.toast(Toast::ok(format!("Snapshot saved ({} KB)", e.bytes / 1024))),
        Ok(Err(e)) => i.toast(Toast::error(format!("Snapshot failed: {e}"))),
        Err(_) => {}
    });
}

/// Native file or folder picker (blocks this helper thread only).
fn pick(kind: PickKind) -> Vec<String> {
    let dialog = rfd::FileDialog::new();
    let to_s = |p: PathBuf| p.to_string_lossy().to_string();
    match kind {
        PickKind::Folder => dialog.pick_folder().map(to_s).into_iter().collect(),
        PickKind::File => dialog.pick_file().map(to_s).into_iter().collect(),
        PickKind::LogFiles => dialog
            .add_filter("Game logs", &["log"])
            .pick_files()
            .unwrap_or_default()
            .into_iter()
            .map(to_s)
            .collect(),
    }
}

/// Desktop notification; failures (no notification service) are ignored.
/// On Windows it waits until the pop-up is gone and says whether it was
/// clicked (one opened later from the notification centre is not noticed).
#[cfg(windows)]
fn notify(title: &str, body: &str) -> bool {
    use notify_rust::NotificationResponse;
    let mut clicked = false;
    if let Ok(h) = notify_rust::Notification::new()
        .appname("GoonCitizen")
        .summary(title)
        .body(body)
        .show()
    {
        let _ = h.wait_for_response(|r: &NotificationResponse| {
            clicked = matches!(
                r,
                NotificationResponse::Default | NotificationResponse::Action(_)
            );
        });
    }
    clicked
}

#[cfg(target_os = "macos")]
fn notify(title: &str, body: &str) -> bool {
    let _ = notify_rust::Notification::new()
        .appname("GoonCitizen")
        .summary(title)
        .body(body)
        .show();
    false
}

#[cfg(not(any(windows, target_os = "macos")))]
fn notify(_title: &str, _body: &str) -> bool {
    false
}

/// Add or remove the per-user Run entry. Windows only; elsewhere a no-op.
#[cfg(windows)]
fn set_start_with_windows(on: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "GoonCitizen-rs";
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new("reg");
    if on {
        let value = format!("\"{}\"", exe.display());
        cmd.args(["add", KEY, "/v", NAME, "/t", "REG_SZ", "/d", &value, "/f"]);
    } else {
        cmd.args(["delete", KEY, "/v", NAME, "/f"]);
    }
    let _ = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(windows))]
fn set_start_with_windows(_on: bool) {}

#[cfg(test)]
mod tests {
    use super::{HealthTracker, HEALTH_MISSES_BEFORE_DOWN};

    /// Review finding 2: one or two slow health answers change nothing;
    /// the window hears "down" only after the misses in a row.
    #[test]
    fn health_down_only_after_misses_in_a_row() {
        assert_eq!(HEALTH_MISSES_BEFORE_DOWN, 3);
        let mut t = HealthTracker::default();
        assert_eq!(t.observe(true), Some(true), "first answer is reported");
        assert_eq!(t.observe(false), None, "one miss keeps the tabs");
        assert_eq!(t.observe(false), None, "two misses keep the tabs");
        assert_eq!(t.observe(true), None, "an answer resets the count");
        assert_eq!(t.observe(false), None);
        assert_eq!(t.observe(false), None);
        assert_eq!(t.observe(false), Some(false), "three misses: down");
        assert_eq!(t.observe(false), None, "reported once");
        assert_eq!(t.observe(true), Some(true), "back up");
        assert_eq!(t.observe(true), None);
    }

    /// A real exit reported by gc-bridge counts at once (the shell already
    /// hides the tabs then), so the next good answer must report "up".
    #[test]
    fn health_reports_up_after_a_reported_exit() {
        let mut t = HealthTracker::default();
        assert_eq!(t.observe(true), Some(true));
        t.exited();
        assert_eq!(t.observe(false), None, "already down, not repeated");
        assert_eq!(t.observe(true), Some(true));
    }
}
