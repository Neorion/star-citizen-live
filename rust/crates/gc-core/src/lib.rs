//! The engine. Built in Wave 2 against `docs/port-specs/store.md` section 5,
//! `tail.md` and `server.md` section 2.2 and 3.
//!
//! Contract (fixed by the orchestrator; implement, do not reshape):
//! - [`Core::start`] runs everything off the UI thread: live tail first, so
//!   the feed shows within seconds, archive backfill after it in the
//!   background, oldest first, one store transaction per batch.
//! - [`Core::api`] returns the [`gc_model::LocalApi`] implementation that
//!   gc-server and gc-app share.
//! - [`Core::shutdown`] stops threads and leaves the store consistent.
//!
//! Threads:
//! - **engine** (`gc-core-live`): finds the log, seeds the monitor from the
//!   last 8 MiB, then follows the log with gc-tail. Each line is parsed once,
//!   applied to the bounded monitor buffers and broadcast as a
//!   [`gc_model::BusMessage::LiveEvent`]. It never writes the database: at
//!   most every [`Tuning::flush_interval`] after new lines it asks the
//!   worker to catch the live file up.
//! - **worker** (`gc-core-store`): owns the database writer. It catches the
//!   live log up from its stored cursor (batches of up to 4000 lines, one
//!   transaction each, cursor in the same transaction), handles rotation of
//!   the live log into `logbackups` without counting it twice, and backfills
//!   the archive oldest first between live catch-ups.
//! - **reparse** (on demand): the read-only `POST P/reparse` job.
//!
//! The API reads the monitor under a short lock and the database through a
//! second, read-only connection; counts come from cached running counters,
//! so `monitor` never scans history.

mod api;
mod bus;
mod corpus;
mod engine;
mod feed;
mod fsbrowse;
mod monitor;
pub mod observe;
mod reparse;
mod time;
mod worker;

use gc_model::Counts;
use gc_store::Store;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use api::CoreApi;
pub use observe::{LineObserver, ObservedBatch, ObserverFault, Observers};
/// This machine's current UTC offset in minutes (east positive), the one
/// gc-core uses for heat buckets when `utc_offset_minutes` is `None`.
pub use time::local_utc_offset_minutes;

/// File name of the history database inside `data_dir`.
pub const DB_FILE: &str = "history.db";

/// Engine settings.
#[derive(Debug, Clone, Default)]
pub struct CoreConfig {
    /// Folder for the database and engine files.
    pub data_dir: PathBuf,
    /// The live `Game.log`; `None` = locate it (gc-tail rules).
    pub log_path: Option<PathBuf>,
    /// Extra archive folders and files (the JS `corpusDirs` / `corpusFiles`).
    pub corpus_dirs: Vec<PathBuf>,
    pub corpus_files: Vec<PathBuf>,
    /// Heat bucket offset from UTC in minutes; `None` = this machine's offset.
    pub utc_offset_minutes: Option<i32>,
    /// Read the archive in the background after start.
    pub backfill: bool,
    /// Feature modules fed every stored batch (see [`observe`]).
    pub observers: Observers,
    /// The Electron app's history folder (`<userData>/stores/gooncitizen`,
    /// holding `history.json` and `log-cursors.json`). When set, it is
    /// imported once at start in place of what the store holds (review
    /// finding 12); its files are only read. Set it only after the
    /// player's yes: the core reads nothing there otherwise.
    pub electron_history: Option<PathBuf>,
}

/// What importing the Electron app's history did at start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElectronImport {
    /// Imported: record rows taken over.
    Imported { rows: u64 },
    /// A legacy history was imported before; nothing done.
    AlreadyDone,
    /// No `history.json` in that folder.
    NotFound,
    /// Reading or importing failed; the store is unchanged.
    Failed(String),
}

/// Timing and discovery knobs. [`Core::start`] uses the defaults; tests and
/// tools use [`Core::start_with`].
#[derive(Debug, Clone)]
pub struct Tuning {
    /// gc-tail's fallback metadata check (file-system events come first).
    pub poll_interval: Duration,
    /// Longest wait between new live lines and their store transaction.
    pub flush_interval: Duration,
    /// Size of the live-log tail replayed into the monitor at start.
    pub seed_max_bytes: u64,
    /// Lines per store transaction.
    pub batch_lines: usize,
    /// Look for other channels' logs and `logbackups` under the game install
    /// roots (drives on Windows, Wine/Proton prefixes elsewhere). Off keeps
    /// discovery to the live log's own `logbackups` and the imported lists.
    pub scan_install_roots: bool,
    /// How long `corpus` and `analytics` answers may be reused (JS 8 s / 4 s).
    pub corpus_cache: Duration,
    pub analytics_cache: Duration,
    /// A live catch-up that ended early (ingest or read error, `stat`
    /// failing) is retried after this delay, doubling up to
    /// [`Tuning::live_retry_cap`], at most [`Tuning::live_retry_attempts`]
    /// times; new live lines start a new round. Nothing runs once caught up.
    pub live_retry_first: Duration,
    pub live_retry_cap: Duration,
    pub live_retry_attempts: u32,
    /// Test hook: counts live catch-ups and can make the next ones end
    /// early on purpose. `None` in the app.
    #[doc(hidden)]
    pub live_probe: Option<Arc<LiveProbe>>,
}

/// Test hook for the store worker's live catch-up ([`Tuning::live_probe`]).
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct LiveProbe {
    /// Live catch-ups started.
    pub runs: std::sync::atomic::AtomicU32,
    /// This many of the next catch-ups end early before reading.
    pub fail_next: std::sync::atomic::AtomicU32,
    /// When non-zero: the batch with this number (1 for the first) while
    /// settling a rotated log fails, as a database write would, once.
    pub fail_settle_batch: std::sync::atomic::AtomicU32,
    /// When non-zero: after this many more stored batches the store thread
    /// acts as if the app were closed (it sets the stop flag).
    pub stop_after_batches: std::sync::atomic::AtomicU32,
    /// Like `stop_after_batches`, but as if the process were killed: the
    /// store thread writes nothing more after that batch.
    pub kill_after_batches: std::sync::atomic::AtomicU32,
    /// Set once `stop_after_batches` or `kill_after_batches` fired.
    pub halted: std::sync::atomic::AtomicBool,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            poll_interval: gc_tail::DEFAULT_POLL,
            flush_interval: Duration::from_millis(700),
            seed_max_bytes: 8 * 1024 * 1024,
            batch_lines: 4000,
            scan_install_roots: true,
            corpus_cache: Duration::from_secs(8),
            analytics_cache: Duration::from_secs(4),
            live_retry_first: Duration::from_millis(250),
            live_retry_cap: Duration::from_secs(30),
            live_retry_attempts: 8,
            live_probe: None,
        }
    }
}

/// Where the live log is.
#[derive(Debug, Clone, Default)]
pub(crate) struct LogLoc {
    pub path: Option<PathBuf>,
    pub key: Option<String>,
    pub channel: Option<String>,
}

/// `historySync` in the monitor payload.
#[derive(Debug, Clone)]
pub(crate) struct HistorySync {
    pub status: &'static str,
    pub files: u64,
    pub file_index: u64,
    pub lines: u64,
    pub current_file: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
}

impl HistorySync {
    pub fn to_json(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "status": self.status,
            "files": self.files,
            "fileIndex": self.file_index,
            "lines": self.lines,
            "startedAt": self.started_at,
            "finishedAt": self.finished_at,
        });
        if let Some(e) = &self.error {
            v["error"] = serde_json::Value::from(e.clone());
            v["currentFile"] = serde_json::json!(self.current_file);
        }
        v
    }
}

#[derive(Default)]
pub(crate) struct Caches {
    pub corpus: Option<(Instant, serde_json::Value)>,
    pub analytics: Option<(Instant, String, serde_json::Value)>,
    pub feed: Option<(u64, usize, serde_json::Value)>,
}

type Covered = std::collections::HashMap<String, (u64, f64)>;

/// State shared by the threads and the API.
pub(crate) struct Shared {
    pub cfg: CoreConfig,
    pub tuning: Tuning,
    pub started_at: String,
    pub status: Mutex<&'static str>,
    pub stop: AtomicBool,
    pub log: RwLock<LogLoc>,
    pub monitor: Mutex<monitor::Monitor>,
    pub counts: RwLock<Counts>,
    pub history_sync: Mutex<HistorySync>,
    pub reparse: Mutex<reparse::Job>,
    pub reparse_thread: Mutex<Option<JoinHandle<()>>>,
    /// Read connection for the API; `None` after shutdown.
    pub reader: Mutex<Option<Store>>,
    pub corpus_lists: Mutex<corpus::CorpusLists>,
    /// Files the last discovery found (the corpus summary lists these).
    pub corpus_files: Mutex<Vec<corpus::CorpusEntry>>,
    /// Backups that are the rotated live log, consumed through the live
    /// cursor: path key -> (size, mtime ms).
    pub covered: Mutex<Covered>,
    pub caches: Mutex<Caches>,
    pub bus: bus::Bus,
    pub worker_tx: Sender<worker::WorkerMsg>,
    /// Names of observers being replayed.
    pub replays: Mutex<Vec<String>>,
    /// Signalled whenever a replay ends.
    pub replay_done: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    pub fn lock_monitor(&self) -> MutexGuard<'_, monitor::Monitor> {
        lock(&self.monitor)
    }
    pub fn lock_reparse(&self) -> MutexGuard<'_, reparse::Job> {
        lock(&self.reparse)
    }
    pub fn lock_sync(&self) -> MutexGuard<'_, HistorySync> {
        lock(&self.history_sync)
    }
    pub fn lock_caches(&self) -> MutexGuard<'_, Caches> {
        lock(&self.caches)
    }
    pub fn lock_reader(&self) -> MutexGuard<'_, Option<Store>> {
        lock(&self.reader)
    }
    pub fn lock_lists(&self) -> MutexGuard<'_, corpus::CorpusLists> {
        lock(&self.corpus_lists)
    }
    pub fn lock_files(&self) -> MutexGuard<'_, Vec<corpus::CorpusEntry>> {
        lock(&self.corpus_files)
    }
    pub fn lock_covered(&self) -> MutexGuard<'_, Covered> {
        lock(&self.covered)
    }
    pub fn status(&self) -> &'static str {
        *lock(&self.status)
    }
    pub fn set_status(&self, s: &'static str) {
        *lock(&self.status) = s;
    }
    pub fn log_loc(&self) -> LogLoc {
        self.log.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn counts(&self) -> Counts {
        self.counts
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn set_counts(&self, c: Counts) {
        *self.counts.write().unwrap_or_else(|e| e.into_inner()) = c;
    }
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    /// Drop cached corpus/analytics answers after history changed.
    pub fn invalidate_history_caches(&self) {
        let mut c = self.lock_caches();
        c.corpus = None;
        c.analytics = None;
    }
    /// Heat offset for the next batch (re-read so a DST change applies).
    pub fn utc_offset(&self) -> i32 {
        self.cfg
            .utc_offset_minutes
            .unwrap_or_else(time::local_utc_offset_minutes)
    }
    /// Gc-tail discovery options for this engine.
    pub fn corpus_options(&self) -> gc_tail::CorpusOptions {
        let live = self.log_loc().path;
        let lists = self.lock_lists().clone();
        gc_tail::CorpusOptions {
            locate: self.locate_options(),
            logfile: live,
            extra_dirs: lists.dir_paths(),
            extra_files: lists.file_paths(),
            repo_root: None,
        }
    }
    pub fn locate_options(&self) -> gc_tail::LocateOptions {
        gc_tail::LocateOptions {
            explicit: self.cfg.log_path.clone(),
            roots: if self.tuning.scan_install_roots {
                None
            } else {
                Some(Vec::new())
            },
            ..Default::default()
        }
    }
}

/// The running engine.
pub struct Core {
    electron: Option<ElectronImport>,
    shared: Arc<Shared>,
    engine: Option<JoinHandle<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Core {
    /// Start the engine with default [`Tuning`].
    pub fn start(config: CoreConfig) -> std::io::Result<Core> {
        Self::start_with(config, Tuning::default())
    }

    /// Start the engine. Opens (or creates) the database in `data_dir`,
    /// imports a legacy `history.json` + `log-cursors.json` once, then starts
    /// the live and store threads and returns at once.
    pub fn start_with(config: CoreConfig, tuning: Tuning) -> std::io::Result<Core> {
        std::fs::create_dir_all(&config.data_dir)?;
        let db = config.data_dir.join(DB_FILE);
        let mut store = Store::open(&db).map_err(std::io::Error::other)?;
        import_legacy_once(&mut store, &config.data_dir);
        let electron = config
            .electron_history
            .as_deref()
            .map(|dir| import_electron(&mut store, dir));
        let reader = Store::open(&db).map_err(std::io::Error::other)?;
        let counts = store.counts().map_err(std::io::Error::other)?;

        let (worker_tx, worker_rx) = mpsc::channel();
        let lists =
            corpus::CorpusLists::load(&config.data_dir, &config.corpus_dirs, &config.corpus_files);
        worker::import_ledger_file_once(&mut store, &config.data_dir);
        let ledger = worker::Ledger::load(&store);
        let shared = Arc::new(Shared {
            tuning,
            started_at: time::iso_now(),
            status: Mutex::new("STARTING"),
            stop: AtomicBool::new(false),
            log: RwLock::new(LogLoc::default()),
            monitor: Mutex::new(monitor::Monitor::new(None)),
            counts: RwLock::new(counts),
            history_sync: Mutex::new(HistorySync {
                status: "idle",
                files: 0,
                file_index: 0,
                lines: 0,
                current_file: None,
                started_at: None,
                finished_at: None,
                error: None,
            }),
            reparse: Mutex::new(reparse::Job::idle()),
            reparse_thread: Mutex::new(None),
            reader: Mutex::new(Some(reader)),
            corpus_lists: Mutex::new(lists),
            corpus_files: Mutex::new(Vec::new()),
            covered: Mutex::new(ledger.covered_map()),
            caches: Mutex::new(Caches::default()),
            bus: bus::Bus::default(),
            worker_tx: worker_tx.clone(),
            replays: Mutex::new(Vec::new()),
            replay_done: Condvar::new(),
            cfg: config,
        });

        // Every subscriber starts from the stored counts, before any batch.
        let initial = shared.counts();
        shared
            .bus
            .publish(gc_model::BusMessage::HistoryUpdated(initial));

        let w = worker::Worker::new(Arc::clone(&shared), store, worker_rx, ledger);
        let worker = std::thread::Builder::new()
            .name("gc-core-store".into())
            .spawn(move || w.run())?;
        let sh = Arc::clone(&shared);
        let engine = std::thread::Builder::new()
            .name("gc-core-live".into())
            .spawn(move || engine::run(sh, worker_tx))?;
        Ok(Core {
            electron,
            shared,
            engine: Some(engine),
            worker: Some(worker),
        })
    }

    /// What importing the Electron app's history did at start; `None` when
    /// it was not asked for ([`CoreConfig::electron_history`]).
    pub fn electron_import(&self) -> Option<&ElectronImport> {
        self.electron.as_ref()
    }

    /// The local API shared by gc-server and gc-app.
    pub fn api(&self) -> Arc<dyn gc_model::LocalApi> {
        Arc::new(CoreApi::new(Arc::clone(&self.shared)))
    }

    /// Re-read every known log file (archive oldest first, then live; live
    /// first for an observer that asks) on a
    /// background thread and feed only the observer named `name`. The
    /// store is not touched. Returns false if no such observer exists or a
    /// replay for it is already running.
    pub fn replay(&self, name: &str) -> bool {
        self.replayer().start(name) == ReplayStart::Started
    }

    /// A handle that starts and waits for replays, for callers that do not
    /// own the core (gc-server's rescan routes).
    pub fn replayer(&self) -> Replayer {
        Replayer {
            shared: Arc::downgrade(&self.shared),
        }
    }

    /// Stop all threads; returns once the store is closed.
    pub fn shutdown(mut self) {
        self.stop_all();
    }

    fn stop_all(&mut self) {
        if self.engine.is_none() && self.worker.is_none() {
            return;
        }
        self.shared.set_status("STOPPING");
        self.shared.stop.store(true, Ordering::Release);
        let _ = self.shared.worker_tx.send(worker::WorkerMsg::Shutdown);
        if let Some(t) = self.engine.take() {
            let _ = t.join();
        }
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
        if let Some(t) = lock(&self.shared.reparse_thread).take() {
            let _ = t.join();
        }
        // Close the read connection too; the API answers 503 from now on.
        lock(&self.shared.reader).take();
        self.shared.set_status("STOPPED");
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// What [`Replayer::start`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayStart {
    /// A replay thread is running now.
    Started,
    /// A replay of that observer was already running; nothing new started.
    Running,
    /// No observer has that name.
    Unknown,
    /// The core is stopping or gone.
    Stopped,
}

/// Starts and waits for observer replays ([`Core::replay`]). Cheap to
/// clone; holds the core weakly, so keeping one does not keep a stopped
/// core alive (calls then answer [`ReplayStart::Stopped`]).
#[derive(Clone)]
pub struct Replayer {
    shared: Weak<Shared>,
}

impl std::fmt::Debug for Replayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Replayer")
    }
}

impl Replayer {
    /// Start a replay for the observer named `name` (see [`Core::replay`]).
    pub fn start(&self, name: &str) -> ReplayStart {
        let Some(sh) = self.shared.upgrade() else {
            return ReplayStart::Stopped;
        };
        if sh.stopping() {
            return ReplayStart::Stopped;
        }
        let Some(obs) = sh.cfg.observers.find(name) else {
            return ReplayStart::Unknown;
        };
        {
            let mut running = lock(&sh.replays);
            if running.iter().any(|n| n == name) {
                return ReplayStart::Running;
            }
            running.push(name.to_string());
        }
        let thread_sh = Arc::clone(&sh);
        let owned = name.to_string();
        let t = std::thread::Builder::new()
            .name(format!("gc-replay-{name}"))
            .spawn(move || {
                worker::replay(&thread_sh, &obs);
                lock(&thread_sh.replays).retain(|n| n != &owned);
                thread_sh.replay_done.notify_all();
            });
        if t.is_err() {
            lock(&sh.replays).retain(|n| n != name);
            sh.replay_done.notify_all();
            return ReplayStart::Stopped;
        }
        ReplayStart::Started
    }

    /// The lines of the current game session that say who is playing, in
    /// which ship and where: the newest of each kind, in log order. For a
    /// sidecar that starts mid-game (it only gets lines from then on).
    /// Reads the end of the live log; empty when there is none.
    pub fn session_context(&self) -> Vec<String> {
        let Some(sh) = self.shared.upgrade() else {
            return Vec::new();
        };
        match sh.log_loc().path {
            Some(p) if !sh.stopping() => engine::session_context(&p, sh.tuning.seed_max_bytes),
            _ => Vec::new(),
        }
    }

    /// Write the stored history to `file` in the JS `history.json` shape,
    /// replacing it only once complete. False when the core is stopping.
    pub fn write_history(&self, file: &std::path::Path) -> std::io::Result<bool> {
        let Some(sh) = self.shared.upgrade() else {
            return Ok(false);
        };
        let history = {
            let r = sh.lock_reader();
            let Some(store) = r.as_ref() else {
                return Ok(false);
            };
            store.export_history().map_err(std::io::Error::other)?
        };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension("json.new");
        std::fs::write(&tmp, serde_json::to_vec(&history)?)?;
        std::fs::rename(&tmp, file)?;
        Ok(true)
    }

    /// True while a replay of `name` runs.
    pub fn running(&self, name: &str) -> bool {
        self.shared
            .upgrade()
            .is_some_and(|sh| lock(&sh.replays).iter().any(|n| n == name))
    }

    /// Block until no replay of `name` runs, at most `timeout`. True when
    /// none runs at return.
    pub fn wait(&self, name: &str, timeout: Duration) -> bool {
        let Some(sh) = self.shared.upgrade() else {
            return true;
        };
        let deadline = Instant::now() + timeout;
        let mut running = lock(&sh.replays);
        loop {
            if !running.iter().any(|n| n == name) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            running = sh
                .replay_done
                .wait_timeout(running, left)
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
    }
}

/// Import the Electron app's `history.json` (+ `log-cursors.json`) from
/// `dir` in place of what the store holds, once (review finding 12). The
/// files are only read, never renamed: the Electron app may still use them.
fn import_electron(store: &mut Store, dir: &std::path::Path) -> ElectronImport {
    let history = dir.join("history.json");
    if !history.is_file() {
        return ElectronImport::NotFound;
    }
    let read = |p: &std::path::Path| -> Result<serde_json::Value, String> {
        let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))
    };
    let h = match read(&history) {
        Ok(v) => v,
        Err(e) => return ElectronImport::Failed(e),
    };
    let cursors_file = dir.join("log-cursors.json");
    let cursors = if cursors_file.is_file() {
        match read(&cursors_file) {
            Ok(v) => Some(v),
            Err(e) => return ElectronImport::Failed(e),
        }
    } else {
        None
    };
    match store.replace_with_legacy(&h, cursors.as_ref()) {
        Ok(rep) => ElectronImport::Imported { rows: rep.rows },
        Err(gc_store::Error::NotEmpty) => ElectronImport::AlreadyDone,
        Err(e) => {
            eprintln!("gc-core: Electron history import failed: {e}");
            ElectronImport::Failed(e.to_string())
        }
    }
}

/// Import `history.json` (+ `log-cursors.json`) from `data_dir` into an empty
/// store. gc-store renames the originals to `*.imported`. A failure is
/// reported on stderr and leaves the files for the next start.
fn import_legacy_once(store: &mut Store, data_dir: &std::path::Path) {
    let history = data_dir.join("history.json");
    if !history.is_file() {
        return;
    }
    let empty = store.cursors().map(|c| c.is_empty()).unwrap_or(false)
        && store
            .counts()
            .map(|c| c == Counts::default())
            .unwrap_or(false);
    if !empty {
        return;
    }
    let cursors = data_dir.join("log-cursors.json");
    if let Err(e) = store.import_legacy_files(&history, Some(&cursors)) {
        eprintln!("gc-core: legacy history import failed: {e}");
    }
}
