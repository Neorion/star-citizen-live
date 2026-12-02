//! Screen snapshots for the overlay.
//!
//! * [`capture_primary`] grabs the primary monitor (Windows: DXGI Desktop Duplication), box-filters
//!   it straight from the mapped GPU copy down to [`CaptureOptions::target_width`] (default 1280)
//!   and returns a small RGB [`Frame`]. No full-size PNG, no full-size copy.
//! * [`encode_jpeg`] encodes a frame.
//! * [`SnapshotStore`] keeps JPEG files plus a small `index.json` of
//!   `{id, ts, file, bytes, width, height}` (server.md rows 43-45).
//! * [`Snapshotter`] runs capture, downscale, encode and write on a worker thread, once at a time.
//!
//! Linux and macOS return [`CaptureError::Unsupported`] from [`capture_primary`]; everything else
//! (downscale, encode, store) is cross-platform.

mod store;
#[cfg(windows)]
mod win;
mod worker;

use std::fmt;

pub use store::{SnapshotEntry, SnapshotStore, StoreStats};
pub use worker::{CaptureFn, Snapshotter, MIN_INTERVAL};

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/overlay-capture.md";

pub type Result<T> = std::result::Result<T, CaptureError>;

#[derive(Debug)]
pub enum CaptureError {
    /// Screen capture is not implemented on this platform.
    Unsupported,
    /// No display output could be opened (headless session, locked screen, secure desktop).
    NoOutput(String),
    /// The capture API failed.
    Failed(String),
    Encode(String),
    Io(std::io::Error),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => write!(f, "screen capture is not supported on this platform"),
            Self::NoOutput(m) => write!(f, "no display output available: {m}"),
            Self::Failed(m) => write!(f, "screen capture failed: {m}"),
            Self::Encode(m) => write!(f, "jpeg encode failed: {m}"),
            Self::Io(e) => write!(f, "snapshot io error: {e}"),
        }
    }
}

impl std::error::Error for CaptureError {}

impl From<std::io::Error> for CaptureError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Capture and encode settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureOptions {
    /// Frames wider than this are scaled down (aspect kept); narrower ones are left alone.
    pub target_width: u32,
    /// JPEG quality, 1 to 100.
    pub jpeg_quality: u8,
}

impl Default for CaptureOptions {
    fn default() -> Self {
        Self {
            target_width: 1280,
            jpeg_quality: 60,
        }
    }
}

/// An RGB8 image, row-major, no padding.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Frame({}x{})", self.width, self.height)
    }
}

/// Channel order of a source buffer (4 bytes per pixel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    Rgba,
    Bgra,
}

impl Frame {
    /// Builds a frame from a strided 4-byte-per-pixel buffer, box-filtering down to
    /// `target_width` when the source is wider. `stride` is bytes per source row.
    pub fn from_strided(
        src: &[u8],
        stride: usize,
        width: u32,
        height: u32,
        order: PixelOrder,
        target_width: u32,
    ) -> Result<Frame> {
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || stride < w * 4 || src.len() < stride * (h - 1) + w * 4 {
            return Err(CaptureError::Failed(
                "source buffer does not match its size".into(),
            ));
        }
        let tw = if target_width == 0 {
            w
        } else {
            (target_width as usize).min(w)
        };
        let th = ((h * tw + w / 2) / w).clamp(1, h);
        let (ri, bi) = match order {
            PixelOrder::Rgba => (0, 2),
            PixelOrder::Bgra => (2, 0),
        };
        let mut rgb = vec![0u8; tw * th * 3];
        for dy in 0..th {
            let y0 = dy * h / th;
            let y1 = ((dy + 1) * h / th).max(y0 + 1).min(h);
            for dx in 0..tw {
                let x0 = dx * w / tw;
                let x1 = ((dx + 1) * w / tw).max(x0 + 1).min(w);
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for y in y0..y1 {
                    let row = &src[y * stride + x0 * 4..y * stride + x1 * 4];
                    for px in row.as_chunks::<4>().0 {
                        r += u32::from(px[ri]);
                        g += u32::from(px[1]);
                        b += u32::from(px[bi]);
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                let o = (dy * tw + dx) * 3;
                rgb[o] = (r / n) as u8;
                rgb[o + 1] = (g / n) as u8;
                rgb[o + 2] = (b / n) as u8;
            }
        }
        Ok(Frame {
            width: tw as u32,
            height: th as u32,
            rgb,
        })
    }
}

/// Encodes a frame as JPEG.
pub fn encode_jpeg(frame: &Frame, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    image::ImageEncoder::write_image(
        enc,
        &frame.rgb,
        frame.width,
        frame.height,
        image::ExtendedColorType::Rgb8,
    )
    .map_err(|e| CaptureError::Encode(e.to_string()))?;
    Ok(out)
}

/// Captures the primary monitor, already scaled to `opts.target_width`.
#[cfg(windows)]
pub fn capture_primary(opts: &CaptureOptions) -> Result<Frame> {
    win::capture_primary(opts)
}

/// Captures the primary monitor. Not supported on this platform.
#[cfg(not(windows))]
pub fn capture_primary(_opts: &CaptureOptions) -> Result<Frame> {
    Err(CaptureError::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic 5120x1440 gradient, BGRA.
    fn synthetic(w: u32, h: u32) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&[(y % 256) as u8, (x % 256) as u8, 200, 255]);
            }
        }
        v
    }

    #[test]
    fn downscale_keeps_aspect_and_colours() {
        let src = synthetic(5120, 1440);
        let f = Frame::from_strided(&src, 5120 * 4, 5120, 1440, PixelOrder::Bgra, 1280).unwrap();
        assert_eq!((f.width, f.height), (1280, 360));
        assert_eq!(f.rgb.len(), 1280 * 360 * 3);
        // BGRA source with b=y, g=x, r=200: red channel is constant.
        assert!(f.rgb.as_chunks::<3>().0.iter().all(|p| p[0] == 200));
    }

    #[test]
    fn never_upscales_and_honours_stride() {
        // 4x2 source with 8 bytes of padding per row.
        let mut src = vec![0u8; 24 * 2];
        for px in src.as_chunks_mut::<4>().0.iter_mut().take(4) {
            px.copy_from_slice(&[10, 20, 30, 255]);
        }
        let f = Frame::from_strided(&src, 24, 4, 2, PixelOrder::Rgba, 1280).unwrap();
        assert_eq!((f.width, f.height), (4, 2));
        assert_eq!(&f.rgb[..3], &[10, 20, 30]);
        assert!(Frame::from_strided(&src[..10], 24, 4, 2, PixelOrder::Rgba, 0).is_err());
    }

    #[test]
    fn jpeg_roundtrips_dimensions() {
        let src = synthetic(640, 200);
        let f = Frame::from_strided(&src, 640 * 4, 640, 200, PixelOrder::Bgra, 320).unwrap();
        let jpg = encode_jpeg(&f, 60).unwrap();
        assert_eq!(&jpg[..2], &[0xff, 0xd8]);
        let img = image::load_from_memory_with_format(&jpg, image::ImageFormat::Jpeg);
        // Decoder is feature-enabled with "jpeg"; dimensions must match.
        let img = img.unwrap();
        assert_eq!((img.width(), img.height()), (320, 100));
    }

    #[cfg(not(windows))]
    #[test]
    fn unsupported_off_windows() {
        assert!(matches!(
            capture_primary(&CaptureOptions::default()),
            Err(CaptureError::Unsupported)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_capture_or_skip() {
        match capture_primary(&CaptureOptions::default()) {
            Ok(f) => {
                assert!(f.width > 0 && f.width <= 1280 && f.height > 0);
                assert_eq!(f.rgb.len(), (f.width * f.height * 3) as usize);
            }
            Err(e @ (CaptureError::NoOutput(_) | CaptureError::Failed(_))) => {
                eprintln!("skipping: no desktop output available ({e})");
            }
            Err(e) => panic!("{e}"),
        }
    }
}
