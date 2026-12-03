//! Database schema (store.md section 6). Versioned with `PRAGMA user_version`.

use rusqlite::Connection;

/// Current schema version. Bump it together with a migration in [`migrate`].
pub const SCHEMA_VERSION: i64 = 3;

/// The 13 `cumulativeCounts` fields, in `Counts` field order.
pub(crate) const COUNTER_NAMES: [&str; 13] = [
    "missions",
    "deaths",
    "sessions",
    "players",
    "quantum",
    "quantumSelect",
    "quantumArrive",
    "incap",
    "crimestat",
    "completed",
    "abandoned",
    "failed",
    "deactivated",
];

const V1: &str = r#"
CREATE TABLE missions (
    id         TEXT PRIMARY KEY,
    type       TEXT NOT NULL,
    faction    TEXT NOT NULL,
    outcome    TEXT NOT NULL,
    player     TEXT NOT NULL,
    ts         TEXT NOT NULL,
    mission_id TEXT,
    source     TEXT NOT NULL DEFAULT 'local'
);
CREATE TABLE deaths (
    id      TEXT PRIMARY KEY,
    player  TEXT NOT NULL,
    ts      TEXT NOT NULL,
    body_id TEXT,
    source  TEXT NOT NULL DEFAULT 'local'
);
CREATE TABLE sessions (
    id     TEXT PRIMARY KEY,
    player TEXT NOT NULL,
    ts     TEXT,
    source TEXT NOT NULL DEFAULT 'local'
);
CREATE TABLE quantum (
    id          TEXT PRIMARY KEY,
    phase       TEXT NOT NULL,
    player      TEXT NOT NULL,
    ts          TEXT NOT NULL,
    destination TEXT,
    vehicle     TEXT,
    source      TEXT NOT NULL DEFAULT 'local'
);
CREATE TABLE incap (
    id     TEXT PRIMARY KEY,
    player TEXT NOT NULL,
    ts     TEXT NOT NULL,
    text   TEXT,
    source TEXT NOT NULL DEFAULT 'local'
);
CREATE TABLE crimestat (
    id     TEXT PRIMARY KEY,
    player TEXT NOT NULL,
    ts     TEXT NOT NULL,
    rating NUMERIC,
    delta  NUMERIC,
    source TEXT NOT NULL DEFAULT 'local'
);
-- Insertion order (rowid) is the JS `players` array order.
CREATE TABLE players (
    handle     TEXT PRIMARY KEY,
    first_seen TEXT
);
CREATE TABLE heat (
    ym   TEXT NOT NULL,
    dow  INTEGER NOT NULL,
    hour INTEGER NOT NULL,
    n    INTEGER NOT NULL,
    PRIMARY KEY (ym, dow, hour)
) WITHOUT ROWID;
CREATE TABLE counters (
    name TEXT PRIMARY KEY,
    n    INTEGER NOT NULL
) WITHOUT ROWID;
-- One row per canonical file path: the cursor plus the per-file ingest state
-- the JS kept in local variables of ingestFile, so a pass can resume.
CREATE TABLE cursors (
    path         TEXT PRIMARY KEY,
    byte_offset  INTEGER NOT NULL,
    size         INTEGER NOT NULL,
    mtime_ms     REAL NOT NULL,
    from_zero    INTEGER NOT NULL,
    count_file   INTEGER NOT NULL,
    session_done INTEGER NOT NULL,
    handle       TEXT,
    session_ts   TEXT,
    lines        INTEGER NOT NULL
) WITHOUT ROWID;
-- mission:marker generators seen in the current pass of a file.
CREATE TABLE generators (
    path       TEXT NOT NULL,
    mission_id TEXT NOT NULL,
    generator  TEXT NOT NULL,
    PRIMARY KEY (path, mission_id)
) WITHOUT ROWID;
CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT
) WITHOUT ROWID;
"#;

/// Version 2 (review finding 5): the live-log bookkeeping gc-core kept in
/// `live-log.json`, now written in the same transaction as the rows.
const V2: &str = r#"
-- The live log's identity as last stored with its cursor: one row.
CREATE TABLE live_log (
    slot    INTEGER PRIMARY KEY CHECK (slot = 1),
    path    TEXT NOT NULL,
    -- File identity (volume, index) as decimal text: a u64 can exceed an
    -- SQLite integer. Both NULL when unknown.
    id_hi   TEXT,
    id_lo   TEXT,
    header  TEXT
);
-- Moved live logs already read through the live cursor, so the archive
-- pass skips them.
CREATE TABLE covered (
    path     TEXT PRIMARY KEY,
    size     INTEGER NOT NULL,
    mtime_ms REAL NOT NULL
) WITHOUT ROWID;
"#;

/// Version 3 (review finding 10): the identity of every other channel's
/// `Game.log` the archive pass reads (PTU, other installs), so a log that
/// channel's game moved into its own `logbackups` is recognised there.
const V3: &str = r#"
CREATE TABLE channel_logs (
    path    TEXT PRIMARY KEY,
    id_hi   TEXT,
    id_lo   TEXT,
    header  TEXT
) WITHOUT ROWID;
"#;

/// Errors from [`migrate`].
pub(crate) enum MigrateError {
    Sqlite(rusqlite::Error),
    TooNew(i64),
}

impl From<rusqlite::Error> for MigrateError {
    fn from(e: rusqlite::Error) -> Self {
        MigrateError::Sqlite(e)
    }
}

/// Create or upgrade the schema in one transaction.
pub(crate) fn migrate(conn: &mut Connection) -> Result<(), MigrateError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(MigrateError::TooNew(version));
    }
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    let tx = conn.transaction()?;
    if version < 1 {
        tx.execute_batch(V1)?;
        for name in COUNTER_NAMES {
            tx.execute(
                "INSERT OR IGNORE INTO counters(name, n) VALUES (?1, 0)",
                [name],
            )?;
        }
    }
    if version < 2 {
        tx.execute_batch(V2)?;
    }
    if version < 3 {
        tx.execute_batch(V3)?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}
