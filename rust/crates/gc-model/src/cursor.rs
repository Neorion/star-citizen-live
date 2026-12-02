//! What gc-tail hands to gc-store: raw lines with the byte position they end
//! at, and per-file cursors that gc-store saves in the same transaction as
//! the rows those lines produced (tail.md section 4, store.md section 6).

use serde::{Deserialize, Serialize};

/// Where a log file came from (logCorpus.js roles).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogRole {
    /// The `Game.log` the game is writing now.
    Live,
    /// A rotated `logbackups/Game Build(...).log`.
    Backup,
    /// Any other archived log found under the configured folders.
    Corpus,
}

/// How far a file has been consumed. `path` is always canonical (one key
/// per file, whether reached live or through the archive).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCursor {
    pub path: String,
    /// Bytes fully consumed: the offset just after the last complete line.
    /// Never includes a held-back partial line.
    pub offset: u64,
    /// File size when last read, to detect truncation or rotation.
    pub size: u64,
    /// Modification time when last read, milliseconds since the epoch.
    pub mtime_ms: f64,
}

/// One complete line read from a log file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawLine {
    pub path: String,
    pub role: LogRole,
    /// 1-based line number within the file, when known (archive reads).
    pub line_no: Option<u64>,
    /// Byte offset just after this line's newline.
    pub end_offset: u64,
    /// The line without its trailing `\r\n` or `\n`.
    pub text: String,
}
