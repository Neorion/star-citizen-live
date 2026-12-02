//! The operator's imported corpus folders and files (JS settings
//! `corpusDirs` / `corpusFiles`) and the `LogCorpus` summary
//! (`summarizeCorpus` in `functions/logCorpus.js`).

use crate::time::iso_from_ms;
use gc_model::{Counts, FileCursor, LogRole};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const LISTS_FILE: &str = "corpus.json";
const MTIME_TOLERANCE_MS: f64 = 0.5;

/// Imported folders and files. Starts from [`crate::CoreConfig`]; once the
/// API changes them they are kept in `<data_dir>/corpus.json`, which then
/// wins over the config on later starts.
#[derive(Debug, Clone, Default)]
pub struct CorpusLists {
    pub dirs: Vec<String>,
    pub files: Vec<String>,
    file: PathBuf,
}

impl CorpusLists {
    pub fn load(data_dir: &Path, cfg_dirs: &[PathBuf], cfg_files: &[PathBuf]) -> Self {
        let file = data_dir.join(LISTS_FILE);
        if let Some(v) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        {
            return CorpusLists {
                dirs: sanitize(v.get("dirs")),
                files: sanitize(v.get("files")),
                file,
            };
        }
        let as_json =
            |l: &[PathBuf]| Value::from(l.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>());
        CorpusLists {
            dirs: sanitize(Some(&as_json(cfg_dirs))),
            files: sanitize(Some(&as_json(cfg_files))),
            file,
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let body = serde_json::to_string_pretty(&json!({ "dirs": self.dirs, "files": self.files }))
            .map_err(std::io::Error::other)?;
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &self.file)
    }

    pub fn dir_paths(&self) -> Vec<PathBuf> {
        self.dirs.iter().map(PathBuf::from).collect()
    }

    pub fn file_paths(&self) -> Vec<PathBuf> {
        self.files.iter().map(PathBuf::from).collect()
    }
}

/// `sanitizePathList`: strings, trimmed, non-empty, made absolute, unique.
pub fn sanitize(v: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(a)) = v else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in a {
        let Some(s) = item.as_str() else { continue };
        let t = s.trim();
        if t.is_empty() {
            continue;
        }
        let p = Path::new(t);
        let abs = if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|d| d.join(p))
                .unwrap_or_else(|_| p.to_path_buf())
        };
        let s = abs.to_string_lossy().to_string();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// `body.dirs` (array) or `body.dir` (single), as JS reads them.
pub fn list_or_single(body: &Value, many: &str, one: &str) -> Value {
    match body.get(many) {
        Some(Value::Array(a)) => Value::Array(a.clone()),
        _ => match body.get(one) {
            Some(v) if crate::api::js_truthy(v) => Value::Array(vec![v.clone()]),
            _ => Value::Array(Vec::new()),
        },
    }
}

/// One file the corpus summary lists.
#[derive(Debug, Clone, PartialEq)]
pub struct CorpusEntry {
    /// Canonical path key.
    pub path: String,
    pub role: LogRole,
}

/// Inputs to [`summarize`] that come from the store.
pub struct StoreView<'a> {
    pub cursors: &'a HashMap<String, FileCursor>,
    pub counts: &'a Counts,
    pub files_meta: u64,
    pub lines_meta: u64,
    pub last_sync_at: Option<String>,
    pub owner_pubkey: Option<String>,
}

/// `summarizeCorpus` plus `importedDirs` / `importedFiles`.
pub fn summarize(
    entries: &[CorpusEntry],
    live_key: Option<&str>,
    covered: &HashMap<String, (u64, f64)>,
    store: &StoreView<'_>,
    lists: &CorpusLists,
) -> Value {
    let mut rows: Vec<(bool, String, Value)> = Vec::new();
    let (mut total_size, mut consumed, mut pending_files) = (0u64, 0u64, 0u64);
    for e in entries {
        let st = gc_tail::stat(Path::new(&e.path)).ok();
        let size = st.map_or(0, |s| s.size);
        let mtime = st.map(|s| s.mtime_ms);
        // A backup that is the rotated live log is covered by the live
        // cursor; report it as consumed.
        let cur: Option<(u64, u64, f64)> = match store.cursors.get(&e.path) {
            Some(c) => Some((c.offset, c.size, c.mtime_ms)),
            None => covered.get(&e.path).map(|&(s, m)| (s, s, m)),
        };
        let cursor_size = cur.map_or(0, |c| c.0);
        let same_mtime = |c: f64| mtime.is_some_and(|m| (m - c).abs() < MTIME_TOLERANCE_MS);
        let synced = st.is_some() && cur.is_some_and(|c| c.1 == size && same_mtime(c.2));
        let pending = st.is_some() && cur.is_none_or(|c| c.1 < size || !same_mtime(c.2));
        if pending {
            pending_files += 1;
        }
        total_size += size;
        consumed += cursor_size.min(if size > 0 { size } else { cursor_size });
        let is_live = live_key == Some(e.path.as_str());
        let role = if is_live {
            "live"
        } else if is_logbackups(&e.path) {
            "backup"
        } else {
            "corpus"
        };
        rows.push((
            is_live,
            e.path.clone(),
            json!({
                "path": e.path,
                "channel": gc_tail::channel_from_path(Path::new(&e.path)),
                "role": role,
                "exists": st.is_some(),
                "size": size,
                "mtime": mtime.map(iso_from_ms),
                "cursorSize": cursor_size,
                "synced": synced,
                "pending": pending,
            }),
        ));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    json!({
        "type": "LogCorpus",
        "fileCount": rows.len(),
        "pendingFiles": pending_files,
        "totalSize": total_size,
        "consumedBytes": consumed,
        "liveLogfile": live_key,
        "ownerPubkey": store.owner_pubkey,
        "lastSyncAt": store.last_sync_at,
        "historyCounts": {
            "missions": store.counts.missions,
            "deaths": store.counts.deaths,
            "sessions": store.counts.sessions,
            "players": store.counts.players,
            "files": store.files_meta,
            "lines": store.lines_meta,
        },
        "files": rows.into_iter().map(|r| r.2).collect::<Vec<_>>(),
        "importedDirs": lists.dirs,
        "importedFiles": lists.files,
    })
}

/// JS `/\blogbackups\b/i`.
fn is_logbackups(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    let b = lower.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    lower.match_indices("logbackups").any(|(i, m)| {
        let before = i == 0 || !word(b[i - 1]);
        let j = i + m.len();
        let after = j >= b.len() || !word(b[j]);
        before && after
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_dedupes_and_absolutizes() {
        let abs = if cfg!(windows) { r"C:\a\b" } else { "/a/b" };
        let v = json!([format!("  {abs}  "), "", 3, abs, "rel"]);
        let out = sanitize(Some(&v));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], abs);
        assert!(Path::new(&out[1]).is_absolute());
    }

    #[test]
    fn logbackups_word_match() {
        assert!(is_logbackups("/x/LIVE/logbackups/Game Build(1).log"));
        assert!(is_logbackups(r"C:\x\LogBackups\a.log"));
        assert!(!is_logbackups("/x/mylogbackupsx/a.log"));
    }
}
