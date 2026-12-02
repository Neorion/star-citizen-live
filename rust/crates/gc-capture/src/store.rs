//! JPEG files plus a small JSON index.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{CaptureError, Result};

/// One index row, the JSON the `/snapshots` routes return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotEntry {
    pub id: String,
    /// ISO 8601 UTC.
    pub ts: String,
    pub file: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreStats {
    pub count: usize,
    pub bytes: u64,
}

struct Inner {
    entries: Vec<SnapshotEntry>, // oldest first on disk, newest last
    counter: u64,
}

pub struct SnapshotStore {
    dir: PathBuf,
    max_bytes: u64,
    inner: Mutex<Inner>,
}

const INDEX: &str = "index.json";

impl SnapshotStore {
    /// Opens (creating) `dir`. `max_bytes` is the disk cap; 0 disables purging.
    pub fn open(dir: impl Into<PathBuf>, max_bytes: u64) -> Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let entries: Vec<SnapshotEntry> = fs::read(dir.join(INDEX))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // Drop rows whose file is gone.
        let entries = entries
            .into_iter()
            .filter(|e| dir.join(&e.file).is_file())
            .collect();
        Ok(Self {
            dir,
            max_bytes,
            inner: Mutex::new(Inner {
                entries,
                counter: 0,
            }),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, inner: &Inner) -> Result<()> {
        let tmp = self.dir.join("index.json.tmp");
        let json =
            serde_json::to_vec(&inner.entries).map_err(|e| CaptureError::Failed(e.to_string()))?;
        fs::write(&tmp, json)?;
        fs::rename(&tmp, self.dir.join(INDEX))?;
        Ok(())
    }

    /// Writes an encoded JPEG and indexes it. Then purges oldest files over the cap.
    pub fn add(&self, jpeg: &[u8], width: u32, height: u32) -> Result<SnapshotEntry> {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut inner = self.lock();
        inner.counter += 1;
        let id = format!("snap-{}-{}", base36(ms), inner.counter);
        let file = format!("{id}.jpg");
        fs::write(self.dir.join(&file), jpeg)?;
        let entry = SnapshotEntry {
            id,
            ts: iso_utc(ms),
            file,
            bytes: jpeg.len() as u64,
            width,
            height,
        };
        inner.entries.push(entry.clone());
        if self.max_bytes > 0 {
            let mut total: u64 = inner.entries.iter().map(|e| e.bytes).sum();
            while total > self.max_bytes && inner.entries.len() > 1 {
                let old = inner.entries.remove(0);
                total -= old.bytes;
                let _ = fs::remove_file(self.dir.join(&old.file));
            }
        }
        self.save(&inner)?;
        Ok(entry)
    }

    /// Newest first. `before` is an id: only entries older than it. `limit` is capped at 1000.
    pub fn list(&self, limit: usize, before: Option<&str>) -> Vec<SnapshotEntry> {
        let inner = self.lock();
        let end = before
            .and_then(|b| inner.entries.iter().position(|e| e.id == b))
            .unwrap_or(inner.entries.len());
        inner.entries[..end]
            .iter()
            .rev()
            .take(limit.clamp(1, 1000))
            .cloned()
            .collect()
    }

    pub fn stats(&self) -> StoreStats {
        let inner = self.lock();
        StoreStats {
            count: inner.entries.len(),
            bytes: inner.entries.iter().map(|e| e.bytes).sum(),
        }
    }

    /// Path of the JPEG for an id (for `GET /snapshots/:id/image`).
    pub fn image_path(&self, id: &str) -> Option<PathBuf> {
        let inner = self.lock();
        inner
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| self.dir.join(&e.file))
    }

    /// Deletes every snapshot; returns how many were removed.
    pub fn delete_all(&self) -> Result<usize> {
        let mut inner = self.lock();
        let n = inner.entries.len();
        for e in inner.entries.drain(..) {
            let _ = fs::remove_file(self.dir.join(&e.file));
        }
        self.save(&inner)?;
        Ok(n)
    }
}

fn base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut s = Vec::new();
    while n > 0 {
        s.push(D[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

/// Milliseconds since the epoch as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
fn iso_utc(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ms % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("gc-capture-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn iso_and_base36() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_utc(1_709_210_096_789), "2024-02-29T12:34:56.789Z");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
    }

    #[test]
    fn add_list_delete_and_reopen() {
        let dir = tmp("index");
        let s = SnapshotStore::open(&dir, 0).unwrap();
        let a = s.add(&[1, 2, 3], 10, 5).unwrap();
        let b = s.add(&[4, 5], 10, 5).unwrap();
        assert_ne!(a.id, b.id);
        assert!(a.file.starts_with("snap-") && a.file.ends_with(".jpg"));
        let l = s.list(10, None);
        assert_eq!(l.iter().map(|e| &e.id).collect::<Vec<_>>(), [&b.id, &a.id]);
        assert_eq!(s.list(10, Some(&b.id)).len(), 1);
        assert_eq!(s.list(1, None).len(), 1);
        assert_eq!(s.stats(), StoreStats { count: 2, bytes: 5 });
        assert!(s.image_path(&a.id).unwrap().is_file());
        let json = serde_json::to_value(&a).unwrap();
        assert_eq!(json["width"], 10);
        drop(s);
        let s = SnapshotStore::open(&dir, 0).unwrap();
        assert_eq!(s.list(10, None).len(), 2);
        assert_eq!(s.delete_all().unwrap(), 2);
        assert!(s.list(10, None).is_empty());
        assert!(s.image_path(&a.id).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn purges_oldest_over_cap() {
        let dir = tmp("cap");
        let s = SnapshotStore::open(&dir, 10).unwrap();
        let a = s.add(&[0; 6], 1, 1).unwrap();
        let b = s.add(&[0; 6], 1, 1).unwrap();
        assert!(s.image_path(&a.id).is_none());
        assert!(s.image_path(&b.id).is_some());
        assert!(!dir.join(&a.file).exists());
        let _ = fs::remove_dir_all(dir);
    }
}
