//! Reads the text on screenshots in a folder the player chose, on this PC
//! (cargo planner Phase 3, first slice).
//!
//! - [`TextReader`]: something that returns the text lines on an image.
//!   [`system`] is the reader built into Windows (`Windows.Media.Ocr`):
//!   nothing to download, nothing leaves the PC. There is none on other
//!   systems yet.
//! - [`scan`]: reads the screenshots in a folder that are new since the
//!   oldest open contract and returns the contracts on them, accepted
//!   ones and offers ([`crate::shot`]).
//! - [`panel_rect`], [`crop_image`] and [`crop_panel`]: where the contract
//!   panel is on a screenshot, from the positions of its own buttons and
//!   tabs, and a picture of just that panel (in memory, or saved).
//! - [`Seen`]: the screenshots already dealt with, so a second press of
//!   the button does not offer them again. Saved as
//!   `data_dir/cargo/shots.json`: file name, size and time only, never
//!   the folder or any text read from a screenshot.
//!
//! The folder is only read. A screenshot shows more than the contract
//! (server, chat, other players' names); only the contract's objectives
//! are kept, and a picture only of the contract panel itself, and only
//! when its edges are certain.

use crate::shot::{self, Panel, Read, Shot};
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

/// A picture of the contract panel is at most this wide, in pixels.
pub const PANEL_MAX_WIDTH: u32 = 1600;

/// One word on a screenshot and the box around it, in pixels from the
/// top left of the image.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// What a text reader found on one image.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// The text lines, top to bottom.
    pub lines: Vec<String>,
    /// Every word with its box. Empty when the reader gives no boxes.
    pub words: Vec<Word>,
    /// The image's size in pixels (0 when not known).
    pub width: u32,
    pub height: u32,
}

/// A rectangle on an image, in pixels from the top left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub trait TextReader: Send + Sync {
    /// The text lines on the image at `file`, top to bottom.
    fn read(&self, file: &Path) -> Result<Vec<String>, String>;

    /// The text lines with each word's box and the image's size. A reader
    /// that gives no boxes returns the lines alone, and then no picture
    /// of the contract panel can be cut out.
    fn read_page(&self, file: &Path) -> Result<Page, String> {
        Ok(Page {
            lines: self.read(file)?,
            ..Page::default()
        })
    }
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
    use super::{Page, TextReader, Word};
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::{FileAccessMode, StorageFile};

    /// The text reader built into Windows 10 and 11.
    pub struct WindowsReader;

    impl TextReader for WindowsReader {
        fn read(&self, file: &Path) -> Result<Vec<String>, String> {
            self.read_page(file).map(|p| p.lines)
        }

        fn read_page(&self, file: &Path) -> Result<Page, String> {
            let run = || -> windows::core::Result<Page> {
                let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
                let path = HSTRING::from(file.as_os_str());
                let f = StorageFile::GetFileFromPathAsync(&path)?.join()?;
                let stream = f.OpenAsync(FileAccessMode::Read)?.join()?;
                let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
                let bitmap = decoder.GetSoftwareBitmapAsync()?.join()?;
                let found = engine.RecognizeAsync(&bitmap)?.join()?;
                let mut page = Page {
                    width: decoder.PixelWidth()?,
                    height: decoder.PixelHeight()?,
                    ..Page::default()
                };
                for l in found.Lines()? {
                    page.lines.push(l.Text()?.to_string());
                    for w in l.Words()? {
                        let r = w.BoundingRect()?;
                        page.words.push(Word {
                            text: w.Text()?.to_string(),
                            x: r.X,
                            y: r.Y,
                            w: r.Width,
                            h: r.Height,
                        });
                    }
                }
                Ok(page)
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

/// True when `w` is exactly the button or tab text `what` (the game writes
/// them in capitals), whatever punctuation the reader put around it.
fn is_word(w: &Word, what: &str) -> bool {
    w.text.trim_matches(|c: char| !c.is_alphanumeric()) == what
}

/// How far past the end of the SHARE button the Track button ends, in
/// text heights: used when the reader missed the word TRACK.
const SHARE_TO_TRACK: f32 = 8.5;

/// Where the contract panel is on a screenshot, from the words the game
/// draws on it: the tab row (OFFERS, ACCEPTED, ...) at the top, the
/// buttons (ABANDON, SHARE, TRACK or UNTRACK) at the bottom. A screenshot
/// is as wide as the player's screen and shows chat and overlays beside
/// the panel; this is the panel alone.
///
/// Measured on a 5120x1440 screenshot (2026-12-17): from three text
/// heights left of the tab row and the Abandon button to three right of
/// Track, and from two above the tabs to two below the buttons. An offer
/// has no Abandon button: its accept button stands in, else the lowest of
/// Share and Track.
///
/// `None` when the page has no word boxes or anything is off: no picture
/// is better than a picture with chat in it.
pub fn panel_rect(page: &Page) -> Option<Rect> {
    if page.width == 0 || page.height == 0 {
        return None;
    }
    let words = &page.words;
    // The tab row: OFFERS with another tab to its right on the same line.
    let offers = words.iter().find(|o| {
        is_word(o, "OFFERS")
            && o.h > 0.0
            && words.iter().any(|w| {
                ["ACCEPTED", "HISTORY", "BEACONS"]
                    .iter()
                    .any(|t| is_word(w, t))
                    && w.x > o.x
                    && (w.y - o.y).abs() <= o.h
            })
    })?;
    let below = |w: &&Word| w.h > 0.0 && w.y > offers.y + offers.h;
    let lowest = |names: &[&str]| {
        words
            .iter()
            .filter(below)
            .filter(|w| names.iter().any(|n| is_word(w, n)))
            .max_by(|a, b| a.y.total_cmp(&b.y))
    };
    // The Abandon button sits under the start of the tab row.
    let abandon = words
        .iter()
        .filter(below)
        .filter(|w| is_word(w, "ABANDON") && (w.x - offers.x).abs() <= 10.0 * w.h)
        .max_by(|a, b| a.y.total_cmp(&b.y));
    let anchor = abandon
        .or_else(|| lowest(&["ACCEPT"]))
        .or_else(|| lowest(&["SHARE", "TRACK", "UNTRACK"]))?;
    let h = anchor.h;
    // The button row: the game's own button words level with the anchor.
    let row: Vec<&Word> = words
        .iter()
        .filter(below)
        .filter(|w| (w.y - anchor.y).abs() <= 2.0 * h)
        .filter(|w| {
            ["ABANDON", "ACCEPT", "OFFER", "SHARE", "TRACK", "UNTRACK"]
                .iter()
                .any(|n| is_word(w, n))
        })
        .collect();
    let right_of = |names: &[&str]| {
        row.iter()
            .filter(|w| names.iter().any(|n| is_word(w, n)))
            .map(|w| w.x + w.w)
            .max_by(f32::total_cmp)
    };
    let right = match (right_of(&["TRACK", "UNTRACK"]), abandon) {
        (Some(r), _) => r,
        // An accepted contract always has the Track button, but the Windows
        // reader sometimes drops that one word. Its right edge sits about
        // 8.5 text heights past the end of SHARE (measured on Neo's 5120 px
        // screenshots, 2026-12-18); the checks below still bound the crop.
        // With neither button read, something is off.
        (None, Some(_)) => right_of(&["SHARE"])? + SHARE_TO_TRACK * h,
        (None, None) => right_of(&["ACCEPT", "OFFER", "SHARE"])?,
    };
    let left = row
        .iter()
        .filter(|w| (w.x - offers.x).abs() <= 10.0 * h)
        .map(|w| w.x)
        .fold(offers.x, f32::min);
    let bottom = row
        .iter()
        .map(|w| w.y + w.h)
        .fold(anchor.y + anchor.h, f32::max);
    let (pw, ph) = (page.width as f32, page.height as f32);
    let x0 = (left - 3.0 * h).floor().clamp(0.0, pw);
    let x1 = (right + 3.0 * h).ceil().clamp(0.0, pw);
    let y0 = (offers.y - 2.0 * h).floor().clamp(0.0, ph);
    let y1 = (bottom + 2.0 * h).ceil().clamp(0.0, ph);
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= 0.0 || h <= 0.0 || h < 0.4 * ph || !(1.1..=2.2).contains(&(w / h)) {
        return None;
    }
    // The objectives are what the picture is for.
    let inside = |o: &Word| o.x >= x0 && o.x + o.w <= x1 && o.y >= y0 && o.y + o.h <= y1;
    if !words.iter().any(|o| is_word(o, "OBJECTIVES") && inside(o)) {
        return None;
    }
    Some(Rect {
        x: x0 as u32,
        y: y0 as u32,
        w: w as u32,
        h: h as u32,
    })
}

/// Cuts `rect` out of the image at `src` and saves it as a JPEG picture
/// at `dst`, scaled down to [`PANEL_MAX_WIDTH`] when wider. `src` is only
/// read; `dst` is the only file written (its folder must exist).
pub fn crop_panel(src: &Path, rect: Rect, dst: &Path) -> Result<(), String> {
    use image::codecs::jpeg::JpegEncoder;
    let cut = image::DynamicImage::ImageRgba8(crop_image(src, rect)?);
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 85)
        .encode_image(&cut.to_rgb8())
        .map_err(|e| format!("could not make the picture ({e})"))?;
    std::fs::write(dst, bytes).map_err(|e| format!("could not save the picture ({e})"))
}

/// Cuts `rect` out of the image at `src`, in memory, scaled down to
/// [`PANEL_MAX_WIDTH`] when wider. A rectangle running off the image is
/// cut at its edge. `src` is only read. Slow for a big screenshot (about
/// a second for 5120x1440): not for the UI thread.
pub fn crop_image(src: &Path, rect: Rect) -> Result<image::RgbaImage, String> {
    use image::imageops::FilterType;
    let img = image::ImageReader::open(src)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| format!("could not open the screenshot ({e})"))?
        .decode()
        .map_err(|e| format!("could not read the screenshot ({e})"))?;
    let x = rect.x.min(img.width());
    let y = rect.y.min(img.height());
    let w = rect.w.min(img.width() - x);
    let h = rect.h.min(img.height() - y);
    if w == 0 || h == 0 {
        return Err("the contract panel is not on the screenshot".into());
    }
    let mut cut = img.crop_imm(x, y, w, h);
    if w > PANEL_MAX_WIDTH {
        let nh = (u64::from(h) * u64::from(PANEL_MAX_WIDTH) / u64::from(w)).max(1) as u32;
        cut = cut.resize_exact(PANEL_MAX_WIDTH, nh, FilterType::Lanczos3);
    }
    Ok(cut.to_rgba8())
}

/// The whole screenshot shown on request is scaled down to at most this
/// wide.
pub const WHOLE_MAX_WIDTH: u32 = 2560;

/// The whole image at `src`, in memory, scaled down to
/// [`WHOLE_MAX_WIDTH`] when wider, for showing it large. `src` is only
/// read. Slow for a big screenshot (about a second for 5120x1440): not
/// for the UI thread. The error is the reason, in plain words.
///
/// The whole screenshot can show chat and other players' names: it is
/// read only when the player asks to see it, and nothing is stored or
/// copied.
pub fn whole_image(src: &Path) -> Result<image::RgbaImage, String> {
    use image::imageops::FilterType;
    let img = image::ImageReader::open(src)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("the picture is empty".into());
    }
    if w > WHOLE_MAX_WIDTH {
        let nh = (u64::from(h) * u64::from(WHOLE_MAX_WIDTH) / u64::from(w)).max(1) as u32;
        return Ok(img
            .resize_exact(WHOLE_MAX_WIDTH, nh, FilterType::Triangle)
            .to_rgba8());
    }
    Ok(img.to_rgba8())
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
    /// Contracts found, same-contract screenshots folded: accepted ones,
    /// and offers ([`Shot::offer`]) whose objectives could be read.
    pub shots: Vec<Shot>,
    /// Accepted contract screens whose objectives could not be read.
    pub unclear: usize,
    /// Screenshots that turned out to be something else (or an offer
    /// that could not be read): mark them seen.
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

/// One screenshot in the folder as a listing sees it: nothing read.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    /// The file name, without the folder.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// When it was last changed, in ms since 1970.
    pub modified_ms: f64,
    /// Its key in [`Seen`].
    pub key: String,
    pub path: std::path::PathBuf,
}

/// The screenshots in `folder` taken since `since_ms` that are not in
/// `seen`, in no order, and how many were left out as seen. Names, sizes
/// and times only: no screenshot is opened.
fn listing(
    folder: &Path,
    since_ms: Option<f64>,
    seen: &Seen,
) -> Result<(Vec<Listed>, usize), String> {
    let dir = std::fs::read_dir(folder)
        .map_err(|e| format!("could not open the screenshot folder ({e})"))?;
    let (mut files, mut skipped) = (Vec::new(), 0);
    for entry in dir.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || !is_image(&path) {
            continue;
        }
        let since_1970 = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let secs = since_1970.map_or(0, |d| d.as_secs());
        if since_ms.is_some_and(|s| (secs as f64 * 1000.0) < s) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let key = format!("{name}|{}|{secs}", meta.len());
        if seen.has(&key) {
            skipped += 1;
            continue;
        }
        files.push(Listed {
            name,
            size: meta.len(),
            modified_ms: since_1970.map_or(0.0, |d| d.as_millis() as f64),
            key,
            path,
        });
    }
    Ok((files, skipped))
}

/// Lists the screenshots in `folder` taken since `since_ms` that are not
/// in `seen`, without reading any: the cheap check for new screenshots.
pub fn list(folder: &Path, since_ms: Option<f64>, seen: &Seen) -> Result<Vec<Listed>, String> {
    listing(folder, since_ms, seen).map(|(files, _)| files)
}

/// Reads the screenshots in `folder` taken since `since_ms` (ms since
/// 1970) that are not in `seen`, newest first, at most [`SCAN_LIMIT`].
pub fn scan(folder: &Path, since_ms: Option<f64>, seen: &Seen, reader: &dyn TextReader) -> Scan {
    let mut out = Scan::default();
    let listed = match listing(folder, since_ms, seen) {
        Ok((listed, skipped)) => {
            out.skipped = skipped;
            listed
        }
        Err(e) => {
            out.error = Some(e);
            return out;
        }
    };
    // Whole seconds, as before, so the order and times do not change.
    let mut files: Vec<(f64, String, std::path::PathBuf)> = listed
        .into_iter()
        .map(|l| ((l.modified_ms / 1000.0).floor() * 1000.0, l.key, l.path))
        .collect();
    files.sort_by(|a, b| b.0.total_cmp(&a.0));
    files.truncate(SCAN_LIMIT);
    let mut shots = Vec::new();
    for (ms, key, path) in files {
        out.read += 1;
        match reader.read_page(&path) {
            Ok(page) => match shot::read(&page.lines) {
                Read::Contract(mut s) => {
                    s.taken_ms = Some(ms);
                    s.sources = vec![key];
                    s.newest = Some(path.clone());
                    s.panel = panel_rect(&page).map(|rect| Panel { file: path, rect });
                    shots.push(*s);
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
