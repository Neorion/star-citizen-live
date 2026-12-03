//! Identity auto-lock after idle (port of Electron's `armIdentityAutoLock`
//! and `identityAutoLockMinutes`, `main.js`).
//!
//! Electron starts the countdown at unlock and restarts it on each signing
//! use; it does not watch the system's idle time. The Rust app cannot see
//! signing uses (the sidecar signs), so it restarts the countdown on unlock
//! and on keyboard, click, scroll or touch input in its window, reported
//! at most every [`ACTIVITY_PING`]. Moving the mouse is not activity. So a
//! player who keeps using the app stays unlocked, and an app left alone
//! (or hidden to the tray) locks after the set time, up to one
//! [`ACTIVITY_PING`] early.
//!
//! [`AutoLock`] is the countdown (time passed in, so tests use a fake
//! clock); [`AutoLockTimer`] runs it on its own thread, which sleeps until
//! the deadline or the next message and never polls.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Electron's `IDENTITY_AUTOLOCK_DEFAULT_MINUTES`.
pub const DEFAULT_MINUTES: u32 = 30;
/// Electron caps the setting at a day.
pub const MAX_MINUTES: u32 = 24 * 60;
/// Least time between two activity reports from the window.
pub const ACTIVITY_PING: Duration = Duration::from_secs(10);

/// The choices Electron's Identity page offers (`AUTOLOCK_OPTIONS`).
pub const OPTIONS: [(u32, &str); 8] = [
    (0, "Off (lock manually only)"),
    (5, "5 minutes"),
    (15, "15 minutes"),
    (30, "30 minutes"),
    (60, "1 hour"),
    (120, "2 hours"),
    (240, "4 hours"),
    (480, "8 hours"),
];

/// The idle time for a minutes setting: `None` (never) for 0, capped at
/// [`MAX_MINUTES`].
pub fn idle_for(minutes: u32) -> Option<Duration> {
    (minutes > 0).then(|| Duration::from_secs(u64::from(minutes.min(MAX_MINUTES)) * 60))
}

/// How a minutes setting reads in the menu.
pub fn label(minutes: u32) -> String {
    OPTIONS
        .iter()
        .find(|(m, _)| *m == minutes)
        .map(|(_, l)| (*l).to_string())
        .unwrap_or_else(|| format!("{} minutes", minutes.min(MAX_MINUTES)))
}

/// The countdown. Times are passed in.
#[derive(Debug, Clone)]
pub struct AutoLock {
    idle: Option<Duration>,
    deadline: Option<Instant>,
    unlocked: bool,
}

impl AutoLock {
    pub fn new(idle: Option<Duration>) -> AutoLock {
        AutoLock {
            idle,
            deadline: None,
            unlocked: false,
        }
    }

    /// The identity was unlocked (or its key is waiting for the sidecar).
    pub fn unlocked(&mut self, now: Instant) {
        self.unlocked = true;
        self.arm(now);
    }

    /// Locked by hand, by this countdown, or the unlock failed.
    pub fn locked(&mut self) {
        self.unlocked = false;
        self.deadline = None;
    }

    /// The player used the app: start the countdown again.
    pub fn activity(&mut self, now: Instant) {
        if self.unlocked {
            self.arm(now);
        }
    }

    /// The setting changed; like Electron, the countdown restarts.
    pub fn set_idle(&mut self, idle: Option<Duration>, now: Instant) {
        self.idle = idle;
        if self.unlocked {
            self.arm(now);
        }
    }

    /// When the lock is due, if it is armed.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// True once when the deadline has passed; the countdown then stops
    /// until the next unlock.
    pub fn poll(&mut self, now: Instant) -> bool {
        match self.deadline {
            Some(d) if now >= d => {
                self.locked();
                true
            }
            _ => false,
        }
    }

    fn arm(&mut self, now: Instant) {
        self.deadline = self.idle.map(|d| now + d);
    }
}

enum Msg {
    Unlocked,
    Locked,
    Activity,
    Idle(Option<Duration>),
}

/// [`AutoLock`] on its own thread. `on_fire` runs on that thread, once per
/// expiry. Dropping the timer ends the thread.
pub struct AutoLockTimer {
    tx: Sender<Msg>,
}

impl AutoLockTimer {
    pub fn spawn(
        idle: Option<Duration>,
        on_fire: impl Fn() + Send + 'static,
    ) -> std::io::Result<AutoLockTimer> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("gc-app-autolock".into())
            .spawn(move || run(AutoLock::new(idle), &rx, &on_fire))?;
        Ok(AutoLockTimer { tx })
    }

    pub fn unlocked(&self) {
        let _ = self.tx.send(Msg::Unlocked);
    }
    pub fn locked(&self) {
        let _ = self.tx.send(Msg::Locked);
    }
    pub fn activity(&self) {
        let _ = self.tx.send(Msg::Activity);
    }
    pub fn set_idle(&self, idle: Option<Duration>) {
        let _ = self.tx.send(Msg::Idle(idle));
    }
}

fn run(mut state: AutoLock, rx: &Receiver<Msg>, on_fire: &dyn Fn()) {
    loop {
        let msg = match state.deadline() {
            Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let now = Instant::now();
        match msg {
            Ok(Msg::Unlocked) => state.unlocked(now),
            Ok(Msg::Locked) => state.locked(),
            Ok(Msg::Activity) => state.activity(now),
            Ok(Msg::Idle(idle)) => state.set_idle(idle, now),
            Err(RecvTimeoutError::Timeout) => {
                if state.poll(now) {
                    on_fire();
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
