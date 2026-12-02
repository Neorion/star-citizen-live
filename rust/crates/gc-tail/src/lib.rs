//! Follows the live Game.log with file-system events, and finds archived logs
//! without scanning every drive.
//!
//! * [`locate`]: find the Game.log from a configured path or known install roots.
//! * [`discover_corpus`]: lazily enumerate every archived log.
//! * [`ArchiveReader`]: stream a closed log from a byte offset, bounded memory.
//! * [`Tail`]: follow the live log, holding back a partial last line.
//!
//! gc-tail persists nothing; the store saves a [`gc_model::FileCursor`]
//! together with the rows built from the lines.

mod archive;
mod corpus;
mod ident;
mod line;
mod locate;
mod tail;

pub use archive::{read_stats, ArchiveReader, ReadStats, READ_BUF_BYTES};
pub use corpus::{discover_corpus, sort_oldest_first, CorpusFile, CorpusIter, CorpusOptions};
pub use ident::{canonical_key, stat, FileId, Stat};
pub use line::{LineSplitter, SplitLine, MAX_LINE_BYTES};
pub use locate::{
    channel_from_path, default_log_file, discover_game_logs, install_bases, locate,
    logbackups_beside, GameLogRow, LocateOptions, LogSource, LogTarget, KNOWN_CHANNELS,
};
pub use tail::{Tail, TailEvent, TailOptions, TailStart, DEFAULT_POLL};

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/tail.md";
