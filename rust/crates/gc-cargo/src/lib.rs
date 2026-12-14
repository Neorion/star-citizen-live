//! Hauling board and suggested cargo route from `Game.log` (Phase 1 of the
//! cargo route planner; ports the fork's `feat/cargo-log-board` and the log
//! side of `feature/cargo-router`).
//!
//! - [`parse`]: the accept, delivery-objective and drop-off lines, read
//!   from the raw line.
//! - [`board`]: missions and parcels, joined by mission and drop-off id,
//!   closed by `mission:end`, one session per game launch.
//! - [`route`]: pickups with their drop-offs ordered by planet (a fixed
//!   circuit; inferred, not shortest).
//! - [`CargoScreen`]: the Cargo tab.
//!
//! Only the live `Game.log` feeds the board (the archive and replays are
//! old launches, not hauls in hand). The board is saved to
//! `data_dir/cargo/board.json` after each change, so a restart mid-run
//! keeps it. Local only: nothing is shared over Fabric or sent anywhere;
//! no handle, player id or path is kept.

pub mod board;
pub mod parse;
pub mod places;
pub mod route;
mod ui;

pub use board::Board;
pub use ui::{CargoScreen, View, PREF_SHIP_SCU, PREF_VIEW};

use gc_core::{LineObserver, ObservedBatch, Observers};
use gc_screen::Registry;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// The observer's name.
pub const OBSERVER: &str = "cargo";
/// Folder under the app's data folder.
pub const FOLDER: &str = "cargo";
/// The saved board.
pub const FILE_NAME: &str = "board.json";
/// Tab order: after Mining (55), the other hauling-and-trade tool.
pub const CARGO_TAB_ORDER: i32 = 57;

type Repaint = Box<dyn Fn() + Send + Sync>;

struct State {
    board: Board,
    position: Option<route::Position>,
    file: Option<PathBuf>,
    version: u64,
    error: Option<String>,
    repaint: Option<Repaint>,
}

impl State {
    fn changed(&mut self) {
        self.version += 1;
        if let Some(file) = &self.file {
            self.error = save(file, &self.board).err().map(|e| e.to_string());
        }
        if let Some(f) = &self.repaint {
            f();
        }
    }
}

/// The shared board behind the observer and the screen. Cheap to clone.
#[derive(Clone)]
pub struct CargoHandle {
    inner: Arc<Mutex<State>>,
}

impl std::fmt::Debug for CargoHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CargoHandle")
    }
}

fn load(file: &Path) -> (Board, Option<String>) {
    match std::fs::read(file) {
        Ok(bytes) => match serde_json::from_slice::<Board>(&bytes) {
            Ok(b) => (b, None),
            Err(e) => (
                Board::default(),
                Some(format!("board file unreadable, started empty: {e}")),
            ),
        },
        Err(_) => (Board::default(), None),
    }
}

fn save(file: &Path, board: &Board) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec_pretty(board).map_err(std::io::Error::other)?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, file)
}

impl CargoHandle {
    /// Opens (or starts) `dir/board.json`.
    pub fn open(dir: &Path) -> CargoHandle {
        let file = dir.join(FILE_NAME);
        let (board, error) = load(&file);
        Self::with(board, Some(file), error)
    }

    /// A board kept in memory only (tests).
    pub fn in_memory() -> CargoHandle {
        Self::with(Board::default(), None, None)
    }

    fn with(mut board: Board, file: Option<PathBuf>, error: Option<String>) -> CargoHandle {
        board.version = board::BOARD_VERSION;
        CargoHandle {
            inner: Arc::new(Mutex::new(State {
                board,
                position: None,
                file,
                version: 0,
                error,
                repaint: None,
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn observer(&self) -> CargoObserver {
        CargoObserver { h: self.clone() }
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
    pub fn board(&self) -> Board {
        self.lock().board.clone()
    }

    /// Where the player is, from a live source (none yet: see
    /// [`route::Position`]).
    pub fn position(&self) -> Option<route::Position> {
        self.lock().position.clone()
    }

    /// Sets or clears the live position (the future telemetry reader, and
    /// tests). Repaints when it changes; never saved.
    pub fn set_position(&self, p: Option<route::Position>) {
        let mut st = self.lock();
        if st.position != p {
            st.position = p;
            st.version += 1;
            if let Some(f) = &st.repaint {
                f();
            }
        }
    }

    /// The last storage problem, if any.
    pub fn last_error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// Applies lines as if read from the live log (tests and tools).
    pub fn apply_lines(&self, lines: &[gc_model::ParsedLine]) -> bool {
        let mut st = self.lock();
        let mut changed = false;
        for l in lines {
            changed |= st.board.apply(l);
        }
        if changed {
            st.changed();
        }
        changed
    }

    pub fn clear_carried_over(&self) -> usize {
        self.edit(Board::clear_carried_over)
    }

    pub fn clear_finished(&self) -> usize {
        self.edit(Board::clear_finished)
    }

    fn edit(&self, f: impl FnOnce(&mut Board) -> usize) -> usize {
        let mut st = self.lock();
        let n = f(&mut st.board);
        if n > 0 {
            st.changed();
        }
        n
    }
}

/// The `cargo` line observer: live `Game.log` lines only.
pub struct CargoObserver {
    h: CargoHandle,
}

impl LineObserver for CargoObserver {
    fn name(&self) -> &str {
        OBSERVER
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        if b.live && !b.replay {
            self.h.apply_lines(b.lines);
        }
    }
}

/// Opens the board under `data_dir/cargo`, adds the `cargo` observer and
/// the Cargo tab.
pub fn install(data_dir: &Path, observers: &mut Observers, r: &mut Registry) -> CargoHandle {
    let h = CargoHandle::open(&data_dir.join(FOLDER));
    observers.add(h.observer());
    r.tab(CARGO_TAB_ORDER, CargoScreen::new(h.clone()));
    h
}

#[cfg(test)]
mod tests;
