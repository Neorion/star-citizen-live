//! File identity, metadata snapshots and path canonicalisation.

use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Identity of a file independent of its path: `(device, inode)` on Unix,
/// `(volume serial, file index)` on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId(pub u64, pub u64);

/// Metadata snapshot used for rotation and truncation checks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stat {
    pub size: u64,
    pub mtime_ms: f64,
    /// `None` when the filesystem reports no usable identity (inode 0).
    pub id: Option<FileId>,
}

pub(crate) fn mtime_ms(md: &std::fs::Metadata) -> f64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Metadata-only snapshot of `path` (never reads file contents).
#[cfg(unix)]
pub fn stat(path: &Path) -> io::Result<Stat> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(path)?;
    Ok(Stat {
        size: md.len(),
        mtime_ms: mtime_ms(&md),
        id: if md.ino() == 0 {
            None
        } else {
            Some(FileId(md.dev(), md.ino()))
        },
    })
}

/// Metadata-only snapshot of `path` (never reads file contents).
#[cfg(windows)]
pub fn stat(path: &Path) -> io::Result<Stat> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let file = std::fs::File::open(path)?;
    let md = file.metadata()?;
    // SAFETY: zeroed POD struct filled by the call below, handle is valid.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut info) };
    let id = if ok != 0 {
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        if index == 0 {
            None
        } else {
            Some(FileId(u64::from(info.dwVolumeSerialNumber), index))
        }
    } else {
        None
    };
    Ok(Stat {
        size: md.len(),
        mtime_ms: mtime_ms(&md),
        id,
    })
}

#[cfg(not(any(unix, windows)))]
pub fn stat(path: &Path) -> io::Result<Stat> {
    let md = std::fs::metadata(path)?;
    Ok(Stat {
        size: md.len(),
        mtime_ms: mtime_ms(&md),
        id: None,
    })
}

/// One string key per file for live and archive use: symlinks resolved, and
/// (for a file that does not exist yet) its parent resolved. A Windows
/// `\\?\C:\` verbatim prefix is stripped so keys compare equal.
pub fn canonical_key(path: &Path) -> String {
    let resolved = canonical_path(path);
    strip_verbatim(&resolved.to_string_lossy())
}

pub(crate) fn canonical_path(path: &Path) -> PathBuf {
    if let Ok(p) = std::fs::canonicalize(path) {
        return p;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    match (abs.parent(), abs.file_name()) {
        (Some(parent), Some(name)) => match std::fs::canonicalize(parent) {
            Ok(p) => p.join(name),
            Err(_) => abs,
        },
        _ => abs,
    }
}

fn strip_verbatim(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return rest.to_string();
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_verbatim_drive_prefix_only() {
        assert_eq!(strip_verbatim(r"\\?\C:\a\b.log"), r"C:\a\b.log");
        assert_eq!(strip_verbatim(r"\\?\UNC\srv\share"), r"\\?\UNC\srv\share");
        assert_eq!(strip_verbatim("/a/b"), "/a/b");
    }

    #[test]
    fn missing_file_keeps_canonical_parent() {
        let d = tempfile::tempdir().unwrap();
        let k = canonical_key(&d.path().join("nope.log"));
        assert!(k.ends_with("nope.log"));
        let real = std::fs::canonicalize(d.path()).unwrap();
        assert!(k.starts_with(&strip_verbatim(&real.to_string_lossy())));
    }
}
