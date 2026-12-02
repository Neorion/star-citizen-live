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
//!    new pass from byte 0.
//! 3. **Archive backfill.** Discover the archive, oldest first, one batch of
//!    up to `batch_lines` lines per step, checking for live work between
//!    steps.

use crate::corpus::CorpusEntry;
use crate::time::iso_now;
use crate::Shared;
use gc_model::{BusMessage, FileCursor, LogRole, ParsedLine};
use gc_store::{IngestBatch, Store};
use gc_tail::{canonical_key, ArchiveReader, FileId};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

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

/// What the worker remembers about the live log between runs
/// (`<data_dir>/live-log.json`).
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    file: PathBuf,
    live: Option<LiveIdent>,
    covered: HashMap<String, (u64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
struct LiveIdent {
    key: String,
    id: Option<FileId>,
    header: Option<String>,
}

impl Ledger {
    pub fn load(data_dir: &Path) -> Ledger {
        let file = data_dir.join(LEDGER_FILE);
        let mut l = Ledger {
            file,
            ..Default::default()
        };
        let Some(v) = std::fs::read_to_string(&l.file)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        else {
            return l;
        };
        if let Some(live) = v.get("live").filter(|x| x.is_object()) {
            let id = live.get("id").and_then(Value::as_array).and_then(|a| {
                Some(FileId(
                    a.first()?.as_str()?.parse().ok()?,
                    a.get(1)?.as_str()?.parse().ok()?,
                ))
            });
            if let Some(key) = live.get("path").and_then(Value::as_str) {
                l.live = Some(LiveIdent {
                    key: key.to_string(),
                    id,
                    header: live
                        .get("header")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        if let Some(c) = v.get("covered").and_then(Value::as_object) {
            for (k, e) in c {
                let size = e.get("size").and_then(Value::as_u64).unwrap_or(0);
                let mtime = e.get("mtimeMs").and_then(Value::as_f64).unwrap_or(0.0);
                l.covered.insert(k.clone(), (size, mtime));
            }
        }
        l
    }

    pub fn covered_map(&self) -> HashMap<String, (u64, f64)> {
        self.covered.clone()
    }

    fn save(&self) {
        let live = self.live.as_ref().map(|l| {
            json!({
                "path": l.key,
                // Strings: a u64 does not fit a JS number.
                "id": l.id.map(|FileId(a, b)| vec![a.to_string(), b.to_string()]),
                "header": l.header,
            })
        });
        let covered: serde_json::Map<String, Value> = self
            .covered
            .iter()
            .map(|(k, (s, m))| (k.clone(), json!({ "size": s, "mtimeMs": m })))
            .collect();
        let body = json!({ "live": live, "covered": covered });
        let tmp = self.file.with_extension("json.tmp");
        let ok = serde_json::to_string_pretty(&body)
            .ok()
            .and_then(|s| std::fs::write(&tmp, s).ok())
            .and_then(|()| std::fs::rename(&tmp, &self.file).ok());
        if ok.is_none() {
            eprintln!("gc-core: could not save {}", self.file.display());
        }
    }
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
}

struct Backfill {
    /// `None` until discovery ran.
    files: Option<Vec<(PathBuf, String, LogRole)>>,
    next: usize,
    current: Option<Reading>,
    done: u32,
    lines: u64,
    changed: bool,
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
        }
    }

    pub fn run(mut self) {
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
        self.sync_live();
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
            if self.live_pending {
                self.live_pending = false;
                self.sync_live();
                continue;
            }
            if self.backfill.is_some() {
                self.backfill_step();
                continue;
            }
            match self.rx.recv() {
                Ok(m) => {
                    if let Flow::Stop = self.on_msg(m) {
                        return;
                    }
                }
                Err(_) => return,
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

    /// Ingest one batch from `r`. Returns true when the file is finished.
    fn ingest_batch(&mut self, r: &mut Reading) -> (bool, u64) {
        let max = self.sh.tuning.batch_lines.max(1);
        let mut lines: Vec<ParsedLine> = Vec::with_capacity(max.min(4096));
        let mut eof = false;
        let mut failed = false;
        while lines.len() < max {
            match r.reader.next() {
                None => {
                    eof = true;
                    break;
                }
                Some(Ok(l)) => {
                    if let Some(p) = gc_parse::parse_line(&l.text) {
                        lines.push(p);
                    }
                }
                Some(Err(_)) => {
                    failed = true;
                    break;
                }
            }
        }
        let mut cursor: FileCursor = r.reader.cursor();
        cursor.path.clone_from(&r.key);
        let batch = IngestBatch {
            cursor: &cursor,
            from_offset: r.from,
            lines: &lines,
            at_eof: eof && !failed,
            utc_offset_minutes: self.sh.utc_offset(),
        };
        match self.store.ingest(&batch) {
            Ok(out) => {
                r.from = cursor.offset;
                let live = self.live.as_ref().is_some_and(|(_, k)| *k == r.key);
                self.sh.cfg.observers.feed(&crate::observe::ObservedBatch {
                    source: &r.key,
                    role: r.role,
                    live,
                    lines: &lines,
                    replay: false,
                });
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
                self.note_error(format!("{}: {e}", r.key));
                (true, 0)
            }
        }
    }

    fn note_error(&self, e: String) {
        eprintln!("gc-core: {e}");
        self.sh.lock_sync().error = Some(e);
    }

    /// Catch the store up with the live log, handling rotation first.
    fn sync_live(&mut self) {
        let Some((path, key)) = self.live.clone() else {
            return;
        };
        let Ok(st) = gc_tail::stat(&path) else {
            return; // missing (not yet created, or mid-rotation)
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
                self.finish_rotated(&path, p, c);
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
        if let Some(start) = start {
            match ArchiveReader::open(&path, LogRole::Live, start) {
                Ok(reader) => {
                    // The game may still be writing the last line: hold it.
                    let mut r = Reading {
                        reader: reader.include_unterminated_tail(false),
                        role: LogRole::Live,
                        key: key.clone(),
                        from: start,
                    };
                    loop {
                        let (done, _) = self.ingest_batch(&mut r);
                        if done || self.sh.stopping() {
                            break;
                        }
                    }
                }
                Err(e) => self.note_error(format!("{}: {e}", path.display())),
            }
        }
        let now = LiveIdent {
            key,
            id: st.id,
            header,
        };
        if self.ledger.live.as_ref() != Some(&now) {
            self.ledger.live = Some(now);
            self.ledger.save();
        }
    }

    /// The live log was replaced. If its old content now sits in
    /// `logbackups`, consume the rest of it through the live cursor and mark
    /// it covered so the archive pass skips it.
    fn finish_rotated(&mut self, live: &Path, prev: &LiveIdent, cur: &FileCursor) {
        let Some(dir) = gc_tail::logbackups_beside(live) else {
            return;
        };
        let Some(found) = find_rotated(&dir, prev, cur.offset) else {
            return;
        };
        let bkey = canonical_key(&found);
        if self.ledger.covered.contains_key(&bkey) {
            return;
        }
        if self.store.cursor(&bkey).ok().flatten().is_some() {
            return; // already read as an archive file; nothing to add
        }
        let Ok(st) = gc_tail::stat(&found) else {
            return;
        };
        match ArchiveReader::open(&found, LogRole::Backup, cur.offset) {
            Ok(reader) => {
                let mut r = Reading {
                    reader: reader.include_unterminated_tail(true),
                    role: LogRole::Backup,
                    key: prev.key.clone(),
                    from: cur.offset,
                };
                loop {
                    let (done, _) = self.ingest_batch(&mut r);
                    if done || self.sh.stopping() {
                        break;
                    }
                }
            }
            Err(e) => {
                self.note_error(format!("{}: {e}", found.display()));
                return;
            }
        }
        self.ledger
            .covered
            .insert(bkey.clone(), (st.size, st.mtime_ms));
        self.ledger.save();
        self.sh.lock_covered().insert(bkey, (st.size, st.mtime_ms));
        self.sh.invalidate_history_caches();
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
            let files = self.discover();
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
            bf.next += 1;
            self.sh.lock_sync().current_file =
                path.file_name().map(|n| n.to_string_lossy().to_string());
            let cursor = self.store.cursor(&key).ok().flatten();
            match ArchiveReader::from_cursor(&path, role, cursor.as_ref()) {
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

    /// Every archive file to fold, oldest first, minus the live log, the
    /// backups it already covers and any file that is the live log under
    /// another name.
    fn discover(&mut self) -> Vec<(PathBuf, String, LogRole)> {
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
        let mut out = Vec::with_capacity(found.len());
        for f in found {
            let key = canonical_key(&f.path);
            if !entries.iter().any(|e| e.path == key) {
                entries.push(CorpusEntry {
                    path: key.clone(),
                    role: f.role,
                });
            }
            if Some(&key) == live_key.as_ref() || self.ledger.covered.contains_key(&key) {
                continue;
            }
            if live_id.is_some() && gc_tail::stat(&f.path).ok().and_then(|s| s.id) == live_id {
                continue;
            }
            out.push((f.path, key, f.role));
        }
        *self.sh.lock_files() = entries;
        out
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
/// live log up to its last complete line. Stops early on shutdown.
pub(crate) fn replay(sh: &crate::Shared, obs: &crate::observe::SharedObserver) {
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
    if let Ok(mut g) = obs.lock() {
        g.on_replay_start();
    }
    let batch = sh.tuning.batch_lines.max(1);
    for (path, key, role) in files {
        if sh.stopping() {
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
                if let Some(p) = gc_parse::parse_line(&l.text) {
                    lines.push(p);
                }
            }
            if lines.len() >= batch || (end && !lines.is_empty()) {
                if let Ok(mut g) = obs.lock() {
                    g.on_lines(&crate::observe::ObservedBatch {
                        source: &key,
                        role,
                        live: role == LogRole::Live,
                        lines: &lines,
                        replay: true,
                    });
                }
                lines.clear();
            }
            if end || sh.stopping() {
                break;
            }
        }
    }
    if let Ok(mut g) = obs.lock() {
        g.on_replay_end();
    }
}
