//! The supervisor: starts the sidecar, waits for health, restarts it with
//! backoff when it crashes or stops answering, and stops it cleanly.

use crate::client::{Health, ReportedPort, SidecarClient};
use crate::config::SidecarConfig;
use crate::error::{BridgeError, Result};
use crate::ingest::{self, IngestHandle, IngestMsg};
use crate::process::{self, Spawned};
use crate::secret::{IdentityKey, SidecarToken};
use gc_model::BusMessage;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Receives every [`BusMessage::SidecarStatus`] the bridge emits.
pub type StatusFn = Arc<dyn Fn(BusMessage) + Send + Sync>;

const POLL: Duration = Duration::from_millis(100);

/// State shared by the handle, the supervisor and the ingest thread.
pub(crate) struct Shared {
    token: SidecarToken,
    /// The port the current process reported on its stdout (see
    /// `process::listening_port`). Swapped for a fresh, empty one at each
    /// spawn, so requests never go to a port a dead process once held.
    port: Arc<Mutex<ReportedPort>>,
    pid: AtomicU32,
    healthy: AtomicBool,
    remembered: Mutex<Option<IdentityKey>>,
    last_health: Mutex<Option<Health>>,
    status: StatusFn,
}

impl Shared {
    pub(crate) fn client(&self) -> SidecarClient {
        SidecarClient::reported(self.current_port(), self.token.clone())
    }

    fn current_port(&self) -> ReportedPort {
        self.port.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn set_current_port(&self, port: ReportedPort) {
        *self.port.lock().unwrap_or_else(|p| p.into_inner()) = port;
    }

    pub(crate) fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::SeqCst)
    }

    fn emit(&self, running: bool, detail: impl Into<String>) {
        (self.status)(BusMessage::SidecarStatus {
            running,
            detail: Some(detail.into()),
        });
    }

    /// Emit a status line when identity or Fabric state changed.
    fn note_health(&self, h: Health) {
        let mut last = self.last_health.lock().unwrap_or_else(|p| p.into_inner());
        let changed = last.as_ref().is_none_or(|old| {
            (old.identity_locked, old.fabric_ready, old.fabric_connected)
                != (h.identity_locked, h.fabric_ready, h.fabric_connected)
        });
        if changed {
            self.emit(true, describe(&h));
        }
        *last = Some(h);
    }

    fn remembered_key(&self) -> Option<IdentityKey> {
        self.remembered
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

fn describe(h: &Health) -> String {
    format!(
        "ready; identity {}; fabric {} ({} connected)",
        if h.identity_locked {
            "locked"
        } else {
            "unlocked"
        },
        if h.fabric_ready { "up" } else { "down" },
        h.fabric_connected
    )
}

enum Control {
    Stop(Sender<()>),
}

/// A running, supervised sidecar. Dropping it stops the sidecar.
pub struct Sidecar {
    shared: Arc<Shared>,
    control: Sender<Control>,
    supervisor: Option<JoinHandle<()>>,
    ingest: IngestHandle,
    ingest_control: Sender<IngestMsg>,
    ingest_thread: Option<JoinHandle<()>>,
    stop_timeout: Duration,
}

impl Sidecar {
    /// Locate Node and the app tree, spawn the sidecar and block until it
    /// reports healthy (or `start_timeout` passes). From then on a
    /// background thread restarts it after a crash or a hang, with backoff,
    /// and re-sends the identity given to [`Sidecar::unlock`].
    ///
    /// `on_status` receives [`BusMessage::SidecarStatus`] from any thread.
    pub fn start(
        config: SidecarConfig,
        on_status: impl Fn(BusMessage) + Send + Sync + 'static,
    ) -> Result<Sidecar> {
        let node = process::locate_node(&config)?;
        let app_dir = process::locate_app_dir(&config)?;
        let shared = Arc::new(Shared {
            token: SidecarToken::generate()?,
            port: Arc::default(),
            pid: AtomicU32::new(0),
            healthy: AtomicBool::new(false),
            remembered: Mutex::new(None),
            last_health: Mutex::new(None),
            status: Arc::new(on_status),
        });
        let (control, control_rx) = mpsc::channel();
        let mut sup = Supervisor {
            shared: shared.clone(),
            control: control_rx,
            config,
            node,
            app_dir,
        };
        let running = match sup.launch() {
            Ok(r) => r,
            Err(Launch::Failed(e)) => {
                shared.emit(false, format!("failed to start: {e}"));
                return Err(e);
            }
            Err(Launch::Stopped(_)) => return Err(BridgeError::Stopped),
        };
        let (ingest, ingest_control, ingest_thread) = ingest::spawn(
            shared.clone(),
            sup.config.ingest_interval,
            sup.config.ingest_queue_cap,
        )
        .map_err(BridgeError::Spawn)?;
        let stop_timeout = sup.config.stop_timeout;
        let supervisor = thread::Builder::new()
            .name("gc-bridge-supervisor".into())
            .spawn(move || sup.run(running))
            .map_err(BridgeError::Spawn)?;
        Ok(Sidecar {
            shared,
            control,
            supervisor: Some(supervisor),
            ingest,
            ingest_control,
            ingest_thread: Some(ingest_thread),
            stop_timeout,
        })
    }

    /// A client for the current sidecar process (port and token).
    pub fn client(&self) -> SidecarClient {
        self.shared.client()
    }

    /// `http://127.0.0.1:<port>` for gc-server's proxy. Read it per use:
    /// every restart gets a new port. Port 0 while no process is listening.
    pub fn base_url(&self) -> String {
        self.shared.client().base_url()
    }

    /// The port of the process running now, read at each call: `None`
    /// before a process reported one and from the moment it is gone (exit,
    /// hang, stop). Give it to gc-server (`SidecarConfig::live_port`) so the
    /// proxy never sends the token to a port the sidecar no longer holds.
    /// Holds no token or key.
    pub fn live_port(&self) -> impl Fn() -> Option<u16> + Send + Sync + 'static {
        let port = Arc::clone(&self.shared.port);
        move || port.lock().unwrap_or_else(|p| p.into_inner()).get()
    }

    /// The per-launch token gc-server must send as `X-Sidecar-Token`.
    /// Stable for the life of this `Sidecar`, restarts included.
    pub fn token(&self) -> &str {
        self.shared.token.as_str()
    }

    /// True while the current process is up and answered its last health check.
    pub fn is_running(&self) -> bool {
        self.shared.is_healthy()
    }

    /// OS process id of the current sidecar process, if one is running.
    pub fn pid(&self) -> Option<u32> {
        match self.shared.pid.load(Ordering::SeqCst) {
            0 => None,
            p => Some(p),
        }
    }

    /// `GET …/sidecar/health` on the current process.
    pub fn health(&self) -> Result<Health> {
        self.shared.client().health()
    }

    /// Unlock the sidecar's identity and keep the key (zeroized on drop) so
    /// it is re-sent after a restart. Returns the identity's public key.
    pub fn unlock(&self, key: IdentityKey) -> Result<String> {
        let pubkey = self.shared.client().unlock(&key)?;
        *self
            .shared
            .remembered
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(key);
        Ok(pubkey)
    }

    /// Lock the sidecar's identity and forget (zeroize) the kept key.
    pub fn lock(&self) -> Result<()> {
        self.shared
            .remembered
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        self.shared.client().lock()
    }

    /// A handle that batches raw `Game.log` lines to the sidecar.
    pub fn ingest(&self) -> IngestHandle {
        self.ingest.clone()
    }

    /// Flush queued lines, ask the sidecar to shut down, wait up to
    /// `stop_timeout`, then kill it.
    pub fn stop(mut self) -> Result<()> {
        self.stop_inner();
        Ok(())
    }

    fn stop_inner(&mut self) {
        if let Some(t) = self.ingest_thread.take() {
            let _ = self.ingest_control.send(IngestMsg::Stop);
            let _ = t.join();
        }
        if let Some(sup) = self.supervisor.take() {
            let (tx, rx) = mpsc::channel();
            if self.control.send(Control::Stop(tx)).is_ok() {
                // The supervisor answers once the process is gone.
                let _ = rx.recv_timeout(self.stop_timeout + Duration::from_secs(5));
            }
            let _ = sup.join();
        }
        self.shared
            .remembered
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

struct Running {
    spawned: Spawned,
    started: Instant,
}

enum Launch {
    Failed(BridgeError),
    Stopped(Option<Sender<()>>),
}

enum Ended {
    Stop(Option<Sender<()>>),
    Exited(ExitStatus),
    Hung,
}

struct Supervisor {
    shared: Arc<Shared>,
    control: Receiver<Control>,
    config: SidecarConfig,
    node: PathBuf,
    app_dir: PathBuf,
}

impl Supervisor {
    /// Spawn one process and wait until it reports healthy.
    fn launch(&mut self) -> std::result::Result<Running, Launch> {
        self.shared.healthy.store(false, Ordering::SeqCst);
        self.shared.emit(false, "starting");
        self.shared.current_port().clear();
        // `PORT=0` unless configured: the sidecar binds an ephemeral port
        // and prints it. Nothing is sent (no health check, so no token)
        // until that line arrives on the child's own stdout, so a program
        // that answers on a guessed or reused port never gets the token or
        // the key (review finding 3).
        let cmd = process::command(
            &self.config,
            &self.node,
            &self.app_dir,
            self.config.port,
            &self.shared.token,
        );
        let mut spawned = process::spawn(cmd).map_err(Launch::Failed)?;
        self.shared.set_current_port(spawned.port.clone());
        self.shared.pid.store(spawned.child.id(), Ordering::SeqCst);
        let client = self.shared.client().with_timeout(Duration::from_secs(2));
        let deadline = Instant::now() + self.config.start_timeout;
        loop {
            match self.control.recv_timeout(POLL) {
                Ok(Control::Stop(reply)) => {
                    self.kill(&mut spawned);
                    return Err(Launch::Stopped(Some(reply)));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.kill(&mut spawned);
                    return Err(Launch::Stopped(None));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Ok(Some(status)) = spawned.child.try_wait() {
                spawned.port.clear();
                self.shared.pid.store(0, Ordering::SeqCst);
                return Err(Launch::Failed(BridgeError::ExitedEarly {
                    code: status.code(),
                    output: spawned.output.text(),
                }));
            }
            if spawned.port.get().is_none() {
                // Not listening yet (or no longer): ask nothing.
            } else if let Ok(h) = client.health() {
                if h.ok {
                    self.shared.healthy.store(true, Ordering::SeqCst);
                    *self
                        .shared
                        .last_health
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = None;
                    self.shared.note_health(h);
                    return Ok(Running {
                        spawned,
                        started: Instant::now(),
                    });
                }
            }
            if Instant::now() >= deadline {
                let output = spawned.output.text();
                self.kill(&mut spawned);
                return Err(Launch::Failed(BridgeError::StartTimeout { output }));
            }
        }
    }

    fn run(mut self, mut running: Running) {
        let mut backoff = self.config.restart_backoff_min;
        let mut restarts: u32 = 0;
        loop {
            let ended = self.watch(&mut running);
            self.shared.healthy.store(false, Ordering::SeqCst);
            match ended {
                Ended::Stop(reply) => {
                    self.graceful_stop(&mut running.spawned);
                    self.shared.emit(false, "stopped");
                    if let Some(r) = reply {
                        let _ = r.send(());
                    }
                    return;
                }
                Ended::Exited(status) => {
                    running.spawned.port.clear();
                    self.shared.pid.store(0, Ordering::SeqCst);
                    let why = match status.code() {
                        Some(c) => format!("exited with code {c}"),
                        None => "was killed".to_string(),
                    };
                    let last = running.spawned.output.last().unwrap_or_default();
                    self.shared.emit(false, format!("sidecar {why}: {last}"));
                }
                Ended::Hung => {
                    self.kill(&mut running.spawned);
                    self.shared.emit(false, "sidecar stopped answering; killed");
                }
            }
            if running.started.elapsed() >= self.config.stable_after {
                backoff = self.config.restart_backoff_min;
                restarts = 0;
            }
            // Restart loop: wait, launch, repeat with a longer wait on failure.
            running = loop {
                if self.config.max_restarts.is_some_and(|max| restarts >= max) {
                    self.shared
                        .emit(false, format!("gave up after {restarts} restarts"));
                    self.wait_for_stop();
                    return;
                }
                restarts += 1;
                self.shared
                    .emit(false, format!("restarting in {} ms", backoff.as_millis()));
                match self.control.recv_timeout(backoff) {
                    Ok(Control::Stop(reply)) => {
                        self.shared.emit(false, "stopped");
                        let _ = reply.send(());
                        return;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                backoff = (backoff * 2).min(self.config.restart_backoff_max);
                match self.launch() {
                    Ok(r) => break r,
                    Err(Launch::Stopped(reply)) => {
                        self.shared.emit(false, "stopped");
                        if let Some(r) = reply {
                            let _ = r.send(());
                        }
                        return;
                    }
                    Err(Launch::Failed(e)) => {
                        self.shared.emit(false, format!("restart failed: {e}"));
                    }
                }
            };
            self.reunlock();
        }
    }

    /// Watch a healthy process until it exits, hangs, or stop is asked.
    fn watch(&mut self, running: &mut Running) -> Ended {
        let check_timeout = self
            .config
            .health_interval
            .clamp(Duration::from_secs(1), Duration::from_secs(5));
        let client = self.shared.client().with_timeout(check_timeout);
        let mut next_check = Instant::now() + self.config.health_interval;
        let mut failures = 0u32;
        loop {
            match self.control.recv_timeout(POLL) {
                Ok(Control::Stop(reply)) => return Ended::Stop(Some(reply)),
                Err(RecvTimeoutError::Disconnected) => return Ended::Stop(None),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Ok(Some(status)) = running.spawned.child.try_wait() {
                return Ended::Exited(status);
            }
            if Instant::now() >= next_check {
                next_check = Instant::now() + self.config.health_interval;
                match client.health() {
                    Ok(h) => {
                        failures = 0;
                        self.shared.healthy.store(h.ok, Ordering::SeqCst);
                        self.shared.note_health(h);
                    }
                    Err(_) => {
                        failures += 1;
                        if failures >= self.config.health_failures_before_restart.max(1) {
                            return Ended::Hung;
                        }
                    }
                }
            }
        }
    }

    fn reunlock(&self) {
        let Some(key) = self.shared.remembered_key() else {
            return;
        };
        match self.shared.client().unlock(&key) {
            Ok(_) => {
                if let Ok(h) = self.shared.client().health() {
                    self.shared.note_health(h);
                }
            }
            Err(e) => self
                .shared
                .emit(true, format!("could not re-unlock identity: {e}")),
        }
    }

    /// Shutdown route, then SIGTERM (Unix), then kill after `stop_timeout`.
    fn graceful_stop(&self, spawned: &mut Spawned) {
        let client = self.shared.client().with_timeout(Duration::from_secs(2));
        if client.shutdown().is_err() {
            process::terminate(&spawned.child);
        }
        let deadline = Instant::now() + self.config.stop_timeout;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = spawned.child.try_wait() {
                spawned.port.clear();
                self.shared.pid.store(0, Ordering::SeqCst);
                spawned.stdin.take();
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        self.kill(spawned);
    }

    fn kill(&self, spawned: &mut Spawned) {
        spawned.port.clear();
        let _ = spawned.child.kill();
        let _ = spawned.child.wait();
        spawned.stdin.take();
        self.shared.pid.store(0, Ordering::SeqCst);
    }

    fn wait_for_stop(&self) {
        if let Ok(Control::Stop(reply)) = self.control.recv() {
            let _ = reply.send(());
        }
    }
}
