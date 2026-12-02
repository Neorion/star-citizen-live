//! Lazy corpus discovery (tail.md section 3). Results stream out of an
//! iterator; directories are listed one at a time as the caller pulls, so the
//! UI can render before a large `logbackups` tree has been walked.

use crate::ident::canonical_path;
use crate::locate::{
    discover_game_logs, install_bases, logbackups_beside, GameLogRow, LocateOptions, KNOWN_CHANNELS,
};
use gc_model::LogRole;
use std::collections::{HashSet, VecDeque};
use std::fs::ReadDir;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct CorpusOptions {
    /// Install-root detection (shared with [`crate::locate`]).
    pub locate: LocateOptions,
    /// The configured/active log (also its `logbackups` sibling folder).
    pub logfile: Option<PathBuf>,
    /// Operator-imported folders.
    pub extra_dirs: Vec<PathBuf>,
    /// Operator-selected files.
    pub extra_files: Vec<PathBuf>,
    /// Folder whose `Gamelogs` child is scanned.
    pub repo_root: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusFile {
    /// Canonical path.
    pub path: PathBuf,
    pub role: LogRole,
}

/// Oldest first, as sync wants (mtime from a metadata-only stat).
pub fn sort_oldest_first(files: &mut [CorpusFile]) {
    files.sort_by_cached_key(|f| {
        std::fs::metadata(&f.path)
            .and_then(|m| m.modified())
            .ok()
            .map(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            })
            .unwrap_or(0)
    });
}

/// Order: live Game.logs, `*.log` under the default corpus dirs, extra files,
/// the explicit logfile. De-duplicated by canonical path.
pub fn discover_corpus(opts: CorpusOptions) -> CorpusIter {
    CorpusIter {
        opts,
        stage: 0,
        seen: HashSet::new(),
        queue: VecDeque::new(),
        dirs: VecDeque::new(),
        walk: Vec::new(),
    }
}

pub struct CorpusIter {
    opts: CorpusOptions,
    stage: u8,
    seen: HashSet<PathBuf>,
    queue: VecDeque<(PathBuf, LogRole)>,
    dirs: VecDeque<PathBuf>,
    walk: Vec<ReadDir>,
}

fn is_log(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("log"))
}

fn role_for(p: &Path) -> LogRole {
    let in_backups = p.parent().is_some_and(|d| {
        d.file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("logbackups"))
    });
    if in_backups {
        LogRole::Backup
    } else if p
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("Game.log"))
    {
        LogRole::Live
    } else {
        LogRole::Corpus
    }
}

impl CorpusIter {
    fn default_dirs(&self, rows: &[GameLogRow]) -> VecDeque<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        let mut add = |p: PathBuf| {
            if p.is_dir() && !out.contains(&p) {
                out.push(p);
            }
        };
        if let Some(r) = &self.opts.repo_root {
            add(r.join("Gamelogs"));
        }
        let mut chans = vec!["LIVE"];
        chans.extend(KNOWN_CHANNELS.iter().copied().filter(|c| *c != "LIVE"));
        for base in install_bases(&self.opts.locate) {
            for ch in &chans {
                add(base.join(ch).join("logbackups"));
            }
        }
        if let Some(d) = self.opts.logfile.as_deref().and_then(logbackups_beside) {
            add(d);
        }
        for row in rows {
            if let Some(d) = logbackups_beside(&row.file) {
                add(d);
            }
        }
        for d in &self.opts.extra_dirs {
            add(d.clone());
        }
        out.into()
    }

    fn advance_stage(&mut self) -> bool {
        match self.stage {
            0 => {
                let rows = discover_game_logs(&self.opts.locate);
                self.dirs = self.default_dirs(&rows);
                self.queue
                    .extend(rows.into_iter().map(|r| (r.file, LogRole::Live)));
            }
            1 => {} // directory walk, driven by `next`
            2 => {
                for f in std::mem::take(&mut self.opts.extra_files) {
                    if f.is_file() {
                        let role = role_for(&f);
                        self.queue.push_back((f, role));
                    }
                }
            }
            3 => {
                if let Some(f) = self.opts.logfile.take() {
                    if f.is_file() {
                        self.queue.push_back((f, LogRole::Live));
                    }
                }
            }
            _ => return false,
        }
        self.stage += 1;
        true
    }

    fn emit(&mut self, path: PathBuf, role: LogRole) -> Option<CorpusFile> {
        let path = canonical_path(&path);
        if self.seen.insert(path.clone()) {
            Some(CorpusFile { path, role })
        } else {
            None
        }
    }
}

impl Iterator for CorpusIter {
    type Item = CorpusFile;

    fn next(&mut self) -> Option<CorpusFile> {
        loop {
            if let Some((p, role)) = self.queue.pop_front() {
                if let Some(f) = self.emit(p, role) {
                    return Some(f);
                }
                continue;
            }
            // Stage 1 is the lazy walk of `dirs`.
            if self.stage == 1 {
                if let Some(rd) = self.walk.last_mut() {
                    match rd.next() {
                        Some(Ok(entry)) => {
                            let path = entry.path();
                            let Ok(ft) = entry.file_type() else { continue };
                            if ft.is_dir() {
                                if let Ok(sub) = std::fs::read_dir(&path) {
                                    self.walk.push(sub);
                                }
                            } else if is_log(&path)
                                && (ft.is_file()
                                    || std::fs::metadata(&path).is_ok_and(|m| m.is_file()))
                            {
                                let role = role_for(&path);
                                if let Some(f) = self.emit(path, role) {
                                    return Some(f);
                                }
                            }
                        }
                        Some(Err(_)) => {}
                        None => {
                            self.walk.pop();
                        }
                    }
                    continue;
                }
                if let Some(d) = self.dirs.pop_front() {
                    if let Ok(rd) = std::fs::read_dir(&d) {
                        self.walk.push(rd);
                    }
                    continue;
                }
            }
            if !self.advance_stage() {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn lazy_order_dedupe_and_roles() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let live = r.join("Program Files/Roberts Space Industries/StarCitizen/LIVE");
        fs::create_dir_all(live.join("logbackups/nested")).unwrap();
        fs::write(live.join("Game.log"), "a\n").unwrap();
        fs::write(
            live.join("logbackups/Game Build(1) 24 Jul 26 (10 33 36).log"),
            "a\n",
        )
        .unwrap();
        fs::write(live.join("logbackups/nested/deep.LOG"), "a\n").unwrap();
        fs::write(live.join("logbackups/readme.txt"), "a\n").unwrap();
        let extra = r.join("extra");
        fs::create_dir_all(&extra).unwrap();
        fs::write(extra.join("x.log"), "a\n").unwrap();
        let opts = CorpusOptions {
            locate: LocateOptions {
                roots: Some(vec![r.to_path_buf()]),
                home: Some(r.to_path_buf()),
                ..Default::default()
            },
            logfile: Some(live.join("Game.log")),
            extra_dirs: vec![extra.clone()],
            extra_files: vec![extra.join("x.log")],
            ..Default::default()
        };
        let mut it = discover_corpus(opts);
        let first = it.next().unwrap();
        assert_eq!(first.role, LogRole::Live);
        let rest: Vec<_> = it.collect();
        assert_eq!(rest.len(), 3, "{rest:?}");
        assert_eq!(rest.iter().filter(|f| f.role == LogRole::Backup).count(), 1);
        assert_eq!(rest.iter().filter(|f| f.role == LogRole::Corpus).count(), 2);
    }
}
