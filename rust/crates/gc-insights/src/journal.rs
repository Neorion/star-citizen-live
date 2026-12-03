//! Append-only JSON-lines files. Observers run on gc-core's ingest thread,
//! so a change is one small append; the whole file is rewritten only when
//! compacting (load, end of a rescan), never per line.

use serde::{de::DeserializeOwned, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Journal {
    path: PathBuf,
    /// The file is known to end with a newline (checked on the first
    /// append; review finding 11).
    tail_ok: Arc<AtomicBool>,
}

impl Journal {
    pub fn new(path: PathBuf) -> Self {
        Journal {
            path,
            tail_ok: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// Every entry that parses; broken lines (a crash mid-append) are
    /// skipped. Returns the entries and the number of lines read.
    pub fn read<T: DeserializeOwned>(&self) -> (Vec<T>, usize) {
        let mut out = Vec::new();
        let lines = self.read_each(|v| out.push(v));
        (out, lines)
    }

    /// Like [`Journal::read`], but hands each entry to `f` as it is parsed,
    /// so a long journal is never held in memory whole. Returns the number
    /// of non-empty lines read.
    pub fn read_each<T: DeserializeOwned>(&self, mut f: impl FnMut(T)) -> usize {
        let Ok(file) = fs::File::open(&self.path) else {
            return 0;
        };
        let mut lines = 0;
        for line in BufReader::new(file).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            lines += 1;
            if let Ok(v) = serde_json::from_str(&line) {
                f(v);
            }
        }
        lines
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
            .read(true)
            .append(true)
            .open(&self.path)?;
        if !self.tail_ok.load(Ordering::Acquire) {
            // A crash mid-append leaves a line without its newline: start
            // a new line so this entry is not glued to the broken one.
            if f.seek(SeekFrom::End(0))? > 0 {
                f.seek(SeekFrom::End(-1))?;
                let mut last = [0u8; 1];
                f.read_exact(&mut last)?;
                if last[0] != b'\n' {
                    line.insert(0, b'\n');
                }
            }
        }
        f.write_all(&line)?;
        self.tail_ok.store(true, Ordering::Release);
        Ok(())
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
        fs::rename(&tmp, &self.path)?;
        self.tail_ok.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Journal;
    use serde_json::{json, Value};

    /// Review finding 11: a crash mid-append leaves a line without its
    /// newline. The next append must start a new line, or the next good
    /// entry is glued to the broken one and lost on load.
    #[test]
    fn an_append_after_a_crash_mid_line_starts_on_a_new_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("j.jsonl");
        std::fs::write(&path, "{\"n\":1}\n{\"n\":2,\"half").unwrap();
        let j = Journal::new(path.clone());
        j.append(&json!({"n": 3})).unwrap();
        j.append(&json!({"n": 4})).unwrap();
        let (got, _) = j.read::<Value>();
        let ns: Vec<i64> = got.iter().filter_map(|v| v["n"].as_i64()).collect();
        assert_eq!(ns, [1, 3, 4], "the broken line alone is dropped");
        // A clean file gets no blank lines.
        let clean = dir.path().join("c.jsonl");
        let j = Journal::new(clean.clone());
        j.append(&json!({"n": 1})).unwrap();
        j.append(&json!({"n": 2})).unwrap();
        assert_eq!(
            std::fs::read_to_string(&clean).unwrap(),
            "{\"n\":1}\n{\"n\":2}\n"
        );
    }
}
