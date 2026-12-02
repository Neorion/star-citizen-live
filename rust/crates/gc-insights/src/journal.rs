//! Append-only JSON-lines files. Observers run on gc-core's ingest thread,
//! so a change is one small append; the whole file is rewritten only when
//! compacting (load, end of a rescan), never per line.

use serde::{de::DeserializeOwned, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Journal {
    path: PathBuf,
}

impl Journal {
    pub fn new(path: PathBuf) -> Self {
        Journal { path }
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// Every entry that parses; broken lines (a crash mid-append) are
    /// skipped. Returns the entries and the number of lines read.
    pub fn read<T: DeserializeOwned>(&self) -> (Vec<T>, usize) {
        let Ok(f) = fs::File::open(&self.path) else {
            return (Vec::new(), 0);
        };
        let mut out = Vec::new();
        let mut lines = 0;
        for line in BufReader::new(f).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            lines += 1;
            if let Ok(v) = serde_json::from_str(&line) {
                out.push(v);
            }
        }
        (out, lines)
    }

    /// Append one entry.
    pub fn append<T: Serialize>(&self, entry: &T) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut line = serde_json::to_vec(entry).map_err(std::io::Error::other)?;
        line.push(b'\n');
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        f.write_all(&line)
    }

    /// Replace the file with exactly these entries (temp file + rename).
    pub fn rewrite<'a, T: Serialize + 'a>(
        &self,
        entries: impl IntoIterator<Item = &'a T>,
    ) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("jsonl.tmp");
        {
            let mut f = std::io::BufWriter::new(fs::File::create(&tmp)?);
            for e in entries {
                serde_json::to_writer(&mut f, e).map_err(std::io::Error::other)?;
                f.write_all(b"\n")?;
            }
            f.flush()?;
        }
        fs::rename(&tmp, &self.path)
    }
}
