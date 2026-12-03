//! The polling thread.

use crate::codes::PollSpec;
use crate::{os, PttBind, PttError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// How often the thread reads the key state.
pub const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Something that reads whether a key is down right now.
pub trait KeySource: Send {
    /// Called once per poll before any [`KeySource::is_down`] (X11 reads the
    /// whole keymap here in one round trip).
    fn refresh(&mut self) {}
    /// Whether the OS key number `key` is down.
    fn is_down(&self, key: u32) -> bool;
}

struct Shared {
    held: AtomicBool,
    stop: Mutex<bool>,
    wake: Condvar,
}

/// Watches the push-to-talk bind globally (also while the game has focus).
/// The thread runs from `start` until [`PttWatcher::stop`] or drop.
pub struct PttWatcher {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl PttWatcher {
    /// Start watching `bind` with this system's key state.
    pub fn start(bind: &PttBind) -> Result<PttWatcher, PttError> {
        Self::start_notify(bind, |_| {})
    }

    /// Like [`PttWatcher::start`], and calls `on_change` on the polling
    /// thread each time the combo goes down or up (for example to request
    /// a repaint or wake the voice session). Keep it cheap.
    pub fn start_notify(
        bind: &PttBind,
        on_change: impl FnMut(bool) + Send + 'static,
    ) -> Result<PttWatcher, PttError> {
        let (spec, source) = os::platform_source(bind)?;
        Ok(Self::with_source(spec, source, POLL_INTERVAL, on_change))
    }

    /// Watch `spec` with any key source (tests, or a custom source).
    pub fn with_source(
        spec: PollSpec,
        mut source: Box<dyn KeySource>,
        interval: Duration,
        mut on_change: impl FnMut(bool) + Send + 'static,
    ) -> PttWatcher {
        let shared = Arc::new(Shared {
            held: AtomicBool::new(false),
            stop: Mutex::new(false),
            wake: Condvar::new(),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("gc-ptt".into())
            .spawn(move || {
                let mut last = false;
                let mut stopped = s.stop.lock().unwrap_or_else(|e| e.into_inner());
                while !*stopped {
                    drop(stopped);
                    source.refresh();
                    let held = spec.held(|k| source.is_down(k));
                    if held != last {
                        last = held;
                        s.held.store(held, Ordering::SeqCst);
                        on_change(held);
                    }
                    stopped = s.stop.lock().unwrap_or_else(|e| e.into_inner());
                    if *stopped {
                        break;
                    }
                    stopped = s
                        .wake
                        .wait_timeout(stopped, interval)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                drop(stopped);
                drop(source);
                if last {
                    s.held.store(false, Ordering::SeqCst);
                    on_change(false);
                }
            })
            .expect("spawn the push-to-talk thread");
        PttWatcher {
            shared,
            thread: Some(thread),
        }
    }

    /// Whether the bind is held right now (as of the last poll).
    pub fn held(&self) -> bool {
        self.shared.held.load(Ordering::SeqCst)
    }

    /// Whether the polling thread is running.
    pub fn is_running(&self) -> bool {
        self.thread.is_some()
    }

    /// Stop polling and join the thread. Safe to call more than once.
    pub fn stop(&mut self) {
        if let Some(t) = self.thread.take() {
            *self.shared.stop.lock().unwrap_or_else(|e| e.into_inner()) = true;
            self.shared.wake.notify_all();
            let _ = t.join();
        }
        self.shared.held.store(false, Ordering::SeqCst);
    }
}

impl Drop for PttWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}
