//! Every contract of this game launch, of every family, from `Game.log`
//! (Neo's ask of 2026-12-17: "shubin and cleanair contracts can go onto
//! the general contracts").
//!
//! - [`board`]: contracts and their objectives, closed by the end line,
//!   one session per game launch.
//! - [`ContractsScreen`]: the tab, two sections (Active and Done this
//!   session), compact cards that open to their objectives, a family
//!   filter. Hauling contracts the Cargo board also lists carry an "On
//!   the Cargo board" tag; their cargo detail stays on the Cargo tab.
//!
//! The board is saved to `data_dir/contracts/board.json` after each
//! change, so a restart mid-run keeps it; a file that cannot be read is
//! kept as `board.json.bad`. It has its own line observer (`contracts`)
//! on the same feed as the Cargo board. Local only: nothing is shared or
//! sent anywhere; no handle, player id or path is kept. Payout and
//! reputation earned are not in the game log, so they are not shown.
//!
//! Resync (`Action::Replay("contracts")`), Clear carried over, Clear
//! finished and the quiet-log warning work as on the Cargo board.

pub mod board;
mod ui;

pub use board::{Contract, ContractBoard, End, ObjState, Objective};
pub use ui::{ContractsScreen, PREF_DENSITY, PREF_FILTER};

use crate::board::{Manual, OldestOpen, Source};
use crate::{Health, RESYNC_MARGIN};
use gc_core::{LineObserver, ObservedBatch};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

/// The observer's name.
pub const OBSERVER: &str = "contracts";
/// Folder under the app's data folder.
pub const FOLDER: &str = "contracts";
/// The saved board.
pub const FILE_NAME: &str = "board.json";
/// Tab order: just after Cargo (57).
pub const CONTRACTS_TAB_ORDER: i32 = 58;
/// Hand edits that can be undone.
const UNDO_DEPTH: usize = 20;

/// One hand edit, kept so it can be undone.
#[derive(Debug, Clone)]
enum Edit {
    Mark { id: String, prev: Option<Manual> },
    Removed { was: Box<Contract> },
    Restored { id: String },
    Cleared { contracts: Vec<Contract> },
}

impl Edit {
    fn label(&self) -> &'static str {
        match self {
            Edit::Mark { .. } => "mark",
            Edit::Removed { .. } => "remove",
            Edit::Restored { .. } => "restore",
            Edit::Cleared { .. } => "clear",
        }
    }
}

type Repaint = Box<dyn Fn() + Send + Sync>;

struct State {
    board: ContractBoard,
    file: Option<PathBuf>,
    version: u64,
    /// The last save failed (cleared by the next good save).
    error: Option<String>,
    /// Said once at open: the saved file could not be read.
    load_note: Option<String>,
    undo: Vec<Edit>,
    started: Instant,
    last_live: Option<Instant>,
    resyncing: bool,
    resync_files: Option<(usize, usize)>,
    /// The next Resync reads every log file (cleared when it ends).
    full_resync: bool,
    repaint: Option<Repaint>,
}

impl State {
    fn changed(&mut self) {
        self.version += 1;
        if let Some(file) = &self.file {
            self.error = crate::save(file, &self.board).err().map(|e| {
                format!("could not save the contracts board ({e}); it is kept in memory and saved again on the next change")
            });
        }
        self.wake();
    }

    fn wake(&self) {
        if let Some(f) = &self.repaint {
            f();
        }
    }

    fn push(&mut self, e: Edit) {
        self.undo.push(e);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
    }
}

/// The shared contracts board behind the observer and the screen. Cheap
/// to clone.
#[derive(Clone)]
pub struct ContractsHandle {
    inner: Arc<Mutex<State>>,
}

impl std::fmt::Debug for ContractsHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ContractsHandle")
    }
}

fn load(file: &Path) -> (ContractBoard, Option<String>) {
    match std::fs::read(file) {
        Ok(bytes) => match serde_json::from_slice::<ContractBoard>(&bytes) {
            Ok(b) => (b, None),
            Err(e) => {
                let bad = file.with_extension("json.bad");
                let kept = std::fs::rename(file, &bad).is_ok();
                let note = if kept {
                    format!("The saved contracts board was unreadable ({e}); it is kept as board.json.bad and a new board started.")
                } else {
                    format!("The saved contracts board was unreadable ({e}); a new board started.")
                };
                (ContractBoard::default(), Some(note))
            }
        },
        Err(_) => (ContractBoard::default(), None),
    }
}

impl ContractsHandle {
    /// Opens (or starts) `dir/board.json`.
    pub fn open(dir: &Path) -> ContractsHandle {
        let file = dir.join(FILE_NAME);
        let (board, note) = load(&file);
        Self::with(board, Some(file), note)
    }

    /// A board kept in memory only (tests).
    pub fn in_memory() -> ContractsHandle {
        Self::with(ContractBoard::default(), None, None)
    }

    fn with(mut board: ContractBoard, file: Option<PathBuf>, note: Option<String>) -> Self {
        board.version = board::BOARD_VERSION;
        ContractsHandle {
            inner: Arc::new(Mutex::new(State {
                board,
                file,
                version: 0,
                error: None,
                load_note: note,
                undo: Vec::new(),
                started: Instant::now(),
                last_live: None,
                resyncing: false,
                resync_files: None,
                full_resync: false,
                repaint: None,
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn observer(&self) -> ContractsObserver {
        ContractsObserver { h: self.clone() }
    }

    /// Bumped on every change.
    pub fn version(&self) -> u64 {
        self.lock().version
    }

    /// Called after each change (set once by the screen).
    pub fn set_repaint(&self, f: impl Fn() + Send + Sync + 'static) {
        self.lock().repaint = Some(Box::new(f));
    }

    /// A copy of the board.
    pub fn board(&self) -> ContractBoard {
        self.lock().board.clone()
    }

    /// The storage problem to show, if any: a failed save, else the note
    /// from opening an unreadable file.
    pub fn last_error(&self) -> Option<String> {
        let st = self.lock();
        st.error.clone().or_else(|| st.load_note.clone())
    }

    /// Applies lines as if read from the live log (tests and tools).
    pub fn apply_lines(&self, lines: &[gc_model::ParsedLine]) -> bool {
        self.apply_from(lines, Source::Live, Instant::now())
    }

    /// Applies lines from `src`; `now` is when they arrived.
    pub fn apply_from(&self, lines: &[gc_model::ParsedLine], src: Source, now: Instant) -> bool {
        let mut st = self.lock();
        if src == Source::Live {
            st.last_live = Some(now);
        }
        let mut changed = false;
        for l in lines {
            changed |= st.board.apply_from(l, src);
        }
        if changed {
            st.changed();
        }
        changed
    }

    /// How well the board keeps up, at `now`.
    pub fn health(&self, now: Instant) -> Health {
        let st = self.lock();
        Health {
            open: st
                .board
                .contracts
                .values()
                .filter(|c| c.outcome().is_none())
                .count(),
            quiet: now.saturating_duration_since(st.last_live.unwrap_or(st.started)),
            heard_live: st.last_live.is_some(),
            resyncing: st.resyncing,
            resync_files: st.resync_files.filter(|_| st.resyncing),
        }
    }

    /// Makes the next Resync read every saved log.
    pub fn full_resync_next(&self) {
        self.lock().full_resync = true;
    }

    /// Clears contracts not seen in this game launch; returns how many.
    /// One the game names again comes back.
    pub fn clear_carried_over(&self) -> usize {
        self.take(ContractBoard::clear_carried_over)
    }

    /// Clears finished contracts; returns how many.
    pub fn clear_finished(&self) -> usize {
        self.take(ContractBoard::clear_finished)
    }

    fn take(&self, f: impl FnOnce(&mut ContractBoard) -> Vec<Contract>) -> usize {
        let mut st = self.lock();
        let contracts = f(&mut st.board);
        let n = contracts.len();
        if n > 0 {
            st.push(Edit::Cleared { contracts });
            st.changed();
        }
        n
    }

    /// Marks a contract done or abandoned by hand (`None` clears the mark).
    pub fn mark(&self, id: &str, how: Option<Manual>) -> bool {
        let mut st = self.lock();
        let Some(c) = st.board.contracts.get_mut(id) else {
            return false;
        };
        if c.manual == how {
            return false;
        }
        let prev = std::mem::replace(&mut c.manual, how);
        st.push(Edit::Mark {
            id: id.to_string(),
            prev,
        });
        st.changed();
        true
    }

    /// Removes a contract; later log lines for it are ignored until it is
    /// restored.
    pub fn remove(&self, id: &str) -> bool {
        let mut st = self.lock();
        let Some(c) = st.board.contracts.remove(id) else {
            return false;
        };
        st.board.removed.insert(id.to_string(), c.clone());
        st.push(Edit::Removed { was: Box::new(c) });
        st.changed();
        true
    }

    /// Puts a removed contract back.
    pub fn restore(&self, id: &str) -> bool {
        let mut st = self.lock();
        let Some(c) = st.board.removed.remove(id) else {
            return false;
        };
        st.board.contracts.insert(id.to_string(), c);
        st.push(Edit::Restored { id: id.to_string() });
        st.changed();
        true
    }

    /// What Undo would undo ("mark", "remove", "restore"), if anything.
    pub fn undo_label(&self) -> Option<&'static str> {
        self.lock().undo.last().map(Edit::label)
    }

    /// Undoes the last hand edit; returns what it undid.
    pub fn undo(&self) -> Option<&'static str> {
        let mut st = self.lock();
        let e = st.undo.pop()?;
        let label = e.label();
        let b = &mut st.board;
        match e {
            Edit::Mark { id, prev } => {
                if let Some(c) = b.contracts.get_mut(&id) {
                    c.manual = prev;
                }
            }
            Edit::Removed { was } => {
                b.removed.remove(&was.mission_id);
                // Lines read since then win over the old copy.
                b.contracts.entry(was.mission_id.clone()).or_insert(*was);
            }
            Edit::Restored { id } => {
                if let Some(c) = b.contracts.remove(&id) {
                    b.removed.insert(id, c);
                }
            }
            Edit::Cleared { contracts } => {
                for c in contracts {
                    b.contracts.entry(c.mission_id.clone()).or_insert(c);
                }
            }
        }
        st.changed();
        Some(label)
    }
}

/// The `contracts` line observer. Live lines add and update; old logs and
/// replays only update contracts already on the board.
pub struct ContractsObserver {
    h: ContractsHandle,
}

impl LineObserver for ContractsObserver {
    fn name(&self) -> &str {
        OBSERVER
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        let src = if b.live && !b.replay {
            Source::Live
        } else {
            Source::Archive
        };
        self.h.apply_from(b.lines, src, Instant::now());
    }

    fn on_replay_start(&mut self) {
        let mut st = self.h.lock();
        st.resyncing = true;
        st.resync_files = None;
        st.version += 1;
        st.wake();
    }

    fn on_replay_end(&mut self) {
        let mut st = self.h.lock();
        st.resyncing = false;
        st.resync_files = None;
        st.full_resync = false;
        st.version += 1;
        st.wake();
    }

    /// As on the Cargo board: old lines only update contracts already
    /// listed, so logs older than the oldest open one are skipped.
    fn replay_since_ms(&self) -> Option<f64> {
        let st = self.h.lock();
        if st.full_resync {
            return None;
        }
        match st.board.oldest_open() {
            OldestOpen::At(t) => Some(t - RESYNC_MARGIN.as_secs_f64() * 1000.0),
            OldestOpen::NoneOpen => Some(f64::MAX),
            OldestOpen::Unknown => None,
        }
    }

    /// Objectives only move forward, so file order does not matter.
    fn replay_live_first(&self) -> bool {
        true
    }

    fn on_replay_progress(&mut self, done: usize, total: usize) {
        let mut st = self.h.lock();
        st.resync_files = Some((done, total));
        st.version += 1;
        st.wake();
    }
}

#[cfg(test)]
mod tests;
