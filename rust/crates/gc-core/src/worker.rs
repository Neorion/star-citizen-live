//! The store thread. It owns the database writer and does three things, in
//! this priority order:
//!
//! 1. **Live catch-up.** On start and whenever the engine reports new lines,
//!    read the live log from its stored cursor to the last complete line and
//!    ingest it in batches (one transaction per batch, cursor included).
//! 2. **Rotation.** When the live log was replaced (new file identity, new
//!    header line, or shorter than the cursor), find the old file in
//!    `logbackups` by its identity or header line, ingest its remaining
//!    bytes under the live cursor and record it as covered, so the archive
//!    never reads it again (DECISIONS.md open item 9). The new file starts a
//!    new pass from byte 0, but only once the old file is finished: if that
//!    ends early (shutdown, read or write error) the file is not marked
//!    covered and the next try resumes it (review finding 1).
//! 3. **Archive backfill.** Discover the archive, oldest first, one batch of
//!    up to `batch_lines` lines per step, checking for live work between
//!    steps. Another channel's `Game.log` (PTU, another install) gets the
//!    same identity and header matching as the followed one: when its game
//!    moved it into its own `logbackups`, the rest of the moved copy is read
//!    under that channel's cursor and marked covered, then the new file
//!    starts from byte 0 (review finding 10).
//!
//! A live catch-up that ends early (an ingest error such as a database busy
//! past its timeout, a read error, `stat` failing, including while settling
//! a rotated log) is retried on a timer
//! with backoff ([`crate::Tuning::live_retry_first`]), a bounded number of
//! times, so history does not stay behind until the game writes again
//! (DECISIONS.md open item 13). Once caught up no timer is armed: an idle
//! worker blocks on its channel.

use crate::corpus::CorpusEntry;
use crate::time::iso_now;
use crate::Shared;
use gc_model::{BusMessage, FileCursor, LogRole, ParsedLine};
use gc_store::{CoveredLog, IngestBatch, LiveLog, LiveNote, Store};
use gc_tail::{canonical_key, ArchiveReader, FileId};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LEDGER_FILE: &str = "live-log.json";
const MTIME_TOLERANCE_MS: f64 = 0.5;
/// Longest header line compared to recognise a rotated log.
const HEADER_MAX: usize = 4096;
/// Backups whose header is read when looking for a rotated log by content.
const HEADER_SCAN_MAX: usize = 64;

pub enum WorkerMsg {
    /// The live log path (sent once the tail is open).
    Live(PathBuf),
    /// New live lines: catch the store up.
    LiveDirty,
    /// Re-scan and fold every log (`POST P/corpus/sync`); the result goes to
    /// the sender when the pass ends.
    Sync(Option<Sender<Value>>),
    Shutdown,
}

/// What the worker remembers about the live log between runs. Kept in the
/// database (gc-store `live_log` and `covered`) and written with the batch
/// it belongs to (review finding 5); this is the in-memory copy.
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    live: Option<LiveIdent>,
    covered: HashMap<String, (u64, f64)>,
    /// Other channels' `Game.log` identities, by key (review finding 10).
    channels: HashMap<String, LiveIdent>,
}

#[derive(Debug, Clone, PartialEq)]
struct LiveIdent {
    key: String,
    id: Option<FileId>,
    header: Option<String>,
}

impl LiveIdent {
    fn to_store(&self) -> LiveLog {
        LiveLog {
            path: self.key.clone(),
            file_id: self.id.map(|FileId(a, b)| (a, b)),
            header: self.header.clone(),
        }
    }

    fn from_store(l: LiveLog) -> Self {
        LiveIdent {
            key: l.path,
            id: l.file_id.map(|(a, b)| FileId(a, b)),
            header: l.header,
        }
    }
}

impl Ledger {
    /// Read the bookkeeping from the database. Unreadable means empty, as
    /// a missing file did before.
    pub fn load(store: &Store) -> Ledger {
        Ledger {
            live: store.live_log().ok().flatten().map(LiveIdent::from_store),
            covered: store.covered().unwrap_or_default(),
            channels: store
                .channel_logs()
                .unwrap_or_default()
                .into_iter()
                .map(|(k, l)| (k, LiveIdent::from_store(l)))
                .collect(),
        }
    }

    pub fn covered_map(&self) -> HashMap<String, (u64, f64)> {
        self.covered.clone()
    }
}

/// One-time import of `<data_dir>/live-log.json` (the bookkeeping file of
/// earlier versions) into the database, then rename it to
/// `live-log.json.imported`. The database wins when it already holds
/// bookkeeping. A read or import failure leaves the file for the next start.
pub fn import_ledger_file_once(store: &mut Store, data_dir: &Path) {
    let file = data_dir.join(LEDGER_FILE);
    let Ok(text) = std::fs::read_to_string(&file) else {
        return;
    };
    // An unparsable file held nothing usable before either.
    let v = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
    let (live, covered) = parse_ledger_file(&v);
    match store.import_live_bookkeeping(live.as_ref(), &covered) {
        Ok(_) => {
            let mut name = file.as_os_str().to_owned();
            name.push(".imported");
            if let Err(e) = std::fs::rename(&file, name) {
                eprintln!("gc-core: could not rename {}: {e}", file.display());
            }
        }
        Err(e) => eprintln!("gc-core: could not import {}: {e}", file.display()),
    }
}

/// The `live-log.json` shape: `{"live": {"path", "id": ["a", "b"],
/// "header"}, "covered": {path: {"size", "mtimeMs"}}}`.
fn parse_ledger_file(v: &Value) -> (Option<LiveLog>, Vec<CoveredLog>) {
    let live = v.get("live").filter(|x| x.is_object()).and_then(|live| {
        let file_id = live.get("id").and_then(Value::as_array).and_then(|a| {
            Some((
                a.first()?.as_str()?.parse().ok()?,
                a.get(1)?.as_str()?.parse().ok()?,
            ))
        });
        Some(LiveLog {
            path: live.get("path").and_then(Value::as_str)?.to_string(),
            file_id,
            header: live
                .get("header")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    });
    let covered = v
        .get("covered")
        .and_then(Value::as_object)
        .map(|c| {
            c.iter()
                .map(|(k, e)| CoveredLog {
                    path: k.clone(),
                    size: e.get("size").and_then(Value::as_u64).unwrap_or(0),
                    mtime_ms: e.get("mtimeMs").and_then(Value::as_f64).unwrap_or(0.0),
                })
                .collect()
        })
        .unwrap_or_default();
    (live, covered)
}

/// The first line of a file (the `Log started on` header), if any.
fn read_header(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; HEADER_MAX];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    let end = buf[..n].iter().position(|&b| b == b'\n')?;
    let line = String::from_utf8_lossy(&buf[..end]);
    let line = line.trim_end_matches('\r').trim();
    (!line.is_empty()).then(|| line.to_string())
}

fn same_mtime(a: f64, b: f64) -> bool {
    (a - b).abs() < MTIME_TOLERANCE_MS
}

/// A file being read in batches.
struct Reading {
    reader: ArchiveReader,
    role: LogRole,
    /// Cursor key the rows are stored under (the live key for a rotated log).
    key: String,
    from: u64,
    /// A read or ingest failed: the file ended early.
    failed: bool,
    /// Store this live identity with the next stored batch.
    note_live: Option<LiveIdent>,
    /// Record this moved log as covered with the batch that finishes it.
    cover: Option<CoveredLog>,
    /// The followed live log: its end is not the end of its session, so
    /// the session row waits until the file is finished (moved and
    /// settled) or the app closes with its pilot known (review finding 6).
    defer_session: bool,
    /// Store this as another channel's `Game.log` identity with the next
    /// stored batch (review finding 10).
    note_channel: Option<LiveIdent>,
}

/// What the archive pass does with another channel's `Game.log` (one the
/// app reads but does not follow), decided at discovery (review finding
/// 10): the same identity and header matching the followed log gets.
#[derive(Debug, Clone)]
struct ChannelPlan {
    /// Its old content now sits in that channel's `logbackups` and was not
    /// all read yet: read the rest under this file's cursor first, then
    /// mark the backup covered (path, key).
    settle: Option<(PathBuf, String)>,
    /// The file was replaced: read it from byte 0.
    restart: bool,
    /// Settling ended early (stop, read or write error): leave this file
    /// alone this pass, so the new file does not overwrite the cursor that
    /// still points inside the moved one.
    blocked: bool,
    /// Its identity now.
    now: LiveIdent,
}

/// One file for the archive pass: path, cursor key, role.
type ArchiveItem = (PathBuf, String, LogRole);

struct Backfill {
    /// `None` until discovery ran.
    files: Option<Vec<ArchiveItem>>,
    /// Other channels' `Game.log` files, by key.
    channels: HashMap<String, ChannelPlan>,
    next: usize,
    current: Option<Reading>,
    done: u32,
    lines: u64,
    changed: bool,
}

/// The next retry of an early-ended live catch-up.
#[derive(Debug, Clone, Copy)]
struct Retry {
    at: Instant,
    /// 1 for the first retry.
    attempt: u32,
}

/// Delay before retry `attempt` (1-based): `first` doubling, at most `cap`.
fn retry_delay(first: Duration, cap: Duration, attempt: u32) -> Duration {
    let factor = 1u32 << attempt.saturating_sub(1).min(16);
    first.saturating_mul(factor).min(cap)
}

pub struct Worker {
    sh: Arc<Shared>,
    store: Store,
    rx: Receiver<WorkerMsg>,
    ledger: Ledger,
    live: Option<(PathBuf, String)>,
    live_pending: bool,
    backfill: Option<Backfill>,
    waiters: Vec<Sender<Value>>,
    next_waiters: Vec<Sender<Value>>,
    rerun: bool,
    retry: Option<Retry>,
    /// A moved live log whose settling ended early: the archive pass skips
    /// it until [`Worker::finish_rotated`] has finished it.
    settling: Option<String>,
    /// Moved logs of other channels that the archive pass reads through
    /// their channel's cursor, not under their own name (review finding 10).
    channel_settling: std::collections::HashSet<String>,
    /// Test hook ([`crate::LiveProbe::kill_after_batches`]): write nothing
    /// more, as if the process had been killed.
    killed: bool,
}

enum Flow {
    Continue,
    Stop,
}

impl Worker {
    pub fn new(sh: Arc<Shared>, store: Store, rx: Receiver<WorkerMsg>, ledger: Ledger) -> Self {
        Worker {
            sh,
            store,
            rx,
            ledger,
            live: None,
            live_pending: false,
            backfill: None,
            waiters: Vec::new(),
            next_waiters: Vec::new(),
            rerun: false,
            retry: None,
            settling: None,
            channel_settling: std::collections::HashSet::new(),
            killed: false,
        }
    }

    pub fn run(mut self) {
        self.run_loop();
        self.finish_live_session();
    }

    /// On the way out: store the live log's session row if its pilot is
    /// known, rather than wait for the game to move the file.
    fn finish_live_session(&mut self) {
        let Some((_, key)) = self.live.clone() else {
            return;
        };
        if self.killed {
            return;
        }
        match self.store.finish_session(&key) {
            Ok(Some(counts)) => {
                self.sh.set_counts(counts.clone());
                self.sh.invalidate_history_caches();
                self.sh.bus.publish(BusMessage::HistoryUpdated(counts));
            }
            Ok(None) => {}
            Err(e) => self.note_error(format!("{key}: {e}")),
        }
    }

    fn run_loop(&mut self) {
        // Nothing to do until the engine has opened the live tail.
        loop {
            match self.rx.recv() {
                Ok(WorkerMsg::Live(p)) => {
                    let key = canonical_key(&p);
                    self.live = Some((p, key));
                    break;
                }
                Ok(WorkerMsg::Sync(w)) => {
                    self.rerun = true;
                    self.next_waiters.extend(w);
                }
                Ok(WorkerMsg::LiveDirty) => {}
                Ok(WorkerMsg::Shutdown) | Err(_) => return,
            }
        }
        self.live_catch_up();
        if self.sh.cfg.backfill || self.rerun {
            self.rerun = false;
            self.waiters = std::mem::take(&mut self.next_waiters);
            self.start_backfill();
        }
        loop {
            if self.sh.stopping() {
                return;
            }
            // Live work first.
            loop {
                match self.rx.try_recv() {
                    Ok(m) => {
                        if let Flow::Stop = self.on_msg(m) {
                            return;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                }
            }
            if self.retry.is_some_and(|r| r.at <= Instant::now()) {
                self.live_pending = true;
            }
            if self.live_pending {
                self.live_pending = false;
                self.live_catch_up();
                continue;
            }
            if self.backfill.is_some() {
                self.backfill_step();
                continue;
            }
            // Idle: block, or sleep until a pending retry is due.
            let next = match self.retry {
                None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(r) => self
                    .rx
                    .recv_timeout(r.at.saturating_duration_since(Instant::now())),
            };
            match next {
                Ok(m) => {
                    if let Flow::Stop = self.on_msg(m) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn on_msg(&mut self, m: WorkerMsg) -> Flow {
        match m {
            WorkerMsg::Shutdown => return Flow::Stop,
            WorkerMsg::Live(p) => {
                let key = canonical_key(&p);
                self.live = Some((p, key));
                self.live_pending = true;
            }
            WorkerMsg::LiveDirty => self.live_pending = true,
            WorkerMsg::Sync(w) => {
                self.live_pending = true;
                if self.backfill.is_some() {
                    self.rerun = true;
                    self.next_waiters.extend(w);
                } else {
                    self.waiters.extend(w);
                    self.start_backfill();
                }
            }
        }
        Flow::Continue
    }

    /// [`Worker::sync_live`], then arm, re-arm or clear the retry timer.
    fn live_catch_up(&mut self) {
        let ok = self.sync_live();
        if ok || self.sh.stopping() {
            self.retry = None;
            return;
        }
        let t = &self.sh.tuning;
        let attempt = self.retry.map_or(1, |r| r.attempt + 1);
        if attempt > t.live_retry_attempts {
            self.retry = None;
            self.note_error(format!(
                "live log catch-up still failing after {} retries; waiting for new lines",
                t.live_retry_attempts
            ));
            return;
        }
        let delay = retry_delay(t.live_retry_first, t.live_retry_cap, attempt);
        self.retry = Some(Retry {
            at: Instant::now() + delay,
            attempt,
        });
    }

    /// Ingest one batch from `r`. Returns true when the file is finished,
    /// and the lines read. A failed read or ingest also ends the file; it
    /// sets `r.failed`.
    fn ingest_batch(&mut self, r: &mut Reading) -> (bool, u64) {
        let max = self.sh.tuning.batch_lines.max(1);
        let mut lines: Vec<ParsedLine> = Vec::with_capacity(max.min(4096));
        let mut eof = false;
        let mut failed = false;
        let mut last_end: Option<u64> = None;
        while lines.len() < max {
            match r.reader.next() {
                None => {
                    eof = true;
                    break;
                }
                Some(Ok(l)) => {
                    last_end = Some(l.end_offset);
                    if let Some(p) = gc_parse::parse_line_current(&l.text) {
                        lines.push(p);
                    }
                }
                Some(Err(_)) => {
                    failed = true;
                    r.failed = true;
                    break;
                }
            }
        }
        let mut cursor: FileCursor = r.reader.cursor();
        cursor.path.clone_from(&r.key);
        // The reader splits a whole read buffer at a time, so its cursor can
        // already be past lines it holds for the next batch. Store the end of
        // the last line in this batch instead, so a stop between batches
        // resumes there rather than skipping those lines. Mid-file cursors
        // carry no mtime, as the reader's own do.
        if let Some(end) = last_end.filter(|&e| !eof && e < cursor.offset) {
            cursor.offset = end;
            cursor.size = end;
            cursor.mtime_ms = -1.0;
        }
        let batch = IngestBatch {
            cursor: &cursor,
            from_offset: r.from,
            lines: &lines,
            at_eof: eof && !failed && !r.defer_session,
            utc_offset_minutes: self.sh.utc_offset(),
        };
        let finishing = eof && !failed;
        let note_live = r.note_live.as_ref().map(LiveIdent::to_store);
        let note_channel = r.note_channel.as_ref().map(LiveIdent::to_store);
        let note = LiveNote {
            live: note_live.as_ref(),
            covered: r.cover.as_ref().filter(|_| finishing),
            channel: note_channel.as_ref(),
        };
        match self.store.ingest_with(&batch, &note) {
            Ok(out) => {
                r.from = cursor.offset;
                if let Some(l) = r.note_live.take() {
                    self.ledger.live = Some(l);
                }
                if let Some(l) = r.note_channel.take() {
                    self.ledger.channels.insert(l.key.clone(), l);
                }
                if finishing {
                    if let Some(c) = &r.cover {
                        self.mark_covered(c);
                    }
                }
                self.probe_after_batch();
                let live = self.live.as_ref().is_some_and(|(_, k)| *k == r.key);
                let faults = self.sh.cfg.observers.feed(&crate::observe::ObservedBatch {
                    source: &r.key,
                    role: r.role,
                    live,
                    lines: &lines,
                    replay: false,
                    end_of_file: finishing && r.role != LogRole::Live,
                });
                for f in faults {
                    self.sh.lock_sync().error = Some(module_off_text(&f));
                }
                // Heat cells are history too (analytics heatcells), so a
                // heat-only batch is announced like a new row.
                if out.changed || out.heat_changed {
                    self.sh.set_counts(out.counts.clone());
                    self.sh.invalidate_history_caches();
                    self.sh.bus.publish(BusMessage::HistoryUpdated(out.counts));
                }
                (eof || failed, lines.len() as u64)
            }
            Err(e) => {
                r.failed = true;
                self.note_error(format!("{}: {e}", r.key));
                (true, 0)
            }
        }
    }

    /// Test hook ([`crate::LiveProbe::stop_after_batches`]): after a stored
    /// batch, count down and act as if the app were closed at zero.
    fn probe_after_batch(&mut self) {
        let Some(p) = self.sh.tuning.live_probe.clone() else {
            return;
        };
        for (counter, kill) in [
            (&p.stop_after_batches, false),
            (&p.kill_after_batches, true),
        ] {
            let n = counter.load(Ordering::SeqCst);
            if n == 0 {
                continue;
            }
            counter.store(n - 1, Ordering::SeqCst);
            if n == 1 {
                self.killed |= kill;
                self.sh.stop.store(true, Ordering::Release);
                p.halted.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Test hook ([`crate::LiveProbe::fail_settle_batch`]): true when batch
    /// `n` (1-based) of settling a rotated log is to fail.
    fn probe_fail_settle(&self, n: u32) -> bool {
        self.sh.tuning.live_probe.as_ref().is_some_and(|p| {
            p.fail_settle_batch
                .compare_exchange(n, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        })
    }

    fn note_error(&self, e: String) {
        eprintln!("gc-core: {e}");
        self.sh.lock_sync().error = Some(e);
    }

    /// Catch the store up with the live log, handling rotation first.
    /// False when it ended early (and may be retried).
    fn sync_live(&mut self) -> bool {
        let Some((path, key)) = self.live.clone() else {
            return true;
        };
        if let Some(p) = &self.sh.tuning.live_probe {
            p.runs.fetch_add(1, Ordering::SeqCst);
            let mut n = p.fail_next.load(Ordering::SeqCst);
            let injected = loop {
                if n == 0 {
                    break false;
                }
                match p
                    .fail_next
                    .compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst)
                {
                    Ok(_) => break true,
                    Err(now) => n = now,
                }
            };
            if injected {
                self.note_error("live catch-up ended early (injected by a test)".into());
                return false;
            }
        }
        let Ok(st) = gc_tail::stat(&path) else {
            return false; // missing (not yet created, or mid-rotation)
        };
        let header = read_header(&path);
        let cur = self.store.cursor(&key).ok().flatten();
        let prev = self.ledger.live.clone().filter(|l| l.key == key);
        let id_changed = prev
            .as_ref()
            .is_some_and(|p| matches!((p.id, st.id), (Some(a), Some(b)) if a != b));
        let header_changed = prev
            .as_ref()
            .is_some_and(|p| matches!((&p.header, &header), (Some(a), Some(b)) if a != b));
        let shrunk = cur.as_ref().is_some_and(|c| st.size < c.offset);
        let replaced = id_changed || header_changed || shrunk;
        if replaced {
            if let (Some(p), Some(c)) = (&prev, &cur) {
                if !self.finish_rotated(&path, p, c) {
                    // Keep the old identity and the cursor inside the moved
                    // log: the retry (or the next start) resumes it before
                    // the new file starts a pass under the same cursor.
                    return false;
                }
            }
        }
        let start = if replaced {
            Some(0)
        } else {
            match &cur {
                None => Some(0),
                Some(c) if st.size < c.size || c.offset > st.size => Some(0),
                Some(c) if st.size == c.size && same_mtime(st.mtime_ms, c.mtime_ms) => None,
                Some(c) => Some(c.offset),
            }
        };
        let now = LiveIdent {
            key: key.clone(),
            id: st.id,
            header,
        };
        // The new identity is stored with the first batch read under it
        // (review finding 5), so rows and identity cannot disagree.
        let note_live = (self.ledger.live.as_ref() != Some(&now)).then(|| now.clone());
        let mut ok = true;
        if let Some(start) = start {
            match ArchiveReader::open(&path, LogRole::Live, start) {
                Ok(reader) => {
                    // The game may still be writing the last line: hold it.
                    let mut r = Reading {
                        reader: reader.include_unterminated_tail(false),
                        role: LogRole::Live,
                        key: key.clone(),
                        from: start,
                        failed: false,
                        note_live,
                        cover: None,
                        defer_session: true,
                        note_channel: None,
                    };
                    loop {
                        let (done, _) = self.ingest_batch(&mut r);
                        if done || self.sh.stopping() {
                            break;
                        }
                    }
                    ok = !r.failed;
                }
                Err(e) => {
                    self.note_error(format!("{}: {e}", path.display()));
                    ok = false;
                }
            }
        }
        // Nothing was read (or no batch was stored): store a changed identity
        // on its own. A failed first pass over a new file keeps the old
        // identity, so the next try sees the replacement again instead of
        // resuming the new file at the old file's offset.
        if ok && !self.killed && self.ledger.live.as_ref() != Some(&now) {
            match self.store.set_live_log(&now.to_store()) {
                Ok(()) => self.ledger.live = Some(now),
                Err(e) => {
                    self.note_error(format!("{}: {e}", now.key));
                    ok = false;
                }
            }
        }
        ok
    }

    /// The live log was replaced. If its old content now sits in
    /// `logbackups`, consume the rest of it through the live cursor and mark
    /// it covered so the archive pass skips it.
    ///
    /// False when that ended early (the app is closing, or a read or
    /// database write failed): the file is then not marked covered, so the
    /// caller must not start the new file's pass, and the next try resumes
    /// from the live cursor (review finding 1).
    fn finish_rotated(&mut self, live: &Path, prev: &LiveIdent, cur: &FileCursor) -> bool {
        let Some(dir) = gc_tail::logbackups_beside(live) else {
            return true;
        };
        let Some(found) = find_rotated(&dir, prev, cur.offset) else {
            return true; // gone: nothing left to read
        };
        let bkey = canonical_key(&found);
        if self.ledger.covered.contains_key(&bkey) {
            self.settling = None;
            return true;
        }
        if self.store.cursor(&bkey).ok().flatten().is_some() {
            self.settling = None;
            return true; // already read as an archive file; nothing to add
        }
        // Until it is covered, the archive pass must not read it under its
        // own name as well.
        self.settling = Some(bkey.clone());
        let Ok(st) = gc_tail::stat(&found) else {
            return false;
        };
        let finished = match ArchiveReader::open(&found, LogRole::Backup, cur.offset) {
            Ok(reader) => {
                let mut r = Reading {
                    reader: reader.include_unterminated_tail(true),
                    role: LogRole::Backup,
                    key: prev.key.clone(),
                    from: cur.offset,
                    failed: false,
                    note_live: None,
                    cover: Some(CoveredLog {
                        path: bkey.clone(),
                        size: st.size,
                        mtime_ms: st.mtime_ms,
                    }),
                    defer_session: false,
                    note_channel: None,
                };
                let mut n = 0u32;
                let mut done = false;
                loop {
                    n += 1;
                    if self.probe_fail_settle(n) {
                        r.failed = true;
                        self.note_error(format!("{}: write failed (injected by a test)", r.key));
                        break;
                    }
                    (done, _) = self.ingest_batch(&mut r);
                    if done || self.sh.stopping() {
                        break;
                    }
                }
                done && !r.failed
            }
            Err(e) => {
                self.note_error(format!("{}: {e}", found.display()));
                false
            }
        };
        if !finished || self.killed {
            return false;
        }
        // The batch that finished it also stored it as covered (and
        // `mark_covered` noted it).
        self.settling = None;
        self.sh.invalidate_history_caches();
        true
    }

    /// A moved log was stored as covered with the batch that finished it.
    fn mark_covered(&mut self, c: &CoveredLog) {
        self.ledger
            .covered
            .insert(c.path.clone(), (c.size, c.mtime_ms));
        self.sh
            .lock_covered()
            .insert(c.path.clone(), (c.size, c.mtime_ms));
        self.channel_settling.remove(&c.path);
    }

    fn start_backfill(&mut self) {
        {
            let mut s = self.sh.lock_sync();
            s.status = "running";
            s.files = 0;
            s.file_index = 0;
            s.lines = 0;
            s.current_file = None;
            s.started_at = Some(iso_now());
            s.finished_at = None;
            s.error = None;
        }
        self.backfill = Some(Backfill {
            files: None,
            channels: HashMap::new(),
            next: 0,
            current: None,
            done: 0,
            lines: 0,
            changed: false,
        });
    }

    /// One unit of archive work: discovery, opening a file, or one batch.
    fn backfill_step(&mut self) {
        let Some(mut bf) = self.backfill.take() else {
            return;
        };
        if bf.files.is_none() {
            let (files, channels) = self.discover();
            bf.channels = channels;
            let total = files.len() as u32;
            self.sh.lock_sync().files = u64::from(total);
            self.sh
                .bus
                .publish(BusMessage::ArchiveProgress { done: 0, total });
            bf.files = Some(files);
            self.backfill = Some(bf);
            return;
        }
        let total = bf.files.as_ref().map_or(0, Vec::len) as u32;
        if let Some(mut r) = bf.current.take() {
            let before = self.sh.counts();
            let (finished, n) = self.ingest_batch(&mut r);
            bf.lines += n;
            bf.changed |= self.sh.counts() != before;
            self.sh.lock_sync().lines = bf.lines;
            if let Some(plan) = bf.channels.get_mut(&r.key).filter(|_| r.cover.is_some()) {
                // Settling a channel's moved log (counted with its file).
                if finished {
                    plan.settle = None;
                    plan.blocked = r.failed || self.killed;
                } else {
                    bf.current = Some(r);
                }
                self.backfill = Some(bf);
                return;
            }
            if finished {
                bf.done += 1;
                self.sh.lock_sync().file_index = u64::from(bf.done);
                self.sh.bus.publish(BusMessage::ArchiveProgress {
                    done: bf.done,
                    total,
                });
                self.sh.invalidate_history_caches();
            } else {
                bf.current = Some(r);
            }
            self.backfill = Some(bf);
            return;
        }
        let files = bf.files.as_ref().expect("discovered");
        if bf.next < files.len() {
            let (path, key, role) = files[bf.next].clone();
            if let Some(plan) = bf.channels.get(&key).cloned() {
                if plan.blocked {
                    bf.next += 1;
                    bf.done += 1;
                    self.sh.lock_sync().file_index = u64::from(bf.done);
                    self.sh.bus.publish(BusMessage::ArchiveProgress {
                        done: bf.done,
                        total,
                    });
                    self.backfill = Some(bf);
                    return;
                }
                if let Some((backup, bkey)) = &plan.settle {
                    // First the rest of the moved copy, under this file's
                    // cursor; this file comes next (same index).
                    match self.open_channel_settle(&key, backup, bkey) {
                        Some(r) => bf.current = Some(r),
                        None => {
                            if let Some(p) = bf.channels.get_mut(&key) {
                                p.settle = None;
                                p.blocked = true;
                            }
                        }
                    }
                    self.backfill = Some(bf);
                    return;
                }
            }
            bf.next += 1;
            // The live log may have rotated since discovery.
            if self.skip_in_archive(&key) {
                bf.done += 1;
                self.sh.lock_sync().file_index = u64::from(bf.done);
                self.sh.bus.publish(BusMessage::ArchiveProgress {
                    done: bf.done,
                    total,
                });
                self.backfill = Some(bf);
                return;
            }
            self.sh.lock_sync().current_file =
                path.file_name().map(|n| n.to_string_lossy().to_string());
            let plan = bf.channels.get(&key);
            // A replaced channel log starts a new pass from byte 0.
            let opened = if plan.is_some_and(|p| p.restart) {
                ArchiveReader::open(&path, role, 0).map(Some)
            } else {
                let cursor = self.store.cursor(&key).ok().flatten();
                ArchiveReader::from_cursor(&path, role, cursor.as_ref())
            };
            let note_channel = plan
                .filter(|p| self.ledger.channels.get(&key) != Some(&p.now))
                .map(|p| p.now.clone());
            if let (Ok(None), Some(now)) = (&opened, &note_channel) {
                // Nothing new to read: store a changed identity on its own.
                match self.store.set_channel_log(&now.to_store()) {
                    Ok(()) => {
                        self.ledger.channels.insert(key.clone(), now.clone());
                    }
                    Err(e) => self.note_error(format!("{key}: {e}")),
                }
            }
            match opened {
                Ok(Some(reader)) => {
                    // 0 for a new pass, else the stored offset.
                    let from = reader.cursor().offset;
                    // Closed archives end where they end; another channel's
                    // Game.log may still be written, so hold its last line.
                    let include_tail = role != LogRole::Live;
                    bf.current = Some(Reading {
                        reader: reader.include_unterminated_tail(include_tail),
                        role,
                        key,
                        from,
                        failed: false,
                        note_live: None,
                        cover: None,
                        defer_session: false,
                        note_channel,
                    });
                }
                Ok(None) | Err(_) => {
                    bf.done += 1;
                    self.sh.lock_sync().file_index = u64::from(bf.done);
                    self.sh.bus.publish(BusMessage::ArchiveProgress {
                        done: bf.done,
                        total,
                    });
                }
            }
            self.backfill = Some(bf);
            return;
        }
        // Pass finished.
        {
            let mut s = self.sh.lock_sync();
            s.status = "done";
            s.current_file = None;
            s.finished_at = Some(iso_now());
        }
        self.sh.invalidate_history_caches();
        let result = json!({ "changed": bf.changed, "files": total, "lines": bf.lines });
        for w in self.waiters.drain(..) {
            let _ = w.send(result.clone());
        }
        if self.rerun {
            self.rerun = false;
            self.waiters = std::mem::take(&mut self.next_waiters);
            self.start_backfill();
        }
    }

    /// A moved live log read (or being read) through the live cursor, or
    /// through another channel's cursor.
    fn skip_in_archive(&self, key: &str) -> bool {
        self.ledger.covered.contains_key(key)
            || self.settling.as_deref() == Some(key)
            || self.channel_settling.contains(key)
    }

    /// A reader for the rest of another channel's moved log, from where
    /// that channel's cursor stopped. `None` if it cannot be read now.
    fn open_channel_settle(&mut self, key: &str, backup: &Path, bkey: &str) -> Option<Reading> {
        let cur = self.store.cursor(key).ok().flatten()?;
        let st = gc_tail::stat(backup).ok()?;
        let reader = match ArchiveReader::open(backup, LogRole::Backup, cur.offset) {
            Ok(r) => r,
            Err(e) => {
                self.note_error(format!("{}: {e}", backup.display()));
                return None;
            }
        };
        self.sh.lock_sync().current_file =
            backup.file_name().map(|n| n.to_string_lossy().to_string());
        Some(Reading {
            reader: reader.include_unterminated_tail(true),
            role: LogRole::Backup,
            key: key.to_string(),
            from: cur.offset,
            failed: false,
            note_live: None,
            cover: Some(CoveredLog {
                path: bkey.to_string(),
                size: st.size,
                mtime_ms: st.mtime_ms,
            }),
            defer_session: false,
            note_channel: None,
        })
    }

    /// Identity and header matching for another channel's `Game.log`, as
    /// [`Worker::sync_live`] does for the followed one (review finding 10).
    fn plan_channel(&mut self, path: &Path, key: &str) -> Option<ChannelPlan> {
        let st = gc_tail::stat(path).ok()?;
        let header = read_header(path);
        let cur = self.store.cursor(key).ok().flatten();
        let prev = self.ledger.channels.get(key).cloned();
        let id_changed = prev
            .as_ref()
            .is_some_and(|p| matches!((p.id, st.id), (Some(a), Some(b)) if a != b));
        let header_changed = prev
            .as_ref()
            .is_some_and(|p| matches!((&p.header, &header), (Some(a), Some(b)) if a != b));
        let shrunk = cur.as_ref().is_some_and(|c| st.size < c.offset);
        let restart = id_changed || header_changed || shrunk;
        let mut settle = None;
        if restart {
            if let (Some(p), Some(c), Some(dir)) = (&prev, &cur, gc_tail::logbackups_beside(path)) {
                if let Some(found) = find_rotated(&dir, p, c.offset) {
                    let bkey = canonical_key(&found);
                    let read = self.ledger.covered.contains_key(&bkey)
                        || self.store.cursor(&bkey).ok().flatten().is_some();
                    if !read {
                        self.channel_settling.insert(bkey.clone());
                        settle = Some((found, bkey));
                    }
                }
            }
        }
        Some(ChannelPlan {
            settle,
            restart,
            blocked: false,
            now: LiveIdent {
                key: key.to_string(),
                id: st.id,
                header,
            },
        })
    }

    /// Every archive file to fold, oldest first, minus the live log, the
    /// backups it already covers and any file that is the live log under
    /// another name.
    fn discover(&mut self) -> (Vec<ArchiveItem>, HashMap<String, ChannelPlan>) {
        let live_key = self.live.as_ref().map(|(_, k)| k.clone());
        let live_id = self
            .live
            .as_ref()
            .and_then(|(p, _)| gc_tail::stat(p).ok())
            .and_then(|s| s.id);
        let mut found: Vec<gc_tail::CorpusFile> = Vec::new();
        for f in gc_tail::discover_corpus(self.sh.corpus_options()) {
            if self.sh.stopping() {
                break;
            }
            found.push(f);
        }
        let mut entries: Vec<CorpusEntry> = Vec::with_capacity(found.len() + 1);
        if let Some(k) = &live_key {
            entries.push(CorpusEntry {
                path: k.clone(),
                role: LogRole::Live,
            });
        }
        gc_tail::sort_oldest_first(&mut found);
        // Other channels' Game.log first: their moved copies are read
        // through them, not on their own.
        self.channel_settling.clear();
        let mut channels = HashMap::new();
        for f in &found {
            let key = canonical_key(&f.path);
            if f.role != LogRole::Live || Some(&key) == live_key.as_ref() {
                continue;
            }
            if live_id.is_some() && gc_tail::stat(&f.path).ok().and_then(|s| s.id) == live_id {
                continue;
            }
            if let Some(plan) = self.plan_channel(&f.path, &key) {
                channels.insert(key, plan);
            }
        }
        let mut out = Vec::with_capacity(found.len());
        for f in found {
            let key = canonical_key(&f.path);
            if !entries.iter().any(|e| e.path == key) {
                entries.push(CorpusEntry {
                    path: key.clone(),
                    role: f.role,
                });
            }
            if Some(&key) == live_key.as_ref() || self.skip_in_archive(&key) {
                continue;
            }
            if live_id.is_some() && gc_tail::stat(&f.path).ok().and_then(|s| s.id) == live_id {
                continue;
            }
            out.push((f.path, key, f.role));
        }
        *self.sh.lock_files() = entries;
        (out, channels)
    }
}

/// The backup that holds the old live log: same file identity, else the
/// same header line, and at least as long as what was already consumed.
fn find_rotated(dir: &Path, prev: &LiveIdent, consumed: u64) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut candidates: Vec<(PathBuf, gc_tail::Stat)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("log")))
        .filter_map(|p| gc_tail::stat(&p).ok().map(|s| (p, s)))
        .filter(|(_, s)| s.size >= consumed)
        .collect();
    if let Some(id) = prev.id {
        if let Some((p, _)) = candidates.iter().find(|(_, s)| s.id == Some(id)) {
            return Some(p.clone());
        }
    }
    let header = prev.header.as_ref()?;
    // Newest first: a rotated log is usually the latest backup.
    candidates.sort_by(|a, b| b.1.mtime_ms.total_cmp(&a.1.mtime_ms));
    candidates
        .into_iter()
        .take(HEADER_SCAN_MAX)
        .find(|(p, _)| read_header(p).as_ref() == Some(header))
        .map(|(p, _)| p)
}

/// Feed one observer every known log file again (see [`crate::Core::replay`]).
/// Archive files first (oldest first, as discovery lists them), then the
/// live log up to its last complete line; the live log comes first for an
/// observer that asks ([`crate::LineObserver::replay_live_first`]), and
/// archive files written before
/// [`crate::LineObserver::replay_since_ms`] are skipped. Tells
/// the observer how many files are read as it goes. Stops early on
/// shutdown.
pub(crate) fn replay(sh: &crate::Shared, obs: &crate::observe::Found) {
    let mut files: Vec<(PathBuf, String, LogRole)> = sh
        .lock_files()
        .iter()
        .filter(|e| e.role != LogRole::Live)
        .map(|e| (PathBuf::from(&e.path), e.path.clone(), e.role))
        .collect();
    if let Some(live) = sh.log_loc().path {
        let p = PathBuf::from(&live);
        let key = canonical_key(&p);
        files.retain(|(_, k, _)| *k != key);
        files.push((p, key, LogRole::Live));
    }
    let off = |o: crate::observe::Outcome| {
        if let crate::observe::Outcome::Fault(f) = o {
            sh.lock_sync().error = Some(module_off_text(&f));
            true
        } else {
            false
        }
    };
    let mut live_first = false;
    let mut since = None;
    if off(obs.call(|g| {
        g.on_replay_start();
        live_first = g.replay_live_first();
        since = g.replay_since_ms();
    })) {
        return;
    }
    if let Some(since) = since {
        // A file whose date cannot be read is kept.
        files.retain(|(p, _, role)| {
            *role == LogRole::Live
                || std::fs::metadata(p)
                    .and_then(|m| m.modified())
                    .map_or(true, |t| crate::time::ms_of(t) >= since)
        });
    }
    if live_first && files.last().is_some_and(|f| f.2 == LogRole::Live) {
        files.rotate_right(1);
    }
    let total = files.len();
    let batch = sh.tuning.batch_lines.max(1);
    for (done, (path, key, role)) in files.into_iter().enumerate() {
        if sh.stopping() || off(obs.call(|g| g.on_replay_progress(done, total))) {
            break;
        }
        let Ok(reader) = ArchiveReader::open(&path, role, 0) else {
            continue;
        };
        let mut reader = reader.include_unterminated_tail(role != LogRole::Live);
        let mut lines: Vec<ParsedLine> = Vec::with_capacity(batch.min(4096));
        loop {
            let next = reader.next();
            let end = !matches!(next, Some(Ok(_)));
            if let Some(Ok(l)) = next {
                if let Some(p) = gc_parse::parse_line_current(&l.text) {
                    lines.push(p);
                }
            }
            if lines.len() >= batch || (end && !lines.is_empty()) {
                let o = obs.call(|g| {
                    g.on_lines(&crate::observe::ObservedBatch {
                        source: &key,
                        role,
                        live: role == LogRole::Live,
                        lines: &lines,
                        replay: true,
                        end_of_file: end && role != LogRole::Live,
                    });
                });
                if off(o) {
                    return;
                }
                lines.clear();
            }
            if end || sh.stopping() {
                break;
            }
        }
    }
    if !sh.stopping() {
        obs.call(|g| g.on_replay_progress(total, total));
    }
    off(obs.call(|g| g.on_replay_end()));
}

/// The `historySync.error` text for a module switched off after a panic.
fn module_off_text(f: &crate::observe::ObserverFault) -> String {
    format!(
        "module {} switched off after an internal error: {}",
        f.name, f.error
    )
}

#[cfg(test)]
mod tests {
    use super::retry_delay;
    use std::time::Duration;

    #[test]
    fn retry_delay_doubles_up_to_the_cap() {
        let ms = Duration::from_millis;
        let d: Vec<Duration> = (1..=6).map(|a| retry_delay(ms(250), ms(3000), a)).collect();
        assert_eq!(
            d,
            [ms(250), ms(500), ms(1000), ms(2000), ms(3000), ms(3000)]
        );
        assert_eq!(retry_delay(ms(250), ms(3000), u32::MAX), ms(3000));
    }
}
