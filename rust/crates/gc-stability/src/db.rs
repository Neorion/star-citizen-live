//! The module's own SQLite file. Small transactions, rows keyed by
//! content so a replay or a resumed read inserts nothing twice.
//!
//! A separate file (not a table in gc-store's `history.db`): gc-store
//! guards its file with a schema version that an older build refuses, and
//! this module's writes stay off the history store's connection.

use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

/// Pending session times are written at least this often.
pub(crate) const TIMES_EVERY: Duration = Duration::from_secs(2);

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sessions(
  id TEXT PRIMARY KEY,
  first_at TEXT,
  last_at TEXT,
  file_version TEXT,
  branch TEXT,
  changelist TEXT,
  clean INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS disconnects(
  id TEXT PRIMARY KEY,
  session TEXT NOT NULL,
  at TEXT,
  cause TEXT NOT NULL,
  category TEXT NOT NULL,
  uptime_secs REAL,
  crash_uptime_secs INTEGER,
  signal TEXT
);
CREATE TABLE IF NOT EXISTS ship_hours(
  ship TEXT NOT NULL,
  hour TEXT NOT NULL,
  last_at TEXT,
  PRIMARY KEY(ship, hour)
);
CREATE TABLE IF NOT EXISTS ship_sessions(
  ship TEXT NOT NULL,
  session TEXT NOT NULL,
  PRIMARY KEY(ship, session)
);
CREATE TABLE IF NOT EXISTS open_files(source TEXT PRIMARY KEY, session TEXT NOT NULL);
";

/// One Replicant disconnect line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DisconnectRec {
    pub id: String,
    pub session: String,
    pub at: Option<String>,
    pub cause: String,
    pub category: String,
    pub uptime_secs: Option<f64>,
    pub crash_uptime_secs: Option<i64>,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SessionRec {
    pub id: String,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    pub file_version: Option<String>,
    pub branch: Option<String>,
    pub changelist: Option<String>,
    pub clean: bool,
}

/// Header column a batch sets once per session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderCol {
    FileVersion,
    Branch,
    Changelist,
}

impl HeaderCol {
    fn sql(self) -> &'static str {
        match self {
            HeaderCol::FileVersion => {
                "UPDATE sessions SET file_version = COALESCE(file_version, ?2) WHERE id = ?1"
            }
            HeaderCol::Branch => "UPDATE sessions SET branch = COALESCE(branch, ?2) WHERE id = ?1",
            HeaderCol::Changelist => {
                "UPDATE sessions SET changelist = COALESCE(changelist, ?2) WHERE id = ?1"
            }
        }
    }
}

/// What one batch of lines changes.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    pub new_sessions: Vec<(String, Option<String>)>,
    /// Earliest and latest time per session in this batch.
    pub times: HashMap<String, (String, String)>,
    pub headers: Vec<(String, HeaderCol, String)>,
    pub clean: Vec<String>,
    pub disconnects: Vec<DisconnectRec>,
    /// (session, ship, hour, at)
    pub ships: Vec<(String, String, String, String)>,
    pub open_file: Option<(String, String)>,
    pub live_session: Option<String>,
}

impl Changes {
    /// Anything but session times.
    pub fn rows(&self) -> bool {
        !self.new_sessions.is_empty()
            || !self.headers.is_empty()
            || !self.clean.is_empty()
            || !self.disconnects.is_empty()
            || !self.ships.is_empty()
            || self.open_file.is_some()
            || self.live_session.is_some()
    }

    pub fn time(&mut self, session: &str, at: &str) {
        match self.times.get_mut(session) {
            Some((lo, hi)) => {
                if at < lo.as_str() {
                    *lo = at.to_string();
                }
                if at > hi.as_str() {
                    *hi = at.to_string();
                }
            }
            None => {
                self.times
                    .insert(session.to_string(), (at.to_string(), at.to_string()));
            }
        }
    }
}

/// Everything the rollups read.
#[derive(Debug, Default)]
pub(crate) struct Loaded {
    pub sessions: Vec<SessionRec>,
    pub disconnects: Vec<DisconnectRec>,
    /// (ship, hour, last_at)
    pub ship_hours: Vec<(String, String, Option<String>)>,
    /// (ship, session)
    pub ship_sessions: Vec<(String, String)>,
    pub live_session: Option<String>,
}

pub(crate) struct Db {
    conn: Connection,
    covered: bool,
    pending: HashMap<String, (String, String)>,
    /// Latest release per (ship, hour), written with the session times:
    /// a later release in a known hour is not a new row.
    pending_ships: HashMap<(String, String), String>,
    /// (ship, hour) and (ship, session) pairs already written.
    known_hours: HashSet<(String, String)>,
    known_ship_sessions: HashSet<(String, String)>,
    last_flush: Instant,
    live: Option<String>,
    pub last_error: Option<String>,
}

impl Db {
    /// Opens the file; on any failure keeps working in memory and says so
    /// in `last_error`. A new file is "covered" (needs no replay) unless
    /// the core already had a history.
    pub fn open(path: &Path, core_known: bool) -> Db {
        let mut last_error = None;
        let conn = match Self::open_file(path) {
            Ok(c) => c,
            Err(e) => {
                last_error = Some(format!("stability store not opened, kept in memory: {e}"));
                let c = Connection::open_in_memory().expect("in-memory sqlite");
                c.execute_batch(SCHEMA).expect("schema");
                c.execute_batch(crate::health::SCHEMA).expect("schema");
                c
            }
        };
        let mut db = Db {
            conn,
            covered: true,
            pending: HashMap::new(),
            pending_ships: HashMap::new(),
            known_hours: HashSet::new(),
            known_ship_sessions: HashSet::new(),
            last_flush: Instant::now(),
            live: None,
            last_error,
        };
        db.live = db.meta("live_session");
        match db.meta("covered") {
            Some(v) => db.covered = v == "1",
            None => {
                db.covered = !core_known || db.last_error.is_some();
                db.set_meta("covered", if db.covered { "1" } else { "0" });
            }
        }
        db
    }

    fn open_file(path: &Path) -> rusqlite::Result<Connection> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let c = Connection::open(path)?;
        let found: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found > SCHEMA_VERSION {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "schema version {found} is newer than supported {SCHEMA_VERSION}"
            )));
        }
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "synchronous", "NORMAL")?;
        c.execute_batch(SCHEMA)?;
        // An added table: older builds leave it alone, so same version.
        c.execute_batch(crate::health::SCHEMA)?;
        c.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(c)
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    fn meta(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    fn set_meta(&mut self, key: &str, value: &str) {
        let r = self.conn.execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        );
        self.note(r.map(|_| ()));
    }

    pub(crate) fn note(&mut self, r: rusqlite::Result<()>) {
        if let Err(e) = r {
            self.last_error = Some(format!("stability store: {e}"));
        }
    }

    /// The live log's newest session.
    pub fn live_session(&self) -> Option<&str> {
        self.live.as_deref()
    }

    pub fn covered(&self) -> bool {
        self.covered
    }

    pub fn set_covered(&mut self) {
        self.covered = true;
        self.set_meta("covered", "1");
    }

    /// The session a file was in when its last batch ended.
    pub fn open_session(&self, source_key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT session FROM open_files WHERE source = ?1",
                [source_key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Applies a batch. Rows are written at once; session times are kept
    /// back until a row is written, `force` is set or [`TIMES_EVERY`]
    /// passed. Returns true when something was written.
    pub fn apply(&mut self, mut c: Changes, force: bool) -> bool {
        // A ship release is a new row only for a new hour or session; a
        // later release in a known one only moves `last_at`, written with
        // the session times.
        for (_, ship, hour, at) in &c.ships {
            match self.pending_ships.get_mut(&(ship.clone(), hour.clone())) {
                Some(t) if at.as_str() <= t.as_str() => {}
                Some(t) => *t = at.clone(),
                None => {
                    self.pending_ships
                        .insert((ship.clone(), hour.clone()), at.clone());
                }
            }
        }
        c.ships.retain(|(session, ship, hour, _)| {
            !self.known_hours.contains(&(ship.clone(), hour.clone()))
                || !self
                    .known_ship_sessions
                    .contains(&(ship.clone(), session.clone()))
        });
        for (id, (lo, hi)) in c.times.iter() {
            match self.pending.get_mut(id) {
                Some((plo, phi)) => {
                    if lo < plo {
                        *plo = lo.clone();
                    }
                    if hi > phi {
                        *phi = hi.clone();
                    }
                }
                None => {
                    self.pending.insert(id.clone(), (lo.clone(), hi.clone()));
                }
            }
        }
        let due = force || c.rows() || self.last_flush.elapsed() >= TIMES_EVERY;
        if !due || (!c.rows() && self.pending.is_empty() && self.pending_ships.is_empty()) {
            return false;
        }
        let r = self.write(&c);
        let ok = r.is_ok();
        self.note(r);
        if ok {
            if let Some(id) = c.live_session {
                self.live = Some(id);
            }
            self.pending.clear();
            self.pending_ships.clear();
            for (session, ship, hour, _) in c.ships {
                self.known_hours.insert((ship.clone(), hour));
                self.known_ship_sessions.insert((ship, session));
            }
            self.last_flush = Instant::now();
        }
        ok
    }

    /// Writes pending session times.
    pub fn flush(&mut self) {
        if !self.pending.is_empty() || !self.pending_ships.is_empty() {
            self.apply(Changes::default(), true);
        }
    }

    fn write(&mut self, c: &Changes) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        for (id, at) in &c.new_sessions {
            tx.execute(
                "INSERT OR IGNORE INTO sessions(id, first_at, last_at) VALUES (?1, ?2, ?2)",
                params![id, at],
            )?;
        }
        for (id, (lo, hi)) in &self.pending {
            tx.prepare_cached(
                "UPDATE sessions SET
                   first_at = CASE WHEN first_at IS NULL OR ?2 < first_at THEN ?2 ELSE first_at END,
                   last_at = CASE WHEN last_at IS NULL OR ?3 > last_at THEN ?3 ELSE last_at END
                 WHERE id = ?1",
            )?
            .execute(params![id, lo, hi])?;
        }
        for (id, col, v) in &c.headers {
            tx.execute(col.sql(), params![id, v])?;
        }
        for id in &c.clean {
            tx.execute("UPDATE sessions SET clean = 1 WHERE id = ?1", [id])?;
        }
        for d in &c.disconnects {
            tx.execute(
                "INSERT OR IGNORE INTO disconnects
                   (id, session, at, cause, category, uptime_secs, crash_uptime_secs, signal)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    d.id,
                    d.session,
                    d.at,
                    d.cause,
                    d.category,
                    d.uptime_secs,
                    d.crash_uptime_secs,
                    d.signal
                ],
            )?;
        }
        for ((ship, hour), at) in &self.pending_ships {
            tx.prepare_cached(
                "INSERT INTO ship_hours(ship, hour, last_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(ship, hour) DO UPDATE SET last_at =
                   CASE WHEN last_at IS NULL OR excluded.last_at > last_at
                        THEN excluded.last_at ELSE last_at END",
            )?
            .execute(params![ship, hour, at])?;
        }
        for (session, ship, _, _) in &c.ships {
            tx.prepare_cached(
                "INSERT OR IGNORE INTO ship_sessions(ship, session) VALUES (?1, ?2)",
            )?
            .execute(params![ship, session])?;
        }
        if let Some((source, session)) = &c.open_file {
            tx.execute(
                "INSERT INTO open_files(source, session) VALUES (?1, ?2)
                 ON CONFLICT(source) DO UPDATE SET session = excluded.session",
                params![source, session],
            )?;
        }
        if let Some(id) = &c.live_session {
            tx.execute(
                "INSERT INTO meta(key, value) VALUES ('live_session', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [id],
            )?;
        }
        tx.commit()
    }

    pub fn load(&self) -> Loaded {
        self.try_load().unwrap_or_default()
    }

    fn try_load(&self) -> rusqlite::Result<Loaded> {
        let mut out = Loaded {
            live_session: self.meta("live_session"),
            ..Default::default()
        };
        let mut st = self.conn.prepare(
            "SELECT id, first_at, last_at, file_version, branch, changelist, clean FROM sessions",
        )?;
        out.sessions = st
            .query_map([], |r| {
                Ok(SessionRec {
                    id: r.get(0)?,
                    first_at: r.get(1)?,
                    last_at: r.get(2)?,
                    file_version: r.get(3)?,
                    branch: r.get(4)?,
                    changelist: r.get(5)?,
                    clean: r.get::<_, i64>(6)? != 0,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut st = self.conn.prepare(
            "SELECT id, session, at, cause, category, uptime_secs, crash_uptime_secs, signal
             FROM disconnects",
        )?;
        out.disconnects = st
            .query_map([], |r| {
                Ok(DisconnectRec {
                    id: r.get(0)?,
                    session: r.get(1)?,
                    at: r.get(2)?,
                    cause: r.get(3)?,
                    category: r.get(4)?,
                    uptime_secs: r.get(5)?,
                    crash_uptime_secs: r.get(6)?,
                    signal: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut st = self
            .conn
            .prepare("SELECT ship, hour, last_at FROM ship_hours")?;
        out.ship_hours = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut st = self
            .conn
            .prepare("SELECT ship, session FROM ship_sessions")?;
        out.ship_sessions = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(out)
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.flush();
    }
}
