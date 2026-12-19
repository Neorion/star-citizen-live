//! `POST/GET P/reparse`: the deterministic oldest-first re-parse job
//! (`_runReparse` in LiveRelay.js). Read-only: it never touches the store or
//! the monitor. Runs on its own thread.

use crate::time::iso_now;
use gc_model::{kinds, LogRole, ParsedLine};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Job state; `{"status":"idle"}` until the first run.
#[derive(Debug, Clone, Default)]
pub struct Job {
    pub status: &'static str,
    pub files: u64,
    pub file_index: u64,
    pub current_file: Option<String>,
    pub lines: u64,
    pub entries: u64,
    pub by_kind: BTreeMap<String, u64>,
    pub digest: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
}

impl Job {
    pub fn idle() -> Self {
        Job {
            status: "idle",
            ..Default::default()
        }
    }

    pub fn to_json(&self) -> Value {
        if self.status == "idle" {
            return json!({ "status": "idle" });
        }
        json!({
            "status": self.status,
            "files": self.files,
            "fileIndex": self.file_index,
            "currentFile": self.current_file,
            "lines": self.lines,
            "entries": self.entries,
            "byKind": self.by_kind,
            "digest": self.digest,
            "startedAt": self.started_at,
            "finishedAt": self.finished_at,
            "error": self.error,
        })
    }
}

/// `canonicalStringify` from functions/identity.js: sorted keys, no spaces.
pub fn canonical_json(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::from(k.as_str()), canonical_json(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical_json).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Message id of one parsed entry: the event without `raw`, wrapped as
/// `{type:'GoonCitizenLogEvent', payload}`.
fn message_id(ev: &ParsedLine) -> String {
    let mut payload = match serde_json::to_value(ev) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    payload.remove("raw");
    payload.remove("line");
    let wrapped = json!({ "type": "GoonCitizenLogEvent", "payload": Value::Object(payload) });
    sha256_hex(&canonical_json(&wrapped))
}

/// Run the job over `files` (already sorted oldest first).
pub fn run(sh: Arc<crate::Shared>, files: Vec<(PathBuf, LogRole)>) {
    {
        let mut j = sh.lock_reparse();
        j.files = files.len() as u64;
    }
    let mut digest = "0".repeat(64);
    let result: Result<(), String> = (|| {
        for (path, role) in &files {
            if sh.stop.load(Ordering::Acquire) {
                return Err("stopped".into());
            }
            {
                let mut j = sh.lock_reparse();
                j.file_index += 1;
                j.current_file = path.file_name().map(|n| n.to_string_lossy().to_string());
            }
            let Ok(reader) = gc_tail::ArchiveReader::open(path, *role, 0) else {
                continue; // unreadable file: skip, keep going
            };
            let reader = reader.include_unterminated_tail(true);
            let (mut lines, mut entries) = (0u64, 0u64);
            let mut by_kind: BTreeMap<String, u64> = BTreeMap::new();
            for line in reader {
                let Ok(line) = line else { break };
                lines += 1;
                let Some(ev) = gc_parse::parse_line_current(&line.text) else {
                    continue;
                };
                if ev.kind == kinds::LOG_RAW || ev.kind == kinds::LOG_NOTICE {
                    continue;
                }
                entries += 1;
                *by_kind.entry(ev.kind.clone()).or_default() += 1;
                let id = message_id(&ev);
                digest = sha256_hex(&format!("{digest}{id}"));
                if lines % 4000 == 0 {
                    if sh.stop.load(Ordering::Acquire) {
                        return Err("stopped".into());
                    }
                    let mut j = sh.lock_reparse();
                    j.lines += lines;
                    j.entries += entries;
                    for (k, n) in std::mem::take(&mut by_kind) {
                        *j.by_kind.entry(k).or_default() += n;
                    }
                    j.digest.clone_from(&digest);
                    lines = 0;
                    entries = 0;
                }
            }
            let mut j = sh.lock_reparse();
            j.lines += lines;
            j.entries += entries;
            for (k, n) in by_kind {
                *j.by_kind.entry(k).or_default() += n;
            }
            j.digest.clone_from(&digest);
        }
        Ok(())
    })();
    let mut j = sh.lock_reparse();
    match result {
        Ok(()) => j.status = "done",
        Err(e) => {
            j.status = "error";
            j.error = Some(e);
        }
    }
    j.digest = digest;
    j.current_file = None;
    j.finished_at = Some(iso_now());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys() {
        let v = json!({"b": 1, "a": {"d": [1, "x"], "c": null}});
        assert_eq!(canonical_json(&v), r#"{"a":{"c":null,"d":[1,"x"]},"b":1}"#);
    }
}
