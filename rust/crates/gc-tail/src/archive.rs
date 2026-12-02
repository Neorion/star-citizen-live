//! Streaming reads of closed log files with durable byte cursors.

use crate::ident::{canonical_key, stat, Stat};
use crate::line::{LineSplitter, SplitLine};
use gc_model::{FileCursor, LogRole, RawLine};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Fixed read buffer size. Memory does not grow with file size.
pub const READ_BUF_BYTES: usize = 64 * 1024;

const MTIME_TOLERANCE_MS: f64 = 0.5;

static ARCHIVE_OPENS: AtomicU64 = AtomicU64::new(0);
static ARCHIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_OPENS: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);

/// Process-wide totals of what every [`ArchiveReader`] opened and read since
/// the process started, split by role: `archive` is any reader whose role is
/// not [`LogRole::Live`] (backups and imported files), `live` the live log
/// (start-up seed and store catch-up). Used by the performance harness to
/// prove a second launch reads no archive file; relaxed counters, one add
/// per 64 KiB read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadStats {
    pub archive_opens: u64,
    pub archive_bytes: u64,
    pub live_opens: u64,
    pub live_bytes: u64,
}

/// The current [`ReadStats`].
pub fn read_stats() -> ReadStats {
    ReadStats {
        archive_opens: ARCHIVE_OPENS.load(Ordering::Relaxed),
        archive_bytes: ARCHIVE_BYTES.load(Ordering::Relaxed),
        live_opens: LIVE_OPENS.load(Ordering::Relaxed),
        live_bytes: LIVE_BYTES.load(Ordering::Relaxed),
    }
}

/// Iterator of complete lines from a start offset. Each [`RawLine`] carries
/// `end_offset`; commit it (or [`ArchiveReader::cursor`]) with the rows built
/// from the lines read so far.
pub struct ArchiveReader {
    file: File,
    key: String,
    role: LogRole,
    splitter: LineSplitter,
    buf: Box<[u8]>,
    pending: VecDeque<RawLine>,
    scratch: Vec<SplitLine>,
    line_numbers: bool,
    include_tail: bool,
    done: bool,
    failed: bool,
    snapshot: Stat,
}

impl ArchiveReader {
    /// Read `path` from byte `start` (use 0 for the whole file). `start` must
    /// be a line boundary taken from a previous `end_offset`.
    pub fn open(path: &Path, role: LogRole, start: u64) -> io::Result<Self> {
        let mut file = File::open(path)?;
        // Snapshot before reading: bytes appended during the read are
        // re-read next time.
        let md = file.metadata()?;
        let snapshot = Stat {
            size: md.len(),
            mtime_ms: crate::ident::mtime_ms(&md),
            id: stat(path).ok().and_then(|s| s.id),
        };
        let start = start.min(snapshot.size);
        if role == LogRole::Live {
            LIVE_OPENS.fetch_add(1, Ordering::Relaxed);
        } else {
            ARCHIVE_OPENS.fetch_add(1, Ordering::Relaxed);
        }
        if start > 0 {
            file.seek(SeekFrom::Start(start))?;
        }
        Ok(Self {
            file,
            key: canonical_key(path),
            role,
            splitter: LineSplitter::new(start),
            buf: vec![0u8; READ_BUF_BYTES].into_boxed_slice(),
            pending: VecDeque::new(),
            scratch: Vec::new(),
            line_numbers: start == 0,
            include_tail: false,
            done: false,
            failed: false,
            snapshot,
        })
    }

    /// Resume from a stored cursor using the JS `ingestFile` rules: no cursor
    /// or a smaller file starts at 0; unchanged size and mtime return
    /// `Ok(None)` (nothing to do); otherwise resume at `cursor.offset`.
    pub fn from_cursor(
        path: &Path,
        role: LogRole,
        cursor: Option<&FileCursor>,
    ) -> io::Result<Option<Self>> {
        let st = stat(path)?;
        let start = match cursor {
            None => 0,
            Some(c) if st.size < c.size || c.offset > st.size => 0,
            Some(c)
                if st.size == c.size && (st.mtime_ms - c.mtime_ms).abs() < MTIME_TOLERANCE_MS =>
            {
                return Ok(None)
            }
            Some(c) => c.offset,
        };
        Self::open(path, role, start).map(Some)
    }

    /// Also emit an unterminated last line at EOF (default: hold it back,
    /// like the live tail, so the cursor never includes half a line).
    pub fn include_unterminated_tail(mut self, yes: bool) -> Self {
        self.include_tail = yes;
        self
    }

    /// Cursor for the progress so far. Once the iterator is exhausted it
    /// records the size/mtime snapshot taken before reading; before that it
    /// reports a size equal to the offset and an impossible mtime, which
    /// forces `from_cursor` to resume rather than skip.
    pub fn cursor(&self) -> FileCursor {
        let offset = self.splitter.consumed_offset();
        let (size, mtime_ms) = if self.done && !self.failed {
            (self.snapshot.size, self.snapshot.mtime_ms)
        } else {
            (offset, -1.0)
        };
        FileCursor {
            path: self.key.clone(),
            offset,
            size,
            mtime_ms,
        }
    }

    /// Fixed read buffer capacity in bytes.
    pub fn buffer_capacity(&self) -> usize {
        self.buf.len()
    }

    /// High-water mark of the line-assembly buffer, for memory tests.
    pub fn max_partial_capacity(&self) -> usize {
        self.splitter.max_partial_capacity()
    }

    fn convert(&self, l: SplitLine) -> RawLine {
        RawLine {
            path: self.key.clone(),
            role: self.role,
            line_no: self.line_numbers.then_some(l.line_no),
            end_offset: l.end_offset,
            text: l.text,
        }
    }

    fn fill(&mut self) -> io::Result<()> {
        let n = loop {
            match self.file.read(&mut self.buf) {
                Ok(n) => break n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        };
        self.scratch.clear();
        if self.role == LogRole::Live {
            LIVE_BYTES.fetch_add(n as u64, Ordering::Relaxed);
        } else {
            ARCHIVE_BYTES.fetch_add(n as u64, Ordering::Relaxed);
        }
        if n == 0 {
            self.done = true;
            if self.include_tail {
                if let Some(l) = self.splitter.take_partial() {
                    self.scratch.push(l);
                }
            }
        } else {
            self.splitter.push(&self.buf[..n], &mut self.scratch);
        }
        let lines = std::mem::take(&mut self.scratch);
        for l in lines {
            let raw = self.convert(l);
            self.pending.push_back(raw);
        }
        Ok(())
    }
}

impl Iterator for ArchiveReader {
    type Item = io::Result<RawLine>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(l) = self.pending.pop_front() {
                return Some(Ok(l));
            }
            if self.done || self.failed {
                return None;
            }
            if let Err(e) = self.fill() {
                self.failed = true;
                return Some(Err(e));
            }
        }
    }
}
