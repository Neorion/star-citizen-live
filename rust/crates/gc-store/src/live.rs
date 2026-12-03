//! Live-log bookkeeping (schema version 2, review finding 5): which file is
//! the live log, and which moved live logs were already read through the
//! live cursor. gc-core kept this in `live-log.json`; it now sits in the
//! database and is written in the same transaction as the rows it describes,
//! so a lost file or a kill between two writes cannot make a log be read
//! twice.

use crate::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;

/// The live log's identity, as last stored with its cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLog {
    /// Canonical path key (the live cursor's path).
    pub path: String,
    /// File identity (volume and index, or device and inode), if known.
    pub file_id: Option<(u64, u64)>,
    /// First line of the file, if any.
    pub header: Option<String>,
}

/// A moved live log already read through the live cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct CoveredLog {
    /// Canonical path key of the moved file.
    pub path: String,
    pub size: u64,
    pub mtime_ms: f64,
}

/// Bookkeeping written together with one batch (see
/// [`crate::Store::ingest_with`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct LiveNote<'a> {
    /// Store this as the live log's identity.
    pub live: Option<&'a LiveLog>,
    /// Record this moved log as covered.
    pub covered: Option<&'a CoveredLog>,
    /// Store this as the identity of another channel's `Game.log` (one
    /// row per path; schema version 3, review finding 10).
    pub channel: Option<&'a LiveLog>,
}

pub(crate) fn write_note(conn: &Connection, note: &LiveNote<'_>) -> Result<()> {
    if let Some(l) = note.live {
        set_live(conn, l)?;
    }
    if let Some(c) = note.covered {
        add_covered(conn, c)?;
    }
    if let Some(l) = note.channel {
        set_channel(conn, l)?;
    }
    Ok(())
}

fn id_text(l: &LiveLog) -> (Option<String>, Option<String>) {
    match l.file_id {
        Some((a, b)) => (Some(a.to_string()), Some(b.to_string())),
        None => (None, None),
    }
}

fn parse_id(hi: Option<String>, lo: Option<String>) -> Option<(u64, u64)> {
    match (hi, lo) {
        (Some(a), Some(b)) => a.parse().ok().zip(b.parse().ok()),
        _ => None,
    }
}

pub(crate) fn set_channel(conn: &Connection, l: &LiveLog) -> Result<()> {
    let (hi, lo) = id_text(l);
    conn.prepare_cached(
        "INSERT OR REPLACE INTO channel_logs(path, id_hi, id_lo, header)
         VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![l.path, hi, lo, l.header])?;
    Ok(())
}

pub(crate) fn channels(conn: &Connection) -> Result<HashMap<String, LiveLog>> {
    let mut st = conn.prepare("SELECT path, id_hi, id_lo, header FROM channel_logs")?;
    let rows = st.query_map([], |r| {
        let path: String = r.get(0)?;
        Ok((
            path.clone(),
            LiveLog {
                path,
                file_id: parse_id(r.get(1)?, r.get(2)?),
                header: r.get(3)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn set_live(conn: &Connection, l: &LiveLog) -> Result<()> {
    let (hi, lo) = id_text(l);
    conn.prepare_cached(
        "INSERT OR REPLACE INTO live_log(slot, path, id_hi, id_lo, header)
         VALUES (1, ?1, ?2, ?3, ?4)",
    )?
    .execute(params![l.path, hi, lo, l.header])?;
    Ok(())
}

pub(crate) fn add_covered(conn: &Connection, c: &CoveredLog) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR REPLACE INTO covered(path, size, mtime_ms) VALUES (?1, ?2, ?3)",
    )?
    .execute(params![c.path, c.size as i64, c.mtime_ms])?;
    Ok(())
}

pub(crate) fn live(conn: &Connection) -> Result<Option<LiveLog>> {
    Ok(conn
        .query_row(
            "SELECT path, id_hi, id_lo, header FROM live_log WHERE slot = 1",
            [],
            |r| {
                Ok(LiveLog {
                    path: r.get(0)?,
                    file_id: parse_id(r.get(1)?, r.get(2)?),
                    header: r.get(3)?,
                })
            },
        )
        .optional()?)
}

pub(crate) fn covered(conn: &Connection) -> Result<HashMap<String, (u64, f64)>> {
    let mut st = conn.prepare("SELECT path, size, mtime_ms FROM covered")?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            (r.get::<_, i64>(1)? as u64, r.get::<_, f64>(2)?),
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// True when no bookkeeping is stored yet.
pub(crate) fn is_empty(conn: &Connection) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM live_log) + (SELECT COUNT(*) FROM covered)",
        [],
        |r| r.get(0),
    )?;
    Ok(n == 0)
}
