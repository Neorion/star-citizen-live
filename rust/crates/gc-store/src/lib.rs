//! Cumulative history in SQLite with running counters and one cursor per file.
//!
//! Replaces `history.json` + `log-cursors.json` (store.md, tail.md section 4).
//! Each [`Store::ingest`] call applies one batch of parsed lines from one file
//! and that file's new cursor in a single transaction: record rows
//! (`INSERT OR IGNORE` on content ids), heat cells (added from a per-batch
//! accumulator), running counters (bumped only when an insert added a row),
//! the cursor and the per-file ingest state. A crash can therefore never leave
//! a cursor ahead of its rows or rows without their cursor.

mod import;
mod js;
mod live;
mod mission;
mod schema;

use gc_model::history::{Crimestat, Death, Incap, Mission, Quantum, Session};
use gc_model::{id_for, kinds, Counts, FileCursor, History, HistoryDoc, ParsedLine};
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;

pub use import::ImportReport;
pub use live::{CoveredLog, LiveLog, LiveNote};
pub use schema::SCHEMA_VERSION;

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/store.md";

/// `source` of rows read from this machine's own logs.
pub const LOCAL_SOURCE: &str = "local";

/// Everything that can go wrong in gc-store.
#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Json(serde_json::Error),
    /// The database was written by a newer gc-store.
    SchemaTooNew {
        found: i64,
        supported: i64,
    },
    /// A batch does not start where the stored cursor ends. Nothing was
    /// applied. `stored` is `None` when the file has no cursor yet.
    CursorMismatch {
        path: String,
        stored: Option<u64>,
        from: u64,
    },
    /// Legacy import needs an empty store.
    NotEmpty,
    /// A legacy file is not the expected JSON shape.
    BadLegacy(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(e) => write!(f, "sqlite: {e}"),
            Error::Io(e) => write!(f, "io: {e}"),
            Error::Json(e) => write!(f, "json: {e}"),
            Error::SchemaTooNew { found, supported } => write!(
                f,
                "database schema version {found} is newer than supported {supported}"
            ),
            Error::CursorMismatch { path, stored, from } => write!(
                f,
                "batch for {path} starts at {from} but the stored cursor is {stored:?}"
            ),
            Error::NotEmpty => write!(f, "legacy import needs an empty store"),
            Error::BadLegacy(m) => write!(f, "legacy history: {m}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Sqlite(e) => Some(e),
            Error::Io(e) => Some(e),
            Error::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// One batch of parsed lines from one file.
#[derive(Debug, Clone)]
pub struct IngestBatch<'a> {
    /// The file's cursor after these lines (canonical `path`).
    pub cursor: &'a FileCursor,
    /// Byte offset the first line starts at. Must equal the stored cursor's
    /// offset, or be 0 to start a new pass over a truncated/rotated file.
    pub from_offset: u64,
    /// Parsed lines in file order.
    pub lines: &'a [ParsedLine],
    /// True when this batch reached the end of the file as it was when read.
    /// The session record of a pass that started at offset 0 is written at
    /// the first batch that reaches the end (JS: on stream close).
    pub at_eof: bool,
    /// Offset of local time from UTC, in minutes, for heat buckets
    /// (JS uses the machine's local time; golden files use 0).
    pub utc_offset_minutes: i32,
}

/// What one [`Store::ingest`] call did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestOutcome {
    /// A record, session or player row was added.
    pub changed: bool,
    /// Rows added (records, sessions and players).
    pub inserted: u64,
    /// At least one heat cell was incremented.
    pub heat_changed: bool,
    /// The batch replayed bytes already consumed from an unchanged file
    /// (same offset, size and mtime) and was ignored.
    pub skipped: bool,
    /// Counters after the batch.
    pub counts: Counts,
}

/// Per-machine bookkeeping (`history.meta` in the JS).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    pub files: u64,
    pub lines: u64,
    pub generated_at: Option<String>,
    pub last_flush_at: Option<String>,
    /// Any other legacy meta key (`ownerPubkey`, `corpusFiles`, ...), as JSON.
    pub extra: BTreeMap<String, Value>,
}

/// The cumulative history database.
pub struct Store {
    conn: Connection,
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    /// Open or create the database at `path` (WAL, `synchronous=NORMAL`).
    pub fn open(path: impl AsRef<Path>) -> Result<Store> {
        Self::setup(Connection::open(path)?)
    }

    /// A private in-memory database, for tests and tools.
    pub fn open_in_memory() -> Result<Store> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(mut conn: Connection) -> Result<Store> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // Returns the new mode; in-memory databases answer "memory".
        let _mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        schema::migrate(&mut conn).map_err(|e| match e {
            schema::MigrateError::Sqlite(e) => Error::Sqlite(e),
            schema::MigrateError::TooNew(found) => Error::SchemaTooNew {
                found,
                supported: SCHEMA_VERSION,
            },
        })?;
        Ok(Store { conn })
    }

    /// Apply one batch and its cursor atomically. See [`IngestBatch`].
    ///
    /// Port of the per-line loop of `ingestFile` and of `applyEvent`
    /// (`functions/cumulativeHistory.js`), with `countHeat: true` and
    /// `source: 'local'`. On any error nothing is written.
    pub fn ingest(&mut self, batch: &IngestBatch<'_>) -> Result<IngestOutcome> {
        self.ingest_with(batch, &LiveNote::default())
    }

    /// [`Store::ingest`], and write `note` (live-log bookkeeping) in the
    /// same transaction: both are stored, or neither.
    pub fn ingest_with(
        &mut self,
        batch: &IngestBatch<'_>,
        note: &LiveNote<'_>,
    ) -> Result<IngestOutcome> {
        let tx = self.conn.transaction()?;
        let path = batch.cursor.path.as_str();
        let mismatch = |stored| Error::CursorMismatch {
            path: path.to_string(),
            stored,
            from: batch.from_offset,
        };
        if batch.cursor.offset < batch.from_offset {
            return Err(mismatch(None));
        }
        let mut state = match load_state(&tx, path)? {
            None if batch.from_offset == 0 => FileState::fresh(true),
            None => return Err(mismatch(None)),
            Some(s) if s.offset == batch.from_offset => s,
            Some(s) if batch.from_offset == 0 => {
                // JS skip rule: same size and mtime means nothing new.
                if s.offset == batch.cursor.offset
                    && s.size == batch.cursor.size
                    && s.mtime_ms == batch.cursor.mtime_ms
                {
                    live::write_note(&tx, note)?;
                    let counts = read_counts(&tx)?;
                    tx.commit()?;
                    return Ok(IngestOutcome {
                        changed: false,
                        inserted: 0,
                        heat_changed: false,
                        skipped: true,
                        counts,
                    });
                }
                // A new pass over a truncated or rotated file.
                tx.execute("DELETE FROM generators WHERE path = ?1", [path])?;
                FileState::fresh(false)
            }
            Some(s) => return Err(mismatch(Some(s.offset))),
        };

        let mut generators = load_generators(&tx, path)?;
        // Only generators set by this batch are written back.
        let mut new_generators = Generators::new();
        let mut w = Writer {
            conn: &tx,
            delta: Counts::default(),
            inserted: 0,
            heat: HashMap::new(),
        };
        for ev in batch.lines {
            state.lines += 1;
            if ev.kind == kinds::PLAYER_LOGIN {
                state.handle = js::truthy_string(ev.fields.get("handle"));
            }
            if ev.kind == kinds::SESSION_START && state.session_ts.is_none() {
                state.session_ts.clone_from(&ev.timestamp);
            }
            if ev.kind == kinds::MISSION_MARKER {
                if let Some(mid) = js::truthy_string(ev.fields.get("missionId")) {
                    let gen = js::truthy_string(ev.fields.get("generator"));
                    generators.insert(mid.clone(), gen.clone());
                    new_generators.insert(mid, gen);
                }
            }
            w.apply_event(
                ev,
                state.handle.as_deref(),
                &generators,
                batch.utc_offset_minutes,
            )?;
        }

        let mut files_delta = 0u64;
        if batch.at_eof {
            files_delta = write_session(&mut w, path, &mut state)?;
            state.count_file = false;
        }

        let heat_changed = !w.heat.is_empty();
        {
            let mut st = tx.prepare_cached(
                "INSERT INTO heat(ym, dow, hour, n) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(ym, dow, hour) DO UPDATE SET n = n + excluded.n",
            )?;
            for ((ym, dow, hour), n) in &w.heat {
                st.execute(params![ym, dow, hour, *n as i64])?;
            }
        }
        add_counters(&tx, &w.delta)?;
        let inserted = w.inserted;
        save_generators(&tx, path, &new_generators)?;
        state.offset = batch.cursor.offset;
        state.size = batch.cursor.size;
        state.mtime_ms = batch.cursor.mtime_ms;
        save_state(&tx, path, &state)?;

        add_meta_int(&tx, "lines", batch.lines.len() as u64)?;
        add_meta_int(&tx, "files", files_delta)?;
        if inserted > 0 || heat_changed {
            let now = js::iso_now();
            set_meta(&tx, "lastFlushAt", &now)?;
            tx.execute(
                "INSERT OR IGNORE INTO meta(key, value) VALUES ('generatedAt', ?1)",
                [&now],
            )?;
        }
        live::write_note(&tx, note)?;
        let counts = read_counts(&tx)?;
        tx.commit()?;
        Ok(IngestOutcome {
            changed: inserted > 0,
            inserted,
            heat_changed,
            skipped: false,
            counts,
        })
    }

    /// Write the session row of `path`'s current pass now, if the pass
    /// started at byte 0, has none yet and its pilot is known. For the live
    /// log, whose row waits for the end of the file (review finding 6), at
    /// shutdown. Returns the counters when a row was written.
    pub fn finish_session(&mut self, path: &str) -> Result<Option<Counts>> {
        let tx = self.conn.transaction()?;
        let Some(mut state) = load_state(&tx, path)? else {
            return Ok(None);
        };
        if state.handle.is_none() || state.session_done || !state.from_zero {
            return Ok(None);
        }
        let mut w = Writer {
            conn: &tx,
            delta: Counts::default(),
            inserted: 0,
            heat: HashMap::new(),
        };
        let files_delta = write_session(&mut w, path, &mut state)?;
        add_counters(&tx, &w.delta)?;
        let inserted = w.inserted;
        state.count_file = false;
        save_state(&tx, path, &state)?;
        add_meta_int(&tx, "files", files_delta)?;
        if inserted > 0 {
            set_meta(&tx, "lastFlushAt", &js::iso_now())?;
        }
        let counts = read_counts(&tx)?;
        tx.commit()?;
        Ok(Some(counts))
    }

    /// The live log's identity, as last stored with its cursor.
    pub fn live_log(&self) -> Result<Option<LiveLog>> {
        live::live(&self.conn)
    }

    /// Store the live log's identity on its own (no batch to go with it).
    pub fn set_live_log(&mut self, l: &LiveLog) -> Result<()> {
        live::set_live(&self.conn, l)
    }

    /// The stored identities of other channels' `Game.log` files, by path
    /// key (see [`LiveNote::channel`]).
    pub fn channel_logs(&self) -> Result<HashMap<String, LiveLog>> {
        live::channels(&self.conn)
    }

    /// Store another channel's `Game.log` identity on its own.
    pub fn set_channel_log(&mut self, l: &LiveLog) -> Result<()> {
        live::set_channel(&self.conn, l)
    }

    /// Moved live logs already read through the live cursor:
    /// path key -> (size, mtime ms).
    pub fn covered(&self) -> Result<HashMap<String, (u64, f64)>> {
        live::covered(&self.conn)
    }

    /// One-time import of the bookkeeping gc-core used to keep in
    /// `live-log.json`, in one transaction. Does nothing and returns false
    /// when the database already holds bookkeeping, so a file left behind
    /// cannot overwrite newer state.
    pub fn import_live_bookkeeping(
        &mut self,
        live: Option<&LiveLog>,
        covered: &[CoveredLog],
    ) -> Result<bool> {
        let tx = self.conn.transaction()?;
        if !live::is_empty(&tx)? {
            return Ok(false);
        }
        if let Some(l) = live {
            live::set_live(&tx, l)?;
        }
        for c in covered {
            live::add_covered(&tx, c)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// The stored cursor of a file, if any.
    pub fn cursor(&self, path: &str) -> Result<Option<FileCursor>> {
        Ok(load_state(&self.conn, path)?.map(|s| s.to_cursor(path)))
    }

    /// Every stored cursor, ordered by path.
    pub fn cursors(&self) -> Result<Vec<FileCursor>> {
        let mut st = self
            .conn
            .prepare("SELECT path, byte_offset, size, mtime_ms FROM cursors ORDER BY path")?;
        let rows = st.query_map([], |r| {
            Ok(FileCursor {
                path: r.get(0)?,
                offset: r.get::<_, i64>(1)? as u64,
                size: r.get::<_, i64>(2)? as u64,
                mtime_ms: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Running counters (O(1); no table scans).
    pub fn counts(&self) -> Result<Counts> {
        read_counts(&self.conn)
    }

    /// Counts recomputed with `COUNT(*)`, to check the running counters.
    pub fn recount(&self) -> Result<Counts> {
        recount(&self.conn)
    }

    /// Bookkeeping: files, lines, timestamps and legacy meta keys.
    pub fn meta(&self) -> Result<Meta> {
        let mut st = self.conn.prepare("SELECT key, value FROM meta")?;
        let mut rows = st.query([])?;
        let mut m = Meta::default();
        while let Some(r) = rows.next()? {
            let key: String = r.get(0)?;
            let value: Option<String> = r.get(1)?;
            match key.as_str() {
                "files" => m.files = value.and_then(|v| v.parse().ok()).unwrap_or(0),
                "lines" => m.lines = value.and_then(|v| v.parse().ok()).unwrap_or(0),
                "generatedAt" => m.generated_at = value,
                "lastFlushAt" => m.last_flush_at = value,
                k => {
                    if let Some(name) = k.strip_prefix(import::LEGACY_META_PREFIX) {
                        let v = value
                            .and_then(|v| serde_json::from_str(&v).ok())
                            .unwrap_or(Value::Null);
                        m.extra.insert(name.to_string(), v);
                    }
                }
            }
        }
        Ok(m)
    }

    /// The whole history in the JS shape, rows in insertion order.
    pub fn export_history(&self) -> Result<History> {
        export_history(&self.conn)
    }

    /// [`Store::export_history`] plus counters, in the golden-file shape.
    pub fn export_doc(&self, ingest_path: &str, tz: &str) -> Result<HistoryDoc> {
        Ok(HistoryDoc {
            counts: self.counts()?,
            history: self.export_history()?,
            ingest_path: ingest_path.to_string(),
            tz: tz.to_string(),
        })
    }

    /// Import a legacy `history.json` value (and optionally the
    /// `log-cursors.json` value) into an empty store in one transaction,
    /// keeping ids as they are.
    pub fn import_legacy(
        &mut self,
        history: &Value,
        cursors: Option<&Value>,
    ) -> Result<ImportReport> {
        import::import(&mut self.conn, history, cursors, false)
    }

    /// Replace everything the store holds (rows, heat, counters, cursors,
    /// bookkeeping) with a legacy history, in one transaction: for the
    /// Electron app's history, imported into a store the logs already
    /// filled (review finding 12). The logs its cursors do not cover are
    /// read again afterwards. Nothing is read from or written to disk
    /// here. Refused with [`Error::NotEmpty`] once a legacy history was
    /// imported, so it runs once.
    pub fn replace_with_legacy(
        &mut self,
        history: &Value,
        cursors: Option<&Value>,
    ) -> Result<ImportReport> {
        import::import(&mut self.conn, history, cursors, true)
    }

    /// Read `history.json` (and `log-cursors.json` when it exists), import
    /// them, then rename both to `<name>.imported`. On a read, parse or
    /// import error the files are left untouched and the store is unchanged.
    pub fn import_legacy_files(
        &mut self,
        history_json: &Path,
        cursors_json: Option<&Path>,
    ) -> Result<ImportReport> {
        let history: Value = serde_json::from_str(&std::fs::read_to_string(history_json)?)?;
        let cursors_path = cursors_json.filter(|p| p.exists());
        let cursors: Option<Value> = match cursors_path {
            Some(p) => Some(serde_json::from_str(&std::fs::read_to_string(p)?)?),
            None => None,
        };
        let report = self.import_legacy(&history, cursors.as_ref())?;
        for p in std::iter::once(history_json).chain(cursors_path) {
            let mut name = p.as_os_str().to_owned();
            name.push(".imported");
            std::fs::rename(p, name)?;
        }
        Ok(report)
    }
}

/// The session row of a pass, once (JS: on stream close). Returns the
/// `meta.files` increment.
fn write_session(w: &mut Writer<'_>, path: &str, state: &mut FileState) -> Result<u64> {
    if !state.from_zero
        || state.session_done
        || (state.session_ts.is_none() && state.handle.is_none() && state.lines == 0)
    {
        return Ok(0);
    }
    let player = state.handle.as_deref().unwrap_or("unknown");
    let id = id_for(&[
        Some("session"),
        Some(path),
        Some(state.session_ts.as_deref().unwrap_or("")),
        Some(player),
    ]);
    if w.insert(
        "INSERT OR IGNORE INTO sessions(id, player, ts, source)
         VALUES (?1, ?2, ?3, 'local')",
        &[&id, &player, &state.session_ts],
    )? {
        w.delta.sessions += 1;
    }
    if let Some(h) = state.handle.as_deref() {
        w.ensure_player(h, state.session_ts.as_deref())?;
    }
    state.session_done = true;
    Ok(u64::from(state.count_file))
}

/// Per-file ingest state persisted next to the cursor (the JS kept it in
/// local variables of `ingestFile`, so it was lost between calls).
#[derive(Debug, Clone)]
struct FileState {
    offset: u64,
    size: u64,
    mtime_ms: f64,
    /// The current pass started at offset 0 (JS `start === 0`).
    from_zero: bool,
    /// Bump `meta.files` when this pass writes its session (JS `!prev`).
    count_file: bool,
    session_done: bool,
    handle: Option<String>,
    session_ts: Option<String>,
    lines: u64,
}

impl FileState {
    fn fresh(count_file: bool) -> Self {
        FileState {
            offset: 0,
            size: 0,
            mtime_ms: 0.0,
            from_zero: true,
            count_file,
            session_done: false,
            handle: None,
            session_ts: None,
            lines: 0,
        }
    }

    fn to_cursor(&self, path: &str) -> FileCursor {
        FileCursor {
            path: path.to_string(),
            offset: self.offset,
            size: self.size,
            mtime_ms: self.mtime_ms,
        }
    }
}

fn load_state(conn: &Connection, path: &str) -> Result<Option<FileState>> {
    Ok(conn
        .prepare_cached(
            "SELECT byte_offset, size, mtime_ms, from_zero, count_file, session_done,
                    handle, session_ts, lines FROM cursors WHERE path = ?1",
        )?
        .query_row([path], |r| {
            Ok(FileState {
                offset: r.get::<_, i64>(0)? as u64,
                size: r.get::<_, i64>(1)? as u64,
                mtime_ms: r.get(2)?,
                from_zero: r.get(3)?,
                count_file: r.get(4)?,
                session_done: r.get(5)?,
                handle: r.get(6)?,
                session_ts: r.get(7)?,
                lines: r.get::<_, i64>(8)? as u64,
            })
        })
        .optional()?)
}

/// A cursor imported from `log-cursors.json`: the whole pass is done.
pub(crate) fn save_imported_cursor(
    conn: &Connection,
    path: &str,
    size: u64,
    mtime_ms: f64,
) -> Result<()> {
    let mut s = FileState::fresh(false);
    s.offset = size;
    s.size = size;
    s.mtime_ms = mtime_ms;
    s.from_zero = false;
    s.session_done = true;
    save_state(conn, path, &s)
}

fn save_state(conn: &Connection, path: &str, s: &FileState) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR REPLACE INTO cursors(path, byte_offset, size, mtime_ms, from_zero, count_file,
             session_done, handle, session_ts, lines)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?
    .execute(params![
        path,
        s.offset as i64,
        s.size as i64,
        s.mtime_ms,
        s.from_zero,
        s.count_file,
        s.session_done,
        s.handle,
        s.session_ts,
        s.lines as i64
    ])?;
    Ok(())
}

/// missionId -> generator; `None` mirrors JS storing `undefined`.
type Generators = HashMap<String, Option<String>>;

fn load_generators(conn: &Connection, path: &str) -> Result<Generators> {
    let mut st =
        conn.prepare_cached("SELECT mission_id, generator FROM generators WHERE path = ?1")?;
    let rows = st.query_map([path], |r| Ok((r.get::<_, String>(0)?, Some(r.get(1)?))))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn save_generators(conn: &Connection, path: &str, gens: &Generators) -> Result<()> {
    let mut put = conn.prepare_cached(
        "INSERT OR REPLACE INTO generators(path, mission_id, generator) VALUES (?1, ?2, ?3)",
    )?;
    let mut del =
        conn.prepare_cached("DELETE FROM generators WHERE path = ?1 AND mission_id = ?2")?;
    for (mid, gen) in gens {
        match gen {
            Some(g) => put.execute(params![path, mid, g])?,
            None => del.execute(params![path, mid])?,
        };
    }
    Ok(())
}

/// Applies events inside one transaction and accumulates counter and heat
/// deltas, which are flushed once per batch.
struct Writer<'c> {
    conn: &'c Connection,
    delta: Counts,
    inserted: u64,
    heat: HashMap<(String, i64, i64), u64>,
}

impl Writer<'_> {
    fn insert(&mut self, sql: &str, p: &[&dyn rusqlite::ToSql]) -> Result<bool> {
        let n = self.conn.prepare_cached(sql)?.execute(p)?;
        if n > 0 {
            self.inserted += 1;
        }
        Ok(n > 0)
    }

    /// `ensurePlayer`: `players` keeps first-seen order.
    fn ensure_player(&mut self, handle: &str, ts: Option<&str>) -> Result<()> {
        if handle.is_empty() {
            return Ok(());
        }
        if self.insert(
            "INSERT OR IGNORE INTO players(handle, first_seen) VALUES (?1, ?2)",
            &[&handle, &ts],
        )? {
            self.delta.players += 1;
        }
        Ok(())
    }

    /// After a record: `ensurePlayer(player === 'unknown' ? null : player)`.
    fn ensure_known(&mut self, player: &str, ts: Option<&str>) -> Result<()> {
        if player == "unknown" {
            return Ok(());
        }
        self.ensure_player(player, ts)
    }

    /// Port of `applyEvent`. Rows without a timestamp are not stored: the
    /// JS keeps them in memory but `normalizeHistory` drops them on save
    /// (their player is still recorded, as in the JS).
    fn apply_event(
        &mut self,
        ev: &ParsedLine,
        handle: Option<&str>,
        gens: &Generators,
        utc_offset_minutes: i32,
    ) -> Result<()> {
        let f = |k: &str| ev.fields.get(k);
        let ts = ev.timestamp.as_deref();
        if ev.kind == kinds::PLAYER_LOGIN {
            if let Some(h) = js::truthy_string(f("handle")) {
                self.ensure_player(&h, ts)?;
            }
        }
        if let Some(key) = ts.and_then(|t| js::heat_bucket(t, utc_offset_minutes)) {
            *self.heat.entry(key).or_insert(0) += 1;
        }
        let ts_part = ts.unwrap_or("");
        // `handle || ev.player || 'unknown'`
        let handle_first = || -> String {
            handle
                .map(str::to_string)
                .or_else(|| js::truthy_string(f("player")))
                .unwrap_or_else(|| "unknown".to_string())
        };

        let player = match ev.kind.as_str() {
            kinds::PLAYER_DEATH => {
                let player = handle_first();
                let body = js::truthy_string(f("bodyId"));
                let id = id_for(&[
                    Some("death"),
                    Some(&player),
                    Some(ts_part),
                    Some(body.as_deref().unwrap_or("")),
                ]);
                if ts.is_some()
                    && self.insert(
                        "INSERT OR IGNORE INTO deaths(id, player, ts, body_id, source)
                         VALUES (?1, ?2, ?3, ?4, 'local')",
                        &[&id, &player, &ts, &body],
                    )?
                {
                    self.delta.deaths += 1;
                }
                player
            }
            kinds::PLAYER_INCAP => {
                let player = handle_first();
                let text = js::truthy_string(f("text"));
                let id = id_for(&[
                    Some("incap"),
                    Some(&player),
                    Some(ts_part),
                    Some(text.as_deref().unwrap_or("")),
                ]);
                if ts.is_some()
                    && self.insert(
                        "INSERT OR IGNORE INTO incap(id, player, ts, text, source)
                         VALUES (?1, ?2, ?3, ?4, 'local')",
                        &[&id, &player, &ts, &text],
                    )?
                {
                    self.delta.incap += 1;
                }
                player
            }
            kinds::PLAYER_CRIMESTAT => {
                let player = handle_first();
                let id = id_for(&[
                    Some("crimestat"),
                    Some(&player),
                    Some(ts_part),
                    Some(&js::or_empty(f("rating"))),
                    Some(&js::or_empty(f("delta"))),
                ]);
                // `ev.rating != null ? Number(ev.rating) : null`
                let num = |v: Option<&Value>| match v {
                    None | Some(Value::Null) => SqlValue::Null,
                    Some(v) => js::js_number(v).map_or(SqlValue::Null, number_to_sql),
                };
                if ts.is_some()
                    && self.insert(
                        "INSERT OR IGNORE INTO crimestat(id, player, ts, rating, delta, source)
                         VALUES (?1, ?2, ?3, ?4, ?5, 'local')",
                        &[&id, &player, &ts, &num(f("rating")), &num(f("delta"))],
                    )?
                {
                    self.delta.crimestat += 1;
                }
                player
            }
            kinds::QUANTUM_SELECT | kinds::QUANTUM_ARRIVE => {
                let player = handle_first();
                let select = ev.kind == kinds::QUANTUM_SELECT;
                let phase = if select { "select" } else { "arrive" };
                let dest = js::truthy_string(f("destination"));
                let vehicle = js::truthy_string(f("vehicle"));
                let id = id_for(&[
                    Some("quantum"),
                    Some(phase),
                    Some(&player),
                    Some(ts_part),
                    Some(dest.as_deref().unwrap_or("")),
                    Some(vehicle.as_deref().unwrap_or("")),
                ]);
                if ts.is_some()
                    && self.insert(
                        "INSERT OR IGNORE INTO quantum(id, phase, player, ts, destination, vehicle, source)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'local')",
                        &[&id, &phase, &player, &ts, &dest, &vehicle],
                    )?
                {
                    self.delta.quantum += 1;
                    if select {
                        self.delta.quantum_select += 1;
                    } else {
                        self.delta.quantum_arrive += 1;
                    }
                }
                player
            }
            kinds::MISSION_END => {
                // `ev.player || handle || 'unknown'` (opposite precedence).
                let player = js::truthy_string(f("player"))
                    .or_else(|| handle.map(str::to_string))
                    .unwrap_or_else(|| "unknown".to_string());
                let mission_id = js::truthy_string(f("missionId"));
                let gen = mission_id
                    .as_ref()
                    .and_then(|m| gens.get(m).cloned().flatten())
                    .or_else(|| js::truthy_string(f("generator")));
                let kind = mission::mission_type(gen.as_deref());
                let faction = mission::mission_faction(gen.as_deref());
                let outcome = js::truthy_string(f("completionType")).unwrap_or_default();
                let id = id_for(&[
                    Some("mission"),
                    Some(&player),
                    Some(ts_part),
                    Some(&outcome),
                    Some(mission_id.as_deref().unwrap_or("")),
                    Some(kind),
                ]);
                if ts.is_some()
                    && self.insert(
                        "INSERT OR IGNORE INTO missions(id, type, faction, outcome, player, ts, mission_id, source)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'local')",
                        &[&id, &kind, &faction, &outcome, &player, &ts, &mission_id],
                    )?
                {
                    self.delta.missions += 1;
                    match outcome.as_str() {
                        "Complete" => self.delta.completed += 1,
                        "Abandon" => self.delta.abandoned += 1,
                        "Fail" => self.delta.failed += 1,
                        "Deactivate" => self.delta.deactivated += 1,
                        _ => {}
                    }
                }
                player
            }
            _ => return Ok(()),
        };
        self.ensure_known(&player, ts)
    }
}

/// A JS number as SQLite stores it: integral values as INTEGER (so they
/// export as `23`, not `23.0`), others as REAL.
pub(crate) fn number_to_sql(x: f64) -> SqlValue {
    if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 {
        SqlValue::Integer(x as i64)
    } else {
        SqlValue::Real(x)
    }
}

fn sql_to_number(v: ValueRef<'_>) -> Option<serde_json::Number> {
    match v {
        ValueRef::Integer(i) => Some(i.into()),
        ValueRef::Real(f) => serde_json::Number::from_f64(f),
        _ => None,
    }
}

/// `Counts` fields in [`schema::COUNTER_NAMES`] order.
fn counter_slots(c: &mut Counts) -> [&mut u64; 13] {
    [
        &mut c.missions,
        &mut c.deaths,
        &mut c.sessions,
        &mut c.players,
        &mut c.quantum,
        &mut c.quantum_select,
        &mut c.quantum_arrive,
        &mut c.incap,
        &mut c.crimestat,
        &mut c.completed,
        &mut c.abandoned,
        &mut c.failed,
        &mut c.deactivated,
    ]
}

fn add_counters(conn: &Connection, delta: &Counts) -> Result<()> {
    let mut d = delta.clone();
    let mut st = conn.prepare_cached("UPDATE counters SET n = n + ?2 WHERE name = ?1")?;
    for (name, n) in schema::COUNTER_NAMES.iter().zip(counter_slots(&mut d)) {
        if *n > 0 {
            st.execute(params![name, *n as i64])?;
        }
    }
    Ok(())
}

pub(crate) fn set_counters(conn: &Connection, counts: &Counts) -> Result<()> {
    let mut c = counts.clone();
    let mut st = conn.prepare_cached("UPDATE counters SET n = ?2 WHERE name = ?1")?;
    for (name, n) in schema::COUNTER_NAMES.iter().zip(counter_slots(&mut c)) {
        st.execute(params![name, *n as i64])?;
    }
    Ok(())
}

fn read_counts(conn: &Connection) -> Result<Counts> {
    let mut st = conn.prepare_cached("SELECT name, n FROM counters")?;
    let rows: HashMap<String, i64> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut c = Counts::default();
    for (name, slot) in schema::COUNTER_NAMES.iter().zip(counter_slots(&mut c)) {
        *slot = rows.get(*name).copied().unwrap_or(0) as u64;
    }
    Ok(c)
}

pub(crate) fn recount(conn: &Connection) -> Result<Counts> {
    let q =
        |sql: &str| -> Result<u64> { Ok(conn.query_row(sql, [], |r| r.get::<_, i64>(0))? as u64) };
    let outcome = |o: &str| -> Result<u64> {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM missions WHERE outcome = ?1",
            [o],
            |r| r.get::<_, i64>(0),
        )? as u64)
    };
    Ok(Counts {
        missions: q("SELECT COUNT(*) FROM missions")?,
        deaths: q("SELECT COUNT(*) FROM deaths")?,
        sessions: q("SELECT COUNT(*) FROM sessions")?,
        players: q("SELECT COUNT(*) FROM players")?,
        quantum: q("SELECT COUNT(*) FROM quantum")?,
        quantum_select: q("SELECT COUNT(*) FROM quantum WHERE phase = 'select'")?,
        quantum_arrive: q("SELECT COUNT(*) FROM quantum WHERE phase = 'arrive'")?,
        incap: q("SELECT COUNT(*) FROM incap")?,
        crimestat: q("SELECT COUNT(*) FROM crimestat")?,
        completed: outcome("Complete")?,
        abandoned: outcome("Abandon")?,
        failed: outcome("Fail")?,
        deactivated: outcome("Deactivate")?,
    })
}

pub(crate) fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.prepare_cached("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)")?
        .execute(params![key, value])?;
    Ok(())
}

pub(crate) fn add_meta_int(conn: &Connection, key: &str, n: u64) -> Result<()> {
    if n == 0 {
        return Ok(());
    }
    conn.prepare_cached(
        "INSERT INTO meta(key, value) VALUES (?1, CAST(?2 AS TEXT))
         ON CONFLICT(key) DO UPDATE SET value = CAST(CAST(value AS INTEGER) + ?2 AS TEXT)",
    )?
    .execute(params![key, n as i64])?;
    Ok(())
}

fn export_history(conn: &Connection) -> Result<History> {
    let mut h = History::default();
    let mut st = conn.prepare(
        "SELECT id, type, faction, outcome, player, ts, mission_id, source
         FROM missions ORDER BY rowid",
    )?;
    h.missions = st
        .query_map([], |r| {
            Ok(Mission {
                id: r.get(0)?,
                kind: r.get(1)?,
                faction: r.get(2)?,
                outcome: r.get(3)?,
                player: r.get(4)?,
                ts: r.get(5)?,
                mission_id: r.get(6)?,
                source: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st =
        conn.prepare("SELECT id, player, ts, body_id, source FROM deaths ORDER BY rowid")?;
    h.deaths = st
        .query_map([], |r| {
            Ok(Death {
                id: r.get(0)?,
                player: r.get(1)?,
                ts: r.get(2)?,
                body_id: r.get(3)?,
                source: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st = conn.prepare("SELECT id, player, ts, source FROM sessions ORDER BY rowid")?;
    h.sessions = st
        .query_map([], |r| {
            Ok(Session {
                id: r.get(0)?,
                player: r.get(1)?,
                ts: r.get(2)?,
                source: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st = conn.prepare(
        "SELECT id, phase, player, ts, destination, vehicle, source FROM quantum ORDER BY rowid",
    )?;
    h.quantum = st
        .query_map([], |r| {
            Ok(Quantum {
                id: r.get(0)?,
                phase: r.get(1)?,
                player: r.get(2)?,
                ts: r.get(3)?,
                destination: r.get(4)?,
                vehicle: r.get(5)?,
                source: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st = conn.prepare("SELECT id, player, ts, text, source FROM incap ORDER BY rowid")?;
    h.incap = st
        .query_map([], |r| {
            Ok(Incap {
                id: r.get(0)?,
                player: r.get(1)?,
                ts: r.get(2)?,
                text: r.get(3)?,
                source: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st =
        conn.prepare("SELECT id, player, ts, rating, delta, source FROM crimestat ORDER BY rowid")?;
    h.crimestat = st
        .query_map([], |r| {
            Ok(Crimestat {
                id: r.get(0)?,
                player: r.get(1)?,
                ts: r.get(2)?,
                rating: sql_to_number(r.get_ref(3)?),
                delta: sql_to_number(r.get_ref(4)?),
                source: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st = conn.prepare("SELECT ym, dow, hour, n FROM heat")?;
    h.heat = st
        .query_map([], |r| {
            let key = format!(
                "{}|{}|{}",
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?
            );
            Ok((key, r.get::<_, i64>(3)? as u64))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st = conn.prepare("SELECT handle FROM players ORDER BY rowid")?;
    h.players = st
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(h)
}
