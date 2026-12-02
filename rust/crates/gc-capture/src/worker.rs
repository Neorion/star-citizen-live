//! The capture worker thread: one capture in flight, off the UI thread.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::store::{SnapshotEntry, SnapshotStore};
use crate::{capture_primary, encode_jpeg, CaptureOptions, Frame, Result};

/// Floor for the automatic interval (the JS used 2 s).
pub const MIN_INTERVAL: Duration = Duration::from_secs(2);

/// Source of frames; [`capture_primary`] in production, a synthetic one in tests.
pub type CaptureFn = Box<dyn FnMut(&CaptureOptions) -> Result<Frame> + Send>;

enum Cmd {
    Snap(Sender<Result<SnapshotEntry>>),
    Interval(Option<Duration>),
    Options(CaptureOptions),
    Stop,
}

/// Runs captures on a worker thread. Dropping it stops the thread.
pub struct Snapshotter {
    tx: Sender<Cmd>,
    store: Arc<SnapshotStore>,
    handle: Option<JoinHandle<()>>,
}

impl Snapshotter {
    /// A snapshotter that captures the primary monitor into `dir`.
    pub fn spawn(dir: impl Into<PathBuf>, max_bytes: u64, opts: CaptureOptions) -> Result<Self> {
        let store = Arc::new(SnapshotStore::open(dir, max_bytes)?);
        Ok(Self::with_capture(store, opts, Box::new(capture_primary)))
    }

    /// Same with an injected frame source.
    pub fn with_capture(
        store: Arc<SnapshotStore>,
        mut opts: CaptureOptions,
        mut capture: CaptureFn,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let st = Arc::clone(&store);
        let handle = std::thread::Builder::new()
            .name("gc-capture".into())
            .spawn(move || {
                let mut interval: Option<Duration> = None;
                let mut run = |opts: &CaptureOptions| -> Result<SnapshotEntry> {
                    let frame = capture(opts)?;
                    let jpeg = encode_jpeg(&frame, opts.jpeg_quality)?;
                    st.add(&jpeg, frame.width, frame.height)
                };
                loop {
                    let cmd = match interval {
                        Some(d) => match rx.recv_timeout(d) {
                            Ok(c) => c,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                let _ = run(&opts); // failures are retried next tick
                                continue;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        },
                        None => match rx.recv() {
                            Ok(c) => c,
                            Err(_) => return,
                        },
                    };
                    match cmd {
                        Cmd::Snap(reply) => {
                            let _ = reply.send(run(&opts));
                        }
                        Cmd::Interval(i) => interval = i.map(|d| d.max(MIN_INTERVAL)),
                        Cmd::Options(o) => opts = o,
                        Cmd::Stop => return,
                    }
                }
            })
            .ok();
        Self { tx, store, handle }
    }

    pub fn store(&self) -> &Arc<SnapshotStore> {
        &self.store
    }

    /// Takes one snapshot now; the result arrives on the returned channel. Requests queue behind
    /// any capture already running, so at most one runs at a time.
    pub fn snap(&self) -> Receiver<Result<SnapshotEntry>> {
        let (rtx, rrx) = mpsc::channel();
        if let Err(mpsc::SendError(Cmd::Snap(r))) = self.tx.send(Cmd::Snap(rtx)) {
            let _ = r.send(Err(crate::CaptureError::Failed(
                "capture worker is not running".into(),
            )));
        }
        rrx
    }

    /// Starts (or with `None` stops) automatic snapshots; clamped to [`MIN_INTERVAL`].
    pub fn set_interval(&self, every: Option<Duration>) {
        let _ = self.tx.send(Cmd::Interval(every));
    }

    pub fn set_options(&self, opts: CaptureOptions) {
        let _ = self.tx.send(Cmd::Options(opts));
    }
}

impl Drop for Snapshotter {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CaptureError, PixelOrder};

    fn fake(opts: &CaptureOptions) -> Result<Frame> {
        let (w, h) = (2000u32, 500u32);
        let src = vec![128u8; (w * h * 4) as usize];
        Frame::from_strided(
            &src,
            (w * 4) as usize,
            w,
            h,
            PixelOrder::Rgba,
            opts.target_width,
        )
    }

    #[test]
    fn snap_writes_downscaled_jpeg_and_index() {
        let dir = std::env::temp_dir().join(format!("gc-capture-worker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(SnapshotStore::open(&dir, 0).unwrap());
        let s = Snapshotter::with_capture(
            Arc::clone(&store),
            CaptureOptions {
                target_width: 500,
                jpeg_quality: 50,
            },
            Box::new(fake),
        );
        let e = s.snap().recv().unwrap().unwrap();
        assert_eq!((e.width, e.height), (500, 125));
        assert_eq!(std::fs::metadata(dir.join(&e.file)).unwrap().len(), e.bytes);
        assert_eq!(store.list(10, None), vec![e]);
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn capture_errors_are_returned() {
        let dir =
            std::env::temp_dir().join(format!("gc-capture-worker-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(SnapshotStore::open(&dir, 0).unwrap());
        let s = Snapshotter::with_capture(
            store,
            CaptureOptions::default(),
            Box::new(|_| Err(CaptureError::Unsupported)),
        );
        assert!(matches!(
            s.snap().recv().unwrap(),
            Err(CaptureError::Unsupported)
        ));
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }
}
