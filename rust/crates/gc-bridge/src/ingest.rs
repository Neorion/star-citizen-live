//! Batches live `Game.log` lines and forwards them to the sidecar's
//! `POST …/ingest/lines`, at most once per `ingest_interval`.

use crate::client::INGEST_MAX_LINES;
use crate::error::BridgeError;
use crate::sidecar::Shared;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub(crate) enum IngestMsg {
    Lines(Vec<String>),
    Restart,
    Stop,
}

enum Item {
    Line(String),
    Restart,
}

/// Feeds lines to the sidecar from any thread (e.g. gc-core's live tail).
/// Cheap to clone. Lines queue while the sidecar is down or restarting; past
/// `ingest_queue_cap` the oldest are dropped (counted in [`IngestHandle::dropped`]).
#[derive(Clone)]
pub struct IngestHandle {
    tx: Sender<IngestMsg>,
    dropped: Arc<AtomicU64>,
    sent: Arc<AtomicU64>,
}

impl IngestHandle {
    /// Queue one raw line.
    pub fn push_line(&self, line: String) {
        let _ = self.tx.send(IngestMsg::Lines(vec![line]));
    }

    /// Queue raw lines in order.
    pub fn push_lines(&self, lines: Vec<String>) {
        if !lines.is_empty() {
            let _ = self.tx.send(IngestMsg::Lines(lines));
        }
    }

    /// Mark a new game session (the log rotated) before the next lines.
    pub fn session_restart(&self) {
        let _ = self.tx.send(IngestMsg::Restart);
    }

    /// Lines dropped because the queue was full or the sidecar refused them.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Lines the sidecar accepted or rejected (i.e. delivered).
    pub fn delivered(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }
}

pub(crate) fn spawn(
    shared: Arc<Shared>,
    interval: Duration,
    cap: usize,
) -> std::io::Result<(IngestHandle, Sender<IngestMsg>, JoinHandle<()>)> {
    let (tx, rx) = mpsc::channel();
    let handle = IngestHandle {
        tx: tx.clone(),
        dropped: Arc::new(AtomicU64::new(0)),
        sent: Arc::new(AtomicU64::new(0)),
    };
    let worker = Worker {
        shared,
        rx,
        interval,
        cap: cap.max(1),
        queue: VecDeque::new(),
        queued_lines: 0,
        dropped: handle.dropped.clone(),
        sent: handle.sent.clone(),
    };
    let join = thread::Builder::new()
        .name("gc-bridge-ingest".into())
        .spawn(move || worker.run())?;
    Ok((handle, tx, join))
}

struct Worker {
    shared: Arc<Shared>,
    rx: Receiver<IngestMsg>,
    interval: Duration,
    cap: usize,
    queue: VecDeque<Item>,
    queued_lines: usize,
    dropped: Arc<AtomicU64>,
    sent: Arc<AtomicU64>,
}

impl Worker {
    fn run(mut self) {
        let mut last_send: Option<Instant> = None;
        loop {
            let wait = match last_send {
                Some(t) => self.interval.saturating_sub(t.elapsed()),
                None => self.interval,
            }
            .max(Duration::from_millis(5));
            match self.rx.recv_timeout(wait) {
                Ok(IngestMsg::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    self.flush();
                    return;
                }
                Ok(msg) => {
                    self.take(msg);
                    while let Ok(more) = self.rx.try_recv() {
                        if matches!(more, IngestMsg::Stop) {
                            self.flush();
                            return;
                        }
                        self.take(more);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            let due = last_send.is_none_or(|t| t.elapsed() >= self.interval);
            if due && !self.queue.is_empty() && self.shared.is_healthy() {
                self.flush();
                last_send = Some(Instant::now());
            }
        }
    }

    fn take(&mut self, msg: IngestMsg) {
        match msg {
            IngestMsg::Lines(lines) => {
                self.queued_lines += lines.len();
                self.queue.extend(lines.into_iter().map(Item::Line));
                while self.queued_lines > self.cap {
                    if let Some(Item::Line(_)) = self.queue.pop_front() {
                        self.queued_lines -= 1;
                        self.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            IngestMsg::Restart => self.queue.push_back(Item::Restart),
            IngestMsg::Stop => {}
        }
    }

    /// Send everything queued, in batches of at most 500 lines. A batch that
    /// fails for a transient reason stays queued for the next tick.
    fn flush(&mut self) {
        if !self.shared.is_healthy() {
            return;
        }
        let client = self.shared.client();
        while !self.queue.is_empty() {
            let mut restart = false;
            let mut lines = Vec::new();
            let mut taken = 0;
            for item in self.queue.iter() {
                match item {
                    Item::Restart if lines.is_empty() && !restart => restart = true,
                    Item::Restart => break,
                    Item::Line(l) => {
                        if lines.len() == INGEST_MAX_LINES {
                            break;
                        }
                        lines.push(l.clone());
                    }
                }
                taken += 1;
            }
            // A session mark with no lines after it yet waits for them, so the
            // mark always travels with the first line of the new session.
            if restart && lines.is_empty() && taken == self.queue.len() {
                return;
            }
            match client.ingest_batch(&lines, restart) {
                Ok(_) => self.sent.fetch_add(lines.len() as u64, Ordering::Relaxed),
                // The sidecar will never take this batch: drop it rather than retry forever.
                Err(BridgeError::Status { status, .. }) if status == 400 || status == 413 => self
                    .dropped
                    .fetch_add(lines.len() as u64, Ordering::Relaxed),
                Err(_) => return,
            };
            self.queue.drain(..taken);
            self.queued_lines -= lines.len();
        }
    }
}
