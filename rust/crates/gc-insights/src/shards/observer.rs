//! The `shards` line observer: one [`ShardTracker`] per log file. Does
//! nothing while capture is off (no tracker, no file), as in the JS.
//!
//! The on/off switch lives in `data_dir/insights/shard-settings.json`
//! (`{"enable": true}`); the environment variable `SC_SHARD_CAPTURE=1`
//! turns it on at start, like the JS relay.

use super::store::ShardStore;
use super::tracker::{Current, ShardTracker};
use crate::notify::{basename, Repaint};
use gc_core::{LineObserver, ObservedBatch};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const NAME: &str = "shards";
pub const SETTINGS_FILE: &str = "shard-settings.json";
pub const ENV_FLAG: &str = "SC_SHARD_CAPTURE";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanStats {
    pub files: usize,
    pub lines: u64,
    pub added: usize,
    pub skipped: usize,
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    #[serde(default)]
    enable: bool,
}

/// What the observer and the Shards screen share.
#[derive(Debug, Default)]
pub struct ShardsShared {
    pub store: ShardStore,
    pub enabled: bool,
    pub version: u64,
    /// The live log's tracker state (current shard, endpoint, place).
    pub current: Option<Current>,
    pub replaying: bool,
    pub scan: ScanStats,
    pub last_scan: Option<ScanStats>,
    pub repaint: Repaint,
    settings_path: Option<PathBuf>,
}

impl ShardsShared {
    /// Capture switch from the settings file and the environment flag.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(SETTINGS_FILE);
        let file_on = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
            .is_some_and(|s| s.enable);
        let env_on = std::env::var(ENV_FLAG).is_ok_and(|v| v == "1" || v == "true");
        let enabled = file_on || env_on;
        ShardsShared {
            store: if enabled {
                ShardStore::open(dir)
            } else {
                ShardStore::memory()
            },
            enabled,
            settings_path: Some(path),
            ..Default::default()
        }
    }

    /// Turn capture on or off and remember it. Turning it on opens the
    /// store file (created on the first record).
    pub fn set_enabled(&mut self, on: bool) -> std::io::Result<()> {
        if let Some(p) = &self.settings_path {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let body =
                serde_json::to_vec(&Settings { enable: on }).map_err(std::io::Error::other)?;
            std::fs::write(p, body)?;
            if on && !self.enabled {
                if let Some(dir) = p.parent() {
                    self.store = ShardStore::open(dir);
                }
            }
        }
        self.enabled = on;
        if !on {
            self.current = None;
        }
        self.changed();
        Ok(())
    }

    pub(crate) fn changed(&mut self) {
        self.version += 1;
        self.repaint.poke();
    }
}

pub type SharedShards = Arc<Mutex<ShardsShared>>;

pub struct ShardsObserver {
    shared: SharedShards,
    files: HashMap<String, ShardTracker>,
    replay: Option<(String, ShardTracker)>,
}

impl ShardsObserver {
    pub fn new(shared: SharedShards) -> Self {
        ShardsObserver {
            shared,
            files: HashMap::new(),
            replay: None,
        }
    }

    fn enabled(&self) -> bool {
        self.shared.lock().map(|s| s.enabled).unwrap_or(false)
    }
}

impl LineObserver for ShardsObserver {
    fn name(&self) -> &str {
        NAME
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        if !self.enabled() {
            self.files.clear();
            self.replay = None;
            return;
        }
        let tracker = if b.replay {
            if self.replay.as_ref().is_none_or(|(s, _)| s != b.source) {
                self.replay = Some((b.source.to_string(), ShardTracker::new(basename(b.source))));
                if let Ok(mut sh) = self.shared.lock() {
                    sh.scan.files += 1;
                }
            }
            match self.replay.as_mut() {
                Some((_, t)) => t,
                None => return,
            }
        } else {
            self.files
                .entry(b.source.to_string())
                .or_insert_with(|| ShardTracker::new(basename(b.source)))
        };
        let mut events = Vec::new();
        for l in b.lines {
            events.extend(tracker.feed(&l.raw));
        }
        let current = (b.live && !b.replay).then(|| tracker.current().clone());
        let Ok(mut sh) = self.shared.lock() else {
            return;
        };
        let mut changed = false;
        for e in &events {
            let added = sh.store.add_saved(e);
            if b.replay && e.kind() != "changeServer" {
                if added {
                    sh.scan.added += 1;
                } else {
                    sh.scan.skipped += 1;
                }
            }
            changed |= added;
        }
        if b.replay {
            sh.scan.lines += b.lines.len() as u64;
        }
        if let Some(c) = current {
            if sh.current.as_ref() != Some(&c) {
                sh.current = Some(c);
                changed = true;
            }
        }
        if changed {
            sh.changed();
        }
    }

    fn on_replay_start(&mut self) {
        self.replay = None;
        if let Ok(mut sh) = self.shared.lock() {
            sh.replaying = true;
            sh.scan = ScanStats::default();
            sh.changed();
        }
    }

    fn on_replay_end(&mut self) {
        self.replay = None;
        if let Ok(mut sh) = self.shared.lock() {
            sh.replaying = false;
            sh.last_scan = Some(sh.scan.clone());
            sh.store.compact();
            sh.changed();
        }
    }
}
