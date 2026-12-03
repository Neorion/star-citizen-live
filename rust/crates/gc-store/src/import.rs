//! One-time import of a legacy `history.json` + `log-cursors.json`
//! (store.md sections 1 and 6, tail.md section 4).
//!
//! Ids already present are kept as they are. A row without an id gets the
//! LEGACY fallback id of `normalizeHistory`, which differs from the live id
//! for some kinds (store.md section 1), so ids are never recomputed when
//! present. Rows without `ts` are dropped (sessions excepted), like
//! `normalizeHistory` does.

use crate::js::{join_part, js_number, js_string, or_empty, truthy, truthy_string};
use crate::{
    add_meta_int, number_to_sql, recount, save_imported_cursor, set_counters, set_meta, Error,
    Result,
};
use gc_model::id_for;
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, ToSql};
use serde_json::{Map, Value};

/// Meta keys other than files/lines/generatedAt/lastFlushAt are kept under
/// this prefix, as JSON text.
pub(crate) const LEGACY_META_PREFIX: &str = "legacy.";

/// What [`crate::Store::import_legacy`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    /// Record rows inserted (missions, deaths, sessions, quantum, incap, crimestat).
    pub rows: u64,
    /// Rows that had no id and got the legacy fallback id.
    pub ids_filled: u64,
    /// Rows dropped for having no `ts` (or not being an object).
    pub dropped: u64,
    /// Rows whose id was already imported (the JS kept such duplicates).
    pub duplicates: u64,
    pub players: u64,
    pub heat_cells: u64,
    /// Heat keys not of the form `YYYY-MM|dow|hour`, skipped.
    pub bad_heat_keys: u64,
    pub cursors: u64,
    /// Cursor entries without a numeric `size`, skipped.
    pub bad_cursors: u64,
}

fn array<'a>(h: &'a Map<String, Value>, key: &str) -> Result<&'a [Value]> {
    match h.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(Error::BadLegacy(format!("`{key}` is not an array"))),
    }
}

/// `String(v)` for present, non-null values.
fn opt_str(o: &Map<String, Value>, k: &str) -> Option<String> {
    match o.get(k) {
        None | Some(Value::Null) => None,
        Some(v) => Some(js_string(v)),
    }
}

fn source(o: &Map<String, Value>) -> String {
    truthy_string(o.get("source")).unwrap_or_else(|| crate::LOCAL_SOURCE.to_string())
}

fn number(o: &Map<String, Value>, k: &str) -> SqlValue {
    match o.get(k) {
        None | Some(Value::Null) => SqlValue::Null,
        Some(v) => js_number(v).map_or(SqlValue::Null, number_to_sql),
    }
}

fn legacy_id(parts: &[String]) -> String {
    let refs: Vec<Option<&str>> = parts.iter().map(|p| Some(p.as_str())).collect();
    id_for(&refs)
}

/// Every table a history lives in: emptied by a replacing import.
const HISTORY_TABLES: [&str; 14] = [
    "missions",
    "deaths",
    "sessions",
    "quantum",
    "incap",
    "crimestat",
    "players",
    "heat",
    "cursors",
    "generators",
    "meta",
    "live_log",
    "covered",
    "channel_logs",
];

/// With `replace`, whatever the store holds is dropped first, in the same
/// transaction; refused like a plain import when a legacy history was
/// already imported (meta `importedAt`), so it runs once.
pub(crate) fn import(
    conn: &mut Connection,
    history: &Value,
    cursors: Option<&Value>,
    replace: bool,
) -> Result<ImportReport> {
    let h = history
        .as_object()
        .ok_or_else(|| Error::BadLegacy("history is not an object".into()))?;
    let cursor_map = match cursors {
        None | Some(Value::Null) => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => return Err(Error::BadLegacy("cursors are not an object".into())),
    };
    let tx = conn.transaction()?;
    if replace {
        let imported: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM meta WHERE key = 'importedAt')",
            [],
            |r| r.get(0),
        )?;
        if imported {
            return Err(Error::NotEmpty);
        }
        for t in HISTORY_TABLES {
            tx.execute(&format!("DELETE FROM {t}"), [])?;
        }
        tx.execute("UPDATE counters SET n = 0", [])?;
    }
    let empty: bool = tx.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM missions) AND NOT EXISTS (SELECT 1 FROM deaths)
            AND NOT EXISTS (SELECT 1 FROM sessions) AND NOT EXISTS (SELECT 1 FROM quantum)
            AND NOT EXISTS (SELECT 1 FROM incap) AND NOT EXISTS (SELECT 1 FROM crimestat)
            AND NOT EXISTS (SELECT 1 FROM players) AND NOT EXISTS (SELECT 1 FROM heat)
            AND NOT EXISTS (SELECT 1 FROM cursors)
            AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'importedAt')",
        [],
        |r| r.get(0),
    )?;
    if !empty {
        return Err(Error::NotEmpty);
    }

    let mut rep = ImportReport::default();
    let put = |rep: &mut ImportReport, sql: &str, p: &[&dyn ToSql]| -> Result<()> {
        if tx.prepare_cached(sql)?.execute(p)? > 0 {
            rep.rows += 1;
        } else {
            rep.duplicates += 1;
        }
        Ok(())
    };
    let rows = |key: &str| -> Result<Vec<&Map<String, Value>>> {
        Ok(array(h, key)?.iter().filter_map(Value::as_object).collect())
    };
    let id_or =
        |rep: &mut ImportReport, o: &Map<String, Value>, parts: Vec<String>| match truthy_string(
            o.get("id"),
        ) {
            Some(id) => id,
            None => {
                rep.ids_filled += 1;
                legacy_id(&parts)
            }
        };

    for key in [
        "missions",
        "deaths",
        "sessions",
        "quantum",
        "incap",
        "crimestat",
    ] {
        let all = array(h, key)?.len() as u64;
        let objs = rows(key)?;
        rep.dropped += all - objs.len() as u64;
        for o in objs {
            let g = |k: &str| o.get(k);
            if key != "sessions" && !truthy(g("ts")) {
                rep.dropped += 1;
                continue;
            }
            let ts = opt_str(o, "ts");
            let s = |k: &str| opt_str(o, k).unwrap_or_default();
            match key {
                "missions" => {
                    let id = id_or(
                        &mut rep,
                        o,
                        vec![
                            "mission".into(),
                            join_part(g("player")),
                            join_part(g("ts")),
                            join_part(g("outcome")),
                            join_part(g("type")),
                            join_part(g("faction")),
                        ],
                    );
                    put(&mut rep,
                        "INSERT OR IGNORE INTO missions(id, type, faction, outcome, player, ts, mission_id, source)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![id, s("type"), s("faction"), s("outcome"), s("player"), ts,
                                opt_str(o, "missionId"), source(o)])?;
                }
                "deaths" => {
                    let id = id_or(
                        &mut rep,
                        o,
                        vec![
                            "death".into(),
                            join_part(g("player")),
                            join_part(g("ts")),
                            or_empty(g("bodyId")),
                        ],
                    );
                    put(
                        &mut rep,
                        "INSERT OR IGNORE INTO deaths(id, player, ts, body_id, source)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![id, s("player"), ts, opt_str(o, "bodyId"), source(o)],
                    )?;
                }
                "sessions" => {
                    let id = id_or(
                        &mut rep,
                        o,
                        vec!["session".into(), join_part(g("player")), or_empty(g("ts"))],
                    );
                    put(&mut rep,
                        "INSERT OR IGNORE INTO sessions(id, player, ts, source) VALUES (?1, ?2, ?3, ?4)",
                        params![id, s("player"), ts, source(o)])?;
                }
                "quantum" => {
                    let id = id_or(
                        &mut rep,
                        o,
                        vec![
                            "quantum".into(),
                            or_empty(g("phase")),
                            or_empty(g("player")),
                            join_part(g("ts")),
                            or_empty(g("destination")),
                            or_empty(g("vehicle")),
                        ],
                    );
                    put(&mut rep,
                        "INSERT OR IGNORE INTO quantum(id, phase, player, ts, destination, vehicle, source)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![id, s("phase"), s("player"), ts, opt_str(o, "destination"),
                                opt_str(o, "vehicle"), source(o)])?;
                }
                "incap" => {
                    let id = id_or(
                        &mut rep,
                        o,
                        vec![
                            "incap".into(),
                            or_empty(g("player")),
                            join_part(g("ts")),
                            or_empty(g("text")),
                        ],
                    );
                    put(&mut rep,
                        "INSERT OR IGNORE INTO incap(id, player, ts, text, source) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![id, s("player"), ts, opt_str(o, "text"), source(o)])?;
                }
                _ => {
                    let id = id_or(
                        &mut rep,
                        o,
                        vec![
                            "crimestat".into(),
                            or_empty(g("player")),
                            join_part(g("ts")),
                            or_empty(g("rating")),
                            or_empty(g("delta")),
                        ],
                    );
                    put(
                        &mut rep,
                        "INSERT OR IGNORE INTO crimestat(id, player, ts, rating, delta, source)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![
                            id,
                            s("player"),
                            ts,
                            number(o, "rating"),
                            number(o, "delta"),
                            source(o)
                        ],
                    )?;
                }
            }
        }
    }

    for p in array(h, "players")? {
        if truthy(Some(p))
            && tx
                .prepare_cached("INSERT OR IGNORE INTO players(handle) VALUES (?1)")?
                .execute([js_string(p)])?
                > 0
        {
            rep.players += 1;
        }
    }

    if let Some(Value::Object(heat)) = h.get("heat") {
        let mut st = tx.prepare_cached(
            "INSERT INTO heat(ym, dow, hour, n) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(ym, dow, hour) DO UPDATE SET n = n + excluded.n",
        )?;
        for (k, v) in heat {
            match (parse_heat_key(k), v.as_u64()) {
                (Some((ym, dow, hour)), Some(n)) => {
                    st.execute(params![ym, dow, hour, n as i64])?;
                    rep.heat_cells += 1;
                }
                _ => rep.bad_heat_keys += 1,
            }
        }
    }

    if let Some(Value::Object(meta)) = h.get("meta") {
        for (k, v) in meta {
            match (k.as_str(), v) {
                ("files" | "lines", v) => {
                    add_meta_int(&tx, k, v.as_f64().map_or(0, |f| f.max(0.0) as u64))?
                }
                ("generatedAt" | "lastFlushAt", Value::String(s)) => set_meta(&tx, k, s)?,
                ("generatedAt" | "lastFlushAt", _) => {}
                _ => set_meta(
                    &tx,
                    &format!("{LEGACY_META_PREFIX}{k}"),
                    &serde_json::to_string(v)?,
                )?,
            }
        }
    }

    for (path, c) in cursor_map.into_iter().flatten() {
        let size = c.get("size").and_then(Value::as_f64).filter(|s| *s >= 0.0);
        match size {
            Some(size) => {
                let mtime = c.get("mtimeMs").and_then(Value::as_f64).unwrap_or(0.0);
                save_imported_cursor(&tx, path, size as u64, mtime)?;
                rep.cursors += 1;
            }
            None => rep.bad_cursors += 1,
        }
    }

    set_counters(&tx, &recount(&tx)?)?;
    set_meta(&tx, "importedAt", &crate::js::iso_now())?;
    tx.commit()?;
    Ok(rep)
}

/// `YYYY-MM|dow|hour` in the exact form `applyEvent` writes.
fn parse_heat_key(k: &str) -> Option<(&str, i64, i64)> {
    let mut it = k.split('|');
    let (ym, dow, hour) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || ym.is_empty() {
        return None;
    }
    let d: i64 = dow.parse().ok()?;
    let h: i64 = hour.parse().ok()?;
    let canonical = d.to_string() == dow && h.to_string() == hour;
    (canonical && (0..7).contains(&d) && (0..24).contains(&h)).then_some((ym, d, h))
}
