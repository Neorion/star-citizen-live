//! Run slow work off the UI thread.
//!
//! [`Slot::start`] runs a closure on a new named thread and hands the result
//! back through a channel; the worker asks egui for one repaint when it is
//! done, so the next `show` picks the answer up with [`Slot::poll`]. Nothing
//! here loops or polls on a timer.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;

/// At most one job of one kind in flight, plus when it last started.
pub(crate) struct Slot<T> {
    rx: Option<Receiver<T>>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Slot { rx: None }
    }
}

impl<T: Send + 'static> Slot<T> {
    /// Start `f` on a background thread unless a job is already running.
    /// Returns false when one was already running.
    pub fn start(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> bool {
        if self.rx.is_some() {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("gc-screen-{name}"))
            .spawn(move || {
                let v = f();
                let _ = tx.send(v);
                ctx.request_repaint();
            });
        if spawned.is_ok() {
            self.rx = Some(rx);
        }
        spawned.is_ok()
    }

    /// The result once the job finished (never blocks).
    pub fn poll(&mut self) -> Option<T> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(v) => {
                self.rx = None;
                Some(v)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                // The worker panicked; allow a new start.
                self.rx = None;
                None
            }
        }
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
}

/// "Refresh when stale, at most once per `min_gap`". Mark stale from
/// `on_bus`; ask [`Refresh::due`] from `show`, so hidden screens do no work.
pub(crate) struct Refresh {
    stale: bool,
    last: Option<Instant>,
    min_gap: std::time::Duration,
}

impl Refresh {
    pub fn new(min_gap: std::time::Duration) -> Self {
        Refresh {
            stale: true,
            last: None,
            min_gap,
        }
    }
    pub fn mark(&mut self) {
        self.stale = true;
    }
    /// True (and clears the flag) when a fetch should start now. When the
    /// flag is set but the gap has not passed, asks egui for one repaint at
    /// the moment it will have.
    pub fn due(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        if !self.stale {
            return false;
        }
        match self.last {
            Some(t) if now.saturating_duration_since(t) < self.min_gap => {
                let waited = now.saturating_duration_since(t);
                ctx.request_repaint_after(self.min_gap.saturating_sub(waited));
                false
            }
            _ => {
                self.stale = false;
                self.last = Some(now);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn slot_runs_once_and_delivers() {
        let ctx = egui::Context::default();
        let mut s: Slot<u32> = Slot::default();
        assert!(s.start(&ctx, "t", || {
            std::thread::sleep(Duration::from_millis(50));
            7
        }));
        assert!(!s.start(&ctx, "t", || 8));
        assert!(s.busy());
        let t0 = Instant::now();
        let v = loop {
            if let Some(v) = s.poll() {
                break v;
            }
            assert!(t0.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(v, 7);
        assert!(!s.busy());
    }

    #[test]
    fn refresh_debounces() {
        let ctx = egui::Context::default();
        let mut r = Refresh::new(Duration::from_secs(2));
        let t0 = Instant::now();
        assert!(r.due(&ctx, t0));
        assert!(!r.due(&ctx, t0));
        r.mark();
        assert!(!r.due(&ctx, t0 + Duration::from_millis(500)));
        assert!(r.due(&ctx, t0 + Duration::from_secs(3)));
    }

    #[test]
    fn refresh_waiting_longer_than_gap_does_not_panic() {
        // A clock reading older than the last fetch (or a gap already
        // used up) must never underflow the "time left" sum.
        let ctx = egui::Context::default();
        let mut r = Refresh::new(Duration::from_secs(2));
        let t0 = Instant::now() + Duration::from_secs(10);
        assert!(r.due(&ctx, t0));
        r.mark();
        assert!(!r.due(&ctx, Instant::now()));
        assert!(Duration::from_secs(1)
            .saturating_sub(Duration::from_secs(5))
            .is_zero());
    }
}
