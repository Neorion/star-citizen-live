//! Server health: one row a minute of what the game itself reports about
//! the server and the connection (its telemetry, with the Debug Info option
//! on). The app feeds it; this crate reads no telemetry. Kept 30 days in
//! this module's file on this PC, and never served or sent anywhere.

use crate::StabilityHandle;
use rusqlite::{params, Connection};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS server_health(
  at TEXT PRIMARY KEY,
  shard TEXT,
  server_fps REAL,
  server_fps_low REAL,
  hitches INTEGER,
  ping_ms REAL,
  loss REAL,
  client_fps REAL
);
";

/// Rows kept: 30 days of minutes.
const KEEP: i64 = 30 * 24 * 60;
/// Minutes the chart shows.
pub const RECENT: usize = 60;

/// One minute. Times are UTC stamps (`2026-12-22T08:00:00.000Z`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HealthSample {
    pub at: String,
    pub shard: Option<String>,
    pub server_fps: Option<f64>,
    pub server_fps_low: Option<f64>,
    pub hitches: Option<u32>,
    pub ping_ms: Option<f64>,
    pub loss_percent: Option<f64>,
    pub client_fps: Option<f64>,
}

/// Every kept minute on one server, together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerRow {
    pub shard: Option<String>,
    pub minutes: u32,
    pub server_fps: Option<f64>,
    pub server_fps_low: Option<f64>,
    pub ping_ms: Option<f64>,
    pub last_at: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerHealth {
    /// The latest minutes, oldest first (at most [`RECENT`]).
    pub recent: Vec<HealthSample>,
    /// Per server, last played first.
    pub servers: Vec<ServerRow>,
}

impl StabilityHandle {
    /// Keep one minute.
    pub fn add_health(&self, s: &HealthSample) {
        let mut st = self.lock();
        let r = insert(st.db.conn(), s);
        st.db.note(r);
        st.changed();
    }

    pub fn server_health(&self) -> ServerHealth {
        let mut st = self.lock();
        match load(st.db.conn()) {
            Ok(h) => h,
            Err(e) => {
                st.db.note(Err(e));
                ServerHealth::default()
            }
        }
    }
}

fn insert(c: &Connection, s: &HealthSample) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO server_health
         (at, shard, server_fps, server_fps_low, hitches, ping_ms, loss, client_fps)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            s.at,
            s.shard,
            s.server_fps,
            s.server_fps_low,
            s.hitches,
            s.ping_ms,
            s.loss_percent,
            s.client_fps
        ],
    )?;
    c.execute(
        "DELETE FROM server_health WHERE at <=
         (SELECT at FROM server_health ORDER BY at DESC LIMIT 1 OFFSET ?1)",
        [KEEP],
    )?;
    Ok(())
}

fn load(c: &Connection) -> rusqlite::Result<ServerHealth> {
    let mut q = c.prepare(
        "SELECT at, shard, server_fps, server_fps_low, hitches, ping_ms, loss, client_fps
         FROM server_health ORDER BY at DESC LIMIT ?1",
    )?;
    let mut recent = q
        .query_map([RECENT as i64], |r| {
            Ok(HealthSample {
                at: r.get(0)?,
                shard: r.get(1)?,
                server_fps: r.get(2)?,
                server_fps_low: r.get(3)?,
                hitches: r.get(4)?,
                ping_ms: r.get(5)?,
                loss_percent: r.get(6)?,
                client_fps: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    recent.reverse();
    let mut q = c.prepare(
        "SELECT shard, COUNT(*), AVG(server_fps), MIN(server_fps_low), AVG(ping_ms), MAX(at)
         FROM server_health GROUP BY shard ORDER BY MAX(at) DESC LIMIT 50",
    )?;
    let servers = q
        .query_map([], |r| {
            Ok(ServerRow {
                shard: r.get(0)?,
                minutes: r.get(1)?,
                server_fps: r.get(2)?,
                server_fps_low: r.get(3)?,
                ping_ms: r.get(4)?,
                last_at: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ServerHealth { recent, servers })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_add_up_per_server_and_survive_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let h = StabilityHandle::open(d.path(), d.path());
        let v = h.version();
        for (at, shard, fps, low) in [
            ("2030-01-01T10:00:00.000Z", "pub_test_one", 30.0, 28.0),
            ("2030-01-01T10:01:00.000Z", "pub_test_one", 20.0, 9.0),
            ("2030-01-01T11:00:00.000Z", "pub_test_two", 10.0, 5.0),
        ] {
            h.add_health(&HealthSample {
                at: at.into(),
                shard: Some(shard.into()),
                server_fps: Some(fps),
                server_fps_low: Some(low),
                ping_ms: Some(100.0),
                ..Default::default()
            });
        }
        assert!(h.version() > v, "the tab redraws");
        assert_eq!(h.last_error(), None);
        drop(h);
        let s = StabilityHandle::open(d.path(), d.path()).server_health();
        assert_eq!(s.recent.len(), 3);
        assert_eq!(s.recent[0].at, "2030-01-01T10:00:00.000Z");
        assert_eq!(s.servers.len(), 2);
        assert_eq!(s.servers[0].shard.as_deref(), Some("pub_test_two"));
        let one = &s.servers[1];
        assert_eq!(
            (one.minutes, one.server_fps, one.server_fps_low),
            (2, Some(25.0), Some(9.0))
        );
    }
}
