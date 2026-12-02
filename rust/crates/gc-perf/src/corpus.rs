//! Writes a synthetic Star Citizen log archive: a live `Game.log` plus
//! `logbackups/*.log`, laid out like a real install:
//!
//! ```text
//! <out>/StarCitizen/LIVE/Game.log
//! <out>/StarCitizen/LIVE/logbackups/Game Build(<n>) <dd Mon yy (HH MM SS)>.log
//! ```
//!
//! Backups are dated oldest first (file times set to each session's end),
//! sizes vary around the mean, and the whole tree is a function of the seed
//! and sizes only.

use crate::lines::{LineGen, Rng, Utc, DEFAULT_EVENT_PERMILLE};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 2024-01-01T00:00:00Z, the first synthetic session.
const BASE_MS: i64 = 1_704_067_200_000;
/// Bytes buffered before each write.
const CHUNK: usize = 1 << 20;

#[derive(Debug, Clone)]
pub struct CorpusSpec {
    /// Total bytes, live log included.
    pub total_bytes: u64,
    /// Size of the live `Game.log`.
    pub live_bytes: u64,
    /// Mean size of one backup (each is 50 % to 150 % of it).
    pub backup_bytes: u64,
    pub seed: u64,
    /// Event lines per thousand ([`DEFAULT_EVENT_PERMILLE`]).
    pub event_permille: u64,
}

impl Default for CorpusSpec {
    fn default() -> Self {
        CorpusSpec {
            total_bytes: 1 << 30,
            live_bytes: 40 << 20,
            backup_bytes: 32 << 20,
            seed: 1,
            event_permille: DEFAULT_EVENT_PERMILLE,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CorpusSummary {
    pub backups: usize,
    pub backup_bytes: u64,
    pub live_bytes: u64,
    pub lines: u64,
}

impl CorpusSummary {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "backups": self.backups,
            "backupBytes": self.backup_bytes,
            "liveBytes": self.live_bytes,
            "totalBytes": self.backup_bytes + self.live_bytes,
            "lines": self.lines,
        })
    }
}

/// `<out>/StarCitizen/LIVE`.
pub fn channel_dir(out: &Path) -> PathBuf {
    out.join("StarCitizen").join("LIVE")
}

/// The live log of a corpus written to `out`.
pub fn live_log(out: &Path) -> PathBuf {
    channel_dir(out).join("Game.log")
}

/// Write `bytes` (at least) of session lines to `path`, starting with a
/// header. Returns (bytes, lines). Leaves `gen.now_ms` at the last line.
fn write_session(path: &Path, gen: &mut LineGen, bytes: u64) -> io::Result<(u64, u64)> {
    let mut f = File::create(path)?;
    let mut buf = String::with_capacity(CHUNK + 4096);
    gen.header(&mut buf);
    let mut written = 0u64;
    let mut lines = 5u64;
    loop {
        while buf.len() < CHUNK && written + (buf.len() as u64) < bytes {
            gen.line(&mut buf);
            lines += 1;
        }
        f.write_all(buf.as_bytes())?;
        written += buf.len() as u64;
        buf.clear();
        if written >= bytes {
            break;
        }
    }
    f.sync_all()?;
    Ok((written, lines))
}

fn set_mtime(path: &Path, ms: i64) -> io::Result<()> {
    let t = UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64);
    let f = File::options().write(true).open(path)?;
    f.set_modified(t)
}

/// Write the corpus. `out` must not already hold one (see [`live_log`]).
pub fn generate(out: &Path, spec: &CorpusSpec) -> io::Result<CorpusSummary> {
    let dir = channel_dir(out);
    if dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a corpus already exists there (delete it or pick another folder)",
        ));
    }
    let backups_dir = dir.join("logbackups");
    fs::create_dir_all(&backups_dir)?;
    let mut sizes_rng = Rng::new(spec.seed.wrapping_mul(31).wrapping_add(7));
    let mut gen = LineGen::with_events(spec.seed, BASE_MS, spec.event_permille);
    let mean = spec.backup_bytes.max(64 * 1024);
    let mut left = spec.total_bytes.saturating_sub(spec.live_bytes);
    let mut sum = CorpusSummary::default();
    while left > 0 {
        let want = (mean / 2 + sizes_rng.below(mean)).min(left);
        // Avoid a tiny last file: fold it into this one.
        let want = if left - want < mean / 4 { left } else { want };
        let start = Utc::from_ms(gen.now_ms);
        let name = format!("Game Build({}) {}.log", gen.build(), start.backup_stamp());
        let path = backups_dir.join(name);
        let (n, l) = write_session(&path, &mut gen, want)?;
        set_mtime(&path, gen.now_ms)?;
        sum.backups += 1;
        sum.backup_bytes += n;
        sum.lines += l;
        left = left.saturating_sub(n);
        // Next session one to three days later.
        gen.now_ms += 86_400_000 + sizes_rng.below(2 * 86_400_000) as i64;
    }
    if spec.live_bytes > 0 {
        let path = live_log(out);
        let (n, l) = write_session(&path, &mut gen, spec.live_bytes)?;
        sum.live_bytes = n;
        sum.lines += l;
        // The live log is "today".
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(gen.now_ms);
        set_mtime(&path, now.max(gen.now_ms))?;
    }
    Ok(sum)
}

/// Event lines per thousand while "playing" (appended lines): a busier
/// mix than the archive, so the live feed has events to show.
pub const ACTIVE_EVENT_PERMILLE: u64 = 50;

/// Appends game-like lines to a live log at a steady rate plus bursts.
#[derive(Debug, Clone)]
pub struct Appender {
    gen: LineGen,
    pub path: PathBuf,
}

impl Appender {
    /// Lines continue the timeline from now, with ids from `seed`.
    pub fn new(path: PathBuf, seed: u64) -> Appender {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(BASE_MS);
        Appender {
            gen: LineGen::with_events(seed ^ 0xA99E_4D00, now, ACTIVE_EVENT_PERMILLE),
            path,
        }
    }

    /// Append `n` lines in one write. Returns the bytes written.
    pub fn append(&mut self, n: usize) -> io::Result<u64> {
        let mut buf = String::with_capacity(n * 200);
        for _ in 0..n {
            self.gen.line(&mut buf);
        }
        let mut f = File::options().append(true).open(&self.path)?;
        f.write_all(buf.as_bytes())?;
        Ok(buf.len() as u64)
    }
}
