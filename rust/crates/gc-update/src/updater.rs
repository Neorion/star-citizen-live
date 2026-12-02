//! The background updater: one low-priority thread that sleeps on a channel
//! (no polling) and wakes for a due check, "Check now", a settings change
//! or stop.

use crate::fetch::{check, restore_ready, verify_ready, Check, Outcome, ReadyUpdate};
use crate::net::Policy;
use crate::{priority, UpdateError, BUSY_RETRY, CHECK_INTERVAL, INITIAL_DELAY};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Where the updater stands, for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Automatic checks are off ("Check now" still works).
    Off,
    /// Automatic checks are on; waiting for the next one.
    Idle,
    Checking,
    /// Downloading this version.
    Downloading {
        version: String,
    },
    /// The feed's latest release is this build.
    UpToDate {
        version: String,
    },
    /// A verified installer for this version is waiting for the user.
    Ready {
        version: String,
    },
    /// Network, server or disk trouble.
    Failed(String),
    /// A security check refused the release.
    Refused(String),
}

/// How the updater runs. [`UpdaterConfig::new`] fills the app defaults.
#[derive(Debug, Clone)]
pub struct UpdaterConfig {
    /// `<data>/updates`: downloads and `state.json`.
    pub dir: PathBuf,
    pub current: Version,
    /// Automatic daily checks (off by default in the app).
    pub enabled: bool,
    pub feed_url: String,
    pub public_key: [u8; 32],
    pub policy: Policy,
    pub initial_delay: Duration,
    pub interval: Duration,
    pub busy_retry: Duration,
}

impl UpdaterConfig {
    /// App defaults: the compiled-in key, [`INITIAL_DELAY`],
    /// [`CHECK_INTERVAL`], [`BUSY_RETRY`] and the default [`Policy`].
    pub fn new(dir: PathBuf, current: Version, enabled: bool, feed_url: String) -> Self {
        UpdaterConfig {
            dir,
            current,
            enabled,
            feed_url,
            public_key: crate::RELEASE_PUBLIC_KEY,
            policy: Policy::default(),
            initial_delay: INITIAL_DELAY,
            interval: CHECK_INTERVAL,
            busy_retry: BUSY_RETRY,
        }
    }
}

enum Msg {
    Configure { enabled: bool, feed_url: String },
    CheckNow,
    Stop,
}

/// `state.json`: when the last check ran (seconds since 1970, UTC).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct State {
    last_check: Option<u64>,
}

const STATE_FILE: &str = "state.json";

impl State {
    fn load(dir: &Path) -> State {
        std::fs::read(dir.join(STATE_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, dir: &Path) {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        if let Ok(b) = serde_json::to_vec(self) {
            let tmp = dir.join("state.json.tmp");
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(&tmp, dir.join(STATE_FILE));
            }
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Says whether the game looks busy right now (automatic checks wait).
pub type BusyFn = Box<dyn Fn() -> bool + Send>;
/// Receives every status change.
pub type StatusFn = Box<dyn Fn(Status) + Send>;

/// Owns the updater thread. Dropping it stops the thread (an in-flight
/// download is abandoned at its next chunk; the thread is not joined).
pub struct Updater {
    tx: Sender<Msg>,
    ready: Arc<Mutex<Option<ReadyUpdate>>>,
    cancel: Arc<AtomicBool>,
    public_key: [u8; 32],
}

impl Updater {
    /// Start the thread. It does nothing until a check is due (enabled and
    /// past the initial delay and interval) or [`Updater::check_now`].
    pub fn spawn(cfg: UpdaterConfig, busy: BusyFn, on_status: StatusFn) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let ready = Arc::new(Mutex::new(None));
        let cancel = Arc::new(AtomicBool::new(false));
        let public_key = cfg.public_key;
        let worker = Worker {
            cfg,
            ready: Arc::clone(&ready),
            cancel: Arc::clone(&cancel),
            busy,
            on_status,
        };
        std::thread::Builder::new()
            .name("gc-update".into())
            .spawn(move || worker.run(rx))?;
        Ok(Updater {
            tx,
            ready,
            cancel,
            public_key,
        })
    }

    /// Apply the user's settings (automatic checks on or off, feed URL).
    pub fn configure(&self, enabled: bool, feed_url: String) {
        let _ = self.tx.send(Msg::Configure { enabled, feed_url });
    }

    /// Check now, whatever the schedule and the game.
    pub fn check_now(&self) {
        let _ = self.tx.send(Msg::CheckNow);
    }

    /// The verified installer waiting for the user, if any.
    pub fn ready(&self) -> Option<ReadyUpdate> {
        self.ready.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Verify the waiting installer once more and return its path for
    /// [`crate::launch_installer`]. Call only on the user's click.
    pub fn prepare_install(&self) -> Result<PathBuf, UpdateError> {
        let r = self
            .ready()
            .ok_or_else(|| UpdateError::Failed("no update is ready".into()))?;
        verify_ready(&r, &self.public_key)?;
        Ok(r.msi)
    }
}

impl Drop for Updater {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.tx.send(Msg::Stop);
    }
}

struct Worker {
    cfg: UpdaterConfig,
    ready: Arc<Mutex<Option<ReadyUpdate>>>,
    cancel: Arc<AtomicBool>,
    busy: BusyFn,
    on_status: StatusFn,
}

impl Worker {
    fn run(mut self, rx: Receiver<Msg>) {
        priority::lower_this_thread();
        let started = Instant::now();
        let mut state = State::load(&self.cfg.dir);
        let mut restored = false;
        let mut deferred: Option<Instant> = None;
        loop {
            let due = self.cfg.enabled.then(|| {
                let now = Instant::now();
                let since_last = state
                    .last_check
                    .map(|t| Duration::from_secs(unix_now().saturating_sub(t)));
                let by_interval = match since_last {
                    Some(s) => now + self.cfg.interval.saturating_sub(s),
                    None => now,
                };
                let mut at = by_interval.max(started + self.cfg.initial_delay);
                if let Some(d) = deferred {
                    at = at.max(d);
                }
                at
            });
            let msg = match due {
                Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match msg {
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Msg::Configure { enabled, feed_url }) => {
                    let switched = enabled != self.cfg.enabled;
                    self.cfg.enabled = enabled;
                    self.cfg.feed_url = feed_url;
                    if switched {
                        (self.on_status)(if enabled { Status::Idle } else { Status::Off });
                    }
                }
                Ok(Msg::CheckNow) => {
                    deferred = None;
                    self.check_once(&mut state, &mut restored);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if (self.busy)() {
                        deferred = Some(Instant::now() + self.cfg.busy_retry);
                        continue;
                    }
                    deferred = None;
                    self.check_once(&mut state, &mut restored);
                }
            }
            if self.cancel.load(Ordering::Acquire) {
                return;
            }
        }
    }

    fn check_once(&self, state: &mut State, restored: &mut bool) {
        let dir = &self.cfg.dir;
        if !*restored {
            *restored = true;
            if let Some(r) = restore_ready(dir, &self.cfg.current, &self.cfg.public_key) {
                let version = r.version.to_string();
                *self.ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                (self.on_status)(Status::Ready { version });
            }
        }
        (self.on_status)(Status::Checking);
        state.last_check = Some(unix_now());
        state.save(dir);
        let c = Check {
            feed_url: self.cfg.feed_url.clone(),
            current: self.cfg.current.clone(),
            dir: dir.clone(),
            public_key: self.cfg.public_key,
            policy: self.cfg.policy.clone(),
            cancel: Some(Arc::clone(&self.cancel)),
        };
        let status = match check(&c, &mut |v| {
            (self.on_status)(Status::Downloading {
                version: v.to_string(),
            })
        }) {
            Ok(Outcome::UpToDate { latest }) => Status::UpToDate {
                version: latest.to_string(),
            },
            Ok(Outcome::Ready(r)) => {
                let version = r.version.to_string();
                *self.ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                Status::Ready { version }
            }
            Err(UpdateError::Refused(r)) => Status::Refused(r.to_string()),
            Err(UpdateError::Failed(m)) => Status::Failed(m),
        };
        if !self.cancel.load(Ordering::Acquire) {
            (self.on_status)(status);
        }
    }
}
