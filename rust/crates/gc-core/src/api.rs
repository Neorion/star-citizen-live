//! [`gc_model::LocalApi`] over the running engine: the JSON shapes of the
//! JS `LiveRelay` routes (server.md section 2.2 and 3).
//!
//! Reads take the monitor lock briefly and use the second (read-only) store
//! connection; `monitor` uses the cached running counters and never scans
//! history. Fabric-backed parts use the server.md section 1 defaults.

use crate::corpus::{self, CorpusEntry, StoreView};
use crate::time::iso_now;
use crate::{feed, fsbrowse, reparse, worker::WorkerMsg, Shared};
use gc_model::{ApiError, ApiResult, BusMessage, Counts, FileCursor, LocalApi, LogRole};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MONITOR_DEFAULT_LIMIT: usize = 250;
const MONITOR_MAX_LIMIT: usize = 1000;
const FEED_DEFAULT_LIMIT: usize = 400;
const FEED_MAX_LIMIT: usize = 2000;
const SLICE_DEFAULT: u64 = 65536;
const SLICE_MIN: u64 = 1024;
const SLICE_MAX: u64 = 512 * 1024;
const ANALYTICS_ROWS: usize = 20000;
/// Longest `POST corpus/sync` waits for the pass before answering.
const SYNC_WAIT: Duration = Duration::from_secs(300);
const LOG_NOT_FOUND: &str = "Game.log not found — set the path in Settings or SC_LOGFILE";

/// The engine's [`LocalApi`].
pub struct CoreApi {
    sh: Arc<Shared>,
}

/// JS truthiness of a JSON value.
pub(crate) fn js_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn stopped() -> ApiError {
    ApiError::new(503, "engine stopped")
}

fn collection(data: Value) -> Value {
    json!({ "type": "Collection", "data": data })
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// JS `s.slice(0, 7)` for a month key; `None` when shorter.
fn ym_of(s: &str) -> Option<String> {
    let mut it = s.char_indices();
    let end = it.nth(7).map_or(s.len(), |(i, _)| i);
    (s.chars().count() >= 7).then(|| s[..end].to_string())
}

fn last_n<T: Clone>(v: &[T], n: usize) -> &[T] {
    &v[v.len().saturating_sub(n)..]
}

impl CoreApi {
    pub(crate) fn new(sh: Arc<Shared>) -> Self {
        CoreApi { sh }
    }

    fn check_running(&self) -> Result<(), ApiError> {
        if self.sh.stopping() || self.sh.lock_reader().is_none() {
            return Err(stopped());
        }
        Ok(())
    }

    /// `_logInfo()`.
    fn log_info_data(&self) -> (Value, Option<(PathBuf, u64)>) {
        let loc = self.sh.log_loc();
        let path = loc.path.clone();
        let mut info = json!({
            "path": path.as_ref().map(|p| p.to_string_lossy().to_string()),
            "channel": loc.channel,
            "exists": false,
            "size": 0,
            "mtime": Value::Null,
        });
        let mut found = None;
        if let Some(p) = path {
            if let Ok(st) = gc_tail::stat(&p) {
                info["exists"] = Value::Bool(true);
                info["size"] = Value::from(st.size);
                info["mtime"] = Value::from(crate::time::iso_from_ms(st.mtime_ms));
                found = Some((p, st.size));
            }
        }
        (info, found)
    }

    /// Every file the corpus covers: the live log first, then discovery.
    fn corpus_entries(&self) -> Vec<CorpusEntry> {
        let live = self.sh.log_loc().key;
        let mut out: Vec<CorpusEntry> = Vec::new();
        if let Some(k) = &live {
            out.push(CorpusEntry {
                path: k.clone(),
                role: LogRole::Live,
            });
        }
        for f in gc_tail::discover_corpus(self.sh.corpus_options()) {
            let key = gc_tail::canonical_key(&f.path);
            if !out.iter().any(|e| e.path == key) {
                out.push(CorpusEntry {
                    path: key,
                    role: f.role,
                });
            }
        }
        out
    }

    /// `_corpusStatus()`, cached for [`crate::Tuning::corpus_cache`].
    fn corpus_json(&self) -> Result<Value, ApiError> {
        if let Some((at, v)) = &self.sh.lock_caches().corpus {
            if at.elapsed() < self.sh.tuning.corpus_cache {
                return Ok(v.clone());
            }
        }
        let entries = self.corpus_entries();
        *self.sh.lock_files() = entries.clone();
        let (cursors, meta) = {
            let r = self.sh.lock_reader();
            let store = r.as_ref().ok_or_else(stopped)?;
            let cursors = store
                .cursors()
                .map_err(|e| ApiError::new(500, e.to_string()))?;
            let meta = store
                .meta()
                .map_err(|e| ApiError::new(500, e.to_string()))?;
            (cursors, meta)
        };
        let cursors: HashMap<String, FileCursor> =
            cursors.into_iter().map(|c| (c.path.clone(), c)).collect();
        let counts = self.sh.counts();
        let covered = self.sh.lock_covered().clone();
        let lists = self.sh.lock_lists().clone();
        let view = StoreView {
            cursors: &cursors,
            counts: &counts,
            files_meta: meta.files,
            lines_meta: meta.lines,
            last_sync_at: meta.last_flush_at.clone().or(meta.generated_at.clone()),
            owner_pubkey: meta
                .extra
                .get("ownerPubkey")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        };
        let live_key = self.sh.log_loc().key;
        let v = corpus::summarize(&entries, live_key.as_deref(), &covered, &view, &lists);
        self.sh.lock_caches().corpus = Some((Instant::now(), v.clone()));
        Ok(v)
    }

    /// Ask the worker for a full pass and wait for its result.
    fn run_sync(&self) -> Value {
        let (tx, rx) = std::sync::mpsc::channel();
        if self.sh.worker_tx.send(WorkerMsg::Sync(Some(tx))).is_err() {
            return Value::Null;
        }
        let deadline = Instant::now() + SYNC_WAIT;
        loop {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(v) => return v,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Value::Null,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if self.sh.stopping() || Instant::now() >= deadline {
                        // Still running; progress shows in historySync.
                        return json!({ "pending": true });
                    }
                }
            }
        }
    }

    fn fs_roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(h) = fsbrowse::home_dir() {
            roots.push(h);
        }
        roots.extend(gc_tail::install_bases(&self.sh.locate_options()));
        if let Some(p) = self.sh.log_loc().path {
            if let Some(dir) = p.parent() {
                roots.push(dir.to_path_buf());
                // `<base>/<CHANNEL>/Game.log`: allow the install base too.
                if gc_tail::channel_from_path(&p).is_some() {
                    if let Some(base) = dir.parent() {
                        roots.push(base.to_path_buf());
                    }
                }
            }
        }
        roots
    }

    fn analytics_json(&self) -> ApiResult {
        let (history, meta) = {
            let r = self.sh.lock_reader();
            let store = r.as_ref().ok_or_else(stopped)?;
            let meta = store
                .meta()
                .map_err(|e| ApiError::new(500, e.to_string()))?;
            let counts = self.sh.counts();
            let groups = self.sh.lock_monitor().mission_group_count();
            let stamp = format!(
                "{}:{}:{}:{}",
                meta.last_flush_at
                    .as_deref()
                    .or(meta.generated_at.as_deref())
                    .unwrap_or(""),
                counts.missions,
                counts.deaths,
                groups
            );
            if let Some((at, s, v)) = &self.sh.lock_caches().analytics {
                if *s == stamp && at.elapsed() < self.sh.tuning.analytics_cache {
                    return Ok(v.clone());
                }
            }
            let h = store
                .export_history()
                .map_err(|e| ApiError::new(500, e.to_string()))?;
            ((h, stamp), meta)
        };
        let (h, stamp) = history;

        // Live missions that started and have no outcome yet.
        let (live_active, live_players) = {
            let mon = self.sh.lock_monitor();
            let me = mon.session_handle.clone().unwrap_or_else(|| "you".into());
            let rows: Vec<Value> = mon
                .active_groups()
                .filter_map(|m| {
                    let ts = m
                        .started_at
                        .clone()
                        .filter(|s| !s.is_empty())
                        .or_else(|| m.first_seen.clone().filter(|s| !s.is_empty()))?;
                    Some(json!({
                        "type": gc_parse::mission_type(m.generator.as_deref()),
                        "faction": gc_parse::mission_faction(m.generator.as_deref()),
                        "outcome": Value::Null,
                        "player": m.player.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| me.clone()),
                        "ts": ts,
                        "active": true,
                        "source": "local",
                    }))
                })
                .collect();
            let names: Vec<String> = mon.player_names().map(str::to_string).collect();
            (rows, names)
        };

        let to_vals = |v: Value| match v {
            Value::Array(a) => a,
            _ => Vec::new(),
        };
        let ser =
            |v: Result<Value, serde_json::Error>| v.map_err(|e| ApiError::new(500, e.to_string()));
        let mut missions = to_vals(ser(serde_json::to_value(&h.missions))?);
        missions.extend(live_active);
        let deaths = to_vals(ser(serde_json::to_value(&h.deaths))?);
        let sessions = ser(serde_json::to_value(&h.sessions))?;
        let quantum = to_vals(ser(serde_json::to_value(&h.quantum))?);
        let incap = to_vals(ser(serde_json::to_value(&h.incap))?);
        let crimestat = to_vals(ser(serde_json::to_value(&h.crimestat))?);

        let heatcells: Vec<Value> = h
            .heat
            .iter()
            .map(|(k, n)| {
                let p: Vec<&str> = k.split('|').collect();
                let num = |s: Option<&&str>| {
                    let s = s.map_or("", |s| s.trim());
                    if s.is_empty() {
                        Value::from(0)
                    } else {
                        s.parse::<i64>().map(Value::from).unwrap_or(Value::Null)
                    }
                };
                json!({ "ym": p.first().copied().unwrap_or(""), "d": num(p.get(1)), "h": num(p.get(2)), "n": n })
            })
            .collect();

        let mut months: HashSet<String> = HashSet::new();
        for rows in [&missions, &deaths, &quantum, &incap, &crimestat] {
            for r in rows.iter() {
                if let Some(y) = r.get("ts").and_then(Value::as_str).and_then(ym_of) {
                    months.insert(y);
                }
            }
        }
        for c in &heatcells {
            if let Some(y) = c.get("ym").and_then(Value::as_str) {
                months.insert(y.to_string());
            }
        }
        let mut months: Vec<String> = months.into_iter().collect();
        months.sort();
        months.reverse();

        let mut seen: HashSet<String> = HashSet::new();
        let mut players: Vec<String> = Vec::new();
        let mut add = |p: &str| {
            if !p.is_empty() && seen.insert(p.to_string()) {
                players.push(p.to_string());
            }
        };
        h.players.iter().for_each(|p| add(p));
        live_players.iter().for_each(|p| add(p));
        for rows in [&missions, &deaths, &quantum, &incap, &crimestat] {
            for r in rows.iter() {
                if let Some(p) = r.get("player").and_then(Value::as_str) {
                    add(p);
                }
            }
        }

        let corpus = self.corpus_json()?;
        let count_of = |k: &str| corpus.get(k).and_then(Value::as_array).map_or(0, Vec::len);
        let sources = json!({
            "fileCount": corpus.get("fileCount").cloned().unwrap_or(Value::from(0)),
            "importedDirs": count_of("importedDirs"),
            "importedFiles": count_of("importedFiles"),
            "pendingFiles": corpus.get("pendingFiles").cloned().unwrap_or(Value::from(0)),
        });
        let counts = ser(serde_json::to_value(Counts::from_history(&h)))?;
        let payload = json!({
            "type": "Analytics",
            "generatedAt": meta.last_flush_at.clone().or(meta.generated_at.clone()),
            "cumulative": true,
            "availableMonths": months,
            "players": players,
            "missions": last_n(&missions, ANALYTICS_ROWS),
            "deaths": last_n(&deaths, ANALYTICS_ROWS),
            "sessions": sessions,
            "quantum": last_n(&quantum, ANALYTICS_ROWS),
            "incap": last_n(&incap, ANALYTICS_ROWS),
            "crimestat": last_n(&crimestat, ANALYTICS_ROWS),
            "heatcells": heatcells,
            "counts": counts,
            "corpus": corpus,
            "sources": sources,
            "ownerPubkey": meta.extra.get("ownerPubkey").filter(|v| js_truthy(v)).cloned().unwrap_or(Value::Null),
        });
        self.sh.lock_caches().analytics = Some((Instant::now(), stamp, payload.clone()));
        Ok(payload)
    }

    fn update_lists(
        &self,
        dirs: Option<Vec<String>>,
        files: Option<Vec<String>>,
    ) -> Result<(Vec<String>, Vec<String>), ApiError> {
        let mut l = self.sh.lock_lists();
        if let Some(d) = dirs {
            l.dirs = d;
        }
        if let Some(f) = files {
            l.files = f;
        }
        l.save().map_err(|e| ApiError::new(400, e.to_string()))?;
        let out = (l.dirs.clone(), l.files.clone());
        drop(l);
        self.sh.invalidate_history_caches();
        Ok(out)
    }
}

impl LocalApi for CoreApi {
    fn status(&self) -> ApiResult {
        let mon = self.sh.lock_monitor();
        let sc = mon.session_counts();
        let g = |k: &str| sc.get(k).cloned().unwrap_or(Value::from(0));
        Ok(json!({
            "type": "StarCitizen",
            "data": {
                "status": self.sh.status(),
                "startedAt": self.sh.started_at,
                "channel": mon.channel,
                "session": mon.session(),
                "sessions": mon.sessions_len(),
                "activities": g("activities"),
                "players": g("players"),
                "logins": g("logins"),
                "vehicles": g("vehicles"),
                "kills": g("kills"),
                "incaps": g("incaps"),
                "deaths": g("deaths"),
                "missionlog": g("missionlog"),
                "missionStats": mon.mission_stats(),
                "logs": g("logs"),
                // Fabric mission manager: none without the sidecar.
                "missions": 0,
            }
        }))
    }

    fn monitor(&self, limit: Option<usize>) -> ApiResult {
        self.check_running()?;
        let limit = match limit {
            None | Some(0) => MONITOR_DEFAULT_LIMIT,
            Some(n) => n.min(MONITOR_MAX_LIMIT),
        };
        let mut out = Map::new();
        {
            let mon = self.sh.lock_monitor();
            let newest = |b: &crate::monitor::Bucket<Value>| -> Value {
                Value::Array(b.iter().rev().take(limit).cloned().collect())
            };
            let feed = {
                let cached = match &self.sh.lock_caches().feed {
                    Some((g, l, v)) if *g == mon.generation && *l == limit => Some(v.clone()),
                    _ => None,
                };
                match cached {
                    Some(v) => v,
                    None => {
                        let v = feed::build(&mon, limit);
                        self.sh.lock_caches().feed = Some((mon.generation, limit, v.clone()));
                        v
                    }
                }
            };
            let sc = mon.session_counts();
            let cum = self.sh.counts();
            let mut counts = Map::new();
            counts.insert("missions".into(), cum.missions.into());
            counts.insert("deaths".into(), cum.deaths.into());
            counts.insert("players".into(), cum.players.into());
            counts.insert("sessions".into(), cum.sessions.into());
            counts.insert("completed".into(), cum.completed.into());
            counts.insert("abandoned".into(), cum.abandoned.into());
            counts.insert("failed".into(), cum.failed.into());
            for k in [
                "activities",
                "kills",
                "incaps",
                "vehicles",
                "logins",
                "missionlog",
                "notifications",
                "combat",
                "logs",
                "flagged",
            ] {
                counts.insert(k.into(), sc.get(k).cloned().unwrap_or(Value::from(0)));
            }
            counts.insert("session".into(), Value::Object(sc));

            out.insert("status".into(), self.sh.status().into());
            out.insert("startedAt".into(), self.sh.started_at.clone().into());
            out.insert("now".into(), iso_now().into());
            out.insert("channel".into(), json!(mon.channel));
            out.insert("session".into(), mon.session());
            out.insert("sessions".into(), mon.sessions());
            out.insert(
                "missions".into(),
                mon.mission_groups_snapshot(limit.min(crate::monitor::MONITOR_MISSION_CAP)),
            );
            out.insert("missionStats".into(), mon.mission_stats());
            out.insert("kills".into(), newest(&mon.kills));
            out.insert("deaths".into(), newest(&mon.deaths));
            out.insert("feed".into(), feed);
            out.insert(
                "sharing".into(),
                json!({ "logs": false, "logsActive": false, "logsTargets": null, "offline": false }),
            );
            out.insert("counts".into(), Value::Object(counts));
            out.insert(
                "recent".into(),
                Value::Array(
                    mon.recent
                        .iter()
                        .rev()
                        .take(limit)
                        .map(|r| r.to_json())
                        .collect(),
                ),
            );
            out.insert(
                "flagged".into(),
                Value::Array(
                    mon.flagged
                        .iter()
                        .rev()
                        .take(limit)
                        .map(|r| r.to_json())
                        .collect(),
                ),
            );
        }
        out.insert("loginfo".into(), self.log_info_data().0);
        out.insert("reparse".into(), self.sh.lock_reparse().to_json());
        out.insert("corpus".into(), self.corpus_json()?);
        let mut sync = self.sh.lock_sync().to_json();
        let off = self.sh.cfg.observers.faults();
        if !off.is_empty() {
            // Modules switched off after a panic (review finding 9).
            sync["modulesOff"] = off
                .iter()
                .map(|f| json!({ "name": f.name, "error": f.error, "at": f.at }))
                .collect();
        }
        out.insert("historySync".into(), sync);
        Ok(Value::Object(out))
    }

    fn feed(&self, limit: Option<usize>) -> ApiResult {
        let limit = match limit {
            None | Some(0) => FEED_DEFAULT_LIMIT,
            Some(n) => n.min(FEED_MAX_LIMIT),
        };
        let v = feed::build(&self.sh.lock_monitor(), limit);
        let mut m = Map::new();
        m.insert("type".into(), "LiveFeed".into());
        if let Value::Object(o) = v {
            m.extend(o);
        }
        Ok(Value::Object(m))
    }

    fn rules(&self) -> ApiResult {
        let data: Vec<Value> = gc_parse::rules()
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                json!({
                    "id": format!("rule-{i}"),
                    "kind": r.kind,
                    "tag": r.tag,
                    "pattern": r.pattern,
                    "flags": r.flags,
                    "verified": r.verified,
                })
            })
            .collect();
        Ok(collection(Value::Array(data)))
    }

    fn mission_groups(&self) -> ApiResult {
        Ok(collection(self.sh.lock_monitor().mission_groups()))
    }

    fn combat(&self) -> ApiResult {
        let mon = self.sh.lock_monitor();
        Ok(collection(Value::Array(
            mon.combatlog.iter().cloned().collect(),
        )))
    }

    fn analytics(&self) -> ApiResult {
        self.check_running()?;
        self.analytics_json()
    }

    fn corpus(&self) -> ApiResult {
        self.check_running()?;
        self.corpus_json()
    }

    fn corpus_sync(&self) -> ApiResult {
        self.check_running()?;
        let result = self.run_sync();
        self.sh.invalidate_history_caches();
        Ok(json!({ "type": "LogCorpusSync", "result": result, "corpus": self.corpus_json()? }))
    }

    fn corpus_import(&self, body: &Value) -> ApiResult {
        self.check_running()?;
        let dirs = corpus::list_or_single(body, "dirs", "dir");
        let files = corpus::list_or_single(body, "files", "file");
        let has = |v: &Value| v.as_array().is_some_and(|a| !a.is_empty());
        if !has(&dirs) && !has(&files) {
            return Err(ApiError::new(400, "dirs and/or files required"));
        }
        let (cur_dirs, cur_files) = {
            let l = self.sh.lock_lists();
            (l.dirs.clone(), l.files.clone())
        };
        let merge = |cur: Vec<String>, add: &Value| -> Option<Vec<String>> {
            if !has(add) {
                return None;
            }
            let mut all: Vec<Value> = cur.into_iter().map(Value::from).collect();
            all.extend(corpus::sanitize(Some(add)).into_iter().map(Value::from));
            Some(corpus::sanitize(Some(&Value::Array(all))))
        };
        let (d, f) = self.update_lists(merge(cur_dirs, &dirs), merge(cur_files, &files))?;
        let sync = body.get("sync") != Some(&Value::Bool(false));
        let result = if sync { self.run_sync() } else { Value::Null };
        self.sh.invalidate_history_caches();
        Ok(json!({
            "type": "LogCorpusImport",
            "importedDirs": d,
            "importedFiles": f,
            "result": result,
            "corpus": self.corpus_json()?,
        }))
    }

    fn corpus_remove(&self, body: &Value) -> ApiResult {
        self.check_running()?;
        let remove_dirs = corpus::sanitize(Some(&corpus::list_or_single(body, "dirs", "dir")));
        let remove_files = corpus::sanitize(Some(&corpus::list_or_single(body, "files", "file")));
        if remove_dirs.is_empty() && remove_files.is_empty() {
            return Err(ApiError::new(400, "dirs and/or files required"));
        }
        let (cur_dirs, cur_files) = {
            let l = self.sh.lock_lists();
            (l.dirs.clone(), l.files.clone())
        };
        let keep = |cur: Vec<String>, rm: &[String]| -> Option<Vec<String>> {
            (!rm.is_empty()).then(|| cur.into_iter().filter(|p| !rm.contains(p)).collect())
        };
        let (d, f) =
            self.update_lists(keep(cur_dirs, &remove_dirs), keep(cur_files, &remove_files))?;
        Ok(json!({
            "type": "LogCorpusRemove",
            "importedDirs": d,
            "importedFiles": f,
            "result": Value::Null,
            "corpus": self.corpus_json()?,
            "removedDirs": remove_dirs,
            "removedFiles": remove_files,
        }))
    }

    fn fs_list(&self, path: &str) -> ApiResult {
        fsbrowse::list(path, &self.fs_roots())
    }

    fn activity_tree(&self) -> ApiResult {
        let h = {
            let r = self.sh.lock_reader();
            let store = r.as_ref().ok_or_else(stopped)?;
            store
                .export_history()
                .map_err(|e| ApiError::new(500, e.to_string()))?
        };
        let truthy = |s: Option<&str>| s.filter(|s| !s.is_empty()).map(str::to_string);
        let mut leaves: Vec<(String, &'static str, Option<String>, Option<String>)> = Vec::new();
        let mut push = |kind: &'static str, id: &str, ts: Option<&str>, player: &str| {
            if !id.is_empty() {
                leaves.push((id.to_string(), kind, truthy(ts), truthy(Some(player))));
            }
        };
        for m in &h.missions {
            push("mission", &m.id, Some(&m.ts), &m.player);
        }
        for d in &h.deaths {
            push("death", &d.id, Some(&d.ts), &d.player);
        }
        for q in &h.quantum {
            push("quantum", &q.id, Some(&q.ts), &q.player);
        }
        for i in &h.incap {
            push("incap", &i.id, Some(&i.ts), &i.player);
        }
        for c in &h.crimestat {
            push("crimestat", &c.id, Some(&c.ts), &c.player);
        }
        for s in &h.sessions {
            push("session", &s.id, s.ts.as_deref(), &s.player);
        }
        leaves.sort_by(|a, b| feed::locale_compare(&a.0, &b.0));
        let leaf_values: Vec<Value> = leaves
            .iter()
            .map(|(id, kind, ts, player)| json!({ "id": id, "kind": kind, "ts": ts, "player": player }))
            .collect();
        let digests: Vec<String> = leaf_values
            .iter()
            .map(|v| sha256_hex(&reparse::canonical_json(v)))
            .collect();
        // JS fallback root (no @fabric/core Tree): sha256 over the digests.
        let root = if digests.is_empty() {
            String::new()
        } else {
            sha256_hex(&digests.concat())
        };
        Ok(json!({
            "type": "GroupActivityTree",
            "leafCount": leaf_values.len(),
            "root": root,
            "leaves": leaf_values,
            "digests": digests,
            "ownerPubkey": Value::Null,
            "generatedAt": iso_now(),
            "counts": serde_json::to_value(Counts::from_history(&h))
                .map_err(|e| ApiError::new(500, e.to_string()))?,
        }))
    }

    fn log_info(&self) -> ApiResult {
        Ok(json!({ "type": "LogInfo", "data": self.log_info_data().0 }))
    }

    fn log_slice(&self, start: Option<u64>, bytes: Option<u64>) -> ApiResult {
        let Some((path, size)) = self.log_info_data().1 else {
            return Err(ApiError::new(404, LOG_NOT_FOUND));
        };
        let bytes = match bytes {
            None | Some(0) => SLICE_DEFAULT,
            Some(b) => b,
        }
        .clamp(SLICE_MIN, SLICE_MAX);
        let start = start.unwrap_or_else(|| size.saturating_sub(bytes));
        let end = size.min(start.saturating_add(bytes));
        let mut buf: Vec<u8> = Vec::new();
        if end > start {
            let mut f =
                std::fs::File::open(&path).map_err(|_| ApiError::new(404, LOG_NOT_FOUND))?;
            f.seek(SeekFrom::Start(start))
                .map_err(|e| ApiError::new(500, e.to_string()))?;
            f.take(end - start)
                .read_to_end(&mut buf)
                .map_err(|e| ApiError::new(500, e.to_string()))?;
        }
        let text = String::from_utf8_lossy(&buf).to_string();
        Ok(json!({
            "type": "LogSlice",
            "data": { "start": start, "end": end, "size": size, "text": text },
        }))
    }

    fn reparse_start(&self) -> ApiResult {
        self.check_running()?;
        let mut slot = self
            .sh
            .reparse_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        {
            let j = self.sh.lock_reparse();
            if j.status == "running" {
                return Ok(json!({ "type": "Reparse", "data": j.to_json() }));
            }
        }
        if let Some(t) = slot.take() {
            let _ = t.join();
        }
        let mut found: Vec<gc_tail::CorpusFile> =
            gc_tail::discover_corpus(self.sh.corpus_options()).collect();
        if let Some(p) = self.sh.log_loc().path {
            let key = gc_tail::canonical_key(&p);
            if p.is_file() && !found.iter().any(|f| gc_tail::canonical_key(&f.path) == key) {
                found.push(gc_tail::CorpusFile {
                    path: PathBuf::from(key),
                    role: LogRole::Live,
                });
            }
        }
        found.retain(|f| Path::new(&f.path).is_file());
        gc_tail::sort_oldest_first(&mut found);
        let files: Vec<(PathBuf, LogRole)> = found.into_iter().map(|f| (f.path, f.role)).collect();
        let snapshot = {
            let mut j = self.sh.lock_reparse();
            *j = reparse::Job {
                status: "running",
                files: files.len() as u64,
                digest: "0".repeat(64),
                started_at: Some(iso_now()),
                ..Default::default()
            };
            j.to_json()
        };
        let sh = Arc::clone(&self.sh);
        let t = std::thread::Builder::new()
            .name("gc-core-reparse".into())
            .spawn(move || reparse::run(sh, files))
            .map_err(|e| ApiError::new(500, e.to_string()))?;
        *slot = Some(t);
        Ok(json!({ "type": "Reparse", "data": snapshot }))
    }

    fn reparse_status(&self) -> ApiResult {
        Ok(json!({ "type": "Reparse", "data": self.sh.lock_reparse().to_json() }))
    }

    fn collection(&self, name: &str) -> Option<ApiResult> {
        let mon = self.sh.lock_monitor();
        let all = |b: &crate::monitor::Bucket<Value>| Value::Array(b.iter().cloned().collect());
        let data = match name {
            "activities" => all(&mon.activities),
            "players" => mon.players_json(),
            "logins" => all(&mon.logins),
            "vehicles" => all(&mon.vehicles),
            "kills" => all(&mon.kills),
            "incaps" => all(&mon.incaps),
            "deaths" => all(&mon.deaths),
            "missionlog" => all(&mon.missionlog),
            "notifications" => all(&mon.notifications),
            "messages" => match serde_json::to_value(mon.logs.iter().collect::<Vec<_>>()) {
                Ok(v) => v,
                Err(e) => return Some(Err(ApiError::new(500, e.to_string()))),
            },
            _ => return None,
        };
        Some(Ok(collection(data)))
    }

    fn subscribe(&self) -> Receiver<BusMessage> {
        self.sh.bus.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthiness_matches_js() {
        assert!(!js_truthy(&json!(null)));
        assert!(!js_truthy(&json!("")));
        assert!(!js_truthy(&json!(0)));
        assert!(js_truthy(&json!("x")));
        assert!(js_truthy(&json!([])));
    }

    #[test]
    fn month_keys() {
        assert_eq!(ym_of("2026-01-02T00:00:00Z").as_deref(), Some("2026-01"));
        assert_eq!(ym_of("2026-1"), None);
        assert_eq!(ym_of("2026-01").as_deref(), Some("2026-01"));
    }
}
