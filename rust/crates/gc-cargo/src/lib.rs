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
//! - [`location`]: the same contracts grouped by place (what to pick up
//!   and drop where), places told apart by marker position.
//! - [`known`]: place names learned from the player's own logs, saved in
//!   `data_dir/cargo/places.json`.
//! - [`shot`] and [`reader`]: amounts and place names read from
//!   screenshots of the contract screen in a folder the player chose, on
//!   this PC, for contracts already on the board. A picture of the
//!   contract's panel is kept in `data_dir/cargo/shots`.
//! - [`CargoScreen`]: the Cargo tab.
//! - [`contracts`]: every contract of every family, on its own tab just
//!   after Cargo, with its own observer and saved board.
//!
//! The live `Game.log` adds contracts; old logs and a Resync
//! (`Action::Replay("cargo")`) only update contracts already on the board
//! (see [`board`]). The board is saved to `data_dir/cargo/board.json`
//! after each change, so a restart mid-run keeps it; a file that cannot be
//! read is kept as `board.json.bad`, and a failed save is retried on the
//! next change. [`CargoHandle::health`] says when the live log has gone
//! quiet. Local only: nothing is shared over Fabric or sent anywhere; no
//! handle, player id or path is kept.

pub mod board;
mod card;
pub mod contracts;
pub mod known;
pub mod layouts;
pub mod legs;
pub mod loadplan;
pub mod location;
pub mod parse;
pub mod places;
pub mod reader;
pub mod route;
pub mod ships;
pub mod shot;
pub mod strip;
mod ui;

pub use board::{Board, Manual, Mission, Source};
pub use known::PlaceBook;
pub use ui::{
    CargoScreen, View, PREF_DENSITY, PREF_SHIP_SCU, PREF_SHOT_FOLDER, PREF_SHOT_WATCH, PREF_VIEW,
};

use gc_core::{LineObserver, ObservedBatch, Observers};
use gc_screen::Registry;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The observer's name.
pub const OBSERVER: &str = "cargo";
/// Folder under the app's data folder.
pub const FOLDER: &str = "cargo";
/// The saved board.
pub const FILE_NAME: &str = "board.json";
/// Folder beside the saved board for the pictures of contract panels cut
/// from screenshots, one `<contract id>.jpg` per contract filled in.
pub const SHOTS_FOLDER: &str = "shots";
/// Tab order: after Mining (55), the other hauling-and-trade tool.
pub const CARGO_TAB_ORDER: i32 = 57;
/// Open contracts and no live log line for this long: say so.
pub const QUIET_LOG: Duration = Duration::from_secs(10 * 60);

/// How far before the oldest open contract a Resync still reads old logs.
/// A saved log's file date can be earlier than its last line: 8 of 648 on
/// Neo's PC, by up to 14.8 hours (measured 2026-12-16), so two days.
pub const RESYNC_MARGIN: Duration = Duration::from_secs(48 * 60 * 60);
/// An open contract with no line for this many minutes (log time) gets a
/// "check in game" tag.
pub const QUIET_CARD_MINUTES: i64 = 30;
/// Hand edits that can be undone.
const UNDO_DEPTH: usize = 20;

/// One hand edit, kept so it can be undone.
#[derive(Debug, Clone)]
enum Edit {
    Mark {
        id: String,
        prev: Option<Manual>,
    },
    Parcels {
        keys: Vec<(String, String)>,
    },
    Took {
        missions: Vec<Mission>,
        removed: bool,
    },
    Restored {
        id: String,
    },
    Scu {
        id: String,
        key: String,
        prev: Option<u32>,
        prev_shot: bool,
        /// Set by "Use screenshot amount", not typed.
        by_shot: bool,
    },
    /// A contract filled from a screenshot: the contract and the place
    /// table as they were.
    Shot {
        was: Box<Mission>,
        book: Box<known::PlaceBook>,
    },
    Named {
        pos: parse::Pos,
        was: Option<known::Known>,
    },
}

impl Edit {
    fn label(&self) -> &'static str {
        match self {
            Edit::Mark { .. } => "mark",
            Edit::Parcels { .. } => "mark delivered",
            Edit::Took { removed: true, .. } => "remove",
            Edit::Took { removed: false, .. } => "clear",
            Edit::Restored { .. } => "restore",
            Edit::Scu { by_shot: true, .. } => "screenshot amount",
            Edit::Scu { .. } => "typed SCU",
            Edit::Shot { .. } => "screenshot fill",
            Edit::Named { .. } => "place name",
        }
    }
}

/// The ship the cargo goes in this game launch.
#[derive(Debug, Clone, PartialEq)]
pub struct ShipNow {
    pub model: String,
    pub name: String,
    pub from: ships::ShipFrom,
    /// Log time of the line that named it (none for a crew pick).
    pub at: Option<String>,
    /// Its cargo data and where that came from.
    pub spec: Option<(ships::Spec, ships::DataFrom)>,
    /// Its grids in place, and where the layout came from.
    pub layout: Option<(layouts::Layout, layouts::LayoutFrom)>,
    /// The hold size the player set for this ship, if any (wins over `spec`).
    pub my_hold: Option<u32>,
}

/// How well the board is keeping up with the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    /// Contracts not finished.
    pub open: usize,
    /// Time since the last live log line (or since the app started, if none).
    pub quiet: Duration,
    /// True once any live line arrived this run.
    pub heard_live: bool,
    /// A Resync is running.
    pub resyncing: bool,
    /// Log files read and to read in the running Resync, once known.
    pub resync_files: Option<(usize, usize)>,
}

impl Health {
    /// Open contracts and a silent live log.
    pub fn log_quiet(&self) -> bool {
        self.open > 0 && !self.resyncing && self.quiet >= QUIET_LOG
    }
}

type Repaint = Box<dyn Fn() + Send + Sync>;

struct State {
    board: Board,
    /// Place names learned on this PC, and labels for unnamed places.
    book: known::PlaceBook,
    book_file: Option<PathBuf>,
    learner: known::Learner,
    /// Screenshots already dealt with.
    seen: reader::Seen,
    seen_file: Option<PathBuf>,
    position: Option<route::Position>,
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
    /// Ship data, the ship last flown and the crew pick
    /// ([`ships::FILE_NAME`]).
    ships: ships::ShipFile,
    ships_file: Option<PathBuf>,
    /// Ship models fetched online during this run.
    fresh: Vec<String>,
    /// Layouts corrected by the player ([`layouts::FILE_NAME`]).
    fixes: layouts::Corrections,
    fixes_file: Option<PathBuf>,
    /// The folder the board is saved in (none in memory).
    dir: Option<PathBuf>,
}

impl State {
    fn changed(&mut self) {
        self.version += 1;
        // A place on the board with no name gets its "Unnamed stop" label.
        let mut book_changed = self.label_unnamed();
        // A kept screenshot stop is placed once it can be told apart.
        for m in self.board.missions.values_mut() {
            book_changed |= shot::settle(m, &mut self.book);
        }
        if book_changed {
            self.save_book();
        }
        if let Some(file) = &self.file {
            self.error = save(file, &self.board)
                .err()
                .map(|e| format!("could not save the cargo board ({e}); it is kept in memory and saved again on the next change"));
        }
        self.wake();
    }

    fn label_unnamed(&mut self) -> bool {
        let mut changed = false;
        for m in self
            .board
            .missions
            .values()
            .filter(|m| m.outcome().is_none())
        {
            let stops = m.parcels.values().filter_map(|p| p.pos);
            for pos in stops.chain(m.pickup_pos.values().copied()) {
                changed |= self.book.tag(pos);
            }
        }
        changed
    }

    /// Saves the learned places. A failure is not shown: the table is
    /// rebuilt from the logs, and the next change saves it again.
    fn save_book(&mut self) {
        if let Some(file) = &self.book_file {
            let _ = save(file, &self.book);
        }
    }

    fn save_ships(&mut self) {
        if let Some(f) = &self.ships_file {
            if let Err(e) = save(f, &self.ships) {
                self.error = Some(format!("could not save the ship data ({e})"));
            }
        }
    }

    fn save_fixes(&mut self) {
        if let Some(f) = &self.fixes_file {
            if let Err(e) = save(f, &self.fixes) {
                self.error = Some(format!("could not save the ship layout ({e})"));
            }
        }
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
            Err(e) => {
                let bad = file.with_extension("json.bad");
                let kept = std::fs::rename(file, &bad).is_ok();
                let note = if kept {
                    format!("The saved cargo board was unreadable ({e}); it is kept as board.json.bad and a new board started.")
                } else {
                    format!("The saved cargo board was unreadable ({e}); a new board started.")
                };
                (Board::default(), Some(note))
            }
        },
        Err(_) => (Board::default(), None),
    }
}

/// A saved file, or the default when it is missing or cannot be read.
fn read_json<T: serde::de::DeserializeOwned + Default>(file: &Path) -> T {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save<T: serde::Serialize>(file: &Path, board: &T) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec_pretty(board).map_err(std::io::Error::other)?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, file)
}

/// The picture's file name for contract `id`, when the id is safe to use
/// as one (ids are GUIDs: letters, digits and dashes).
fn picture_name(id: &str) -> Option<String> {
    let safe = !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    safe.then(|| format!("{id}.jpg"))
}

/// Deletes the pictures in `dir` (the `shots` folder) that no contract on
/// the board refers to, open, finished or removed. Only `.jpg` files
/// directly in that folder are touched.
fn sweep_pictures(dir: &Path, board: &Board) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let kept: Vec<&str> = board
        .missions
        .values()
        .chain(board.removed.values())
        .filter_map(|m| m.shot_image.as_deref())
        .collect();
    for entry in entries.flatten() {
        let path = entry.path();
        let jpg = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("jpg"));
        let name = entry.file_name();
        let is_file = entry.file_type().is_ok_and(|t| t.is_file());
        if is_file && jpg && !kept.iter().any(|k| name.to_str() == Some(*k)) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

impl CargoHandle {
    /// Opens (or starts) `dir/board.json`.
    pub fn open(dir: &Path) -> CargoHandle {
        let file = dir.join(FILE_NAME);
        let (board, error) = load(&file);
        // Pictures no contract refers to any more go. Not when the board
        // could not be read: its pictures stay with `board.json.bad`.
        if error.is_none() {
            sweep_pictures(&dir.join(SHOTS_FOLDER), &board);
        }
        let book_file = dir.join(known::FILE_NAME);
        // An unreadable table is started again: the logs rebuild it.
        let book = std::fs::read(&book_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let h = Self::with(board, Some(file), error, book, Some(book_file));
        let seen_file = dir.join(reader::SEEN_FILE);
        {
            let mut st = h.lock();
            st.seen = std::fs::read(&seen_file)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            st.seen_file = Some(seen_file);
            let ships_file = dir.join(ships::FILE_NAME);
            st.ships = read_json(&ships_file);
            st.ships_file = Some(ships_file);
            let fixes_file = dir.join(layouts::FILE_NAME);
            st.fixes = read_json(&fixes_file);
            st.fixes_file = Some(fixes_file);
            st.dir = Some(dir.to_path_buf());
        }
        h
    }

    /// A board kept in memory only (tests).
    pub fn in_memory() -> CargoHandle {
        Self::with(
            Board::default(),
            None,
            None,
            known::PlaceBook::default(),
            None,
        )
    }

    fn with(
        mut board: Board,
        file: Option<PathBuf>,
        error: Option<String>,
        mut book: known::PlaceBook,
        book_file: Option<PathBuf>,
    ) -> CargoHandle {
        board.version = board::BOARD_VERSION;
        book.version = known::BOOK_VERSION;
        CargoHandle {
            inner: Arc::new(Mutex::new(State {
                board,
                book,
                book_file,
                learner: known::Learner::default(),
                seen: reader::Seen::default(),
                seen_file: None,
                position: None,
                file,
                version: 0,
                error: None,
                load_note: error,
                undo: Vec::new(),
                started: Instant::now(),
                last_live: None,
                resyncing: false,
                resync_files: None,
                full_resync: false,
                repaint: None,
                ships: ships::ShipFile::default(),
                ships_file: None,
                fresh: Vec::new(),
                fixes: layouts::Corrections::new(),
                fixes_file: None,
                dir: None,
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

    /// True when contract `id` is on the hauling board (not removed).
    pub fn has_contract(&self, id: &str) -> bool {
        self.lock().board.missions.contains_key(id)
    }

    /// A copy of the places learned on this PC.
    pub fn places(&self) -> known::PlaceBook {
        self.lock().book.clone()
    }

    /// Where the player is, from the game's telemetry when that is
    /// on (see [`route::Position`]).
    pub fn position(&self) -> Option<route::Position> {
        self.lock().position.clone()
    }

    /// Sets or clears the live position (gc-app, from the telemetry
    /// reader). Repaints when it changes; never saved.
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

    /// The storage problem to show, if any: a failed save, else the note
    /// from opening an unreadable file.
    pub fn last_error(&self) -> Option<String> {
        let st = self.lock();
        st.error.clone().or_else(|| st.load_note.clone())
    }

    /// Hides the note from opening an unreadable file.
    pub fn dismiss_note(&self) {
        let mut st = self.lock();
        if st.load_note.take().is_some() {
            st.version += 1;
            st.wake();
        }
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
        let mut ship_seen = false;
        for l in lines {
            changed |= st.board.apply_from(l, src);
            st.learner.line(l);
            if src == Source::Live {
                if let Some(model) = ships::model_from_line(&l.raw) {
                    let session = st.board.session;
                    *st.ships.seen.entry(model.clone()).or_insert(0) += 1;
                    st.ships.flown = Some(ships::Flown {
                        model,
                        at: l.timestamp.clone(),
                        session,
                    });
                    ship_seen = true;
                }
            }
        }
        if ship_seen {
            st.save_ships();
            if !changed {
                st.version += 1;
                st.wake();
            }
        }
        // Names are learned from every log read, old ones included.
        let mut learned = false;
        for (pos, name, from) in st.learner.flush() {
            learned |= st.book.learn(pos, &name, from);
        }
        if learned {
            st.save_book();
        }
        if changed {
            st.changed();
        } else if learned {
            st.version += 1;
            st.wake();
        }
        changed
    }

    /// How well the board keeps up, at `now`.
    pub fn health(&self, now: Instant) -> Health {
        let st = self.lock();
        let since = st.last_live.unwrap_or(st.started);
        Health {
            open: st
                .board
                .missions
                .values()
                .filter(|m| m.outcome().is_none())
                .count(),
            quiet: now.saturating_duration_since(since),
            heard_live: st.last_live.is_some(),
            resyncing: st.resyncing,
            resync_files: st.resync_files.filter(|_| st.resyncing),
        }
    }

    pub fn clear_carried_over(&self) -> usize {
        self.take(Board::clear_carried_over)
    }

    pub fn clear_finished(&self) -> usize {
        self.take(Board::clear_finished)
    }

    fn take(&self, f: impl FnOnce(&mut Board) -> Vec<Mission>) -> usize {
        let mut st = self.lock();
        let missions = f(&mut st.board);
        let n = missions.len();
        if n > 0 {
            st.push(Edit::Took {
                missions,
                removed: false,
            });
            st.changed();
        }
        n
    }

    /// Marks a contract done or abandoned by hand (`None` clears the mark).
    pub fn mark(&self, id: &str, how: Option<Manual>) -> bool {
        let mut st = self.lock();
        let Some(m) = st.board.missions.get_mut(id) else {
            return false;
        };
        if m.manual == how {
            return false;
        }
        let prev = std::mem::replace(&mut m.manual, how);
        st.push(Edit::Mark {
            id: id.to_string(),
            prev,
        });
        st.changed();
        true
    }

    /// Marks parcels (mission id, drop key) delivered by hand.
    pub fn mark_delivered(&self, keys: &[(String, String)]) -> usize {
        let mut st = self.lock();
        let mut done = Vec::new();
        for (id, key) in keys {
            if let Some(p) = st
                .board
                .missions
                .get_mut(id)
                .and_then(|m| m.parcels.get_mut(key))
            {
                if !p.hand_delivered && !p.done() {
                    p.hand_delivered = true;
                    done.push((id.clone(), key.clone()));
                }
            }
        }
        let n = done.len();
        if n > 0 {
            st.push(Edit::Parcels { keys: done });
            st.changed();
        }
        n
    }

    /// Sets (or with `None` or 0 clears) the amount typed in for a stop
    /// whose amount is not in the log. False when the stop is unknown, the
    /// log already gives its amount, or nothing changes.
    pub fn set_scu(&self, id: &str, key: &str, scu: Option<u32>) -> bool {
        let scu = scu.filter(|s| *s > 0);
        let mut st = self.lock();
        let Some(p) = st
            .board
            .missions
            .get_mut(id)
            .and_then(|m| m.parcels.get_mut(key))
        else {
            return false;
        };
        if p.scu_need > 0 || p.scu_typed == scu {
            return false;
        }
        let prev = std::mem::replace(&mut p.scu_typed, scu);
        let prev_shot = std::mem::replace(&mut p.scu_shot, false);
        st.push(Edit::Scu {
            id: id.to_string(),
            key: key.to_string(),
            prev,
            prev_shot,
            by_shot: false,
        });
        st.changed();
        true
    }

    /// Takes the amount a screenshot showed for a stop in place of the one
    /// typed in, as a screenshot amount (Undo puts the typed one back).
    /// False when the stop has no such amount.
    pub fn use_shot_scu(&self, id: &str, key: &str) -> bool {
        let mut st = self.lock();
        let Some(p) = st
            .board
            .missions
            .get_mut(id)
            .and_then(|m| m.parcels.get_mut(key))
        else {
            return false;
        };
        let Some(n) = p.shot_differs() else {
            return false;
        };
        let prev = p.scu_typed.replace(n);
        let prev_shot = std::mem::replace(&mut p.scu_shot, true);
        st.push(Edit::Scu {
            id: id.to_string(),
            key: key.to_string(),
            prev,
            prev_shot,
            by_shot: true,
        });
        st.changed();
        true
    }

    /// Where a contract screenshot belongs on the board.
    pub fn find_shot(&self, s: &shot::Shot) -> shot::Found {
        let st = self.lock();
        shot::find(&st.board, &st.book, s)
    }

    /// Where several contract screenshots belong on the board, matched
    /// together so each helps to place the others
    /// ([`shot::find_all`]). Same order as `shots`.
    pub fn find_shots(&self, shots: &[shot::Shot]) -> Vec<shot::Found> {
        let st = self.lock();
        shot::find_all(&st.board, &st.book, shots)
    }

    /// Fills the open contract `id` from a screenshot of it: amounts the
    /// log does not give, and place names. False when the screenshot does
    /// not fit that contract or adds nothing.
    ///
    /// When the screenshot's contract panel was found and the board is
    /// saved to disk, a picture of the panel is saved beside it
    /// (`shots/<id>.jpg`) and kept with the contract. A picture that
    /// cannot be made or saved is left out without a word: the fill
    /// stands. Undo takes the picture off the contract again; the file is
    /// cleared away the next time the board is opened.
    pub fn fill_from_shot(&self, id: &str, s: &shot::Shot) -> bool {
        let folder = {
            let mut st = self.lock();
            let st = &mut *st;
            let Some(m) = st.board.missions.get_mut(id) else {
                return false;
            };
            let Some(fit) = shot::fit(m, &st.book, s) else {
                return false;
            };
            let (was, book) = (m.clone(), st.book.clone());
            if !shot::fill(m, &mut st.book, &fit, s) {
                return false;
            }
            m.shot_source = s
                .panel
                .as_ref()
                .map(|p| &p.file)
                .or(s.newest.as_ref())
                .map(|p| p.to_string_lossy().into_owned());
            st.push(Edit::Shot {
                was: Box::new(was),
                book: Box::new(book),
            });
            st.save_book();
            st.changed();
            st.file
                .as_deref()
                .and_then(Path::parent)
                .map(|d| d.join(SHOTS_FOLDER))
        };
        // Reading and cutting a screenshot can take a second: the board
        // is not held meanwhile.
        if let (Some(folder), Some(panel), Some(name)) = (folder, &s.panel, picture_name(id)) {
            let saved = std::fs::create_dir_all(&folder).is_ok()
                && reader::crop_panel(&panel.file, panel.rect, &folder.join(&name)).is_ok();
            if saved {
                let mut st = self.lock();
                if let Some(m) = st.board.missions.get_mut(id) {
                    m.shot_image = Some(name);
                    st.changed();
                }
            }
        }
        true
    }

    /// The picture of contract `id`'s panel, when it has one and the file
    /// is there.
    pub fn shot_image_path(&self, id: &str) -> Option<PathBuf> {
        let st = self.lock();
        let m = st
            .board
            .missions
            .get(id)
            .or_else(|| st.board.removed.get(id))?;
        let name = m.shot_image.as_deref()?;
        // A file name only, never a path out of the folder.
        if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name) {
            return None;
        }
        let path = st.file.as_deref()?.parent()?.join(SHOTS_FOLDER).join(name);
        path.is_file().then_some(path)
    }

    /// The screenshot contract `id` was filled in from, when it was. The
    /// file may have gone since: check before reading it.
    pub fn shot_source(&self, id: &str) -> Option<PathBuf> {
        let st = self.lock();
        let m = st
            .board
            .missions
            .get(id)
            .or_else(|| st.board.removed.get(id))?;
        m.shot_source.as_deref().map(PathBuf::from)
    }

    /// The screenshots already dealt with.
    pub fn seen_shots(&self) -> reader::Seen {
        self.lock().seen.clone()
    }

    /// Remembers screenshots as dealt with.
    pub fn mark_shots_seen(&self, keys: &[String]) {
        let mut st = self.lock();
        if st.seen.add(keys) {
            if let Some(file) = &st.seen_file {
                let _ = save(file, &st.seen);
            }
        }
    }

    /// Log time (ms since 1970) of the oldest open contract's first line.
    pub fn oldest_open_ms(&self) -> Option<f64> {
        let st = self.lock();
        st.board
            .missions
            .values()
            .filter(|m| m.outcome().is_none())
            .filter_map(|m| m.first_seen.as_deref().and_then(board::log_ms))
            .min_by(f64::total_cmp)
    }

    /// Names the place at `pos` by hand; `None` or an empty name takes a
    /// hand name away. False when a delivery line already named it, or
    /// nothing changes.
    pub fn name_place(&self, pos: parse::Pos, name: Option<&str>) -> bool {
        let mut st = self.lock();
        let was = st.book.find(&pos).cloned();
        if !st.book.name_by_hand(pos, name) {
            return false;
        }
        st.push(Edit::Named { pos, was });
        st.save_book();
        st.changed();
        true
    }

    /// Removes a contract; later log lines for it are ignored until it is
    /// restored.
    pub fn remove(&self, id: &str) -> bool {
        let mut st = self.lock();
        let Some(m) = st.board.missions.remove(id) else {
            return false;
        };
        st.board.removed.insert(id.to_string(), m.clone());
        st.push(Edit::Took {
            missions: vec![m],
            removed: true,
        });
        st.changed();
        true
    }

    /// Puts a removed contract back.
    pub fn restore(&self, id: &str) -> bool {
        let mut st = self.lock();
        let Some(m) = st.board.removed.remove(id) else {
            return false;
        };
        st.board.missions.insert(id.to_string(), m);
        st.push(Edit::Restored { id: id.to_string() });
        st.changed();
        true
    }

    /// Makes the next Resync read every log file, not only those since the
    /// oldest open contract.
    /// Ship data, the ship last flown and the crew pick.
    pub fn ships(&self) -> ships::ShipFile {
        self.lock().ships.clone()
    }

    /// The ship in use for this game launch, why, its data and where the
    /// data came from.
    pub fn current_ship(&self) -> Option<ShipNow> {
        let st = self.lock();
        let (model, from) = st.ships.current(st.board.session)?;
        let spec = st.ships.spec(&model, &st.fresh);
        let layout = layouts::for_ship(&model, spec.as_ref().map(|s| &s.0), &st.fixes);
        let at = st
            .ships
            .flown
            .as_ref()
            .filter(|f| f.model == model)
            .and_then(|f| f.at.clone());
        let my_hold = st.ships.holds.get(&model).copied();
        Some(ShipNow {
            name: ships::display_name(&model, spec.as_ref().map(|s| &s.0)),
            model,
            from,
            at,
            my_hold,
            spec,
            layout,
        })
    }

    /// Sets the hold size for `model` (`None` or 0: back to the ship's own).
    pub fn set_hold(&self, model: &str, scu: Option<u32>) {
        let mut st = self.lock();
        match scu.filter(|s| *s > 0) {
            Some(s) => {
                st.ships.holds.insert(model.into(), s);
            }
            None => {
                st.ships.holds.remove(model);
            }
        }
        st.save_ships();
        st.version += 1;
        st.wake();
    }

    /// "I'm crewing a": `Some` picks a ship for this game launch, `None`
    /// goes back to the ship in the log.
    pub fn set_crew(&self, model: Option<&str>) {
        let mut st = self.lock();
        let session = st.board.session;
        st.ships.crew = model.map(|m| ships::Crew {
            model: m.into(),
            session,
        });
        st.save_ships();
        st.version += 1;
        st.wake();
    }

    /// Keeps ship data fetched online.
    pub fn save_spec(&self, spec: ships::Spec) {
        let mut st = self.lock();
        if !st.fresh.contains(&spec.model) {
            st.fresh.push(spec.model.clone());
        }
        st.ships.specs.insert(spec.model.clone(), spec);
        st.save_ships();
        st.version += 1;
        st.wake();
    }

    /// Saves the player's layout for `model` (`None`: back to ours).
    pub fn set_layout(&self, model: &str, layout: Option<layouts::Layout>) {
        let mut st = self.lock();
        match layout {
            Some(mut l) => {
                l.by_you = true;
                st.fixes.insert(model.into(), l);
            }
            None => {
                st.fixes.remove(model);
            }
        }
        st.save_fixes();
        st.version += 1;
        st.wake();
    }

    /// The folder the board is saved in (`None` for a board in memory).
    pub fn data_dir(&self) -> Option<PathBuf> {
        self.lock().dir.clone()
    }

    pub fn full_resync_next(&self) {
        self.lock().full_resync = true;
    }

    /// What Undo would undo ("mark", "remove", ...), if anything.
    pub fn undo_label(&self) -> Option<&'static str> {
        self.lock().undo.last().map(Edit::label)
    }

    /// Undoes the last hand edit; returns what it undid.
    pub fn undo(&self) -> Option<&'static str> {
        let mut st = self.lock();
        let st = &mut *st;
        let e = st.undo.pop()?;
        let label = e.label();
        let b = &mut st.board;
        match e {
            Edit::Mark { id, prev } => {
                if let Some(m) = b.missions.get_mut(&id) {
                    m.manual = prev;
                }
            }
            Edit::Parcels { keys } => {
                for (id, key) in keys {
                    if let Some(p) = b
                        .missions
                        .get_mut(&id)
                        .and_then(|m| m.parcels.get_mut(&key))
                    {
                        p.hand_delivered = false;
                    }
                }
            }
            Edit::Took { missions, removed } => {
                for m in missions {
                    if removed {
                        b.removed.remove(&m.mission_id);
                    }
                    // Lines read since then win over the old copy.
                    b.missions.entry(m.mission_id.clone()).or_insert(m);
                }
            }
            Edit::Restored { id } => {
                if let Some(m) = b.missions.remove(&id) {
                    b.removed.insert(id, m);
                }
            }
            Edit::Scu {
                id,
                key,
                prev,
                prev_shot,
                ..
            } => {
                if let Some(p) = b
                    .missions
                    .get_mut(&id)
                    .and_then(|m| m.parcels.get_mut(&key))
                {
                    p.scu_typed = prev;
                    p.scu_shot = prev_shot;
                }
            }
            Edit::Shot { was, book } => {
                // Only while the contract is still on the board.
                if let Some(m) = b.missions.get_mut(&was.mission_id) {
                    *m = *was;
                }
                st.book = *book;
                st.save_book();
            }
            Edit::Named { pos, was } => {
                st.book.put_back(pos, was);
                st.save_book();
            }
        }
        st.changed();
        Some(label)
    }
}

/// The `cargo` line observer. Live lines add and update; old logs and
/// replays (Resync) only update contracts already on the board.
pub struct CargoObserver {
    h: CargoHandle,
}

impl LineObserver for CargoObserver {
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

    /// A Resync only updates contracts on the board, and a contract cannot
    /// be in a log last written before it was accepted: skip those files.
    /// With no open contract only today's log is read. "Full resync" and
    /// an open contract with no readable time read everything.
    fn replay_since_ms(&self) -> Option<f64> {
        let st = self.h.lock();
        if st.full_resync {
            return None;
        }
        match st.board.oldest_open() {
            board::OldestOpen::At(t) => Some(t - RESYNC_MARGIN.as_secs_f64() * 1000.0),
            board::OldestOpen::NoneOpen => Some(f64::MAX),
            board::OldestOpen::Unknown => None,
        }
    }

    /// The board only moves forward and only for contracts it knows, so it
    /// does not matter which file comes first: take today's log first and
    /// be right for this game launch within seconds.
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

/// Opens the board under `data_dir/cargo`, adds the `cargo` observer and
/// the Cargo tab; then opens the contracts board under
/// `data_dir/contracts`, adds the `contracts` observer and its tab.
pub fn install(
    data_dir: &Path,
    observers: &mut Observers,
    r: &mut Registry,
    travel: Option<gc_travel::TravelHandle>,
) -> CargoHandle {
    let h = CargoHandle::open(&data_dir.join(FOLDER));
    observers.add(h.observer());
    let travel = travel.map(|t| Arc::new(t) as Arc<dyn legs::Times>);
    r.tab(
        CARGO_TAB_ORDER,
        CargoScreen::new(h.clone())
            .with_ship_fetcher(Some(ships::wiki_fetcher()))
            .with_travel(travel),
    );
    let c = contracts::ContractsHandle::open(&data_dir.join(contracts::FOLDER));
    observers.add(c.observer());
    r.tab(
        contracts::CONTRACTS_TAB_ORDER,
        contracts::ContractsScreen::new(c, h.clone()),
    );
    h
}

#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
