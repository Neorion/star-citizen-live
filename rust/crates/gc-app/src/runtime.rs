//! The services behind the shell: gc-core, gc-server, the gc-bridge sidecar,
//! snapshots, and the threads that connect them to the UI.
//!
//! Threads (none on the UI thread):
//! - `gc-app-bus`: core bus -> overlay model, sidecar ingest, UI events.
//! - `gc-app-sidecar`: starts the sidecar (can take seconds), then
//!   health-checks it every [`HEALTH_EVERY`] and reports only changes.
//! - `gc-app-host`: carries out the shell's [`HostCmd`]s; anything that may
//!   block (HTTP, dialogs, notifications) gets its own short thread.
//!
//! Shutdown order: snapshotter, overlay, server, sidecar, core.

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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Least time between two sidecar health checks.
pub const HEALTH_EVERY: Duration = Duration::from_secs(5);
/// How long the sidecar gets to stop before it is killed.
pub const SIDECAR_STOP: Duration = Duration::from_millis(1500);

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

impl RuntimeConfig {
    /// The app's configuration for `data_dir` and the saved settings.
    pub fn for_app(data_dir: &Path, settings: &AppSettings) -> RuntimeConfig {
        let core = CoreConfig {
            data_dir: data_dir.join("engine"),
            log_path: settings.log_path.as_ref().map(PathBuf::from),
            corpus_dirs: settings.corpus_dirs.iter().map(PathBuf::from).collect(),
            corpus_files: settings.corpus_files.iter().map(PathBuf::from).collect(),
            utc_offset_minutes: None,
            backfill: true,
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
    /// A sidecar is starting or running (an unlock can wait for it).
    sidecar_expected: AtomicBool,
    events: Sender<AppEvent>,
    waker: Waker,
    writer: Writer,
    overlay: SharedOverlay,
}

impl Inner {
    fn send(&self, ev: AppEvent) {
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
        let core = match cfg.tuning.clone() {
            Some(t) => Core::start_with(cfg.core.clone(), t)?,
            None => Core::start(cfg.core.clone())?,
        };
        let local = core.api();
        let (ev_tx, ev_rx) = mpsc::channel();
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

        let overlay = SharedOverlay::new(cfg.settings.overlay.opacity);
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
            sidecar_expected: AtomicBool::new(sidecar_cfg.is_some()),
            events: ev_tx,
            waker,
            writer: Writer::spawn(cfg.data_dir.clone()),
            overlay: overlay.clone(),
        });
        apply_snapshots(&inner, &cfg.settings);

        let rx = local.subscribe();
        let i = Arc::clone(&inner);
        // Not joined: it notices shutdown within a second on its own.
        spawn("gc-app-bus", move || bus_loop(&i, rx))?;
        if let Some(c) = sidecar_cfg {
            let i = Arc::clone(&inner);
            // Not joined: `Sidecar::start` may block for its start timeout.
            // If the app exits first the sidecar sees stdin close and stops.
            spawn("gc-app-sidecar", move || sidecar_loop(&i, c, stop_rx))?;
        }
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
            },
        ))
    }

    /// The local web server's base URL, if it started.
    pub fn server_url(&self) -> Option<String> {
        lock(&self.inner.server).as_ref().map(|s| s.base_url())
    }

    /// Stop everything in order: snapshotter, overlay, server, sidecar,
    /// core. Returns when done; the caller bounds the wait.
    pub fn shutdown(mut self) {
        let inner = &self.inner;
        inner.stopping.store(true, Ordering::Release);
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

fn bus_loop(inner: &Inner, rx: Receiver<BusMessage>) {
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
            if let Some(h) = &ingest {
                match &msg {
                    BusMessage::LiveEvent(p) => h.push_line(p.raw.clone()),
                    // The log rotated or reappeared: a new game session.
                    BusMessage::LogStatus { open: true, .. } => h.session_restart(),
                    _ => {}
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

fn sidecar_loop(inner: &Arc<Inner>, cfg: SidecarConfig, stop: Receiver<()>) {
    let status = {
        let i = Arc::clone(inner);
        move |m: BusMessage| {
            if i.overlay.apply(&m) {
                (i.waker.overlay)();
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
    set_server_sidecar(inner, &url, sc.token());
    *lock(&inner.ingest) = Some(sc.ingest());
    *lock(&inner.sidecar) = Some(Arc::clone(&sc));
    drop(sc);
    inner.send(AppEvent::Sidecar(SidecarPhase::Running));
    inner.send(AppEvent::Health(true));
    if let Some((key, nickname)) = lock(&inner.pending_key).take() {
        unlock_now(inner, key, nickname);
    }
    let mut healthy = true;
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
        if ok != healthy {
            healthy = ok;
            inner.send(AppEvent::Health(ok));
        }
        if ok && now_url != url {
            url = now_url;
            set_server_sidecar(inner, &url, &token);
        }
    }
}

fn set_server_sidecar(inner: &Inner, url: &str, token: &str) {
    if let Some(s) = lock(&inner.server).as_ref() {
        let _ = s.set_sidecar(Some(gc_server::SidecarConfig {
            base_url: url.to_string(),
            token: Some(token.to_string()),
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
    match sc.unlock(key) {
        Ok(pubkey) => inner.send(AppEvent::Unlocked { pubkey, nickname }),
        Err(e) => inner.send(AppEvent::UnlockFailed(e.to_string())),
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
                apply_snapshots(inner, &s);
                inner.overlay.lock().opacity = s.overlay.opacity;
                let mut sw = lock(&inner.start_with_windows);
                if *sw != s.start_with_windows {
                    *sw = s.start_with_windows;
                    set_start_with_windows(s.start_with_windows);
                }
            }
            HostCmd::Pick { id, kind } => {
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-pick", move || {
                    let paths = pick(kind);
                    i.send(AppEvent::Picked { id, paths });
                });
            }
            HostCmd::Unlock { mut xprv, nickname } => {
                // Move the text out without copying it; `xprv` is wiped.
                let key = IdentityKey::new(std::mem::take(&mut *xprv));
                drop(xprv);
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-unlock", move || unlock_now(&i, key, nickname));
            }
            HostCmd::Lock => {
                lock(&inner.pending_key).take();
                let i = Arc::clone(inner);
                let _ = spawn("gc-app-lock", move || {
                    if let Some(sc) = i.sidecar() {
                        if let Err(e) = sc.lock() {
                            i.toast(Toast::error(format!("Lock failed: {e}")));
                        }
                    }
                    i.send(AppEvent::Locked);
                });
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
            HostCmd::Snapshot => snapshot_now(inner),
            HostCmd::Notify { title, body } => {
                let _ = spawn("gc-app-notify", move || notify(&title, &body));
            }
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
#[cfg(any(windows, target_os = "macos"))]
fn notify(title: &str, body: &str) {
    let _ = notify_rust::Notification::new()
        .appname("GoonCitizen")
        .summary(title)
        .body(body)
        .show();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn notify(_title: &str, _body: &str) {}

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
