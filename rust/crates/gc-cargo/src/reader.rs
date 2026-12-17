//! Reads the text on screenshots in a folder the player chose, on this PC
//! (cargo planner Phase 3, first slice).
//!
//! - [`TextReader`]: something that returns the text lines on an image.
//!   [`system`] is the reader built into Windows (`Windows.Media.Ocr`):
//!   nothing to download, nothing leaves the PC. There is none on other
//!   systems yet.
//! - [`scan`]: reads the screenshots in a folder that are new since the
//!   oldest open contract and returns the accepted contracts on them
//!   ([`crate::shot`]).
//! - [`Seen`]: the screenshots already dealt with, so a second press of
//!   the button does not offer them again. Saved as
//!   `data_dir/cargo/shots.json`: file name, size and time only, never
//!   the folder or any text read from a screenshot.
//!
//! The folder is only read. A screenshot shows more than the contract
//! (server, chat, other players' names); only the contract's objectives
//! are kept.

use crate::shot::{self, Read, Shot};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// Screenshots read in one press, newest first.
pub const SCAN_LIMIT: usize = 80;
/// How long before the oldest open contract a screenshot may be.
pub const SCAN_MARGIN_MS: f64 = 10.0 * 60.0 * 1000.0;
/// File names remembered in [`Seen`].
const SEEN_LIMIT: usize = 5000;
/// The saved list's file name.
pub const SEEN_FILE: &str = "shots.json";

pub trait TextReader: Send + Sync {
    /// The text lines on the image at `file`, top to bottom.
    fn read(&self, file: &Path) -> Result<Vec<String>, String>;
}

/// The text reader this system has, if any.
pub fn system() -> Option<Arc<dyn TextReader>> {
    #[cfg(windows)]
    {
        Some(Arc::new(win::WindowsReader))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
mod win {
    use super::TextReader;
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::{FileAccessMode, StorageFile};

    /// The text reader built into Windows 10 and 11.
    pub struct WindowsReader;

    impl TextReader for WindowsReader {
        fn read(&self, file: &Path) -> Result<Vec<String>, String> {
            let run = || -> windows::core::Result<Vec<String>> {
                let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
                let path = HSTRING::from(file.as_os_str());
                let f = StorageFile::GetFileFromPathAsync(&path)?.join()?;
                let stream = f.OpenAsync(FileAccessMode::Read)?.join()?;
                let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
                let bitmap = decoder.GetSoftwareBitmapAsync()?.join()?;
                let found = engine.RecognizeAsync(&bitmap)?.join()?;
                let mut lines = Vec::new();
                for l in found.Lines()? {
                    lines.push(l.Text()?.to_string());
                }
                Ok(lines)
            };
            run().map_err(|e| {
                let m = e.message();
                if m.is_empty() {
                    "Windows could not read text from it (is a language with text recognition installed?)".to_string()
                } else {
                    m
                }
            })
        }
    }
}

/// The screenshots already dealt with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub version: u32,
    /// "name|size|modified seconds", oldest first.
    pub files: Vec<String>,
}

impl Seen {
    pub fn has(&self, key: &str) -> bool {
        self.files.iter().any(|f| f == key)
    }

    /// Adds keys; true when the list changed.
    pub fn add(&mut self, keys: &[String]) -> bool {
        let before = self.files.len();
        for k in keys {
            if !self.has(k) {
                self.files.push(k.clone());
            }
        }
        if self.files.len() > SEEN_LIMIT {
            let drop = self.files.len() - SEEN_LIMIT;
            self.files.drain(..drop);
        }
        self.files.len() != before
    }
}

/// What one press of "Read screenshots" found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scan {
    /// Screenshots read this time.
    pub read: usize,
    /// Screenshots skipped because they were dealt with before.
    pub skipped: usize,
    /// Accepted contracts found, same-contract screenshots folded.
    pub shots: Vec<Shot>,
    /// Contract screens whose objectives could not be read.
    pub unclear: usize,
    /// Screenshots that turned out to be something else: mark them seen.
    pub others: Vec<String>,
    /// The folder or a file could not be read.
    pub error: Option<String>,
}

fn is_image(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "bmp"
        )
    })
}

/// Reads the screenshots in `folder` taken since `since_ms` (ms since
/// 1970) that are not in `seen`, newest first, at most [`SCAN_LIMIT`].
pub fn scan(folder: &Path, since_ms: Option<f64>, seen: &Seen, reader: &dyn TextReader) -> Scan {
    let mut out = Scan::default();
    let dir = match std::fs::read_dir(folder) {
        Ok(d) => d,
        Err(e) => {
            out.error = Some(format!("could not open the screenshot folder ({e})"));
            return out;
        }
    };
    let mut files: Vec<(f64, String, std::path::PathBuf)> = Vec::new();
    for entry in dir.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || !is_image(&path) {
            continue;
        }
        let secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let ms = secs as f64 * 1000.0;
        if since_ms.is_some_and(|s| ms < s) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let key = format!("{name}|{}|{secs}", meta.len());
        if seen.has(&key) {
            out.skipped += 1;
            continue;
        }
        files.push((ms, key, path));
    }
    files.sort_by(|a, b| b.0.total_cmp(&a.0));
    files.truncate(SCAN_LIMIT);
    let mut shots = Vec::new();
    for (ms, key, path) in files {
        out.read += 1;
        match reader.read(&path) {
            Ok(lines) => match shot::read(&lines) {
                Read::Contract(mut s) => {
                    s.taken_ms = Some(ms);
                    s.sources = vec![key];
                    shots.push(s);
                }
                Read::Unclear => out.unclear += 1,
                Read::Other | Read::Offer => out.others.push(key),
            },
            Err(e) => out.error = Some(format!("a screenshot could not be read ({e})")),
        }
    }
    out.shots = shot::merge(shots);
    out
}
