//! Finding the Game.log (tail.md section 1) without probing every drive
//! letter: Windows asks the OS for its fixed drives once (a bitmask, no
//! probing of absent letters); Linux/macOS look at Wine and Steam prefixes.
//! Only exact `<base>/<CHANNEL>/Game.log` paths are stat'ed; nothing walks.

use crate::ident::mtime_ms;
use std::path::{Path, PathBuf};

/// Channel order is the tie-break for equal mtimes (test channels first).
pub const KNOWN_CHANNELS: [&str; 5] = ["HOTFIX", "EPTU", "PTU", "TECH-PREVIEW", "LIVE"];

const INSTALL_SUBDIRS: [&str; 5] = [
    "Program Files/Roberts Space Industries/StarCitizen",
    "Roberts Space Industries/StarCitizen",
    "Program Files (x86)/Roberts Space Industries/StarCitizen",
    "Games/Roberts Space Industries/StarCitizen",
    "Games/StarCitizen/Roberts Space Industries/StarCitizen",
];

const STEAM_ROOTS: [&str; 4] = [
    ".steam/steam",
    ".steam/root",
    ".local/share/Steam",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
];
const STEAM_ROOT_MAC: &str = "Library/Application Support/Steam";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogSource {
    Explicit,
    /// Newest Game.log of the forced channel.
    Channel,
    /// Newest Game.log across all channels.
    AutoLatest,
    /// Nothing found; the poller should retry until the file appears.
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTarget {
    pub file: PathBuf,
    pub channel: Option<String>,
    pub source: LogSource,
}

#[derive(Debug, Clone, Default)]
pub struct LocateOptions {
    /// Configured path (the app resolves env > setting > local settings).
    pub explicit: Option<PathBuf>,
    /// Forced channel (case-insensitive match against [`KNOWN_CHANNELS`]).
    pub channel: Option<String>,
    /// Extra install bases tried first.
    pub extra_bases: Vec<PathBuf>,
    /// Home directory override; default from `HOME` / `USERPROFILE`.
    pub home: Option<PathBuf>,
    /// Drive/prefix roots override (`C:\`, a Wine `drive_c`, ...); default is
    /// detected. Tests use this to stay inside a temp dir.
    pub roots: Option<Vec<PathBuf>>,
}

/// A discovered live-channel Game.log.
#[derive(Debug, Clone, PartialEq)]
pub struct GameLogRow {
    pub file: PathBuf,
    pub channel: String,
    pub mtime_ms: f64,
    pub size: u64,
}

fn home_dir(opts: &LocateOptions) -> Option<PathBuf> {
    opts.home.clone().or_else(|| {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    })
}

#[cfg(windows)]
fn os_drive_roots() -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: plain Win32 calls with valid arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let wide: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
        // Fixed disks only: card readers and dead network drives are what
        // stalled the old C..Z probe.
        if unsafe { GetDriveTypeW(wide.as_ptr()) } == DRIVE_FIXED {
            out.push(PathBuf::from(format!("{letter}:\\")));
        }
    }
    out
}

#[cfg(not(windows))]
fn os_drive_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// Wine `drive_c` plus every Steam Proton prefix `drive_c` (one directory
/// listing per Steam root).
fn wine_roots(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let wine = home.join(".wine/drive_c");
    if wine.is_dir() {
        out.push(wine);
    }
    let mut steam: Vec<PathBuf> = STEAM_ROOTS.iter().map(|s| home.join(s)).collect();
    steam.push(home.join(STEAM_ROOT_MAC));
    for root in steam {
        let compat = root.join("steamapps/compatdata");
        let Ok(rd) = std::fs::read_dir(&compat) else {
            continue;
        };
        let mut names: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        names.sort();
        for p in names {
            let c = p.join("pfx/drive_c");
            if c.is_dir() {
                out.push(c);
            }
        }
    }
    out
}

fn roots(opts: &LocateOptions) -> Vec<PathBuf> {
    if let Some(r) = &opts.roots {
        return r.clone();
    }
    if cfg!(windows) {
        os_drive_roots()
    } else {
        home_dir(opts).map(|h| wine_roots(&h)).unwrap_or_default()
    }
}

/// Candidate install bases (`.../StarCitizen`), `extra_bases` first. Not
/// checked for existence.
pub fn install_bases(opts: &LocateOptions) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    for b in &opts.extra_bases {
        push(b.clone());
    }
    for root in roots(opts) {
        for sub in INSTALL_SUBDIRS {
            push(sub.split('/').fold(root.clone(), |p, s| p.join(s)));
        }
    }
    out
}

fn channels(forced: &Option<String>) -> Vec<&'static str> {
    match forced {
        Some(c) => KNOWN_CHANNELS
            .iter()
            .copied()
            .filter(|k| k.eq_ignore_ascii_case(c))
            .collect(),
        None => KNOWN_CHANNELS.to_vec(),
    }
}

/// Every existing `<base>/<channel>/Game.log` (regular files), oldest first.
pub fn discover_game_logs(opts: &LocateOptions) -> Vec<GameLogRow> {
    let mut rows = Vec::new();
    for base in install_bases(opts) {
        for ch in KNOWN_CHANNELS {
            let file = base.join(ch).join("Game.log");
            if let Ok(md) = std::fs::metadata(&file) {
                if md.is_file() {
                    rows.push(GameLogRow {
                        file,
                        channel: ch.to_string(),
                        mtime_ms: mtime_ms(&md),
                        size: md.len(),
                    });
                }
            }
        }
    }
    rows.sort_by(|a, b| a.mtime_ms.total_cmp(&b.mtime_ms));
    rows
}

/// Platform default used when nothing is found.
pub fn default_log_file(opts: &LocateOptions) -> PathBuf {
    let tail = [
        "Program Files",
        "Roberts Space Industries",
        "StarCitizen",
        "LIVE",
        "Game.log",
    ];
    if cfg!(windows) {
        let mut p = PathBuf::from("C:\\");
        p.extend(tail);
        return p;
    }
    let home = home_dir(opts).unwrap_or_default();
    let steam = STEAM_ROOTS
        .iter()
        .map(|s| home.join(s))
        .find(|p| p.is_dir());
    let mut base = match steam {
        Some(s) => s.join("steamapps/compatdata/starcitizen/pfx/drive_c"),
        None => home.join(".wine/drive_c"),
    };
    base.extend(tail);
    base
}

/// Resolve the log to follow: explicit, else newest `Game.log` (greatest
/// mtime, first seen wins ties), else the platform default.
pub fn locate(opts: &LocateOptions) -> LogTarget {
    if let Some(file) = &opts.explicit {
        return LogTarget {
            channel: channel_from_path(file),
            file: file.clone(),
            source: LogSource::Explicit,
        };
    }
    let chans = channels(&opts.channel);
    let mut best: Option<(f64, PathBuf, &str)> = None;
    for base in install_bases(opts) {
        for ch in &chans {
            let file = base.join(ch).join("Game.log");
            if let Ok(md) = std::fs::metadata(&file) {
                if md.is_file() {
                    let m = mtime_ms(&md);
                    if best.as_ref().is_none_or(|(bm, _, _)| m > *bm) {
                        best = Some((m, file, ch));
                    }
                }
            }
        }
    }
    match best {
        Some((_, file, ch)) => LogTarget {
            file,
            channel: Some(ch.to_string()),
            source: if opts.channel.is_some() {
                LogSource::Channel
            } else {
                LogSource::AutoLatest
            },
        },
        None => {
            let file = default_log_file(opts);
            LogTarget {
                channel: Some("LIVE".into()),
                file,
                source: LogSource::Default,
            }
        }
    }
}

fn segments(p: &Path) -> Vec<String> {
    p.to_string_lossy()
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Channel name from a path: the segment before the last `logbackups`, else
/// the segment before the last `Game.log`.
pub fn channel_from_path(p: &Path) -> Option<String> {
    let segs = segments(p);
    if let Some(i) = segs
        .iter()
        .rposition(|s| s.eq_ignore_ascii_case("logbackups"))
    {
        return i.checked_sub(1).map(|j| segs[j].clone());
    }
    let i = segs
        .iter()
        .rposition(|s| s.eq_ignore_ascii_case("Game.log"))?;
    i.checked_sub(1).map(|j| segs[j].clone())
}

/// `<dir of file>/logbackups`, or `None` when the file already sits inside
/// one.
pub fn logbackups_beside(file: &Path) -> Option<PathBuf> {
    let dir = file.parent()?;
    if dir
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("logbackups"))
    {
        return None;
    }
    Some(dir.join("logbackups"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::time::{Duration, SystemTime};

    fn mk(root: &Path, sub: &str, ch: &str, age_s: u64) -> PathBuf {
        let dir = root.join(sub).join(ch);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("Game.log");
        fs::write(&f, b"x\n").unwrap();
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000 - age_s);
        File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(t)
            .unwrap();
        f
    }

    fn opts(root: &Path) -> LocateOptions {
        LocateOptions {
            roots: Some(vec![root.to_path_buf()]),
            home: Some(root.to_path_buf()),
            ..Default::default()
        }
    }

    #[test]
    fn explicit_wins_and_names_channel() {
        let o = LocateOptions {
            explicit: Some(PathBuf::from("/x/PTU/logbackups/Game Build(1).log")),
            ..Default::default()
        };
        let t = locate(&o);
        assert_eq!(t.source, LogSource::Explicit);
        assert_eq!(t.channel.as_deref(), Some("PTU"));
    }

    #[test]
    fn newest_mtime_wins_ties_keep_first() {
        let d = tempfile::tempdir().unwrap();
        let sub = "Program Files/Roberts Space Industries/StarCitizen";
        mk(d.path(), sub, "LIVE", 100);
        let ptu = mk(d.path(), sub, "PTU", 10);
        let t = locate(&opts(d.path()));
        assert_eq!(t.file, ptu);
        assert_eq!(t.source, LogSource::AutoLatest);
        // Tie: HOTFIX comes before LIVE in channel order.
        let d2 = tempfile::tempdir().unwrap();
        let hf = mk(d2.path(), sub, "HOTFIX", 50);
        mk(d2.path(), sub, "LIVE", 50);
        assert_eq!(locate(&opts(d2.path())).file, hf);
    }

    #[test]
    fn forced_channel_and_default() {
        let d = tempfile::tempdir().unwrap();
        let sub = "Games/StarCitizen/Roberts Space Industries/StarCitizen";
        let live = mk(d.path(), sub, "LIVE", 500);
        mk(d.path(), sub, "PTU", 1);
        let mut o = opts(d.path());
        o.channel = Some("live".into());
        let t = locate(&o);
        assert_eq!((t.file, t.source), (live, LogSource::Channel));
        let empty = tempfile::tempdir().unwrap();
        let t = locate(&opts(empty.path()));
        assert_eq!(t.source, LogSource::Default);
        assert_eq!(t.channel.as_deref(), Some("LIVE"));
    }

    #[test]
    fn wine_and_proton_roots_are_found() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let c = home.join(".steam/steam/steamapps/compatdata/123/pfx/drive_c");
        fs::create_dir_all(&c).unwrap();
        fs::create_dir_all(home.join(".wine/drive_c")).unwrap();
        let o = LocateOptions {
            home: Some(home.to_path_buf()),
            ..Default::default()
        };
        if !cfg!(windows) {
            let r = roots(&o);
            assert!(r.contains(&c));
            assert!(r.contains(&home.join(".wine/drive_c")));
        }
    }

    #[test]
    fn channel_and_backup_paths() {
        assert_eq!(
            channel_from_path(Path::new(r"C:\SC\LIVE\LogBackups\a.log")).as_deref(),
            Some("LIVE")
        );
        assert_eq!(
            channel_from_path(Path::new("/a/EPTU/Game.log")).as_deref(),
            Some("EPTU")
        );
        assert_eq!(channel_from_path(Path::new("/a/b.log")), None);
        assert_eq!(
            logbackups_beside(Path::new("/a/LIVE/Game.log")),
            Some(PathBuf::from("/a/LIVE/logbackups"))
        );
        assert_eq!(
            logbackups_beside(Path::new("/a/LIVE/logbackups/x.log")),
            None
        );
    }
}
