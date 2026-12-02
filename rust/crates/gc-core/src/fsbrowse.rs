//! `GET P/fs?path=`: `listDirectory` from `functions/fsBrowser.js`, limited to
//! the user's home folder, the game install folders and imported corpus
//! folders (server.md row 17: the JS lists any path).

use crate::time::iso_from_ms;
use gc_model::{ApiError, ApiResult};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

/// The user's home folder (`HOME`, else `USERPROFILE`).
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
        .map(PathBuf::from)
}

/// `path.resolve` without touching the disk: absolute, `.` and `..` folded.
fn lexical_resolve(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Canonical form for prefix checks: symlinks resolved when the path exists,
/// the Windows `\\?\` prefix dropped.
fn canonical(p: &Path) -> PathBuf {
    PathBuf::from(gc_tail::canonical_key(p))
}

fn within(p: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| p.starts_with(r))
}

fn is_log_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".log")
}

/// `countLogsHere(dir)`.
fn count_logs_here(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| {
            !e.file_type().is_ok_and(|t| t.is_dir())
                && is_log_name(&e.file_name().to_string_lossy())
        })
        .count() as u64
}

fn dirname(p: &Path) -> PathBuf {
    p.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| p.to_path_buf())
}

fn s(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// List `input` (empty = home) when it lies under one of `roots`.
pub fn list(input: &str, roots: &[PathBuf]) -> ApiResult {
    let roots: Vec<PathBuf> = roots.iter().map(|r| canonical(r)).collect();
    let raw = input.trim();
    let target = if raw.is_empty() {
        match home_dir() {
            Some(h) => h,
            None => return Err(ApiError::new(400, "no home folder")),
        }
    } else {
        PathBuf::from(raw)
    };
    let abs = canonical(&lexical_resolve(&target));
    if !within(&abs, &roots) {
        return Err(ApiError {
            status: 403,
            body: json!({
                "error": "path outside the home and game folders",
                "path": s(&abs),
            }),
        });
    }
    let parent_of = |p: &Path| -> Value {
        match p.parent() {
            Some(par) if par != p && within(par, &roots) => Value::from(s(par)),
            _ => Value::Null,
        }
    };
    let md = match std::fs::metadata(&abs) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(ApiError {
                status: 404,
                body: json!({
                    "type": "FsListing", "path": s(&abs), "parent": s(&dirname(&abs)),
                    "entries": [], "error": "path not found",
                }),
            })
        }
        Err(e) => {
            return Ok(json!({
                "type": "FsListing", "path": s(&abs), "parent": s(&dirname(&abs)),
                "entries": [], "error": e.to_string(),
            }))
        }
    };
    if !md.is_dir() {
        let dir = dirname(&abs);
        return Ok(json!({
            "type": "FsListing",
            "path": s(&dir),
            "parent": parent_of(&dir),
            "entries": [],
            "error": "not a directory",
            "selectedFile": s(&abs),
        }));
    }
    let parent = parent_of(&abs);
    let rd = match std::fs::read_dir(&abs) {
        Ok(rd) => rd,
        Err(e) => {
            return Ok(json!({
                "type": "FsListing", "path": s(&abs), "parent": parent,
                "entries": [], "error": e.to_string(),
            }))
        }
    };
    struct Row {
        name: String,
        is_dir: bool,
        is_log: bool,
        json: Value,
    }
    let mut rows: Vec<Row> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let child = abs.join(&name);
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir())
            || std::fs::metadata(&child).is_ok_and(|m| m.is_dir());
        let (size, mtime) = match std::fs::metadata(&child) {
            Ok(m) => (
                Value::from(m.len()),
                m.modified()
                    .ok()
                    .map(|t| Value::from(iso_from_ms(crate::time::ms_of(t))))
                    .unwrap_or(Value::Null),
            ),
            Err(_) => (Value::Null, Value::Null),
        };
        let is_log = !is_dir && is_log_name(&name);
        rows.push(Row {
            json: json!({
                "name": name,
                "path": s(&child),
                "type": if is_dir { "dir" } else { "file" },
                "size": size,
                "mtime": mtime,
                "isLog": is_log,
                "logCount": if is_dir { Value::from(count_logs_here(&child)) } else { Value::Null },
            }),
            name,
            is_dir,
            is_log,
        });
    }
    rows.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(b.is_log.cmp(&a.is_log))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let log_count = rows.iter().filter(|r| r.is_log).count();
    let dir_count = rows.iter().filter(|r| r.is_dir).count();
    Ok(json!({
        "type": "FsListing",
        "path": s(&abs),
        "parent": parent,
        "entries": rows.into_iter().map(|r| r.json).collect::<Vec<_>>(),
        "logCount": log_count,
        "dirCount": dir_count,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_outside_and_lists_inside() {
        let d = tempfile::tempdir().unwrap();
        let inside = d.path().join("in");
        std::fs::create_dir_all(inside.join("sub")).unwrap();
        std::fs::write(inside.join("a.log"), "x").unwrap();
        std::fs::write(inside.join("b.txt"), "x").unwrap();
        std::fs::write(inside.join(".hidden"), "x").unwrap();
        let roots = vec![inside.clone()];

        let ok = list(&inside.to_string_lossy(), &roots).unwrap();
        let names: Vec<&str> = ok["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["sub", "a.log", "b.txt"]);
        assert_eq!(ok["logCount"], 1);
        assert_eq!(ok["parent"], Value::Null);

        let up = format!("{}/../", inside.to_string_lossy());
        assert_eq!(list(&up, &roots).unwrap_err().status, 403);
        assert_eq!(list("/", &roots).unwrap_err().status, 403);
        let missing = inside.join("nope");
        assert_eq!(
            list(&missing.to_string_lossy(), &roots).unwrap_err().status,
            404
        );
    }
}
