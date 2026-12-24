//! The Cargo tab, in three views (Fly and Plan: Neo's choice, 2026-12-14;
//! By location: his ask of 2026-12-16):
//!
//! - **Fly**: the next stop in a large card, the hold, then the rest of the
//!   route. For the cockpit.
//! - **Plan**: every contract as a card in four columns (Accepted, Carrying,
//!   Partly delivered, Done). For the contract terminal. Cards move from
//!   the log; when the log misses a step the player can fix a card by hand
//!   (Mark delivered, Mark done, Mark abandoned, Remove), every fix shows
//!   "set by you" and can be undone, and a later end line in the log wins.
//! - **By location**: every place with what to pick up and what to drop
//!   there, and SCU totals. Places are told apart by marker position and
//!   named from the table learned on this PC ([`crate::known`]).
//!
//! Plan cards are compact by default: two lines with the status shape, the
//! contract type, the SCU, the route in short and a step meter. A card opens
//! to show everything (click its top line or the caret); "Compact | Full" in
//! the toolbar opens them all, and is remembered. Done contracts are always
//! one-line rows.
//!
//! Where the log has no amount for a stop the player can type it in (By
//! location and Plan); it shows as "typed in" and an amount from the log
//! replaces it.
//!
//! Where the log has no amounts or names, the player can also have the
//! app read them off screenshots of the contract screen: "Read
//! screenshots" reads a folder the player chooses (More > Choose
//! screenshot folder), on this PC, and offers each contract found as a
//! draft to fill in (see [`crate::shot`]). While the tab is open, new
//! screenshots in the folder are read without the press (More > Read new
//! screenshots automatically, on by default): the folder is listed every
//! few seconds on a helper thread, and a file that appeared since the last
//! look and has stopped changing starts the same reading as the button.
//! Drafts still wait for the player. A screenshot never adds a
//! contract. All drafts are matched together, again after every change.
//! A draft that could be one of several contracts marks them on the Plan
//! view ("Could be this one"), and the player picks one there with "Use
//! for this contract". A draft goes once nothing it fits would gain
//! anything, or when skipped. A contract filled from a screenshot keeps a
//! picture of the contract panel: a thumbnail on its open card, shown
//! large on a click. Before that, while choosing, each draft shows the
//! same picture, cut in memory on a helper thread (at most
//! [`DRAFT_PICTURES`] at a time): beside its buttons in the drafts panel
//! and on every card marked "Could be this one".
//!
//! When the cut is not enough, or no contract panel was found, "Show the
//! whole screenshot" shows the whole original screenshot in the same
//! enlarged view, on this PC only (see [`Whole`]).
//!
//! Keeping in step: a banner when the live log goes quiet with contracts
//! open, a "check in game" tag on cards silent for 30 minutes (log time),
//! and Resync, which re-reads the logs (`Action::Replay("cargo")`) to close
//! contracts that ended while the app was not watching.
//!
//! The last view used is remembered.

use crate::board::{not_log_note, AmountFrom};
use crate::card::{self, LINE_H};
use crate::location::{self, NameSource, Place, Row};
use crate::parse::Pos;
use crate::reader::{self, Scan, TextReader};
use crate::route::{self, Card, Hub, Leg, Position, Route, Stage, Stop, StopKind};
use crate::shot::{Fit, Found, Shot};
use crate::{CargoHandle, Health, Manual, OBSERVER};
use egui::{vec2, Align, Color32, Layout, Margin, Rect, RichText, Sense, Stroke, Ui};
use gc_screen::{Action, Cx, PickKind, Screen, ScreenClass, ShellEvent};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{
    empty_state, focus_ring, ghost_button, panel, panel_frame, primary_button, secondary_button,
    stat_tile, tab_bar,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod hold3d;
mod load;
mod ship;
mod strip;
mod zoom;

/// Preference: the ship's hold size in SCU (0 or missing: not set).
pub const PREF_SHIP_SCU: &str = "cargo.shipScu";
/// Preference: the last view, `fly`, `plan` or `places`.
pub const PREF_VIEW: &str = "cargo.view";
/// Preference: the folder the player's screenshots are saved in.
pub const PREF_SHOT_FOLDER: &str = "cargo.shotFolder";
/// Preference: how the Plan cards are drawn, `compact` (or missing) or
/// `full`.
pub const PREF_DENSITY: &str = "cargo.density";
/// Preference: read new screenshots in the folder without a press, `on`
/// (or missing) or `off`.
pub const PREF_SHOT_WATCH: &str = "cargo.shotWatch";
/// How often the screenshot folder is looked at for new files.
pub const WATCH_EVERY: Duration = Duration::from_secs(5);
/// A new screenshot changed this recently may still be being written.
const WATCH_SETTLE_MS: f64 = 2000.0;
/// Folder-picker request ids of this screen.
const PICK_BASE: u64 = 0xca26_0000;
/// Drafts that hold a picture of their contract panel at one time, to
/// keep memory modest (one picture is up to about 6 MB).
pub const DRAFT_PICTURES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Fly,
    Plan,
    /// By location.
    Places,
    /// The route strip and the 3D load plan.
    Load,
}

impl View {
    fn key(self) -> &'static str {
        match self {
            View::Fly => "fly",
            View::Plan => "plan",
            View::Places => "places",
            View::Load => "load",
        }
    }
}

/// How the Plan cards are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Density {
    /// Two lines each; a card opens on its own.
    Compact,
    /// Every card open, as before.
    Full,
}

impl Density {
    fn key(self) -> &'static str {
        match self {
            Density::Compact => "compact",
            Density::Full => "full",
        }
    }
}

pub struct CargoScreen {
    h: CargoHandle,
    wake_set: bool,
    loaded: bool,
    view: View,
    /// The hold size typed in (0: none typed; the ship's is used).
    ship_scu: u32,
    /// The ship the cargo goes in, refreshed with the board.
    ship: Option<crate::ShipNow>,
    /// Ship data fetched online.
    fetch: ship::Fetch,
    /// Travel times between stops (learned by `gc-travel`).
    travel: Option<Arc<dyn crate::legs::Times>>,
    /// The strip's legs, worked out every few seconds.
    legs: Option<crate::legs::Legs>,
    legs_at: Option<Instant>,
    /// What "Suggest order" found, until the order changes.
    suggestion: Option<crate::legs::Suggestion>,
    /// The ship layout being corrected.
    layout_edit: Option<ship::LayoutEdit>,
    /// The route strip, in [`Self::stop_order`] where the player set one.
    strip: crate::strip::Strip,
    /// The player's stop order (place labels; empty: suggested).
    stop_order: Vec<String>,
    /// The load plan and its 3D view.
    load: load::LoadState,
    route: Route,
    cards: Vec<Card>,
    stops: Vec<Stop>,
    position: Option<Position>,
    built_for: Option<(u64, u32)>,
    message: Option<String>,
    health: Option<Health>,
    tracked: Option<String>,
    removed: Vec<(String, String)>,
    undo: Option<&'static str>,
    places: Vec<Place>,
    /// Place names learned on this PC so far.
    names_learned: usize,
    /// (mission id, drop-off id) -> place label, for the Plan cards.
    stop_labels: HashMap<(String, String), String>,
    /// Drop-off stops whose place a contract screenshot named.
    shot_stops: HashSet<(String, String)>,
    /// Some value on the board was filled from a contract screenshot: the
    /// Plan and By location views show the violet legend.
    any_shot: bool,
    /// The stop whose SCU is being typed in.
    scu_edit: Option<ScuEdit>,
    /// The place whose name is being typed in.
    name_edit: Option<NameEdit>,
    /// Reads the text on a screenshot (none on this system: `None`).
    reader: Option<Arc<dyn TextReader>>,
    /// The folder the player's screenshots are in.
    shot_folder: Option<String>,
    /// A folder was just picked: save it at the next draw.
    folder_picked: bool,
    /// Read the folder once it is picked.
    scan_after_pick: bool,
    pick_id: Option<u64>,
    pick_seq: u64,
    /// A reading of the folder in progress.
    scan_rx: Option<mpsc::Receiver<Scan>>,
    /// The reading in progress was started by [`Watch`], not the button.
    scan_auto: bool,
    /// Looks for new screenshots in the folder.
    watch: Watch,
    /// Contracts found on screenshots, waiting for the player's yes.
    drafts: Vec<Draft>,
    /// Numbers the drafts.
    draft_seq: u64,
    /// The draft whose contracts the player asked to see ("Show which").
    shown_draft: Option<u64>,
    density: Density,
    /// Plan cards opened by the player (this session only).
    open_cards: HashSet<String>,
    /// Contracts with a picture of their screen: the file and when it was
    /// last changed. Looked up when the board changes, not every frame.
    pictures: HashMap<String, PictureFile>,
    /// Pictures loaded for drawing, by contract id.
    textures: HashMap<String, Loaded>,
    /// The contract whose picture is shown large.
    viewing: Option<String>,
    /// Draft pictures being cut on a helper thread: the draft's number and
    /// the picture, or why there is none.
    cut_rx: Option<mpsc::Receiver<(u64, Result<image::RgbaImage, String>)>>,
    /// The draft whose picture is shown large.
    viewing_draft: Option<u64>,
    /// The whole screenshot shown large instead of the contract panel.
    whole: Option<Whole>,
    /// How far the enlarged picture is zoomed in, and where.
    zoom: Zoom,
}

/// The zoom of the enlarged picture. Starts fitted, and starts again when
/// the view opens or shows another picture.
#[derive(Default)]
struct Zoom {
    /// The picture it is for.
    image: Option<egui::TextureId>,
    /// Zoomed by the player: the scale (screen points per pixel held) and
    /// where the picture's top left sits in the viewport. `None` while
    /// the whole picture is fitted, which follows the window's size.
    manual: Option<(f32, egui::Vec2)>,
}

/// What the player asked of the zoom.
enum ZoomAsk {
    Fit,
    /// One original pixel per screen point.
    Full,
    /// Zoom by this factor about this viewport point.
    By(f32, egui::Vec2),
    /// Fit the contract panel (in pixels held).
    Part(Rect),
    Pan(egui::Vec2),
}

/// The whole original screenshot, shown large on request in place of the
/// cut contract panel.
///
/// Privacy: the whole screenshot can show chat and other players' names.
/// It is shown only on this PC, only when the player asks, and never
/// stored or copied by the app. Only the one being viewed is held, and it
/// is let go when the enlarged view closes or goes back to the panel.
struct Whole {
    file: PathBuf,
    state: WholeState,
}

enum WholeState {
    /// Asked for: loading starts at the next draw.
    Wanted,
    /// Being read and scaled on a helper thread, with the screenshot's
    /// own size when it could be read.
    Loading(mpsc::Receiver<WholeLoad>),
    /// Shown; with the screenshot's own size in pixels, before it was
    /// scaled down to be held.
    Ready(egui::TextureHandle, egui::Vec2),
    /// Why it could not be shown.
    Failed(String),
}

/// A whole screenshot read on the helper thread, and its own size.
type WholeLoad = Result<(image::RgbaImage, Option<(u32, u32)>), String>;

/// What the player pressed in the enlarged view.
enum ViewPress {
    Close,
    Whole,
    Panel,
}

/// A contract found on screenshots and where it fits on the board.
struct Draft {
    id: u64,
    shot: Shot,
    /// The contracts it could be that it would add something to.
    fits: Vec<Fit>,
    /// The picture of its contract panel, to compare with the contracts.
    picture: DraftPicture,
}

/// A draft's picture of the contract panel, cut from its screenshot in
/// memory. Nothing is saved until the draft is filled in.
enum DraftPicture {
    /// The contract panel could not be found on the screenshot.
    NoPanel,
    /// Not cut yet: waiting for the helper thread, or for room (at most
    /// [`DRAFT_PICTURES`] drafts hold one).
    Queued,
    /// Being cut on the helper thread.
    Cutting,
    Ready(egui::TextureHandle),
    /// The screenshot could not be read.
    Failed(String),
}

impl DraftPicture {
    fn for_shot(shot: &Shot) -> Self {
        if shot.panel.is_some() {
            DraftPicture::Queued
        } else {
            DraftPicture::NoPanel
        }
    }

    /// Holds a picture, or will once cut.
    fn held(&self) -> bool {
        matches!(self, DraftPicture::Cutting | DraftPicture::Ready(_))
    }
}

impl Draft {
    /// It could be more than one contract: the player picks on the Plan
    /// view.
    fn to_pick(&self) -> bool {
        self.fits.len() > 1
    }
}

/// Reads new screenshots without a press: lists the folder on a helper
/// thread at most every [`WATCH_EVERY`], and starts the same reading as
/// the button once a file that was not there at the last look has stopped
/// changing. Only while the Cargo tab is drawn.
struct Watch {
    /// The player's choice ([`PREF_SHOT_WATCH`]).
    on: bool,
    every: Duration,
    /// The unread screenshots at the last look, by name: their sizes.
    /// `None` until this folder has been looked at once; what is there
    /// then is left to the button.
    known: Option<HashMap<String, u64>>,
    /// New files waiting to stop changing.
    waiting: HashSet<String>,
    /// A look in progress.
    rx: Option<mpsc::Receiver<Result<Vec<reader::Listed>, String>>>,
    /// When the next look may start.
    next: Option<Instant>,
    /// When the last look finished.
    last: Option<Instant>,
    /// Why watching stopped. Until the folder is chosen again.
    error: Option<String>,
    /// Looks done (tests).
    checks: u64,
}

impl Watch {
    fn new() -> Self {
        Watch {
            on: true,
            every: WATCH_EVERY,
            known: None,
            waiting: HashSet::new(),
            rx: None,
            next: None,
            last: None,
            error: None,
            checks: 0,
        }
    }

    /// Starts again from a fresh look: a new folder, or turned on again.
    fn restart(&mut self) {
        self.known = None;
        self.waiting.clear();
        self.rx = None;
        self.next = None;
        self.last = None;
        self.error = None;
    }

    /// Takes a finished look at the folder. True when a new screenshot is
    /// ready to read. `now_ms` is the time now, in ms since 1970.
    fn take(&mut self, files: Vec<reader::Listed>, now_ms: f64, reading: bool) -> bool {
        self.checks += 1;
        let Some(before) = self.known.take() else {
            self.known = Some(files.into_iter().map(|f| (f.name, f.size)).collect());
            self.waiting.clear();
            return false;
        };
        let mut ready = false;
        for f in &files {
            match before.get(&f.name) {
                None => {
                    self.waiting.insert(f.name.clone());
                }
                Some(&size)
                    if self.waiting.contains(&f.name)
                        && size == f.size
                        && f.modified_ms <= now_ms - WATCH_SETTLE_MS =>
                {
                    // A reading already running may have missed it: it
                    // waits for the next look.
                    if !reading {
                        self.waiting.remove(&f.name);
                        ready = true;
                    }
                }
                Some(_) => {}
            }
        }
        self.waiting
            .retain(|name| files.iter().any(|f| &f.name == name));
        self.known = Some(files.into_iter().map(|f| (f.name, f.size)).collect());
        ready
    }
}

/// A picture file saved with a contract.
#[derive(Debug, Clone, PartialEq)]
struct PictureFile {
    path: PathBuf,
    modified: Option<SystemTime>,
}

/// A picture loaded once for drawing.
struct Loaded {
    /// The file's change time when it was loaded: a newer file is loaded
    /// again.
    modified: Option<SystemTime>,
    /// `None` when the file could not be loaded.
    texture: Option<egui::TextureHandle>,
}

/// How tall the picture is on an open card.
const THUMB_H: f32 = 96.0;

/// The open "name this place" field.
struct NameEdit {
    pos: Pos,
    text: String,
}

/// The longest place name that can be typed in.
const MAX_PLACE_NAME: usize = 60;

/// The open "type in SCU" field.
struct ScuEdit {
    mission: String,
    key: String,
    text: String,
}

/// The most SCU that can be typed in for one stop.
const MAX_TYPED_SCU: u32 = 100_000;

/// A button press on a card, done after drawing.
enum Click {
    Delivered(Vec<(String, String)>),
    Mark(String, Option<Manual>),
    Remove(String),
    Restore(String),
    /// Mission id, drop-off id, the amount typed in (`None` clears it).
    Scu(String, String, Option<u32>),
    /// Mission id, drop-off id: take the screenshot's amount in place of
    /// the one typed in.
    UseShot(String, String),
    /// A place's position and the name typed in (`None` clears it).
    Name(Pos, Option<String>),
    /// Fill the contract with this id from draft number `.0`.
    Fill(usize, String),
    /// Drop draft number `.0`.
    SkipDraft(usize),
    /// Mark the contracts draft number `.0` could be, on the Plan view.
    ShowDraft(usize),
    /// Show the picture of the draft with this id large.
    ViewDraft(u64),
    /// Show the whole screenshot of the draft with this id large.
    WholeDraft(u64),
}

impl CargoScreen {
    pub fn new(h: CargoHandle) -> Self {
        CargoScreen {
            h,
            wake_set: false,
            loaded: false,
            view: View::Fly,
            ship_scu: 0,
            ship: None,
            fetch: ship::Fetch::default(),
            travel: None,
            legs: None,
            legs_at: None,
            suggestion: None,
            layout_edit: None,
            strip: crate::strip::Strip::default(),
            stop_order: Vec::new(),
            load: load::LoadState::default(),
            route: Route::default(),
            cards: Vec::new(),
            stops: Vec::new(),
            position: None,
            built_for: None,
            message: None,
            health: None,
            tracked: None,
            removed: Vec::new(),
            undo: None,
            places: Vec::new(),
            names_learned: 0,
            stop_labels: HashMap::new(),
            shot_stops: HashSet::new(),
            any_shot: false,
            scu_edit: None,
            name_edit: None,
            reader: reader::system(),
            shot_folder: None,
            folder_picked: false,
            scan_after_pick: false,
            pick_id: None,
            pick_seq: 0,
            scan_rx: None,
            scan_auto: false,
            watch: Watch::new(),
            drafts: Vec::new(),
            draft_seq: 0,
            shown_draft: None,
            density: Density::Compact,
            open_cards: HashSet::new(),
            pictures: HashMap::new(),
            textures: HashMap::new(),
            viewing: None,
            cut_rx: None,
            viewing_draft: None,
            whole: None,
            zoom: Zoom::default(),
        }
    }

    /// Uses `reader` to read screenshots (tests; another reader later).
    pub fn with_reader(mut self, reader: Option<Arc<dyn TextReader>>) -> Self {
        self.reader = reader;
        self
    }

    /// The screenshot folder in use.
    pub fn shot_folder(&self) -> Option<&str> {
        self.shot_folder.as_deref()
    }

    /// Contracts found on screenshots, waiting to be filled in.
    pub fn drafts(&self) -> usize {
        self.drafts.len()
    }

    /// True while the screenshot folder is being read.
    pub fn reading_shots(&self) -> bool {
        self.scan_rx.is_some()
    }

    /// True while pictures of the drafts' contract panels are being cut.
    pub fn cutting_pictures(&self) -> bool {
        self.cut_rx.is_some()
    }

    /// True while a whole screenshot asked for is being loaded.
    pub fn loading_screenshot(&self) -> bool {
        self.whole
            .as_ref()
            .is_some_and(|w| matches!(w.state, WholeState::Wanted | WholeState::Loading(_)))
    }

    /// Looks at the folder for new screenshots at most this often
    /// ([`WATCH_EVERY`] unless changed; tests use no wait).
    pub fn with_watch_every(mut self, every: Duration) -> Self {
        self.watch.every = every;
        self
    }

    /// How many times the folder has been looked at for new screenshots.
    pub fn shot_checks(&self) -> u64 {
        self.watch.checks
    }

    /// True while new screenshots are watched for: a reader, a folder,
    /// the setting on, and no error.
    fn watching(&self) -> bool {
        self.watch.on
            && self.watch.error.is_none()
            && self.reader.is_some()
            && self.shot_folder.is_some()
    }

    /// Takes a finished look at the folder and starts the next when it is
    /// due: never during a reading, never two at once, and not at all with
    /// no open contract. Asks for a frame when the next look is due.
    fn watch_tick(&mut self, ctx: &egui::Context, now: Instant) {
        if let Some(rx) = &self.watch.rx {
            match rx.try_recv() {
                Ok(Ok(files)) => {
                    self.watch.rx = None;
                    self.watch.last = Some(now);
                    let now_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0.0, |d| d.as_millis() as f64);
                    if self.watch.take(files, now_ms, self.scan_rx.is_some()) {
                        self.start_scan(ctx, true);
                    }
                }
                Ok(Err(e)) => {
                    self.watch.restart();
                    self.watch.error = Some(e);
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.watch.rx = None,
            }
        }
        if !self.watching() {
            return;
        }
        let due = self.watch.next.is_none_or(|t| now >= t);
        if due && self.watch.rx.is_none() && self.scan_rx.is_none() {
            if let (Some(folder), Some(oldest)) =
                (self.shot_folder.clone(), self.h.oldest_open_ms())
            {
                let seen = self.h.seen_shots();
                let since = Some(oldest - reader::SCAN_MARGIN_MS);
                let (tx, rx) = mpsc::channel();
                let wake = ctx.clone();
                let spawned = std::thread::Builder::new()
                    .name("gc-cargo-watch".into())
                    .spawn(move || {
                        let _ = tx.send(reader::list(&PathBuf::from(folder), since, &seen));
                        wake.request_repaint();
                    });
                if spawned.is_ok() {
                    self.watch.rx = Some(rx);
                }
            }
            self.watch.next = now
                .checked_add(self.watch.every)
                .or(now.checked_add(WATCH_EVERY));
        }
        // A look or reading in progress asks for a frame when it ends.
        if self.watch.rx.is_none() && self.scan_rx.is_none() {
            let wait = self
                .watch
                .next
                .map_or(self.watch.every, |t| t.saturating_duration_since(now));
            ctx.request_repaint_after(wait.max(Duration::from_millis(1)));
        }
    }

    /// The quiet line that says whether new screenshots are watched for.
    fn watch_line(&self, ui: &mut Ui, now: Instant) {
        if let Some(e) = &self.watch.error {
            if self.watch.on && self.reader.is_some() && self.shot_folder.is_some() {
                ui.label(
                    RichText::new(format!(
                        "Stopped watching for new screenshots: {e}. Choose the folder again \
                         under More to start again."
                    ))
                    .size(12.0)
                    .color(theme::warning()),
                );
            }
            return;
        }
        if !self.watching() {
            return;
        }
        let text = match (self.h.oldest_open_ms(), self.watch.last) {
            (None, _) => "Watching for new screenshots once a contract is open.".to_string(),
            (Some(_), None) => "Watching for new screenshots.".to_string(),
            (Some(_), Some(t)) => format!(
                "Watching for new screenshots. Last checked {} s ago.",
                now.saturating_duration_since(t).as_secs()
            ),
        };
        sub(ui, text);
    }

    fn pick_folder(&mut self, cx: &mut Cx<'_>, then_scan: bool) {
        self.pick_seq += 1;
        let id = PICK_BASE + self.pick_seq;
        self.pick_id = Some(id);
        self.scan_after_pick = then_scan;
        cx.actions.push(Action::Pick {
            id,
            kind: PickKind::Folder,
        });
    }

    /// Starts reading the folder on a helper thread. `auto`: started by
    /// [`Watch`] after a new screenshot appeared, not by the button.
    fn start_scan(&mut self, ctx: &egui::Context, auto: bool) {
        let (Some(reader), Some(folder)) = (self.reader.clone(), self.shot_folder.clone()) else {
            return;
        };
        if self.scan_rx.is_some() {
            return;
        }
        let Some(oldest) = self.h.oldest_open_ms() else {
            self.message = Some(
                "No open contracts to fill in. Screenshots only add details to contracts the \
                 game log has put on the board."
                    .into(),
            );
            return;
        };
        let seen = self.h.seen_shots();
        let since = Some(oldest - reader::SCAN_MARGIN_MS);
        let (tx, rx) = mpsc::channel();
        self.scan_rx = Some(rx);
        self.scan_auto = auto;
        self.message = Some(if auto {
            "A new screenshot appeared: reading it.".into()
        } else {
            "Reading screenshots taken since your oldest open contract.".into()
        });
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("gc-cargo-shots".into())
            .spawn(move || {
                let scan = reader::scan(&PathBuf::from(folder), since, &seen, reader.as_ref());
                let _ = tx.send(scan);
                ctx.request_repaint();
            });
        if spawned.is_err() {
            self.scan_rx = None;
            self.message = Some("Could not start reading screenshots.".into());
        }
    }

    /// Takes a finished reading: drafts for contracts that fit the board.
    fn take_scan(&mut self) {
        let Some(rx) = &self.scan_rx else { return };
        let scan = match rx.try_recv() {
            Ok(s) => s,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.scan_rx = None;
                self.message = Some("Reading screenshots stopped early.".into());
                return;
            }
        };
        self.scan_rx = None;
        self.h.mark_shots_seen(&scan.others);
        let (mut unmatched, mut nothing_new) = (0, 0);
        // A reading started by a new screenshot keeps the draft the player
        // asked to see, when it is found again.
        let shown_sources = self
            .shown_draft
            .and_then(|id| self.drafts.iter().find(|d| d.id == id))
            .map(|d| d.shot.sources.clone());
        self.drafts.clear();
        self.shown_draft = None;
        // All together, so each screenshot helps to place the others.
        let found = self.h.find_shots(&scan.shots);
        for (shot, found) in scan.shots.into_iter().zip(found) {
            match useful(found) {
                None => unmatched += 1,
                Some(fits) if fits.is_empty() => {
                    nothing_new += 1;
                    self.h.mark_shots_seen(&shot.sources);
                }
                Some(fits) => {
                    self.draft_seq += 1;
                    if self.scan_auto && shown_sources.as_ref() == Some(&shot.sources) {
                        self.shown_draft = Some(self.draft_seq);
                    }
                    self.drafts.push(Draft {
                        id: self.draft_seq,
                        picture: DraftPicture::for_shot(&shot),
                        shot,
                        fits,
                    });
                }
            }
        }
        let mut parts = vec![if self.scan_auto {
            format!("New screenshot: read {} screenshot(s)", scan.read)
        } else {
            format!("Read {} screenshot(s)", scan.read)
        }];
        let mut say = |n: usize, what: &str| {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        };
        say(self.drafts.len(), "contract(s) to fill in, below");
        say(nothing_new, "contract(s) with nothing new");
        say(
            unmatched,
            "contract(s) that match no open contract (left off the board)",
        );
        say(scan.unclear, "contract screen(s) that could not be read");
        say(scan.skipped, "skipped as already read");
        let mut msg = parts.join("; ") + ".";
        if let Some(e) = scan.error {
            msg.push_str(&format!(" Problem: {e}."));
        }
        self.message = Some(msg);
    }

    /// Takes the draft pictures cut so far, and starts cutting the next
    /// ones on a helper thread while fewer than [`DRAFT_PICTURES`] drafts
    /// hold one. Cutting a big screenshot takes about a second: never on
    /// this thread.
    fn pictures_tick(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.cut_rx {
            loop {
                match rx.try_recv() {
                    Ok((id, cut)) => {
                        // A draft that went meanwhile: its picture is dropped.
                        if let Some(d) = self.drafts.iter_mut().find(|d| d.id == id) {
                            d.picture = match cut.and_then(|img| draft_texture(ctx, id, img)) {
                                Ok(t) => DraftPicture::Ready(t),
                                Err(e) => DraftPicture::Failed(e),
                            };
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => return,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.cut_rx = None;
                        for d in &mut self.drafts {
                            if matches!(d.picture, DraftPicture::Cutting) {
                                d.picture =
                                    DraftPicture::Failed("the picture could not be cut".into());
                            }
                        }
                        break;
                    }
                }
            }
        }
        let held = self.drafts.iter().filter(|d| d.picture.held()).count();
        let room = DRAFT_PICTURES.saturating_sub(held);
        let jobs: Vec<(u64, PathBuf, reader::Rect)> = self
            .drafts
            .iter_mut()
            .filter(|d| matches!(d.picture, DraftPicture::Queued))
            .take(room)
            .filter_map(|d| {
                let p = d.shot.panel.as_ref()?;
                d.picture = DraftPicture::Cutting;
                Some((d.id, p.file.clone(), p.rect))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let ids: Vec<u64> = jobs.iter().map(|j| j.0).collect();
        let (tx, rx) = mpsc::channel();
        self.cut_rx = Some(rx);
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("gc-cargo-pictures".into())
            .spawn(move || {
                for (id, file, rect) in jobs {
                    if tx.send((id, reader::crop_image(&file, rect))).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        if spawned.is_err() {
            self.cut_rx = None;
            for d in &mut self.drafts {
                if ids.contains(&d.id) {
                    d.picture = DraftPicture::Failed("could not start cutting the picture".into());
                }
            }
        }
    }

    /// After any change (a fill, a skip, Undo, a log line): every draft is
    /// matched again, all together. A draft that no longer fits an open
    /// contract goes; one that fits but would add nothing to any of them
    /// goes and its screenshots are marked as dealt with.
    fn recheck_drafts(&mut self) {
        if self.drafts.is_empty() {
            return;
        }
        let shots: Vec<Shot> = self.drafts.iter().map(|d| d.shot.clone()).collect();
        let found = self.h.find_shots(&shots);
        let drafts = std::mem::take(&mut self.drafts);
        for (mut d, found) in drafts.into_iter().zip(found) {
            match useful(found) {
                Some(fits) if !fits.is_empty() => {
                    d.fits = fits;
                    self.drafts.push(d);
                }
                Some(_) => self.h.mark_shots_seen(&d.shot.sources),
                None => {}
            }
        }
        if let Some(id) = self.shown_draft {
            if !self.drafts.iter().any(|d| d.id == id) {
                self.shown_draft = None;
            }
        }
    }

    /// The draft whose contracts are marked on the Plan view: the one the
    /// player asked to see, else the first that needs a pick.
    fn shown(&self) -> Option<usize> {
        self.shown_draft
            .and_then(|id| self.drafts.iter().position(|d| d.id == id && d.to_pick()))
            .or_else(|| self.drafts.iter().position(Draft::to_pick))
    }

    /// "Stellar Medium Haul from Ruin Station (stops: A, B)".
    fn contract_label(&self, id: &str) -> String {
        let Some(c) = self.cards.iter().find(|c| c.mission_id == id) else {
            return "a contract".to_string();
        };
        let mut s = c.contract_type.clone();
        if let Some((p, _)) = card::pickup_text(c) {
            s.push_str(&format!(" from {p}"));
        }
        let stops: Vec<String> = c
            .stops
            .iter()
            .enumerate()
            .map(|(n, st)| {
                self.stop_labels
                    .get(&(c.mission_id.clone(), st.drop_key.clone()))
                    .or(st.station.as_ref())
                    .map_or_else(|| format!("Stop {}", n + 1), String::clone)
            })
            .collect();
        if !stops.is_empty() {
            s.push_str(&format!(" (stops: {})", stops.join(", ")));
        }
        s
    }

    /// The contracts found on screenshots. One that fits a single contract
    /// has Fill in; one that could be several points to the Plan view,
    /// where they are marked. Each can be skipped.
    fn drafts_panel(&self, ui: &mut Ui) -> Option<Click> {
        if self.drafts.is_empty() {
            return None;
        }
        let mut click = None;
        let shown = self.shown();
        panel(ui, "From your screenshots", |ui| {
            sub(
                ui,
                "Read on this PC from your screenshot folder. Check each against your contract \
                 manager, then fill it in: amounts and place names show as \"from screenshot\", \
                 an amount from the game log replaces them, and Undo takes a fill back.",
            );
            for (n, d) in self.drafts.iter().enumerate() {
                ui.add_space(6.0);
                ui.push_id(("draft", d.id), |ui| {
                    ui.label(RichText::new(draft_title(&d.shot)).strong());
                    if d.shot.offer {
                        sub(
                            ui,
                            "Offer screenshot: taken before accepting, so it is matched to the \
                             contract you accepted just after it.",
                        );
                    }
                    let one = (d.fits.len() == 1).then(|| &d.fits[0]);
                    for (si, s) in d.shot.stops.iter().enumerate() {
                        let place = if s.place.is_empty() {
                            "a place the screen does not name"
                        } else {
                            s.place.as_str()
                        };
                        let to = one.and_then(|f| {
                            let key = &f.pairs.iter().find(|(_, t)| *t == si)?.0;
                            self.stop_labels.get(&(f.mission_id.clone(), key.clone()))
                        });
                        let how = match (one, to) {
                            (Some(_), Some(l)) if same_label(l, place) => String::new(),
                            (Some(_), Some(l)) => format!(" (the stop now shown as {l})"),
                            (Some(_), None) => {
                                " (kept with the contract until the stop can be told apart)".into()
                            }
                            (None, _) => String::new(),
                        };
                        sub(ui, format!("{} SCU {} to {place}{how}", s.scu, s.commodity));
                    }
                    if d.to_pick() {
                        let marked = if shown == Some(n) && self.view == View::Plan {
                            " They are marked \"Could be this one\"."
                        } else {
                            ""
                        };
                        ui.label(
                            RichText::new(format!(
                                "Could be one of {} contracts: pick one on the Plan view.{marked}",
                                d.fits.len()
                            ))
                            .size(12.0)
                            .color(theme::shot()),
                        );
                    }
                    if matches!(d.picture, DraftPicture::NoPanel) {
                        ui.horizontal_wrapped(|ui| {
                            draft_picture_note(ui, &d.picture, self.cut_rx.is_some());
                            if whole_button(ui, draft_source(&d.shot).as_deref()) {
                                click = Some(Click::WholeDraft(d.id));
                            }
                        });
                    } else {
                        draft_picture_note(ui, &d.picture, self.cut_rx.is_some());
                    }
                    ui.horizontal_wrapped(|ui| {
                        if draft_thumbnail(ui, &d.picture) {
                            click = Some(Click::ViewDraft(d.id));
                        }
                        if let Some(f) = one {
                            let b = secondary_button(ui, "Fill in")
                                .on_hover_text(self.contract_label(&f.mission_id));
                            if b.clicked() {
                                click = Some(Click::Fill(n, f.mission_id.clone()));
                            }
                        } else {
                            let b = secondary_button(ui, "Show which").on_hover_text(
                                "Opens the Plan view with the contracts it could be marked. \
                                 Press \"Use for this contract\" on the right one.",
                            );
                            if b.clicked() {
                                click = Some(Click::ShowDraft(n));
                            }
                        }
                        if ghost_button(ui, "Skip").clicked() {
                            click = Some(Click::SkipDraft(n));
                        }
                    });
                    if let Some(f) = one {
                        sub(ui, format!("Fits: {}", self.contract_label(&f.mission_id)));
                    }
                });
            }
        });
        ui.add_space(8.0);
        click
    }

    /// The route on screen (for tests).
    pub fn route(&self) -> &Route {
        &self.route
    }

    /// The view on screen.
    pub fn view(&self) -> View {
        self.view
    }

    /// Saves a newly picked screenshot folder and takes a finished reading.
    fn shots_tick(&mut self, ui: &Ui, cx: &mut Cx<'_>) {
        if self.folder_picked {
            self.folder_picked = false;
            if let Some(f) = &self.shot_folder {
                cx.prefs.set(PREF_SHOT_FOLDER, json!(f));
                self.message = Some(format!("Screenshot folder set: {f}"));
            }
            if std::mem::take(&mut self.scan_after_pick) {
                self.start_scan(ui.ctx(), false);
            }
        }
        self.take_scan();
        self.pictures_tick(ui.ctx());
        self.watch_tick(ui.ctx(), cx.now);
    }

    fn refresh(&mut self, ui: &Ui, cx: &Cx<'_>) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            self.h.set_repaint(move || ctx.request_repaint());
            self.wake_set = true;
        }
        if !self.loaded {
            self.loaded = true;
            self.ship_scu = cx
                .prefs
                .get(PREF_SHIP_SCU)
                .and_then(serde_json::Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0);
            self.shot_folder = cx
                .prefs
                .str(PREF_SHOT_FOLDER)
                .filter(|f| !f.is_empty())
                .map(str::to_string);
            self.watch.on = cx.prefs.str(PREF_SHOT_WATCH) != Some("off");
            self.density = match cx.prefs.str(PREF_DENSITY) {
                Some("full") => Density::Full,
                _ => Density::Compact,
            };
            self.stop_order = cx
                .prefs
                .get(crate::strip::PREF_ORDER)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            self.view = match cx.prefs.str(PREF_VIEW) {
                Some("plan") => View::Plan,
                Some("places") => View::Places,
                Some("load") => View::Load,
                _ => View::Fly,
            };
        }
        let v = self.h.version();
        if self.built_for.map(|b| b.0) != Some(v) {
            self.ship = self.h.current_ship();
        }
        if self.built_for != Some((v, self.hold())) {
            let board = self.h.board();
            let hold = (self.hold() > 0).then_some(self.hold());
            let book = self.h.places();
            self.route = route::build_named(&board, hold, Some(&book));
            self.cards = route::cards(&board);
            self.tracked = board.tracked.as_ref().map(|t| t.text.clone());
            let place = board.tracked.as_ref().and_then(|t| t.place.clone());
            self.stops = route::stops_tracked(&self.route, place.as_deref());
            // A tracked stop the log does not name is found by its ids.
            if let Some(t) = &board.tracked {
                for s in &mut self.stops {
                    s.tracked |= s.parcels.iter().any(|(m, k)| t.is_parcel(m, k));
                }
            }
            self.removed = board
                .removed
                .values()
                .map(|m| (m.mission_id.clone(), m.contract_type()))
                .collect();
            self.undo = self.h.undo_label();
            self.places = location::by_place(&board, &book);
            self.stop_labels = location::stop_labels(&self.places);
            self.strip = crate::strip::build(&self.places, &self.stop_order);
            self.load.dirty = true;
            self.legs_at = None;
            self.suggestion = None;
            self.shot_stops = location::shot_stops(&self.places);
            self.any_shot = any_shot(&self.cards, &self.places);
            self.names_learned = book.named();
            self.position = self.h.position();
            self.built_for = Some((v, self.hold()));
            self.find_pictures();
            self.recheck_drafts();
        }
        self.load_refresh();
        self.health = Some(self.h.health(cx.now));
    }

    /// Which contracts on the board have a picture, and when each file
    /// last changed. Loaded pictures of contracts with none any more are
    /// let go.
    fn find_pictures(&mut self) {
        self.pictures = self
            .cards
            .iter()
            .filter_map(|c| {
                let path = self.h.shot_image_path(&c.mission_id)?;
                let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                Some((c.mission_id.clone(), PictureFile { path, modified }))
            })
            .collect();
        let pictures = &self.pictures;
        self.textures.retain(|id, _| pictures.contains_key(id));
        if self
            .viewing
            .as_ref()
            .is_some_and(|id| !pictures.contains_key(id))
        {
            self.viewing = None;
        }
    }

    /// The picture of contract `id`, or of a draft, shown large in most
    /// of the window, fitted at first and zoomable ([`zoom_picture`]).
    /// "Close", Escape or a click beside it closes it. "Show
    /// the whole screenshot" swaps in the whole original screenshot
    /// ([`Whole`]), and "Show the contract panel" goes back.
    fn picture_view(&mut self, ctx: &egui::Context) {
        // The cut picture (its label, and how many of the screenshot's
        // pixels each pixel held stands for), the title, the screenshot
        // it came from, and where the contract panel is on it.
        type Crop = Option<(egui::TextureHandle, &'static str, f32)>;
        type Shown = (String, Crop, Option<PathBuf>, Option<reader::Rect>);
        let shown: Option<Shown> = if let Some(id) = &self.viewing {
            // A saved picture: one of its pixels is one pixel.
            let crop = self
                .textures
                .get(id)
                .and_then(|l| l.texture.clone())
                .map(|t| (t, "Contract screen, enlarged", 1.0));
            Some((self.contract_label(id), crop, self.h.shot_source(id), None))
        } else if let Some(n) = self.viewing_draft {
            self.drafts.iter().find(|d| d.id == n).map(|d| {
                let rect = d.shot.panel.as_ref().map(|p| p.rect);
                let crop = match &d.picture {
                    DraftPicture::Ready(t) => {
                        // Cut from the panel's rectangle, maybe scaled down.
                        let full =
                            rect.map_or(1.0, |r| r.w as f32 / t.resolution_vec2().x.max(1.0));
                        Some((t.clone(), "Contract screenshot, enlarged", full))
                    }
                    _ => None,
                };
                (
                    format!("From your screenshot: {}", draft_title(&d.shot)),
                    crop,
                    draft_source(&d.shot),
                    rect,
                )
            })
        } else {
            self.whole = None;
            return;
        };
        let whole_on = self.whole.is_some();
        let Some((title, crop, source, panel)) =
            shown.filter(|(_, crop, _, _)| crop.is_some() || whole_on)
        else {
            self.close_view();
            return;
        };
        self.whole_tick(ctx);
        let screen = ctx.content_rect().size();
        let whole = self.whole.as_ref().map(|w| &w.state);
        let zoom = &mut self.zoom;
        let modal = egui::Modal::new(egui::Id::unique("gc-cargo-picture")).show(ctx, |ui| {
            ui.label(RichText::new(title).strong().color(theme::ink_strong()));
            ui.add_space(6.0);
            // Most of the window, less room for the frame, the title, the
            // zoom row and the button row.
            let room = vec2(screen.x * 0.95 - 32.0, screen.y * 0.95 - 140.0).max(vec2(1.0, 1.0));
            match (whole, &crop) {
                (Some(WholeState::Ready(t, own)), _) => {
                    let held = t.resolution_vec2();
                    // The screenshot's pixels per pixel held: 2 for a
                    // 5120 wide one held at 2560.
                    let per = vec2(own.x / held.x.max(1.0), own.y / held.y.max(1.0));
                    let part = panel.map(|r| {
                        Rect::from_min_size(
                            egui::pos2(r.x as f32 / per.x, r.y as f32 / per.y),
                            vec2(r.w as f32 / per.x, r.h as f32 / per.y),
                        )
                    });
                    zoom_picture(ui, t, room, "Whole screenshot, enlarged", zoom, per.x, part);
                }
                (Some(WholeState::Failed(e)), _) => {
                    ui.label(format!("Could not open the screenshot: {e}"));
                }
                (Some(_), _) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Loading the screenshot");
                    });
                }
                (None, Some((t, label, full))) => {
                    zoom_picture(ui, t, room, label, zoom, *full, None);
                }
                (None, None) => {}
            }
            ui.add_space(6.0);
            let mut press = None;
            ui.horizontal(|ui| {
                if whole.is_some() {
                    if crop.is_some() && secondary_button(ui, "Show the contract panel").clicked() {
                        press = Some(ViewPress::Panel);
                    }
                } else if whole_button(ui, source.as_deref()) {
                    press = Some(ViewPress::Whole);
                }
                if secondary_button(ui, "Close").clicked() {
                    press = Some(ViewPress::Close);
                }
            });
            press
        });
        let press = if modal.should_close() {
            Some(ViewPress::Close)
        } else {
            modal.inner
        };
        match press {
            Some(ViewPress::Close) => self.close_view(),
            Some(ViewPress::Whole) => {
                if let Some(file) = source {
                    self.whole = Some(Whole {
                        file,
                        state: WholeState::Wanted,
                    });
                    ctx.request_repaint();
                }
            }
            // The whole screenshot is let go: only the one viewed is held.
            Some(ViewPress::Panel) => self.whole = None,
            None => {}
        }
    }

    /// Closes the enlarged view and lets go of a whole screenshot.
    fn close_view(&mut self) {
        self.viewing = None;
        self.viewing_draft = None;
        self.whole = None;
        self.zoom = Zoom::default();
    }

    /// Starts loading a whole screenshot asked for, on a helper thread
    /// (a 5120x1440 screenshot takes about a second), and takes it once
    /// loaded.
    fn whole_tick(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.whole else {
            return;
        };
        match &w.state {
            WholeState::Wanted => {
                let (tx, rx) = mpsc::channel();
                let file = w.file.clone();
                let wake = ctx.clone();
                let spawned = std::thread::Builder::new()
                    .name("gc-cargo-whole-screenshot".into())
                    .spawn(move || {
                        // Its own size, from the file's header only: the
                        // picture held is scaled down.
                        let own = image::ImageReader::open(&file)
                            .and_then(|r| r.with_guessed_format())
                            .ok()
                            .and_then(|r| r.into_dimensions().ok());
                        let load = reader::whole_image(&file).map(|img| (img, own));
                        // Closed meanwhile: nothing waits for it.
                        if tx.send(load).is_ok() {
                            wake.request_repaint();
                        }
                    });
                w.state = match spawned {
                    Ok(_) => WholeState::Loading(rx),
                    Err(e) => WholeState::Failed(format!("could not start loading it ({e})")),
                };
            }
            WholeState::Loading(rx) => match rx.try_recv() {
                Ok(img) => {
                    w.state = match img.and_then(|(img, own)| {
                        let (ow, oh) = own.unwrap_or((img.width(), img.height()));
                        let max = ctx.input(|i| i.max_texture_side);
                        color_image(image::DynamicImage::ImageRgba8(img), max)
                            .map(|img| (img, vec2(ow as f32, oh as f32)))
                    }) {
                        Ok((img, own)) => WholeState::Ready(
                            ctx.load_texture(
                                "cargo-whole-screenshot",
                                img,
                                egui::TextureOptions::LINEAR,
                            ),
                            own,
                        ),
                        Err(e) => WholeState::Failed(e),
                    };
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    w.state = WholeState::Failed("loading it stopped".into());
                }
            },
            WholeState::Ready(..) | WholeState::Failed(_) => {}
        }
    }

    fn apply(&mut self, c: Click, cx: &mut Cx<'_>) {
        let msg = match c {
            Click::ViewDraft(id) => {
                self.viewing_draft = Some(id);
                return;
            }
            Click::WholeDraft(id) => {
                let Some(file) = self
                    .drafts
                    .iter()
                    .find(|d| d.id == id)
                    .and_then(|d| draft_source(&d.shot))
                else {
                    return;
                };
                self.viewing_draft = Some(id);
                self.whole = Some(Whole {
                    file,
                    state: WholeState::Wanted,
                });
                return;
            }
            Click::Delivered(keys) => match self.h.mark_delivered(&keys) {
                0 => "Nothing left to mark delivered there.".to_string(),
                n => format!("Marked {n} delivery(ies) done by hand. Undo puts them back."),
            },
            Click::Mark(id, how) => {
                self.h.mark(&id, how);
                match how {
                    Some(Manual::Done) => {
                        "Marked done by hand. A later end line in the log still wins."
                    }
                    Some(Manual::Abandoned) => {
                        "Marked abandoned by hand. A later end line in the log still wins."
                    }
                    None => "Hand mark cleared.",
                }
                .to_string()
            }
            Click::Remove(id) => {
                self.h.remove(&id);
                "Removed. Later log lines for it are ignored; Restore brings it back.".to_string()
            }
            Click::Restore(id) => {
                self.h.restore(&id);
                "Restored.".to_string()
            }
            Click::Scu(id, key, scu) => match (self.h.set_scu(&id, &key, scu), scu) {
                (true, Some(n)) => format!(
                    "Saved {n} SCU, typed in. An amount from the game log replaces it; Undo takes it back."
                ),
                (true, None) => "Typed-in amount cleared.".to_string(),
                (false, _) => "Nothing changed.".to_string(),
            },
            Click::UseShot(id, key) => {
                if self.h.use_shot_scu(&id, &key) {
                    "Now using the screenshot's amount. Undo puts your typed one back.".to_string()
                } else {
                    "Nothing changed.".to_string()
                }
            }
            Click::Name(pos, name) => match (self.h.name_place(pos, name.as_deref()), name) {
                (true, Some(n)) => format!(
                    "Named \"{n}\", by you. A name from a delivery line in the game log replaces it; Undo takes it back."
                ),
                (true, None) => "Name cleared.".to_string(),
                (false, _) => "Nothing changed.".to_string(),
            },
            Click::Fill(n, id) => {
                let Some(shot) = self.drafts.get(n).map(|d| d.shot.clone()) else {
                    return;
                };
                let filled = self.h.fill_from_shot(&id, &shot);
                // The draft stays while a contract it fits (an identical
                // one, say) would still gain something from it.
                self.recheck_drafts();
                if filled {
                    "Filled in from your screenshot. Undo takes it back; an amount from the game \
                     log replaces a screenshot's."
                        .to_string()
                } else {
                    "Nothing to fill in: the board already has it, or the contract changed."
                        .to_string()
                }
            }
            Click::SkipDraft(n) => {
                if n >= self.drafts.len() {
                    return;
                }
                let d = self.drafts.remove(n);
                self.h.mark_shots_seen(&d.shot.sources);
                if self.shown_draft == Some(d.id) {
                    self.shown_draft = None;
                }
                "Skipped. Those screenshots will not be offered again.".to_string()
            }
            Click::ShowDraft(n) => {
                let Some(d) = self.drafts.get(n) else {
                    return;
                };
                self.shown_draft = Some(d.id);
                if self.view != View::Plan {
                    self.view = View::Plan;
                    cx.prefs.set(PREF_VIEW, json!(self.view.key()));
                }
                "The contracts it could be are marked \"Could be this one\" below. Press \"Use \
                 for this contract\" on the right one."
                    .to_string()
            }
        };
        self.message = Some(msg);
    }

    /// Says when the board may be out of step with the game.
    fn banner(&self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(h) = self.health else { return };
        if h.resyncing {
            match h.resync_files {
                Some((done, total)) if total > 0 => {
                    let what = if done == 0 {
                        "Resync running: reading today's log first.".to_string()
                    } else {
                        format!(
                            "Resync running: today's log is read, the board is up to date for this \
                             launch. Log files: {done} of {total}."
                        )
                    };
                    sub(ui, what);
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total as f32)
                            .desired_width(320.0)
                            .show_percentage(),
                    );
                }
                _ => sub(ui, "Resync running: re-reading the game logs."),
            }
            return;
        }
        if !h.log_quiet() {
            return;
        }
        panel_frame().inner_margin(Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mins = h.quiet.as_secs() / 60;
            let what = if h.heard_live {
                format!("No new lines from Game.log for {mins} min, and {} contract(s) are open.", h.open)
            } else {
                format!("No lines from Game.log since the app started ({mins} min), and {} contract(s) are open.", h.open)
            };
            ui.label(RichText::new(what).color(theme::warning()));
            sub(
                ui,
                "Is the game running? Settings > Game log shows which file is followed. If you \
                 finished or dropped contracts while the app was closed, Resync reads the logs again.",
            );
            if secondary_button(ui, "Resync now").clicked() {
                cx.actions.push(Action::Replay(OBSERVER.into()));
            }
        });
        ui.add_space(6.0);
    }

    fn toolbar(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.horizontal_wrapped(|ui| {
            let before = self.view;
            tab_bar(
                ui,
                &mut self.view,
                &[
                    (View::Fly, "Fly"),
                    (View::Plan, "Plan"),
                    (View::Places, "By location"),
                    (View::Load, "Load plan"),
                ],
            );
            if self.view != before {
                cx.prefs.set(PREF_VIEW, json!(self.view.key()));
            }
            if self.view == View::Plan {
                ui.add_space(8.0);
                let changed = card::segmented(
                    ui,
                    &mut self.density,
                    &[(Density::Compact, "Compact"), (Density::Full, "Full")],
                );
                if changed {
                    cx.prefs.set(PREF_DENSITY, json!(self.density.key()));
                }
            }
            ui.add_space(16.0);
            let label = ui.label("Ship hold (SCU)").id;
            // Shows the hold in use; changing it types one in.
            let mut hold = self.hold();
            let r = ui
                .add(egui::DragValue::new(&mut hold).range(0..=10_000).speed(1.0))
                .labelled_by(label);
            if r.changed() {
                if let Some(m) = self.ship.as_ref().map(|s| s.model.clone()) {
                    // Kept for this ship; wins over its online, saved or
                    // built-in hold until "Use ship's hold".
                    self.h.set_hold(&m, Some(hold));
                    if let Some(s) = self.ship.as_mut() {
                        s.my_hold = (hold > 0).then_some(hold);
                    }
                    self.ship_scu = 0;
                    cx.prefs.set(PREF_SHIP_SCU, json!(0));
                } else {
                    self.ship_scu = hold;
                    cx.prefs.set(PREF_SHIP_SCU, json!(self.ship_scu));
                }
            }
            self.hold_note(ui, cx);
            if self.ship.is_none() {
                ui.add_space(16.0);
                self.ship_inline(ui);
            }
            ui.add_space(16.0);
            if self.route.carried_over > 0 && secondary_button(ui, "Clear carried over").clicked() {
                let n = self.h.clear_carried_over();
                self.message = Some(format!("Cleared {n} carried-over contract(s)."));
            }
            if !self.route.done.is_empty() && secondary_button(ui, "Clear finished").clicked() {
                let n = self.h.clear_finished();
                self.message = Some(format!("Cleared {n} finished contract(s)."));
            }
            let resync = ghost_button(ui, "Resync").on_hover_text(
                "Re-read today's log, and older logs back to your oldest open contract, to catch \
                 contracts that ended or moved while the app was not watching.",
            );
            if resync.clicked() {
                cx.actions.push(Action::Replay(OBSERVER.into()));
                self.message = Some(
                    "Resync started: reading the logs since your oldest open contract.".into(),
                );
            }
            let reading = self.scan_rx.is_some();
            let hover = match (&self.reader, &self.shot_folder) {
                (None, _) => {
                    "Reading screenshots uses the text reader built into Windows; it is not \
                     available on this system yet."
                        .to_string()
                }
                (_, None) => {
                    "Choose the folder your screenshots are saved in. The app then reads \
                     screenshots of your contract screen, on this PC, and offers the amounts and \
                     place names the game log lacks."
                        .to_string()
                }
                (_, Some(f)) => format!(
                    "Reads new screenshots in {f} taken since your oldest open contract, on this \
                     PC, and offers what it finds for contracts already on the board. Change the \
                     folder under More."
                ),
            };
            let label = if reading {
                "Reading screenshots\u{2026}"
            } else {
                "Read screenshots"
            };
            let read = ui
                .add_enabled(
                    !reading && self.reader.is_some(),
                    egui::Button::new(RichText::new(label).size(12.0)),
                )
                .on_hover_text(&hover)
                .on_disabled_hover_text(hover);
            if read.clicked() {
                if self.shot_folder.is_some() {
                    self.start_scan(ui.ctx(), false);
                } else {
                    self.pick_folder(cx, true);
                }
            }
            ui.menu_button(RichText::new("More").size(12.0), |ui| {
                let folder = ui.button("Choose screenshot folder").on_hover_text(
                    match &self.shot_folder {
                        Some(f) => format!("Now: {f}. The folder is only read."),
                        None => "The folder your screenshot tool saves into. It is only read."
                            .to_string(),
                    },
                );
                if folder.clicked() {
                    self.pick_folder(cx, false);
                }
                let mut on = self.watch.on;
                let auto = ui
                    .add_enabled(
                        self.reader.is_some(),
                        egui::Checkbox::new(&mut on, "Read new screenshots automatically"),
                    )
                    .on_hover_text(
                        "While this tab is open, checks the screenshot folder every few seconds \
                         and reads new screenshots of your contract screen. You still confirm \
                         each one.",
                    );
                if auto.changed() {
                    self.watch.on = on;
                    self.watch.restart();
                    cx.prefs.set(PREF_SHOT_WATCH, json!(if on { "on" } else { "off" }));
                }
                // Page owned by gc-travel (route "/travel-times").
                if ui
                    .button("Travel times")
                    .on_hover_text("Quantum travel times learned from your game log.")
                    .clicked()
                {
                    cx.actions.push(Action::Navigate("/travel-times".into()));
                }
                let full = ui.button("Full resync").on_hover_text(
                    "Re-read every saved game log. Slow; use it if the board still looks wrong after a Resync.",
                );
                if full.clicked() {
                    self.h.full_resync_next();
                    cx.actions.push(Action::Replay(OBSERVER.into()));
                    self.message =
                        Some("Full resync started: re-reading every saved game log.".into());
                }
            });
            if let Some(what) = self.undo {
                if secondary_button(ui, &format!("Undo {what}")).clicked() {
                    if let Some(w) = self.h.undo() {
                        self.message = Some(format!("Undid {w}."));
                    }
                }
            }
        });
    }

    fn fly(&self, ui: &mut Ui) -> Option<Click> {
        let r = &self.route;
        let next = route::next_stop(&self.stops, self.position.as_ref());
        let unload = next
            .map(|i| self.unload_lines(&self.stops[i].parcels))
            .unwrap_or_default();
        let click = next_card(
            ui,
            next.map(|i| (&self.stops[i], i)),
            &unload,
            self.stops.len(),
            self.position.as_ref(),
            self.tracked.as_deref(),
        );
        ui.add_space(8.0);
        hold_bar(ui, route::carrying_scu(r), self.hold());
        ui.add_space(8.0);
        if !r.hubs.is_empty() {
            panel(ui, "Route", |ui| {
                let mut n = 0;
                for (i, h) in r.hubs.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(6.0);
                    }
                    let ink = if h.carried_over {
                        theme::muted()
                    } else {
                        ui.visuals().strong_text_color()
                    };
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    ui.label(hub_job(&hub_title(i, h), font, ink));
                    for l in &h.legs {
                        n += 1;
                        leg_row(ui, n, l);
                    }
                }
            });
            ui.add_space(8.0);
        }
        notes(ui, r);
        click
    }

    fn plan(&mut self, ui: &mut Ui) -> Option<Click> {
        let mut click = None;
        let r = &self.route;
        if self.any_shot {
            shot_legend(ui);
        }
        ui.horizontal_wrapped(|ui| {
            stat_tile(ui, &r.missions.to_string(), "Active contracts", None);
            stat_tile(ui, &r.hubs.len().to_string(), "Pickups", None);
            stat_tile(ui, &r.dropoffs.to_string(), "Drop-offs", None);
            stat_tile(
                ui,
                &r.total_scu.to_string(),
                if r.shot_scu > 0 {
                    "SCU to move (part from screenshots)"
                } else if r.typed_scu > 0 {
                    "SCU to move (part typed in)"
                } else {
                    "SCU to move"
                },
                Some(theme::accent()),
            );
        });
        ui.add_space(8.0);
        // Four columns on a wide window, two on a narrow one.
        let per_row = if ui.available_width() >= 760.0 { 4 } else { 2 };
        let pick = self.shown().map(|n| {
            let ids: HashSet<String> = self.drafts[n]
                .fits
                .iter()
                .map(|f| f.mission_id.clone())
                .collect();
            (n, ids)
        });
        let pick_picture = pick.as_ref().map(|(n, _)| {
            let d = &self.drafts[*n];
            (d.id, &d.picture)
        });
        let mut cx = CardCx {
            labels: &self.stop_labels,
            shot: &self.shot_stops,
            edit: &mut self.scu_edit,
            open: &mut self.open_cards,
            full: self.density == Density::Full,
            pick: pick.as_ref().map(|(n, ids)| (*n, ids)),
            pick_picture,
            pictures: &self.pictures,
            textures: &mut self.textures,
            viewing: &mut self.viewing,
            sits: &self.load.sits,
        };
        for row in Stage::ALL.chunks(per_row) {
            ui.columns(per_row, |cols| {
                for (col, stage) in cols.iter_mut().zip(row) {
                    col.with_layout(Layout::top_down(Align::Min), |col| {
                        if let Some(c) = column(col, *stage, &self.cards, &mut cx) {
                            click = Some(c);
                        }
                    });
                }
            });
            ui.add_space(8.0);
        }
        if !self.removed.is_empty() {
            panel(ui, &format!("Removed ({})", self.removed.len()), |ui| {
                for (id, kind) in &self.removed {
                    ui.push_id(id, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(kind);
                            if ghost_button(ui, "Restore").clicked() {
                                click = Some(Click::Restore(id.clone()));
                            }
                        });
                    });
                }
            });
            ui.add_space(8.0);
        }
        notes(ui, r);
        click
    }

    fn by_location(&mut self, ui: &mut Ui) -> Option<Click> {
        let mut click = None;
        let open: Vec<&Place> = self.places.iter().filter(|p| p.open()).collect();
        let pick: u32 = open.iter().map(|p| p.pickup_totals().scu).sum();
        let drop: u32 = open.iter().map(|p| p.dropoff_totals().scu).sum();
        let unknown: usize = open.iter().map(|p| p.dropoff_totals().no_amount).sum();
        if self.any_shot {
            shot_legend(ui);
        }
        ui.horizontal_wrapped(|ui| {
            stat_tile(ui, &open.len().to_string(), "Places to visit", None);
            stat_tile(ui, &pick.to_string(), "SCU to pick up", None);
            stat_tile(
                ui,
                &drop.to_string(),
                "SCU to drop off",
                Some(theme::accent()),
            );
            stat_tile(ui, &unknown.to_string(), "Stops with no amount", None);
        });
        sub(
            ui,
            format!(
                "Places are told apart by the position on each stop's map marker (same position, \
                 same place). Names are learned on this PC from your own game logs: {} so far. \
                 Amounts come from the log unless marked \"typed in\". No order or distance is \
                 worked out here.",
                self.names_learned
            ),
        );
        ui.add_space(8.0);
        if self.places.is_empty() {
            sub(ui, "No open contracts.");
        }
        for (i, p) in self.places.iter().enumerate() {
            ui.push_id(("place", i), |ui| {
                if let Some(c) = place_panel(ui, p, &mut self.scu_edit, &mut self.name_edit) {
                    click = Some(c);
                }
            });
            ui.add_space(6.0);
        }
        notes(ui, &self.route);
        click
    }
}

/// One place: its name, then what to pick up and what to drop off.
fn place_panel(
    ui: &mut Ui,
    p: &Place,
    edit: &mut Option<ScuEdit>,
    name_edit: &mut Option<NameEdit>,
) -> Option<Click> {
    let mut click = None;
    panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut title = RichText::new(place(Some(&p.label), p.body.as_deref(), ""))
            .size(16.0)
            .strong();
        title = if p.open() {
            title.color(theme::ink_strong())
        } else {
            title.color(theme::muted())
        };
        ui.label(title).on_hover_text(p.source.label());
        // A place the log has not named can be named by hand, and so can a
        // drop-off named only from a title, which may be wrong for one stop
        // of several.
        let by_hand = match p.source {
            NameSource::Unnamed | NameSource::Hand => true,
            NameSource::Title => !p.dropoffs.is_empty(),
            _ => false,
        };
        if let Some(pos) = p.pos.filter(|_| by_hand) {
            ui.horizontal_wrapped(|ui| {
                let held = (p.source == NameSource::Hand).then_some(p.label.as_str());
                if let Some(c) = name_control(ui, name_edit, pos, held) {
                    click = Some(c);
                }
            });
        }
        match p.source {
            NameSource::Delivery => {}
            NameSource::Hand => sub(ui, "named by you"),
            NameSource::Shot => {
                card::tag(ui, "name from your contract screenshot", theme::shot());
            }
            NameSource::Title => sub(ui, "name from a contract title (inferred)"),
            NameSource::Unnamed => sub(ui, "no name in the log for this place yet"),
            NameSource::NotInLog => sub(
                ui,
                "no position or name in the log for these stops; Resync re-reads the markers",
            ),
        }
        for (verb, rows, totals) in [
            ("Pick up here", &p.pickups, p.pickup_totals()),
            ("Drop off here", &p.dropoffs, p.dropoff_totals()),
        ] {
            if rows.is_empty() {
                continue;
            }
            ui.add_space(4.0);
            ui.label(RichText::new(format!("{verb}: {}", totals.text())).strong());
            for r in rows {
                ui.push_id((verb, &r.mission_id, &r.drop_key), |ui| {
                    if let Some(c) = place_row(ui, r, edit) {
                        click = Some(c);
                    }
                });
            }
        }
    });
    click
}

/// One contract's work at a place, drawn like a Plan card line: the
/// contract on the left, the amount and where it came from on the right.
/// A screen reader hears the whole sentence, e.g. "To do: Stellar Medium
/// Haul, Waste, 75 SCU (typed in)".
fn place_row(ui: &mut Ui, r: &Row, edit: &mut Option<ScuEdit>) -> Option<Click> {
    let head = format!("{}: {}", if r.done { "Done" } else { "To do" }, r.contract);
    let mut full = head.clone();
    let mut words = head;
    if let Some(c) = &r.commodity {
        full.push_str(&format!(" \u{b7} {c}"));
        words.push_str(&format!(" \u{b7} {c}"));
    }
    full.push_str(&format!(" \u{b7} {}", r.amount_text()));
    let mut extra = String::new();
    if let Some((done, seen)) = r.progress.filter(|p| p.1 > 0) {
        extra.push_str(&format!(" \u{b7} picked up {done} of {seen}"));
    }
    if r.carried_over {
        extra.push_str(" \u{b7} carried over");
    }
    full.push_str(&extra);
    words.push_str(&extra);
    let muted = r.done || r.carried_over;
    let mut words = RichText::new(words);
    if muted {
        words = words.color(theme::muted());
    }
    let mut bits = Vec::new();
    if r.tracked {
        bits.push(Bit::Tag("tracked in game".into(), theme::success()));
    }
    if r.cargo_shot {
        bits.push(Bit::Tag("cargo from screenshot".into(), theme::shot()));
    }
    let ink = if muted { theme::muted() } else { theme::ink() };
    match r.scu {
        Some(s) => {
            bits.push(Bit::Amount(format!("{s} SCU"), ink));
            if r.scu_typed > 0 {
                let note = not_log_note(r.scu_typed, r.scu_shot);
                // Only part of it not from the log: say how much.
                let tag = if r.scu_typed >= s {
                    note.to_string()
                } else {
                    format!("{} {note}", r.scu_typed)
                };
                bits.push(Bit::Tag(tag, card::source_color(r.scu_shot)));
            }
            if r.no_amount > 0 {
                bits.push(Bit::Needs(
                    format!("+ {} stop(s) with no amount", r.no_amount),
                    None,
                ));
            }
        }
        None if r.done => bits.push(Bit::Tag("SCU not in the log".into(), theme::muted())),
        // A drop-off with no amount at all is for the player to fill in.
        None => bits.push(Bit::Needs(
            "SCU not in the log".into(),
            (!r.drop_key.is_empty())
                .then_some("No amount in the log: type it in from your contract manager."),
        )),
    }
    // Only a drop-off stop has an amount of its own, and the log's wins.
    let from_log = r.scu.is_some() && r.scu_typed == 0;
    let control = !r.drop_key.is_empty() && !r.done && !from_log;
    let editing = edit
        .as_ref()
        .is_some_and(|e| e.mission == r.mission_id && e.key == r.drop_key);
    let typed = r.scu.filter(|_| r.scu_typed > 0);
    let control =
        control.then_some(|ui: &mut Ui| scu_control(ui, edit, &r.mission_id, &r.drop_key, typed));
    let click = list_row(ui, words, &full, &bits, editing, control);
    let note = r
        .scu_seen
        .filter(|_| !r.done)
        .and_then(|n| shot_note(ui, n, &r.mission_id, &r.drop_key));
    click.or(note)
}

/// Under a stop whose typed-in amount a contract screenshot disagrees
/// with: an amber "Screenshot shows N SCU" and "Use screenshot amount".
/// The typed amount stays until the player picks the other.
fn shot_note(ui: &mut Ui, scu: u32, mission: &str, key: &str) -> Option<Click> {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(12.0);
        card::needs_you(ui, &format!("Screenshot shows {scu} SCU")).on_hover_text(
            "Your typed-in amount is kept. Your contract screenshot shows a different one;              check the contract manager.",
        );
        let b = card::small_button(ui, "Use screenshot amount", theme::shot(), false)
            .on_hover_text("Use the screenshot's amount for this stop. Undo takes it back.");
        b.clicked()
            .then(|| Click::UseShot(mission.to_string(), key.to_string()))
    })
    .inner
}

/// "Violet: filled from your contract screenshots", with a violet dot.
fn shot_legend(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 4.0, theme::shot());
        ui.label(
            RichText::new("Violet: filled from your contract screenshots")
                .size(12.0)
                .color(theme::muted()),
        );
    });
    ui.add_space(4.0);
}

/// True when some value on the board came from a contract screenshot: a
/// pickup, a place name, an amount, cargo, or a stop not placed yet.
fn any_shot(cards: &[Card], places: &[Place]) -> bool {
    let card = |c: &Card| {
        card::pickup_from_shot(c)
            || c.cargo_shot
            || !c.loose.is_empty()
            || c.stops
                .iter()
                .any(|s| matches!(s.amount, Some((_, AmountFrom::Shot))))
    };
    let place = |p: &Place| {
        p.source == NameSource::Shot
            || p.pickups
                .iter()
                .chain(&p.dropoffs)
                .any(|r| r.scu_shot > 0 || r.cargo_shot)
    };
    cards.iter().filter(|c| c.outcome.is_none()).any(card) || places.iter().any(place)
}

/// A compact card's route line: the parts a contract screenshot filled in
/// are violet (the hover says so in words), the rest `ink`.
fn route_job(lead: &str, r: &card::RouteLine, size: f32, ink: Color32) -> egui::text::LayoutJob {
    let font = egui::FontId::proportional(size);
    let mut job = egui::text::LayoutJob::default();
    let mut add = |text: &str, shot: bool| {
        let color = if shot { theme::shot() } else { ink };
        job.append(text, 0.0, egui::TextFormat::simple(font.clone(), color));
    };
    add(lead, false);
    add(&r.from, r.from_shot);
    add(" \u{2192} ", false);
    add(&r.to, r.to_shot);
    add(&r.cargo, r.cargo_shot);
    job
}

/// Below this width a list row puts its amount and controls on a line of
/// their own, so they never push its words off the left edge.
const ROW_STACK_W: f32 = 520.0;

/// One piece at the right of a list row.
enum Bit {
    /// "75 SCU", in the ink the Plan cards use for amounts.
    Amount(String, Color32),
    /// A small coloured word, as on the cards ("typed in").
    Tag(String, Color32),
    /// An amber "!" and words, with an optional hover text.
    Needs(String, Option<&'static str>),
}

fn draw_bit(ui: &mut Ui, b: &Bit) {
    match b {
        Bit::Amount(t, c) => {
            ui.label(RichText::new(t).size(13.0).color(*c));
        }
        Bit::Tag(t, c) => {
            card::tag(ui, t, *c);
        }
        Bit::Needs(t, hover) => {
            let r = card::needs_you(ui, t);
            if let Some(h) = hover {
                r.on_hover_text(*h);
            }
        }
    }
}

/// A row of the By location and Fly lists, laid out like a Plan card
/// line: `words` at the left, cut short when long (the whole of `full`
/// on hover), then `bits` and `control` at the right. `full` is also the
/// row's accessible label, so a screen reader hears the whole sentence.
/// In a narrow column, or while `stacked` (a field being typed in), the
/// bits and control go on a second line that wraps, left to right.
fn list_row(
    ui: &mut Ui,
    words: impl Into<egui::WidgetText>,
    full: &str,
    bits: &[Bit],
    stacked: bool,
    control: Option<impl FnOnce(&mut Ui) -> Option<Click>>,
) -> Option<Click> {
    let w = ui.available_width();
    if stacked || w < ROW_STACK_W {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            row_words(ui, words, full);
        });
        if bits.is_empty() && control.is_none() {
            return None;
        }
        return ui
            .horizontal_wrapped(|ui| {
                ui.add_space(12.0);
                for b in bits {
                    draw_bit(ui, b);
                }
                control.and_then(|c| c(ui))
            })
            .inner;
    }
    let h = ui.spacing().interact_size.y.max(LINE_H);
    ui.allocate_ui_with_layout(vec2(w, h), Layout::right_to_left(Align::Center), |ui| {
        let click = control.and_then(|c| c(ui));
        for b in bits.iter().rev() {
            draw_bit(ui, b);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(12.0);
            row_words(ui, words, full);
        });
        click
    })
    .inner
}

/// The words of a list row, cut short to fit, with `full` on hover and as
/// what a screen reader hears.
fn row_words(ui: &mut Ui, words: impl Into<egui::WidgetText>, full: &str) {
    let resp = ui
        .add(
            egui::Label::new(words)
                .truncate()
                .show_tooltip_when_elided(false),
        )
        .on_hover_text(full);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, full));
}

/// "Name this place": a button, then a field with Save and Cancel. Saving
/// an empty field takes a hand name away.
fn name_control(
    ui: &mut Ui,
    edit: &mut Option<NameEdit>,
    pos: Pos,
    held: Option<&str>,
) -> Option<Click> {
    let Some(e) = edit.as_mut().filter(|e| e.pos == pos) else {
        let label = if held.is_some() {
            "Rename"
        } else {
            "Name this place"
        };
        let b = ghost_button(ui, label).on_hover_text(
            "The log has no name for this place. Type the station's name from your contract \
             manager; it shows as \"named by you\" for every contract that stops here, and a \
             name from a delivery line in the log replaces it.",
        );
        if b.clicked() {
            *edit = Some(NameEdit {
                pos,
                text: held.unwrap_or_default().to_string(),
            });
        }
        return None;
    };
    let label = ui.label("Place name").id;
    let field = ui
        .add(
            egui::TextEdit::singleline(&mut e.text)
                .desired_width(220.0)
                .char_limit(MAX_PLACE_NAME),
        )
        .labelled_by(label);
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let save = secondary_button(ui, "Save name").clicked() || enter;
    let cancel = ghost_button(ui, "Cancel").clicked();
    if save {
        let name = Some(e.text.trim().to_string()).filter(|n| !n.is_empty());
        *edit = None;
        return Some(Click::Name(pos, name));
    }
    if cancel {
        *edit = None;
    }
    None
}

/// "Type in SCU" for one stop: a button, then a small field with Save and
/// Cancel. Saving an empty field or 0 clears the typed amount.
fn scu_control(
    ui: &mut Ui,
    edit: &mut Option<ScuEdit>,
    mission: &str,
    key: &str,
    typed: Option<u32>,
) -> Option<Click> {
    let Some(e) = edit
        .as_mut()
        .filter(|e| e.mission == mission && e.key == key)
    else {
        let label = if typed.is_some() {
            "Change SCU"
        } else {
            "Type in SCU"
        };
        let b = ghost_button(ui, label).on_hover_text(
            "The log has no amount for this stop. Type the SCU from your contract manager; it \
             shows as \"typed in\", and an amount from the log replaces it.",
        );
        if b.clicked() {
            *edit = Some(ScuEdit {
                mission: mission.to_string(),
                key: key.to_string(),
                text: typed.map(|t| t.to_string()).unwrap_or_default(),
            });
        }
        return None;
    };
    let label = ui.label("SCU").id;
    let field = ui
        .add(
            egui::TextEdit::singleline(&mut e.text)
                .desired_width(64.0)
                .hint_text("0"),
        )
        .labelled_by(label);
    e.text.retain(|c| c.is_ascii_digit());
    e.text.truncate(6);
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let save = secondary_button(ui, "Save").clicked() || enter;
    let cancel = ghost_button(ui, "Cancel").clicked();
    if save {
        let scu = e
            .text
            .parse::<u32>()
            .ok()
            .map(|v| v.min(MAX_TYPED_SCU))
            .filter(|v| *v > 0);
        let click = Click::Scu(mission.to_string(), key.to_string(), scu);
        *edit = None;
        return Some(click);
    }
    if cancel {
        *edit = None;
    }
    None
}

fn sub(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(12.0).color(theme::muted()));
}

fn place(name: Option<&str>, body: Option<&str>, missing: &str) -> String {
    match (name, body) {
        (Some(n), Some(b)) if !n.contains(b) => format!("{n} ({b})"),
        (Some(n), _) => n.to_string(),
        (None, _) => missing.to_string(),
    }
}

/// A stop group's title, strong, with "(from screenshot)" in violet.
fn hub_job(title: &str, font: egui::FontId, ink: Color32) -> egui::text::LayoutJob {
    const NOTE: &str = "(from screenshot)";
    let mut job = egui::text::LayoutJob::default();
    let mut add = |text: &str, color: Color32| {
        if !text.is_empty() {
            job.append(text, 0.0, egui::TextFormat::simple(font.clone(), color));
        }
    };
    match title.find(NOTE) {
        Some(at) => {
            add(&title[..at], ink);
            add(NOTE, theme::shot());
            add(&title[at + NOTE.len()..], ink);
        }
        None => add(title, ink),
    }
    job
}

fn hub_title(i: usize, h: &Hub) -> String {
    let from = place(h.pickup.as_deref(), h.body.as_deref(), "Pickup not in log");
    let from = match (&h.pickup, h.shot_pickups.as_slice()) {
        (Some(_), _) if h.pickup_shot => format!("Pick up at {from} (from screenshot)"),
        (Some(_), _) => format!("Pick up at {from}"),
        (None, []) => from,
        (None, names) => format!(
            "Pick up at {} places (from screenshot): {}",
            names.len(),
            names.join(", ")
        ),
    };
    format!("Stop group {}: {from} \u{b7} {} SCU", i + 1, h.collect_scu)
}

fn leg_row(ui: &mut Ui, n: usize, l: &Leg) {
    let to = place(
        l.dropoff.as_deref(),
        l.body.as_deref(),
        "drop-off not in log yet",
    );
    // The sentence a screen reader hears; the row shows the amount and
    // its source at the right instead, as the Plan cards do.
    let ink = if l.carried_over {
        theme::muted()
    } else {
        theme::ink()
    };
    let mut bits = Vec::new();
    let (text, words) = match (l.scu, &l.commodity) {
        (Some(scu), Some(c)) => {
            bits.push(Bit::Amount(format!("{scu} SCU"), ink));
            let mut text = format!("{n}. Drop {scu} SCU {c} at {to}");
            if l.typed {
                let how = not_log_note(1, u32::from(l.shot));
                text.push_str(&format!(" ({how})"));
                bits.push(Bit::Tag(how.into(), card::source_color(u32::from(l.shot))));
            }
            (text, format!("{n}. Drop {c} at {to}"))
        }
        _ => {
            let text = format!("{n}. {to}: cargo not picked up yet");
            (text.clone(), text)
        }
    };
    let mut tail = l.contract_type.clone();
    if let Some(rw) = &l.reward {
        tail.push_str(&format!(" \u{b7} {rw}"));
    }
    if l.carried_over {
        tail.push_str(" \u{b7} carried over");
    }
    // The words in body text, then the contract in small grey text.
    let body = egui::TextStyle::Body.resolve(ui.style());
    let words_ink = if l.carried_over {
        theme::muted()
    } else {
        ui.visuals().text_color()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(&words, 0.0, egui::TextFormat::simple(body, words_ink));
    job.append(
        &tail,
        8.0,
        egui::TextFormat::simple(egui::FontId::proportional(12.0), theme::muted()),
    );
    let full = format!("{text} \u{b7} {tail}");
    list_row(
        ui,
        job,
        &full,
        &bits,
        false,
        None::<fn(&mut Ui) -> Option<Click>>,
    );
}

/// Splits "75 SCU Waste (typed in)" into "75 SCU Waste" and "typed in".
/// The Fly card's items are written that way by [`route::stops`]; an item
/// with no note from there is from the log.
fn split_note(item: &str) -> (&str, Option<&str>) {
    for note in ["typed in or from screenshot", "from screenshot", "typed in"] {
        if let Some(what) = item
            .strip_suffix(')')
            .and_then(|i| i.strip_suffix(note))
            .and_then(|i| i.strip_suffix(" ("))
        {
            return (what, Some(note));
        }
    }
    (item, None)
}

fn next_card(
    ui: &mut Ui,
    next: Option<(&Stop, usize)>,
    unload: &[String],
    total: usize,
    at: Option<&Position>,
    tracked: Option<&str>,
) -> Option<Click> {
    let mut click = None;
    panel_frame().inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let Some((s, i)) = next else {
            ui.label(RichText::new("No stop to fly to").size(18.0).strong());
            sub(
                ui,
                "Every named stop is done, or the log has not named one yet.",
            );
            if let Some(t) = tracked {
                sub(ui, format!("Tracked in game: {t}"));
            }
            return;
        };
        let here = at.is_some_and(|p| p.at(&s.place));
        let head = match (here, s.kind) {
            (true, _) => "You are here",
            (false, StopKind::Pickup) => "Next: pick up",
            (false, StopKind::Dropoff) => "Next: drop off",
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(head).size(12.0).color(theme::accent()));
            if s.tracked {
                ui.label(
                    RichText::new("tracked in game")
                        .size(12.0)
                        .color(theme::success()),
                );
            }
        });
        ui.label(
            RichText::new(place(Some(&s.place), s.body.as_deref(), ""))
                .size(22.0)
                .strong()
                .color(theme::ink_strong()),
        );
        if s.shot {
            card::tag(ui, "name from your contract screenshot", theme::shot());
        }
        let verb = match s.kind {
            StopKind::Pickup => "Pick up",
            StopKind::Dropoff => "Drop",
        };
        // Each item's source as a small tag, as on the Plan cards; the
        // whole sentence is what a screen reader hears.
        let full = format!("{verb}: {}", s.items.join(", "));
        let body = egui::TextStyle::Body.resolve(ui.style());
        let ink = ui.visuals().text_color();
        let mut job = egui::text::LayoutJob::default();
        job.append(&format!("{verb}: "), 0.0, egui::TextFormat::simple(body.clone(), ink));
        for (k, item) in s.items.iter().enumerate() {
            let (what, note) = split_note(item);
            let lead = if k > 0 { ", " } else { "" };
            job.append(
                &format!("{lead}{what}"),
                0.0,
                egui::TextFormat::simple(body.clone(), ink),
            );
            if let Some(note) = note {
                let shot = u32::from(note.contains("screenshot"));
                job.append(
                    note,
                    6.0,
                    egui::TextFormat::simple(
                        egui::FontId::proportional(12.0),
                        card::source_color(shot),
                    ),
                );
            }
        }
        let resp = ui.label(job);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &full));
        // Where the load plan put what comes off here.
        for u in unload {
            ui.label(RichText::new(u).color(theme::ink_strong()));
        }
        let left = total.saturating_sub(i + 1);
        sub(
            ui,
            format!("Stop {} of {total} \u{b7} {left} after this", i + 1),
        );
        match at {
            Some(p) => sub(
                ui,
                match p.places.last() {
                    Some(l) => format!("You are at {l}, reported by {}.", p.source),
                    None => format!("Location from {}.", p.source),
                },
            ),
            None => sub(
                ui,
                "Location: not known. Advances as the log reports pickups and deliveries; \
                 live location needs Game telemetry (Settings).",
            ),
        }
        if let Some(t) = tracked {
            sub(ui, format!("Tracked in game: {t}"));
        }
        if !s.parcels.is_empty() {
            ui.add_space(4.0);
            let b = secondary_button(ui, "Mark delivered here").on_hover_text(
                "The game says it is delivered but the log did not? Mark it by hand; Undo puts it back.",
            );
            if b.clicked() {
                click = Some(Click::Delivered(s.parcels.clone()));
            }
        }
    });
    click
}

fn hold_bar(ui: &mut Ui, carrying: u32, hold: u32) {
    ui.horizontal(|ui| {
        if hold == 0 {
            ui.label(format!("Carrying about {carrying} SCU"));
            sub(
                ui,
                "(inferred from the log; set your ship hold to see the fill)",
            );
            return;
        }
        let frac = carrying as f32 / hold as f32;
        let color = if carrying > hold {
            theme::warning()
        } else {
            theme::accent()
        };
        ui.label(format!("Hold: about {carrying} / {hold} SCU"));
        ui.add(
            egui::ProgressBar::new(frac.min(1.0))
                .desired_width(220.0)
                .fill(color),
        );
        if carrying > hold {
            sub(ui, "more than the hold: more than one load");
        } else {
            sub(ui, "inferred from the log");
        }
    });
}

/// Extra marks on a Plan card, for matching a screenshot to its contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Look {
    /// The screenshot being placed could be this contract: a 2 px violet
    /// outline, a "Could be this one" tag, and the card open.
    candidate: bool,
    /// A picture of the contract screen is saved with it: a small picture
    /// icon on the closed card.
    has_picture: bool,
}

/// What the Plan cards share while they are drawn.
struct CardCx<'a> {
    labels: &'a HashMap<(String, String), String>,
    /// Drop-off stops whose place a contract screenshot named.
    shot: &'a HashSet<(String, String)>,
    edit: &'a mut Option<ScuEdit>,
    /// Cards the player opened.
    open: &'a mut HashSet<String>,
    /// "Full": every card open (Done rows still open one at a time).
    full: bool,
    /// The draft being placed (its number) and the contracts it could be.
    pick: Option<(usize, &'a HashSet<String>)>,
    /// That draft's id and its picture, shown on each card it could be.
    pick_picture: Option<(u64, &'a DraftPicture)>,
    /// Contracts with a picture of their screen.
    pictures: &'a HashMap<String, PictureFile>,
    /// Pictures loaded so far.
    textures: &'a mut HashMap<String, Loaded>,
    /// Set when a picture is clicked: it is shown large.
    viewing: &'a mut Option<String>,
    /// Where each open contract's cargo sits in the load plan.
    sits: &'a HashMap<String, String>,
}

fn column(ui: &mut Ui, stage: Stage, cards: &[Card], cx: &mut CardCx<'_>) -> Option<Click> {
    let mut click = None;
    let mine: Vec<&Card> = cards.iter().filter(|c| c.stage == stage).collect();
    ui.horizontal(|ui| {
        card::status_shape(ui, stage, None);
        ui.label(
            RichText::new(format!("{} ({})", stage.label(), mine.len()))
                .strong()
                .color(card::stage_color(stage)),
        );
    });
    if mine.is_empty() {
        sub(ui, "None");
    }
    for c in mine {
        ui.push_id(&c.mission_id, |ui| {
            let look = Look {
                candidate: cx.pick.is_some_and(|(_, ids)| ids.contains(&c.mission_id)),
                has_picture: cx.pictures.contains_key(&c.mission_id),
            };
            if let Some(k) = contract_card(ui, c, look, cx) {
                click = Some(k);
            }
        });
        ui.add_space(4.0);
    }
    click
}

/// "completed", "completed, set by you", "abandoned".
fn outcome_text(c: &Card) -> String {
    match c.outcome {
        Some(o) if c.set_by_you && !c.ended_in_log => format!("{}, set by you", o.label()),
        Some(o) => o.label().to_string(),
        None => "done".to_string(),
    }
}

/// One contract on the Plan board. Closed, an open contract is two lines
/// and a Done one is one line; open, it shows everything the log knows.
fn contract_card(ui: &mut Ui, c: &Card, look: Look, cx: &mut CardCx<'_>) -> Option<Click> {
    let mut click = None;
    let done = c.stage == Stage::Done;
    let editing = cx.edit.as_ref().is_some_and(|e| e.mission == c.mission_id);
    // Open whatever the player says: Full (not for Done rows), a candidate,
    // or an amount being typed in.
    let held = look.candidate || editing || (cx.full && !done);
    let open = held || cx.open.contains(&c.mission_id);
    let v = card::volume(c);
    let mut toggle = false;
    let mut frame = panel_frame().inner_margin(Margin::symmetric(10, 6));
    if look.candidate {
        frame = frame.stroke(Stroke::new(2.0, theme::shot()));
    }
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        if look.candidate {
            ui.horizontal_wrapped(|ui| {
                // The screenshot first, beside the button, to compare with
                // this card's details.
                if let Some((id, pic)) = cx.pick_picture {
                    if draft_thumbnail(ui, pic) {
                        click = Some(Click::ViewDraft(id));
                    }
                }
                card::tag(ui, "Could be this one", theme::shot());
                let b = primary_button(ui, "Use for this contract").on_hover_text(
                    "Fill this contract in from the screenshot. Undo takes it back.",
                );
                if let Some((n, _)) = cx.pick.filter(|_| b.clicked()) {
                    click = Some(Click::Fill(n, c.mission_id.clone()));
                }
            });
        }
        // Line 1: status, type, then (from the right) caret, menu, amount.
        let w = ui.available_width();
        let line = ui.allocate_ui_with_layout(
            vec2(w, LINE_H),
            Layout::right_to_left(Align::Center),
            |ui| {
                if !held && card::caret_button(ui, open).clicked() {
                    toggle = true;
                }
                let menu = card::dots_button(ui, "Fix by hand").on_hover_text(
                    "Fix by hand: when the game and the log disagree, mark it delivered, done or \
                     abandoned, or remove it.",
                );
                if let Some(k) = fix_menu(&menu, c) {
                    click = Some(k);
                }
                if done {
                    card::tag(ui, &outcome_text(c), theme::muted());
                } else if v.total > 0 {
                    if let Some(note) = v.note() {
                        card::tag(ui, note, card::source_color(v.shot));
                    }
                    ui.label(
                        RichText::new(format!("{} / {} SCU delivered", v.delivered, v.total))
                            .size(13.0)
                            .color(theme::ink()),
                    );
                } else if c.details_known {
                    card::needs_you(ui, "SCU not in the log");
                } else {
                    card::tag(ui, "details not in the log yet", theme::muted());
                }
                // Shown on a closed card only, so a click opens it. An open
                // contract has it on its second line, where there is room.
                if done && look.has_picture && !open && card::picture_icon(ui).clicked() {
                    toggle = true;
                }
                let left = menu.rect.left();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    card::status_shape(ui, c.stage, c.outcome);
                    if done {
                        let r = card::route_parts(c, cx.labels, cx.shot);
                        let size = egui::TextStyle::Body.resolve(ui.style()).size;
                        let lead = format!("{} \u{b7} ", c.contract_type);
                        ui.add(
                            egui::Label::new(route_job(&lead, &r, size, theme::muted()))
                                .truncate()
                                .show_tooltip_when_elided(false),
                        )
                        .on_hover_text(r.full);
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&c.contract_type)
                                    .strong()
                                    .color(theme::ink_strong()),
                            )
                            .truncate(),
                        );
                    }
                });
                left
            },
        );
        // The top line, up to the menu, opens and closes the card too.
        if !held {
            let r = line.response.rect;
            let hit = Rect::from_min_max(r.min, egui::pos2(line.inner - 4.0, r.max.y));
            let head = ui
                .interact(hit, ui.scope_id().with("head"), Sense::CLICK)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "{} \u{b7} {}",
                    c.contract_type,
                    card::status_words(c.stage, c.outcome)
                ));
            if head.clicked() {
                toggle = true;
            }
        }
        // Line 2 (open contracts): the route in short, then what is left.
        if !done {
            ui.allocate_ui_with_layout(
                vec2(w, LINE_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if look.has_picture && !open && card::picture_icon(ui).clicked() {
                        toggle = true;
                    }
                    if v.missing > 0 && !open {
                        let b = card::small_button(
                            ui,
                            &format!("Add amounts ({})", v.missing),
                            theme::warning(),
                            true,
                        )
                        .on_hover_text(
                            "Stops with no amount in the log. Opens the card so you can type \
                             each one in from your contract manager.",
                        );
                        if b.clicked() {
                            cx.open.insert(c.mission_id.clone());
                        }
                    } else if c.stops_total > 0 {
                        ui.label(
                            RichText::new(format!("{} of {} stops", c.stops_done, c.stops_total))
                                .size(12.0)
                                .color(theme::muted()),
                        );
                        card::step_meter(
                            ui,
                            c.stops_done,
                            c.stops_total,
                            card::stage_color(c.stage),
                        );
                    }
                    if c.carried_over {
                        card::needs_you(ui, "carried over").on_hover_text(
                            "From an earlier game launch: check your contract manager and clear \
                             it if it is gone.",
                        );
                    } else if c.check_in_game() {
                        card::needs_you(ui, "check in game")
                            .on_hover_text("No news for a while: check in game.");
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add_space(18.0);
                        let r = card::route_parts(c, cx.labels, cx.shot);
                        ui.add(
                            egui::Label::new(route_job("", &r, 12.0, theme::muted()))
                                .truncate()
                                .show_tooltip_when_elided(false),
                        )
                        .on_hover_text(r.full);
                    });
                },
            );
        }
        if open {
            ui.add_space(4.0);
            if let Some(k) = card_details(ui, c, cx) {
                click = Some(k);
            }
            if look.has_picture {
                ui.add_space(4.0);
                thumbnail(ui, &c.mission_id, cx);
            }
        }
    });
    if toggle && !cx.open.remove(&c.mission_id) {
        cx.open.insert(c.mission_id.clone());
    }
    click
}

/// The picture of contract `id`'s screen, about 96 px tall; a click shows
/// it large. Loaded once, and again only when the file changes.
fn thumbnail(ui: &mut Ui, id: &str, cx: &mut CardCx<'_>) {
    let Some(file) = cx.pictures.get(id) else {
        return;
    };
    let Some(t) = texture(ui.ctx(), cx.textures, id, file) else {
        sub(ui, "Picture could not be loaded");
        return;
    };
    if picture_button(
        ui,
        &t,
        "Show the picture larger",
        "Picture of the contract screen, cut from your screenshot. Click to enlarge.",
    ) {
        *cx.viewing = Some(id.to_string());
    }
}

/// A picture shown large in a viewport of `room`, labelled `label` for
/// screen readers, that can be zoomed and moved:
///
/// - a row of buttons above it: "Fit" (the whole picture), "100%" (one of
///   the screenshot's own pixels per screen point), "Zoom in", "Zoom
///   out", and "Zoom to contract panel" when `part` (where the panel is,
///   in pixels held) is known; and how far it is zoomed;
/// - the mouse wheel (or Ctrl and the wheel, or a pinch) zooms about the
///   pointer, a drag moves it, a double click goes between Fit and 100%;
/// - keys: + and - zoom, 0 fits, the arrow keys move it.
///
/// `full` is the scale at 100%: how many of the screenshot's pixels each
/// pixel held stands for (a 5120 wide screenshot is held at 2560, so 2).
/// It zooms from fitted up to [`zoom::MAX_ZOOM`] times that, and cannot
/// be moved out of view.
fn zoom_picture(
    ui: &mut Ui,
    t: &egui::TextureHandle,
    room: egui::Vec2,
    label: &str,
    z: &mut Zoom,
    full: f32,
    part: Option<Rect>,
) {
    if z.image != Some(t.id()) {
        *z = Zoom {
            image: Some(t.id()),
            manual: None,
        };
    }
    let image = t.resolution_vec2().max(vec2(1.0, 1.0));
    let full = if full.is_finite() && full > 0.0 {
        full
    } else {
        1.0
    };
    let fit = zoom::fit_scale(image, room);
    let limits = zoom::limits(fit, full);
    let mut asks = Vec::new();
    // The row above the picture.
    ui.horizontal(|ui| {
        if secondary_button(ui, "Fit")
            .on_hover_text("Shows the whole picture (0 key or a double click)")
            .clicked()
        {
            asks.push(ZoomAsk::Fit);
        }
        if secondary_button(ui, "100%")
            .on_hover_text("One pixel of your screenshot per screen point (a double click)")
            .clicked()
        {
            asks.push(ZoomAsk::Full);
        }
        if secondary_button(ui, "Zoom in")
            .on_hover_text("Zooms in (+ key or the mouse wheel)")
            .clicked()
        {
            asks.push(ZoomAsk::By(zoom::STEP, room / 2.0));
        }
        if secondary_button(ui, "Zoom out")
            .on_hover_text("Zooms out (- key or the mouse wheel)")
            .clicked()
        {
            asks.push(ZoomAsk::By(1.0 / zoom::STEP, room / 2.0));
        }
        if let Some(p) = part {
            if secondary_button(ui, "Zoom to contract panel")
                .on_hover_text("Fills the view with the contract panel")
                .clicked()
            {
                asks.push(ZoomAsk::Part(p));
            }
        }
        // How far it is zoomed. A change shows at the next frame, asked
        // for below.
        let scale = z.manual.map_or(fit, |(s, _)| s);
        ui.label(format!("Zoom: {}%", (scale / full * 100.0).round()))
            .on_hover_text("100% is one pixel of your screenshot per screen point");
    });
    let (view, resp) = ui.allocate_exact_size(room, Sense::click_and_drag());
    // The wheel, a pinch and the keys: only while the view is open, which
    // is while this is drawn.
    let pointer = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| view.contains(*p))
        .map(|p| p - view.min);
    if let Some(at) = pointer {
        let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let by = pinch * (wheel / 200.0).exp();
        if (by - 1.0).abs() > 1e-4 {
            asks.push(ZoomAsk::By(by, at));
        }
    }
    if resp.double_clicked() {
        let at = pointer.unwrap_or(room / 2.0);
        asks.push(if z.manual.is_none() {
            ZoomAsk::By(full / fit, at)
        } else {
            ZoomAsk::Fit
        });
    } else if resp.dragged() {
        asks.push(ZoomAsk::Pan(resp.drag_delta()));
    }
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(if resp.dragged() {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::Grab
        });
    }
    ui.input(|i| {
        if i.modifiers.command {
            return;
        }
        if i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) {
            asks.push(ZoomAsk::By(zoom::STEP, room / 2.0));
        }
        if i.key_pressed(egui::Key::Minus) {
            asks.push(ZoomAsk::By(1.0 / zoom::STEP, room / 2.0));
        }
        if i.key_pressed(egui::Key::Num0) {
            asks.push(ZoomAsk::Fit);
        }
        const STEP: f32 = 80.0;
        for (key, by) in [
            (egui::Key::ArrowLeft, vec2(STEP, 0.0)),
            (egui::Key::ArrowRight, vec2(-STEP, 0.0)),
            (egui::Key::ArrowUp, vec2(0.0, STEP)),
            (egui::Key::ArrowDown, vec2(0.0, -STEP)),
        ] {
            if i.key_pressed(key) {
                asks.push(ZoomAsk::Pan(by));
            }
        }
    });
    if !asks.is_empty() {
        ui.ctx().request_repaint();
    }
    for ask in asks {
        let (scale, offset) = z.manual.unwrap_or((fit, zoom::centred(image, fit, room)));
        let next = match ask {
            ZoomAsk::Fit => None,
            ZoomAsk::Full => {
                let to = full.clamp(limits.0, limits.1);
                Some((to, zoom::zoom_about(offset, scale, to, room / 2.0)))
            }
            ZoomAsk::By(by, at) => {
                let to = (scale * by).clamp(limits.0, limits.1);
                Some((to, zoom::zoom_about(offset, scale, to, at)))
            }
            ZoomAsk::Part(p) => Some(zoom::fit_part(p, image, room, limits)),
            ZoomAsk::Pan(by) => Some((scale, offset + by)),
        };
        z.manual = next
            // Back at fitted: fitted again, so it follows the window.
            .filter(|(s, _)| (s - fit).abs() > fit * 1e-4)
            .map(|(s, o)| (s, zoom::clamp_offset(o, image * s, room)));
    }
    // The window may have changed size since.
    let (scale, offset) = match z.manual {
        Some((s, o)) => {
            let s = s.clamp(limits.0, limits.1);
            (s, zoom::clamp_offset(o, image * s, room))
        }
        None => (fit, zoom::centred(image, fit, room)),
    };
    if z.manual.is_some() {
        z.manual = Some((scale, offset));
    }
    let shown = Rect::from_min_size(view.min + offset, image * scale);
    ui.painter_at(view).image(
        t.id(),
        shown,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
    // The picture as seen, for screen readers (and tests).
    ui.interact(
        shown.intersect(view),
        resp.id.with("picture"),
        Sense::hover(),
    )
    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
}

/// The screenshot a draft was read from: the one its panel was found on,
/// else the newest of its screenshots.
fn draft_source(shot: &Shot) -> Option<PathBuf> {
    shot.panel
        .as_ref()
        .map(|p| p.file.clone())
        .or_else(|| shot.newest.clone())
}

/// "Show the whole screenshot", turned off when the screenshot is not
/// there. True when clicked.
fn whole_button(ui: &mut Ui, source: Option<&Path>) -> bool {
    let there = source.is_some_and(Path::is_file);
    let b = ui
        .add_enabled_ui(there, |ui| {
            secondary_button(ui, "Show the whole screenshot")
        })
        .inner;
    let b = match source {
        _ if there => b.on_hover_text(
            "Shows the whole screenshot this was read from, on this PC only. It can show chat \
             and other players' names.",
        ),
        Some(_) => b.on_disabled_hover_text("The original screenshot is no longer in its folder"),
        None => {
            b.on_disabled_hover_text("Filled in before the app kept which screenshot it came from")
        }
    };
    b.clicked()
}

/// "Contract offer from Ruin Station, on 2 screenshot(s)".
fn draft_title(shot: &Shot) -> String {
    let from = match shot.pickups.as_slice() {
        [_, _, ..] => format!(" from {} pickups", shot.pickups.len()),
        _ => shot
            .pickup
            .as_deref()
            .map_or_else(String::new, |p| format!(" from {p}")),
    };
    let kind = if shot.offer {
        "Contract offer"
    } else {
        "Contract"
    };
    format!("{kind}{from}, on {} screenshot(s)", shot.files)
}

/// A draft's picture as a thumbnail, when it is ready. True when clicked
/// (show it large).
fn draft_thumbnail(ui: &mut Ui, pic: &DraftPicture) -> bool {
    let DraftPicture::Ready(t) = pic else {
        return false;
    };
    picture_button(
        ui,
        t,
        "Show the contract screenshot larger",
        "Picture of the contract panel, cut from your screenshot. Compare it with the \
         contract's details, and click to enlarge.",
    )
}

/// Why a draft has no picture (yet), in a small grey line. Nothing when it
/// has one. `cutting`: pictures are being cut now.
fn draft_picture_note(ui: &mut Ui, pic: &DraftPicture, cutting: bool) {
    match pic {
        DraftPicture::Ready(_) => {}
        DraftPicture::NoPanel => sub(
            ui,
            "No picture: the contract panel could not be found on this screenshot",
        ),
        DraftPicture::Cutting => sub(ui, "Cutting the picture from your screenshot"),
        DraftPicture::Queued if cutting => sub(ui, "Cutting the picture from your screenshot"),
        DraftPicture::Queued => {
            ui.label(
                RichText::new("No picture yet")
                    .size(12.0)
                    .color(theme::muted()),
            )
            .on_hover_text(format!(
                "Pictures are kept for {DRAFT_PICTURES} contracts from screenshots at a time, \
                     to save memory. Fill in or skip one and this one gets its picture."
            ));
        }
        DraftPicture::Failed(e) => sub(ui, format!("No picture: {e}")),
    }
}

/// A picture as a button about [`THUMB_H`] tall, with `label` for screen
/// readers and `hover` on hover. True when clicked.
fn picture_button(ui: &mut Ui, t: &egui::TextureHandle, label: &str, hover: &str) -> bool {
    let size = t.resolution_vec2();
    let scale = (THUMB_H / size.y).min(ui.available_width() / size.x);
    let (rect, resp) = ui.allocate_exact_size(size * scale, Sense::click());
    let p = ui.painter();
    p.image(
        t.id(),
        rect,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
    let line = if resp.hovered() {
        theme::line_strong()
    } else {
        theme::line()
    };
    p.rect_stroke(rect, 1.0, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    if resp.has_focus() {
        focus_ring(p, rect);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover)
        .clicked()
}

/// A draft's picture, cut from its screenshot, made into a texture egui
/// can draw (scaled down if bigger than the screen's largest texture).
fn draft_texture(
    ctx: &egui::Context,
    id: u64,
    img: image::RgbaImage,
) -> Result<egui::TextureHandle, String> {
    let max = ctx.input(|i| i.max_texture_side);
    let img = color_image(image::DynamicImage::ImageRgba8(img), max)?;
    Ok(ctx.load_texture(
        format!("cargo-draft-picture-{id}"),
        img,
        egui::TextureOptions::LINEAR,
    ))
}

/// The loaded picture of contract `id`, loading it when it is not loaded
/// yet or the file changed since. `None` when it cannot be loaded.
fn texture(
    ctx: &egui::Context,
    cache: &mut HashMap<String, Loaded>,
    id: &str,
    file: &PictureFile,
) -> Option<egui::TextureHandle> {
    let fresh = cache.get(id).is_some_and(|l| l.modified == file.modified);
    if !fresh {
        let max = ctx.input(|i| i.max_texture_side);
        let texture = load_picture(&file.path, max).ok().map(|img| {
            ctx.load_texture(
                format!("cargo-picture-{id}"),
                img,
                egui::TextureOptions::LINEAR,
            )
        });
        cache.insert(
            id.to_string(),
            Loaded {
                modified: file.modified,
                texture,
            },
        );
    }
    cache.get(id).and_then(|l| l.texture.clone())
}

/// Reads a saved picture into an image egui can draw, scaled down if it
/// is bigger than the screen's largest texture.
fn load_picture(path: &Path, max_side: usize) -> Result<egui::ColorImage, String> {
    color_image(image::open(path).map_err(|e| e.to_string())?, max_side)
}

/// `img` as an image egui can draw, scaled down if it is bigger than
/// `max_side` (the screen's largest texture).
fn color_image(mut img: image::DynamicImage, max_side: usize) -> Result<egui::ColorImage, String> {
    let max = u32::try_from(max_side).unwrap_or(u32::MAX).max(1);
    if img.width() > max || img.height() > max {
        img = img.thumbnail(max, max);
    }
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    if size[0] == 0 || size[1] == 0 {
        return Err("empty picture".into());
    }
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        size,
        rgba.as_raw(),
    ))
}

/// The "Fix by hand" menu under `button`.
fn fix_menu(button: &egui::Response, c: &Card) -> Option<Click> {
    egui::Popup::menu(button)
        .show(|ui| {
            let mut click = None;
            if c.outcome.is_none() {
                if !c.open_parcels.is_empty() && ui.button("Mark delivered").clicked() {
                    click = Some(Click::Delivered(c.open_parcels.clone()));
                }
                if ui.button("Mark done").clicked() {
                    click = Some(Click::Mark(c.mission_id.clone(), Some(Manual::Done)));
                }
                if ui.button("Mark abandoned").clicked() {
                    click = Some(Click::Mark(c.mission_id.clone(), Some(Manual::Abandoned)));
                }
            } else if c.hand_mark && ui.button("Reopen").clicked() {
                click = Some(Click::Mark(c.mission_id.clone(), None));
            }
            if ui.button("Remove").clicked() {
                click = Some(Click::Remove(c.mission_id.clone()));
            }
            sub(
                ui,
                "Undo takes a fix back. The log's own end line still wins.",
            );
            click
        })
        .and_then(|r| r.inner)
}

/// Everything on an open card under its top lines.
fn card_details(ui: &mut Ui, c: &Card, cx: &mut CardCx<'_>) -> Option<Click> {
    let mut click = None;
    if !c.details_known {
        sub(ui, "Active in game; details not in the log yet");
    }
    if let Some((_, from)) = card::pickup_text(c) {
        if card::pickup_from_shot(c) {
            ui.horizontal_wrapped(|ui| {
                sub(ui, format!("From {from}"));
                card::tag(ui, "from screenshot", theme::shot());
            });
        } else {
            sub(ui, format!("From {from}"));
        }
    }
    for (d, shot) in card::drop_lines(c, cx.labels, cx.shot) {
        if shot {
            ui.horizontal_wrapped(|ui| {
                sub(ui, format!("To {d}"));
                card::tag(ui, "name from your contract screenshot", theme::shot());
            });
        } else {
            sub(ui, format!("To {d}"));
        }
    }
    if let Some(cargo) = &c.commodity {
        if c.cargo_shot {
            ui.horizontal_wrapped(|ui| {
                sub(ui, format!("Cargo: {cargo}"));
                card::tag(ui, "from screenshot", theme::shot());
            });
        } else {
            sub(ui, format!("Cargo: {cargo}"));
        }
    }
    if c.outcome.is_none() {
        if let Some(at) = cx.sits.get(&c.mission_id) {
            sub(ui, format!("Cargo sits: {at}"));
        }
    }
    if c.pickups_total > 0 {
        sub(
            ui,
            format!("Picked up {} of {}", c.pickups_done, c.pickups_total),
        );
    }
    if c.stops_total > 0 {
        sub(
            ui,
            format!("{} of {} stops delivered", c.stops_done, c.stops_total),
        );
    }
    // An open contract has its amount on its top line.
    if c.outcome.is_some() && c.scu_total > 0 {
        sub(
            ui,
            format!("{} / {} SCU delivered", c.scu_done, c.scu_total),
        );
    } else if c.scu_total == 0 && c.details_known && c.outcome.is_none() && c.scu_typed == 0 {
        sub(
            ui,
            "Amounts and places not in the log: see contract manager",
        );
    }
    if c.outcome.is_none() && !c.loose.is_empty() {
        ui.label(
            RichText::new(
                "From your screenshot, not matched to a stop yet (name the stop in By location \
                 and it is placed):",
            )
            .size(12.0)
            .color(theme::shot()),
        );
        for l in &c.loose {
            sub(ui, format!("  {l}"));
        }
    }
    // Stops the log gives no amount for: show or take a typed one.
    if c.outcome.is_none() {
        for (n, s) in c.stops.iter().enumerate() {
            if s.done || matches!(s.amount, Some((_, AmountFrom::Log))) {
                continue;
            }
            let name = cx
                .labels
                .get(&(c.mission_id.clone(), s.drop_key.clone()))
                .or(s.station.as_ref())
                .map_or_else(|| format!("Stop {}", n + 1), String::clone);
            ui.push_id(("scu", &c.mission_id, &s.drop_key), |ui| {
                if let Some(k) = stop_amount_row(ui, c, s, &name, cx.edit) {
                    click = Some(k);
                }
            });
        }
    }
    if let Some(o) = c.outcome {
        let by = if c.set_by_you && !c.ended_in_log {
            "set by you"
        } else {
            "from game log"
        };
        sub(ui, format!("{}, {by}", o.label()));
    } else if c.set_by_you {
        sub(ui, "some deliveries set by you");
    }
    if let Some(q) = c.quiet_minutes.filter(|q| *q > 0) {
        sub(ui, format!("updated {q} min ago (log time)"));
    }
    if let Some(rw) = &c.reward {
        sub(ui, rw.clone());
    }
    click
}

/// One stop with no amount from the log: its name and amount, and "Type in
/// SCU" kept on the same line at the right (a long name is cut short, in
/// full on hover). While the amount is being typed the field gets its own
/// line.
fn stop_amount_row(
    ui: &mut Ui,
    c: &Card,
    s: &route::CardStop,
    name: &str,
    edit: &mut Option<ScuEdit>,
) -> Option<Click> {
    let (text, color) = match s.amount {
        Some((scu, from)) => (
            format!("{name}: {scu} SCU, {}", from.note()),
            if from == AmountFrom::Shot {
                theme::shot()
            } else {
                theme::muted()
            },
        ),
        None => (format!("{name}: SCU not in the log"), theme::warning()),
    };
    let typed = s.amount.map(|a| a.0);
    let this = edit
        .as_ref()
        .is_some_and(|e| e.mission == c.mission_id && e.key == s.drop_key);
    if this {
        ui.label(RichText::new(text).size(12.0).color(color));
        let mut click = None;
        ui.horizontal_wrapped(|ui| {
            click = scu_control(ui, edit, &c.mission_id, &s.drop_key, typed);
        });
        return click;
    }
    let h = ui.spacing().interact_size.y;
    let click = ui
        .allocate_ui_with_layout(
            vec2(ui.available_width(), h),
            Layout::right_to_left(Align::Center),
            |ui| {
                let click = scu_control(ui, edit, &c.mission_id, &s.drop_key, typed);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(text).size(12.0).color(color)).truncate(),
                    );
                });
                click
            },
        )
        .inner;
    let note = s
        .seen
        .and_then(|n| shot_note(ui, n, &c.mission_id, &s.drop_key));
    click.or(note)
}

fn notes(ui: &mut Ui, r: &Route) {
    if r.notes.is_empty() {
        return;
    }
    panel(ui, "Worth knowing", |ui| {
        for note in &r.notes {
            sub(ui, format!("\u{2022} {note}"));
        }
    });
}

impl Screen for CargoScreen {
    fn id(&self) -> &str {
        "cargo"
    }
    fn title(&self) -> &str {
        "Cargo"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.refresh(ui, cx);
        self.shots_tick(ui, cx);
        ui.label(RichText::new("Cargo").size(20.0).color(theme::ink_strong()));
        sub(
            ui,
            "Hauling contracts from this game launch's log. Fly shows the next stop; Plan shows \
             every contract by status; By location shows what to pick up and drop at each place. \
             The order is a planet-by-planet grouping, not a shortest path. Stays on this PC.",
        );
        ui.add_space(6.0);
        self.toolbar(ui, cx);
        self.fetch_tick(ui, cx);
        self.ship_row(ui);
        self.watch_line(ui, cx.now);
        if let Some(m) = &self.message {
            sub(ui, m.clone());
        }
        if let Some(e) = self.h.last_error() {
            ui.label(RichText::new(format!("Storage: {e}")).color(theme::warning()));
        }
        self.banner(ui, cx);
        // The toolbar can change the board this frame.
        self.refresh(ui, cx);
        self.legs_tick(cx.now);
        ui.add_space(8.0);
        if self.route.is_empty() && self.removed.is_empty() {
            empty_state(
                ui,
                "No hauling contracts yet",
                "Accept a hauling contract in game. It shows here as the game log records it; \
                 the cargo lines appear once you pick the cargo up.",
                None,
            );
            return;
        }
        let click = egui::ScrollArea::vertical()
            .id_salt("cargo-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let draft = self.drafts_panel(ui);
                // The route strip leads the Fly view (Plan and By location
                // keep their room for cards and places).
                let ask = if matches!(self.view, View::Fly | View::Load) {
                    let a = self.strip_panel(ui);
                    ui.add_space(8.0);
                    a
                } else {
                    None
                };
                let view = match self.view {
                    View::Fly => self.fly(ui),
                    View::Plan => self.plan(ui),
                    View::Places => self.by_location(ui),
                    View::Load => {
                        self.load_view(ui);
                        None
                    }
                };
                (draft.or(view), ask)
            })
            .inner;
        let (click, ask) = click;
        let order = match ask {
            Some(strip::StripAsk::Order(o) | strip::StripAsk::Use(o)) => Some(o),
            Some(strip::StripAsk::Reset) => Some(Vec::new()),
            Some(strip::StripAsk::Suggest) => {
                self.suggest_order();
                None
            }
            Some(strip::StripAsk::Dismiss) => {
                self.suggestion = None;
                None
            }
            None => None,
        };
        if let Some(o) = order {
            self.stop_order = o;
            self.legs_at = None;
            self.suggestion = None;
            cx.prefs
                .set(crate::strip::PREF_ORDER, json!(self.stop_order));
            self.strip = crate::strip::build(&self.places, &self.stop_order);
            self.load.dirty = true;
            self.load_refresh();
        }
        if let Some(c) = click {
            self.apply(c, cx);
        }
        self.picture_view(ui.ctx());
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        let ShellEvent::Picked { id, paths } = ev else {
            return;
        };
        if Some(*id) != self.pick_id {
            return;
        }
        self.pick_id = None;
        match paths.first() {
            Some(dir) => {
                self.shot_folder = Some(dir.clone());
                self.folder_picked = true;
                self.watch.restart();
            }
            // Cancelled.
            None => self.scan_after_pick = false,
        }
    }
}

/// What a screenshot can still do: `None` when it fits no open contract;
/// else the contracts it fits that it would add something to (empty when
/// every contract it fits already has what it says).
fn useful(found: Found) -> Option<Vec<Fit>> {
    match found {
        Found::None => None,
        Found::One(f) => Some(if f.adds > 0 { vec![f] } else { Vec::new() }),
        Found::Many(fs) => Some(fs.into_iter().filter(|f| f.adds > 0).collect()),
    }
}

/// A stop's label already says the screenshot's place.
fn same_label(label: &str, place: &str) -> bool {
    crate::shot::same_name(label, place)
}

#[cfg(test)]
mod look_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;

    /// Draws `sample` with `look`, closed, in a themed harness.
    fn draw(look: Look) -> Harness<'static, bool> {
        let mut h = Harness::builder()
            .with_size(vec2(400.0, 400.0))
            .build_ui_state(
                move |ui, themed: &mut bool| {
                    if !*themed {
                        gc_ui_kit::theme::apply(ui.ctx());
                        *themed = true;
                        return;
                    }
                    let labels = HashMap::new();
                    let shot = HashSet::new();
                    let mut edit = None;
                    let mut open = HashSet::new();
                    let pictures = HashMap::new();
                    let mut textures = HashMap::new();
                    let mut viewing = None;
                    let sits = HashMap::new();
                    let mut cx = CardCx {
                        labels: &labels,
                        shot: &shot,
                        edit: &mut edit,
                        open: &mut open,
                        full: false,
                        pick: None,
                        pick_picture: None,
                        pictures: &pictures,
                        textures: &mut textures,
                        viewing: &mut viewing,
                        sits: &sits,
                    };
                    contract_card(ui, &card::sample(), look, &mut cx);
                },
                false,
            );
        h.run();
        h
    }

    fn has(h: &Harness<'static, bool>, needle: &str) -> bool {
        h.query_all_by_label_contains(needle).next().is_some()
    }

    #[test]
    fn a_plain_card_is_closed_with_no_marks() {
        let h = draw(Look::default());
        assert!(has(&h, "Stellar Medium Haul"));
        assert!(has(&h, "SCU not in the log"));
        assert!(has(&h, "Add amounts (3)"));
        assert!(has(&h, "Show details"));
        assert!(!has(&h, "Cargo: Waste"));
        assert!(!has(&h, "Could be this one"));
        assert!(!has(&h, "Picture of the contract screen"));
    }

    #[test]
    fn a_candidate_is_tagged_and_open_and_a_picture_shows_when_closed() {
        let h = draw(Look {
            candidate: true,
            has_picture: false,
        });
        assert!(has(&h, "Could be this one"));
        assert!(has(&h, "Cargo: Waste"));
        assert!(!has(&h, "Show details"));
        let h = draw(Look {
            candidate: false,
            has_picture: true,
        });
        assert!(has(&h, "Picture of the contract screen"));
        assert!(!has(&h, "Could be this one"));
    }
}

#[cfg(test)]
mod watch_tests {
    use super::Watch;
    use crate::reader::Listed;

    fn file(name: &str, size: u64, modified_ms: f64) -> Listed {
        Listed {
            name: name.into(),
            size,
            modified_ms,
            key: format!("{name}|{size}|0"),
            path: name.into(),
        }
    }

    #[test]
    fn a_new_file_is_read_once_it_stops_changing() {
        let now = 100_000.0;
        let mut w = Watch::new();
        // The first look only notes what is there.
        assert!(!w.take(vec![file("old.png", 5, 0.0)], now, false));
        assert!(!w.take(vec![file("old.png", 5, 0.0)], now, false));
        // A new file: seen once, so it waits.
        let new = |size, ms| vec![file("old.png", 5, 0.0), file("new.png", size, ms)];
        assert!(!w.take(new(10, now - 9000.0), now, false));
        // Still growing: waits.
        assert!(!w.take(new(20, now - 9000.0), now, false));
        // Same size but changed in the last 2 seconds: waits.
        assert!(!w.take(new(20, now - 500.0), now, false));
        // A reading is running: waits for the next look.
        assert!(!w.take(new(20, now - 9000.0), now, true));
        // Stopped changing: read, once.
        assert!(w.take(new(20, now - 9000.0), now, false));
        assert!(!w.take(new(20, now - 9000.0), now, false));
        assert_eq!(w.checks, 8);
    }
}
