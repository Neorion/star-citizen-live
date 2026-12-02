//! Live follow of a growing log (tail.md section 2).
//!
//! A worker thread waits on `notify` events with the 700 ms poll as the
//! fallback. Every wake does a metadata-only check; the file is read only
//! when its size grew or its identity changed. Lines go out over a std
//! channel. The offset in each [`RawLine`] never covers a held-back partial
//! line.

use crate::ident::{canonical_key, canonical_path, stat};
use crate::line::LineSplitter;
use gc_model::{LogRole, RawLine};
use notify::{RecursiveMode, Watcher};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Fallback poll period (the JS poller's 700 ms).
pub const DEFAULT_POLL: Duration = Duration::from_millis(700);
const READ_CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailStart {
    /// Only new lines (the live default; the seed replay covers history).
    End,
    Beginning,
    /// A stored cursor offset (a line boundary).
    Offset(u64),
}

#[derive(Debug, Clone)]
pub struct TailOptions {
    pub start: TailStart,
    pub role: LogRole,
    /// Fallback metadata check period. A watcher event only shortens the
    /// latency. Clamped to at least 10 ms.
    pub poll_interval: Duration,
}

impl Default for TailOptions {
    fn default() -> Self {
        Self {
            start: TailStart::End,
            role: LogRole::Live,
            poll_interval: DEFAULT_POLL,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TailEvent {
    Line(RawLine),
    /// Truncation or recreation: offsets restart at 0 (JS `session:restart`).
    Restarted,
    /// A read failed; following continues.
    Error(String),
}

/// Handle to a running tail. Dropping it stops the worker.
pub struct Tail {
    rx: Receiver<TailEvent>,
    stop: Arc<AtomicBool>,
    wake: Sender<()>,
    thread: Option<JoinHandle<()>>,
    key: String,
}

impl Tail {
    pub fn open(path: &Path, opts: TailOptions) -> Tail {
        let (tx, rx) = mpsc::channel();
        let (wake_tx, wake_rx) = mpsc::channel::<()>();
        let stop = Arc::new(AtomicBool::new(false));
        let target = canonical_path(path);
        let key = canonical_key(path);

        // Watch the parent directory so creation and replacement of the file
        // are seen too. Failure just means polling only.
        let watcher = {
            let w = wake_tx.clone();
            let mut watcher = notify::recommended_watcher(move |_res| {
                let _ = w.send(());
            })
            .ok();
            if let (Some(wt), Some(parent)) = (watcher.as_mut(), target.parent()) {
                if wt.watch(parent, RecursiveMode::NonRecursive).is_err() {
                    watcher = None;
                }
            }
            watcher
        };

        let mut worker = Worker {
            path: target,
            key: key.clone(),
            role: opts.role,
            tx,
            splitter: LineSplitter::new(0),
            id: None,
            seen_file: false,
        };
        worker.init(opts.start);
        let poll = opts.poll_interval.max(Duration::from_millis(10));
        let stop2 = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("gc-tail".into())
            .spawn(move || {
                let _watcher = watcher; // keep alive for the thread's life
                loop {
                    if stop2.load(Ordering::Acquire) {
                        break;
                    }
                    if !worker.check() {
                        break;
                    }
                    match wake_rx.recv_timeout(poll) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    // Coalesce a burst of watcher events into one check.
                    while wake_rx.try_recv().is_ok() {}
                }
            })
            .expect("spawn gc-tail thread");

        Tail {
            rx,
            stop,
            wake: wake_tx,
            thread: Some(thread),
            key,
        }
    }

    /// Canonical path key carried by every line.
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn recv(&self) -> Option<TailEvent> {
        self.rx.recv().ok()
    }

    pub fn recv_timeout(&self, d: Duration) -> Option<TailEvent> {
        self.rx.recv_timeout(d).ok()
    }

    pub fn try_recv(&self) -> Option<TailEvent> {
        self.rx.try_recv().ok()
    }

    /// Blocking iterator that ends when the tail stops.
    pub fn iter(&self) -> impl Iterator<Item = TailEvent> + '_ {
        self.rx.iter()
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Tail {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    path: PathBuf,
    key: String,
    role: LogRole,
    tx: Sender<TailEvent>,
    splitter: LineSplitter,
    id: Option<crate::ident::FileId>,
    seen_file: bool,
}

impl Worker {
    fn init(&mut self, start: TailStart) {
        let Ok(st) = stat(&self.path) else { return };
        let pos = match start {
            TailStart::End => st.size,
            TailStart::Beginning => 0,
            TailStart::Offset(o) => o.min(st.size),
        };
        self.splitter = LineSplitter::new(pos);
        self.id = st.id;
        self.seen_file = true;
    }

    /// One metadata-first check. Returns false when the receiver is gone.
    fn check(&mut self) -> bool {
        let Ok(st) = stat(&self.path) else {
            return true; // gone mid-rotation: wait for it
        };
        let pos = self.splitter.next_offset();
        let identity_changed = matches!((self.id, st.id), (Some(a), Some(b)) if a != b);
        if self.seen_file && (identity_changed || st.size < pos) {
            self.splitter = LineSplitter::new(0);
            self.id = st.id;
            if self.tx.send(TailEvent::Restarted).is_err() {
                return false;
            }
        } else if self.id.is_none() {
            self.id = st.id;
        }
        self.seen_file = true;
        let pos = self.splitter.next_offset();
        if st.size <= pos {
            return true; // metadata only, no read
        }
        match self.read_to(pos, st.size) {
            Ok(()) => true,
            Err(Some(e)) => self.tx.send(TailEvent::Error(e)).is_ok(),
            Err(None) => false,
        }
    }

    /// `Err(None)`: receiver dropped. `Err(Some(msg))`: IO error.
    fn read_to(&mut self, from: u64, to: u64) -> Result<(), Option<String>> {
        let mut file = File::open(&self.path).map_err(|e| Some(e.to_string()))?;
        file.seek(SeekFrom::Start(from))
            .map_err(|e| Some(e.to_string()))?;
        let mut buf = vec![0u8; READ_CHUNK];
        let mut remaining = to - from;
        let mut lines = Vec::new();
        while remaining > 0 {
            let want = remaining.min(READ_CHUNK as u64) as usize;
            let n = match file.read(&mut buf[..want]) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(Some(e.to_string())),
            };
            remaining -= n as u64;
            lines.clear();
            self.splitter.push(&buf[..n], &mut lines);
            for l in lines.drain(..) {
                let raw = RawLine {
                    path: self.key.clone(),
                    role: self.role,
                    line_no: None,
                    end_offset: l.end_offset,
                    text: l.text,
                };
                if self.tx.send(TailEvent::Line(raw)).is_err() {
                    return Err(None);
                }
            }
        }
        Ok(())
    }
}
