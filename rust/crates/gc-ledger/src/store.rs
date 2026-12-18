//! The shared ledger: the gc-core line observer that feeds it, its pairing
//! contexts, and its file `data_dir/ledger/ledger.json`.
//!
//! - Live lines pair in one context (`live`). Archive (backfill) files and
//!   replayed files each pair in their own context, so a replay never
//!   disturbs the live tail, and the last kiosk never carries over between
//!   files.
//! - An archive file's open requests become `Unknown` when the next file
//!   starts, when it has been quiet for [`FILE_IDLE`], or at shutdown; a
//!   replayed file's when the next file starts or the replay ends. Live
//!   requests wait for their answer (oldest pushed out past
//!   [`crate::ledger::MAX_PENDING`]).
//! - Saves are atomic (temporary file, then rename). The write runs on a
//!   small saver thread, so the ingest thread only serialises. When:
//!   a live change within [`SAVE_SOON`]; the end of an archive file at
//!   once (the core's `end_of_file`); other archive changes at most every
//!   [`SAVE_EVERY`], and a change left over is saved that long after the
//!   last save even if no more lines come (a timer thread, idle when there
//!   is nothing to save); once at the end of a replay; and at shutdown
//!   (review finding 11: the store's bookmark is already past those lines,
//!   so a crash must not find them unsaved for long).

use crate::ledger::{Ctx, Ledger, Overrides, Row, Stats, Summary};
use crate::resolve::Seeds;
use gc_core::{LineObserver, ObservedBatch};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The observer name for `Action::Replay` / `Core::replay`.
pub const OBSERVER: &str = "ledger";
/// File name inside the ledger folder.
pub const FILE_NAME: &str = "ledger.json";
/// Least time between two saves of archive changes.
pub const SAVE_EVERY: Duration = Duration::from_secs(2);
/// Longest wait before a live change is saved (changes in that window are
/// saved together).
pub const SAVE_SOON: Duration = Duration::from_millis(500);
/// An archive file with no lines for this long is taken as finished.
pub const FILE_IDLE: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct StoreFile {
    version: u32,
    transactions: BTreeMap<String, Row>,
    commodity_names: BTreeMap<String, String>,
    overrides: Overrides,
}

enum SaveMsg {
    Write(Vec<u8>),
    Sync(mpsc::Sender<()>),
}

/// Writes snapshots in order on its own thread.
struct Saver {
    tx: Option<mpsc::Sender<SaveMsg>>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    fn start(file: PathBuf) -> Option<Saver> {
        let (tx, rx) = mpsc::channel::<SaveMsg>();
        let thread = std::thread::Builder::new()
            .name("gc-ledger-save".into())
            .spawn(move || {
                for m in rx {
                    match m {
                        SaveMsg::Write(bytes) => {
                            if let Err(e) = write_atomic(&file, &bytes) {
                                eprintln!("gc-ledger: save failed: {e}");
                            }
                        }
                        SaveMsg::Sync(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })
            .ok()?;
        Some(Saver {
            tx: Some(tx),
            thread: Some(thread),
        })
    }
    fn send(&self, m: SaveMsg) -> bool {
        self.tx.as_ref().is_some_and(|t| t.send(m).is_ok())
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Write `bytes` to `file` through `file.tmp` and a rename.
pub fn write_atomic(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, file)
}

/// The log file's name from a cursor key (never the path).
pub fn file_name_of(source: &str) -> String {
    source
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("log")
        .to_string()
}

/// Everything behind the [`LedgerHandle`] lock.
pub struct State {
    pub ledger: Ledger,
    live: Ctx,
    /// Archive files being read by the core's backfill, with last activity.
    files: HashMap<String, (Ctx, Instant)>,
    replays: HashMap<String, Ctx>,
    replay_source: Option<String>,
    /// True between `on_replay_start` and `on_replay_end`.
    pub replaying: bool,
    /// Files read by the current (or last) replay.
    pub replay_files: usize,
    /// The ledger file did not exist when it was opened.
    pub new_store: bool,
    /// An archive (non-live) batch arrived since start.
    pub backfill_seen: bool,
    /// A load or save problem worth showing.
    pub last_error: Option<String>,
    file: Option<PathBuf>,
    saver: Option<Saver>,
    saved_rev: u64,
    last_save: Option<Instant>,
    repaint: Option<egui::Context>,
    /// This state's own handle, for the save timer.
    me: Weak<Mutex<State>>,
    /// Wakes the save timer thread (started on first use).
    timer: Option<mpsc::Sender<Instant>>,
    /// When the timer will save next, if armed.
    save_at: Option<Instant>,
}

/// Saves `state` at each deadline it is sent. Not joined: it ends when the
/// state (which holds the sender) is dropped. It never keeps the state
/// alive between deadlines.
fn start_timer(state: Weak<Mutex<State>>) -> Option<mpsc::Sender<Instant>> {
    let (tx, rx) = mpsc::channel::<Instant>();
    std::thread::Builder::new()
        .name("gc-ledger-timer".into())
        .spawn(move || {
            let mut due: Option<Instant> = None;
            loop {
                let next = match due {
                    None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                    Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
                };
                match next {
                    Ok(t) => due = Some(due.map_or(t, |d| d.min(t))),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        due = None;
                        let Some(st) = state.upgrade() else { return };
                        let mut g = st.lock().unwrap_or_else(|p| p.into_inner());
                        g.save_at = None;
                        g.maybe_save(true);
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .ok()?;
    Some(tx)
}

impl State {
    fn new(ledger: Ledger, file: Option<PathBuf>) -> State {
        let saved_rev = ledger.rev();
        State {
            ledger,
            live: Ctx::new("live"),
            files: HashMap::new(),
            replays: HashMap::new(),
            replay_source: None,
            replaying: false,
            replay_files: 0,
            new_store: false,
            backfill_seen: false,
            last_error: None,
            file,
            saver: None,
            saved_rev,
            last_save: None,
            repaint: None,
            me: Weak::new(),
            timer: None,
            save_at: None,
        }
    }

    /// Save no later than `delay` from now (sooner if already armed).
    fn save_later(&mut self, delay: Duration) {
        if !self.dirty() || self.file.is_none() {
            return;
        }
        let at = Instant::now() + delay;
        if self.save_at.is_some_and(|t| t <= at) {
            return;
        }
        if self.timer.is_none() {
            self.timer = start_timer(self.me.clone());
        }
        if self.timer.as_ref().is_some_and(|t| t.send(at).is_ok()) {
            self.save_at = Some(at);
        }
    }

    /// After a change: save now if the last save is older than `every`,
    /// else when it will be.
    fn save_within(&mut self, every: Duration) {
        let since = self.last_save.map(|t| t.elapsed());
        match since {
            Some(e) if e < every => self.save_later(every.saturating_sub(e)),
            _ => self.maybe_save(true),
        }
    }

    pub fn dirty(&self) -> bool {
        self.ledger.rev() != self.saved_rev
    }

    pub fn stats(&self) -> Stats {
        self.ledger.stats(self.live.pending.len())
    }

    /// Rows matching the default query (or every row), newest first, and
    /// the `Success`-only summary.
    pub fn view(&self, include_non_success: bool) -> (Vec<Row>, Summary) {
        let q = crate::ledger::Query {
            include_non_success,
            ..Default::default()
        };
        let mut rows: Vec<Row> = self.ledger.query(&q).into_iter().cloned().collect();
        rows.reverse();
        let summary = self.ledger.summary(&crate::ledger::Query::default());
        (rows, summary)
    }

    fn snapshot(&self) -> Vec<u8> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Out<'a> {
            version: u32,
            transactions: &'a BTreeMap<String, Row>,
            commodity_names: &'a BTreeMap<String, String>,
            overrides: &'a Overrides,
        }
        serde_json::to_vec(&Out {
            version: 1,
            transactions: &self.ledger.transactions,
            commodity_names: &self.ledger.commodity_names,
            overrides: &self.ledger.overrides,
        })
        .unwrap_or_default()
    }

    /// Hand a snapshot to the saver when dirty and (`force` or the last
    /// save is older than [`SAVE_EVERY`]).
    pub fn maybe_save(&mut self, force: bool) {
        if !self.dirty() || self.file.is_none() {
            return;
        }
        if !force && self.last_save.is_some_and(|t| t.elapsed() < SAVE_EVERY) {
            return;
        }
        if self.saver.is_none() {
            self.saver = self.file.clone().and_then(Saver::start);
        }
        let bytes = self.snapshot();
        let sent = self
            .saver
            .as_ref()
            .is_some_and(|s| s.send(SaveMsg::Write(bytes)));
        if sent {
            self.saved_rev = self.ledger.rev();
            self.last_save = Some(Instant::now());
        }
    }

    fn repaint(&self, soon: bool) {
        if let Some(c) = &self.repaint {
            if soon {
                c.request_repaint_after(Duration::from_millis(250));
            } else {
                c.request_repaint();
            }
        }
    }

    fn flush_files(&mut self, keep: Option<&str>, idle_only: bool) {
        let stale: Vec<String> = self
            .files
            .iter()
            .filter(|(k, (_, t))| {
                Some(k.as_str()) != keep && (!idle_only || t.elapsed() >= FILE_IDLE)
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in stale {
            if let Some((mut c, _)) = self.files.remove(&k) {
                self.ledger.flush_pending(&mut c);
            }
        }
    }

    fn flush_replays(&mut self, keep: Option<&str>) {
        let done: Vec<String> = self
            .replays
            .keys()
            .filter(|k| Some(k.as_str()) != keep)
            .cloned()
            .collect();
        for k in done {
            if let Some(mut c) = self.replays.remove(&k) {
                self.ledger.flush_pending(&mut c);
            }
        }
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        let before = self.ledger.rev();
        self.flush_files(Some(b.source), true);
        let mut ctx = if b.replay {
            if self.replay_source.as_deref() != Some(b.source) {
                self.flush_replays(Some(b.source));
                self.replay_source = Some(b.source.to_string());
                self.replay_files += 1;
            }
            self.replays
                .remove(b.source)
                .unwrap_or_else(|| Ctx::new(file_name_of(b.source)))
        } else if b.live {
            std::mem::take(&mut self.live)
        } else {
            self.backfill_seen = true;
            // The core reads archive files one after another.
            self.flush_files(Some(b.source), false);
            self.files
                .remove(b.source)
                .map(|(c, _)| c)
                .unwrap_or_else(|| Ctx::new(file_name_of(b.source)))
        };
        for l in b.lines {
            self.ledger.observe(&l.raw, &mut ctx);
        }
        if b.replay {
            self.replays.insert(b.source.to_string(), ctx);
        } else if b.live {
            self.live = ctx;
        } else if b.end_of_file {
            // Nothing more comes from this file: settle what it left open.
            self.ledger.flush_pending(&mut ctx);
        } else {
            self.files
                .insert(b.source.to_string(), (ctx, Instant::now()));
        }
        if !self.replaying {
            if b.end_of_file {
                self.maybe_save(true);
            } else if b.live {
                self.save_within(SAVE_SOON);
            } else {
                self.save_within(SAVE_EVERY);
            }
        }
        if self.ledger.rev() != before {
            self.repaint(self.replaying);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.flush_files(None, false);
        self.flush_replays(None);
        // Let queued writes finish, then write the last state directly.
        self.saver.take();
        if self.dirty() {
            if let Some(f) = &self.file {
                if let Err(e) = write_atomic(f, &self.snapshot()) {
                    eprintln!("gc-ledger: final save failed: {e}");
                }
            }
        }
    }
}

/// A cheap, cloneable handle on the ledger, shared by the observer (on the
/// core's ingest thread) and the screen (on the UI thread).
#[derive(Clone)]
pub struct LedgerHandle(Arc<Mutex<State>>);

impl LedgerHandle {
    /// A ledger that lives in memory only.
    pub fn in_memory() -> Self {
        Self::wrap(State::new(Ledger::default(), None))
    }

    fn wrap(st: State) -> Self {
        let h = LedgerHandle(Arc::new(Mutex::new(st)));
        h.lock().me = Arc::downgrade(&h.0);
        h
    }

    /// Open (or start) the ledger in `dir` (`data_dir/ledger`). Nothing is
    /// written until there is something to save. A file that does not
    /// parse is moved aside to `ledger.json.bad`.
    pub fn open(dir: &Path) -> Self {
        Self::open_with(dir, Seeds::builtin())
    }

    pub fn open_with(dir: &Path, seeds: Seeds) -> Self {
        let file = dir.join(FILE_NAME);
        let mut ledger = Ledger::new(seeds);
        let mut error = None;
        let mut new_store = false;
        match std::fs::read(&file) {
            Ok(bytes) => match serde_json::from_slice::<StoreFile>(&bytes) {
                Ok(s) => {
                    ledger.transactions = s.transactions;
                    ledger.commodity_names = s.commodity_names;
                    ledger.overrides = s.overrides;
                    // Seeds may have grown since the rows were saved.
                    ledger.reresolve_all();
                }
                Err(e) => {
                    let _ = std::fs::rename(&file, dir.join(format!("{FILE_NAME}.bad")));
                    error = Some(format!(
                        "The saved ledger could not be read ({e}); starting a new one."
                    ));
                    new_store = true;
                }
            },
            Err(_) => new_store = true,
        }
        let mut st = State::new(ledger, Some(file));
        st.new_store = new_store;
        st.last_error = error;
        Self::wrap(st)
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Repaint this egui context when new rows arrive.
    pub fn set_repaint(&self, ctx: &egui::Context) {
        let mut st = self.lock();
        if st.repaint.is_none() {
            st.repaint = Some(ctx.clone());
        }
    }

    /// Save now and wait for the write (tests, shutdown hooks).
    pub fn flush(&self) {
        let rx = {
            let mut st = self.lock();
            st.maybe_save(true);
            let (tx, rx) = mpsc::channel();
            if !st.saver.as_ref().is_some_and(|s| s.send(SaveMsg::Sync(tx))) {
                return;
            }
            rx
        };
        let _ = rx.recv_timeout(Duration::from_secs(10));
    }

    /// Name a location (saved soon, applied to every matching row).
    pub fn learn_location(&self, id: &str, display: &str) {
        let mut st = self.lock();
        st.ledger.learn_location(id, display);
        st.maybe_save(true);
    }

    /// Name an item class or commodity GUID.
    pub fn learn_item(&self, id: &str, display: &str) {
        let mut st = self.lock();
        st.ledger.learn_item(id, display);
        st.maybe_save(true);
    }

    /// The gc-core observer that feeds this ledger.
    pub fn observer(&self) -> LedgerObserver {
        LedgerObserver(self.clone())
    }
}

/// The `ledger` line observer.
pub struct LedgerObserver(LedgerHandle);

impl LineObserver for LedgerObserver {
    fn name(&self) -> &str {
        OBSERVER
    }
    fn on_lines(&mut self, batch: &ObservedBatch<'_>) {
        self.0.lock().on_lines(batch);
    }
    fn on_replay_start(&mut self) {
        let mut st = self.0.lock();
        st.replaying = true;
        st.replay_files = 0;
        st.replays.clear();
        st.replay_source = None;
        st.repaint(false);
    }
    fn on_replay_end(&mut self) {
        let mut st = self.0.lock();
        st.flush_replays(None);
        st.replay_source = None;
        st.replaying = false;
        st.new_store = false;
        st.maybe_save(true);
        st.repaint(false);
    }
}
