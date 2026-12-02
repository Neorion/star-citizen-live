//! Snapshot routes (server.md rows 43-45) from the snapshots folder.
//!
//! Folder layout (written by gc-capture, read here):
//! - `snap-<id>.jpg` image files, and optionally
//! - `index.json`: a JSON array of `{id, ts, file, bytes, width, height}`
//!   (`ts` ISO-8601 UTC). When the index is absent, the folder is scanned and
//!   `ts` comes from the file's modified time, `width`/`height` are null.
//!
//! Records whose file is missing are dropped. Ids are restricted to
//! `[A-Za-z0-9_-]` and files to plain names so a request cannot leave the folder.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct Record {
    pub id: String,
    pub ts: String,
    pub file: String,
    pub bytes: u64,
    pub width: Value,
    pub height: Value,
}

impl Record {
    fn to_json(&self) -> Value {
        json!({"id": self.id, "ts": self.ts, "file": self.file, "bytes": self.bytes,
               "width": self.width, "height": self.height})
    }
}

fn plain_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !s.starts_with('.')
}

pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

fn is_image(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".jpg") || l.ends_with(".jpeg")
}

/// ISO-8601 UTC with milliseconds from a system time.
pub fn iso(t: SystemTime) -> String {
    let ms = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil from days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ms.rem_euclid(1000)
    )
}

/// All records, newest first.
pub fn list(dir: &Path) -> Vec<Record> {
    let mut out = Vec::new();
    let indexed: Option<Vec<Value>> = std::fs::read(dir.join("index.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    if let Some(items) = indexed {
        for v in items {
            let (Some(id), Some(file)) = (
                v.get("id").and_then(Value::as_str),
                v.get("file").and_then(Value::as_str),
            ) else {
                continue;
            };
            if !valid_id(id) || !plain_name(file) {
                continue;
            }
            let Ok(meta) = std::fs::metadata(dir.join(file)) else {
                continue;
            };
            out.push(Record {
                id: id.to_string(),
                ts: v
                    .get("ts")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| iso(meta.modified().unwrap_or(UNIX_EPOCH))),
                file: file.to_string(),
                bytes: meta.len(),
                width: v.get("width").cloned().unwrap_or(Value::Null),
                height: v.get("height").cloned().unwrap_or(Value::Null),
            });
        }
    } else if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !is_image(&name) || !plain_name(&name) {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let id = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
            if !valid_id(id) {
                continue;
            }
            out.push(Record {
                id: id.to_string(),
                ts: iso(meta.modified().unwrap_or(UNIX_EPOCH)),
                file: name.clone(),
                bytes: meta.len(),
                width: Value::Null,
                height: Value::Null,
            });
        }
    }
    out.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| b.id.cmp(&a.id)));
    out
}

/// `GET P/snapshots?limit=&before=`. `before` is a record id or an ISO time;
/// only strictly older records are returned.
pub fn list_json(dir: Option<&Path>, limit: usize, before: Option<&str>) -> Value {
    let all = dir.map(list).unwrap_or_default();
    let total_bytes: u64 = all.iter().map(|r| r.bytes).sum();
    let count = all.len();
    let cut_ts = before.filter(|b| !b.is_empty()).map(|b| {
        all.iter()
            .find(|r| r.id == b)
            .map(|r| (r.ts.clone(), Some(r.id.clone())))
            .unwrap_or((b.to_string(), None))
    });
    let data: Vec<Value> = all
        .iter()
        .filter(|r| match &cut_ts {
            None => true,
            Some((ts, Some(id))) => (r.ts.as_str(), r.id.as_str()) < (ts.as_str(), id.as_str()),
            Some((ts, None)) => r.ts.as_str() < ts.as_str(),
        })
        .take(limit)
        .map(Record::to_json)
        .collect();
    json!({"type": "Collection", "data": data, "stats": {"count": count, "bytes": total_bytes}})
}

/// `DELETE P/snapshots`: remove every snapshot image and the index.
pub fn purge(dir: Option<&Path>) -> Value {
    let mut removed = 0u64;
    if let Some(dir) = dir {
        for r in list(dir) {
            if std::fs::remove_file(dir.join(&r.file)).is_ok() {
                removed += 1;
            }
        }
        let _ = std::fs::remove_file(dir.join("index.json"));
    }
    json!({"success": true, "removed": removed})
}

/// Path of the image for an id, if it exists.
pub fn image_path(dir: Option<&Path>, id: &str) -> Option<PathBuf> {
    if !valid_id(id) {
        return None;
    }
    let dir = dir?;
    list(dir)
        .into_iter()
        .find(|r| r.id == id)
        .map(|r| dir.join(r.file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_formats_epoch_and_leap() {
        assert_eq!(iso(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        let t = UNIX_EPOCH + std::time::Duration::from_millis(1_709_210_096_789);
        assert_eq!(iso(t), "2024-02-29T12:34:56.789Z");
    }
}
