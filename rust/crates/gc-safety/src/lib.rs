//! The disconnect safety net: when the game drops you from a server (the
//! "30k" error 30000, a server-side cause or a client crash), keep what was
//! at risk at that moment and give a recovery checklist.
//!
//! - **What sets it off** (verified): a live `<Channel Process
//!   Disconnection>` line on the server channel (`hostType="Replicant"`)
//!   whose cause is not routine (teardown 30010, shutdown 30020) and not the
//!   player's own choice (30016). Read with gc-parse's
//!   [`process_disconnection`]; cause, time and uptime only.
//! - **What was at risk** (mostly inferred): the app asks its own stores
//!   (Cargo board, ship in use, where you left your ships, where you are)
//!   through the capture function it gives [`SafetyHandle::observer`], at
//!   the moment the line arrives. Each value says verified or inferred.
//! - **Only live lines count**: archive reads, backfill and replays never
//!   add a record, so an old disconnect never shows today's cargo.
//! - Kept on this PC in `data_dir/safety/disconnects.json`, newest first,
//!   at most [`MAX_RECORDS`]. No player name, player or ship id, session id,
//!   address or path is saved, and nothing is sent anywhere.

pub mod checklist;
pub mod screen;

use gc_core::{LineObserver, ObservedBatch};
use gc_parse::stability::{disconnect_category, process_disconnection, Category};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub use screen::{SafetyBanner, SafetyScreen, SAFETY_TAB_ORDER};

/// The app's folder for this feature, inside its data folder.
pub const FOLDER: &str = "safety";
/// The file inside [`FOLDER`].
pub const FILE_NAME: &str = "disconnects.json";
/// Oldest records are dropped past this many.
pub const MAX_RECORDS: usize = 20;
/// Observer name (see [`LineObserver::name`]).
pub const NAME: &str = "disconnect-safety-net";
const FILE_VERSION: u32 = 1;

/// Where a value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// An explicit line from the game or its telemetry said so.
    Verified,
    /// Put together from other lines (a guess with a reason).
    Inferred,
}

impl Basis {
    pub fn label(self) -> &'static str {
        match self {
            Basis::Verified => "verified",
            Basis::Inferred => "inferred",
        }
    }
}

/// The ship you were flying or last left.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShipAtRisk {
    /// The name to show ("Drake Cutlass Black").
    pub name: String,
    /// Why this ship: "from your game log", "picked by you (crewing)".
    pub why: Option<String>,
    /// Where it was last left, if the app knows.
    pub left_at_place: Option<String>,
    /// When it was left there (UTC log time).
    pub left_at_time: Option<String>,
    /// Where `left_at_place` came from.
    pub place_basis: Option<Basis>,
    /// "left", "stored" or "destroyed", as the app last heard.
    pub fate: Option<String>,
    /// The law there, as the game names it.
    pub law: Option<String>,
}

/// One open contract.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractAtRisk {
    /// The contract type or title ("Hauling", "Covalex Local Delivery").
    pub title: String,
    /// The Cargo board's stage: "Accepted", "Carrying", "Partly delivered".
    pub stage: String,
    pub reward: Option<String>,
    pub cargo: Option<String>,
    /// Standard Cargo Units (SCU) delivered, and in the whole contract.
    pub scu_done: u32,
    pub scu_total: u32,
    /// Drop-off places, in route order.
    pub dropoffs: Vec<String>,
    /// The contract you were tracking in game.
    pub tracked: bool,
}

/// What was at risk at the moment of the disconnect.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtRisk {
    pub ship: Option<ShipAtRisk>,
    /// Cargo picked up and not yet delivered, in SCU (inferred from the
    /// Cargo board's route).
    pub carrying_scu: Option<u32>,
    /// Open contracts only (not done, not abandoned).
    pub contracts: Vec<ContractAtRisk>,
    /// The game's tracked objective text, as shown in game.
    pub tracked: Option<String>,
    /// The last place the log named (inferred: it never says where you are).
    pub place: Option<String>,
    pub place_time: Option<String>,
}

impl AtRisk {
    pub fn is_empty(&self) -> bool {
        self.ship.is_none()
            && self.carrying_scu.unwrap_or(0) == 0
            && self.contracts.is_empty()
            && self.tracked.is_none()
            && self.place.is_none()
    }
}

/// One disconnect and what was at risk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disconnect {
    /// Key from time and cause only (no ids), so a line read twice is one
    /// record.
    pub id: String,
    /// Log time of the disconnect line (UTC).
    pub at: Option<String>,
    /// The game's cause code ("30000").
    pub code: String,
    /// The cause in plain words.
    pub what: String,
    /// Seconds the connection had been up (the line's `uptime_secs`).
    pub uptime_secs: Option<f64>,
    pub risk: AtRisk,
    /// Checklist steps ticked by the player, by [`checklist::Step::key`].
    #[serde(default)]
    pub ticked: Vec<String>,
    /// The player saw it (opened the tab or closed the banner).
    #[serde(default)]
    pub seen: bool,
}

/// The cause in plain words, from its code alone.
pub fn plain_cause(code: &str) -> String {
    match disconnect_category(code) {
        Category::Timeout => "the connection to the server timed out (the \"30k\" error)".into(),
        Category::Crash => "the game crashed".into(),
        Category::Server => "the server ended the connection".into(),
        Category::Idle => "you were removed for being idle".into(),
        Category::Other => format!("the game reported disconnect cause {code}"),
        Category::Voluntary => "you chose to disconnect".into(),
        Category::Shutdown | Category::Teardown => "the game closed normally".into(),
    }
}

/// True for a cause worth a safety net: not routine, not the player's own.
pub fn worth_a_record(code: &str) -> bool {
    let c = disconnect_category(code);
    !c.routine() && c != Category::Voluntary
}

/// Asked once per disconnect, on the core's store thread: read the app's
/// stores and say what was at risk. Keep it cheap.
pub type Capture = Arc<dyn Fn() -> AtRisk + Send + Sync>;

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    disconnects: Vec<Disconnect>,
}

#[derive(Default)]
struct State {
    list: Vec<Disconnect>,
    path: Option<PathBuf>,
    error: Option<String>,
    repaint: Option<Box<dyn Fn() + Send + Sync>>,
}

impl State {
    fn save(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let f = File {
            version: FILE_VERSION,
            disconnects: self.list.clone(),
        };
        let res = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension("json.tmp");
            let body = serde_json::to_vec_pretty(&f).map_err(std::io::Error::other)?;
            std::fs::write(&tmp, body)?;
            std::fs::rename(&tmp, &path)
        })();
        self.error = res
            .err()
            .map(|e| format!("The disconnect list could not be saved: {e}"));
    }
}

/// Shared between the observer, the tab and the banner. Cheap to clone.
#[derive(Clone, Default)]
pub struct SafetyHandle {
    st: Arc<Mutex<State>>,
    version: Arc<AtomicU64>,
}

impl SafetyHandle {
    /// In memory only (tests).
    pub fn memory() -> Self {
        Self::default()
    }

    /// Open the list in `data_dir/safety`. A file that can't be read is
    /// kept aside as `disconnects.json.bad`.
    pub fn open(data_dir: &Path) -> Self {
        let path = data_dir.join(FOLDER).join(FILE_NAME);
        let mut st = State::default();
        if let Ok(b) = std::fs::read(&path) {
            match serde_json::from_slice::<File>(&b) {
                Ok(f) => st.list = f.disconnects,
                Err(e) => {
                    let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                    st.error = Some(format!("The disconnect list could not be read: {e}"));
                }
            }
        }
        st.path = Some(path);
        SafetyHandle {
            st: Arc::new(Mutex::new(st)),
            version: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Moves on every change.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    /// Called after each change, to ask the window for one repaint.
    pub fn set_repaint(&self, f: impl Fn() + Send + Sync + 'static) {
        self.lock().repaint = Some(Box::new(f));
    }

    fn changed(&self, mut st: MutexGuard<'_, State>) {
        st.save();
        self.version.fetch_add(1, Ordering::Relaxed);
        if let Some(f) = &st.repaint {
            f();
        }
    }

    /// Every record, newest first.
    pub fn list(&self) -> Vec<Disconnect> {
        self.lock().list.clone()
    }

    /// The newest record the player has not seen yet.
    pub fn unseen(&self) -> Option<Disconnect> {
        self.lock().list.first().filter(|d| !d.seen).cloned()
    }

    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// Keep a record; one with the same id is not added twice.
    pub fn add(&self, d: Disconnect) -> bool {
        let mut st = self.lock();
        if st.list.iter().any(|x| x.id == d.id) {
            return false;
        }
        st.list.insert(0, d);
        st.list.sort_by(|a, b| b.at.cmp(&a.at));
        st.list.truncate(MAX_RECORDS);
        self.changed(st);
        true
    }

    /// Mark every record seen.
    pub fn mark_seen(&self) {
        let mut st = self.lock();
        if st.list.iter().all(|d| d.seen) {
            return;
        }
        st.list.iter_mut().for_each(|d| d.seen = true);
        self.changed(st);
    }

    /// Tick or untick one checklist step of one record.
    pub fn tick(&self, id: &str, step: &str, on: bool) {
        let mut st = self.lock();
        let Some(d) = st.list.iter_mut().find(|d| d.id == id) else {
            return;
        };
        let has = d.ticked.iter().any(|s| s == step);
        match (on, has) {
            (true, false) => d.ticked.push(step.to_string()),
            (false, true) => d.ticked.retain(|s| s != step),
            _ => return,
        }
        self.changed(st);
    }

    pub fn remove(&self, id: &str) {
        let mut st = self.lock();
        let n = st.list.len();
        st.list.retain(|d| d.id != id);
        if st.list.len() != n {
            self.changed(st);
        }
    }

    pub fn clear(&self) {
        let mut st = self.lock();
        if st.list.is_empty() {
            return;
        }
        st.list.clear();
        self.changed(st);
    }

    /// The line observer; `capture` reads the app's stores.
    pub fn observer(&self, capture: Capture) -> SafetyObserver {
        SafetyObserver {
            h: self.clone(),
            capture,
        }
    }
}

/// Watches the live log for disconnects. Add it after the Cargo, ship and
/// "where you are" observers, so their stores already hold the batch.
pub struct SafetyObserver {
    h: SafetyHandle,
    capture: Capture,
}

impl LineObserver for SafetyObserver {
    fn name(&self) -> &str {
        NAME
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        if b.replay || !b.live {
            return;
        }
        for l in b.lines {
            let Some(d) = process_disconnection(l) else {
                continue;
            };
            if !d.is_replicant() || !worth_a_record(&d.cause) {
                continue;
            }
            let at = l.timestamp.clone();
            let uptime = d.uptime_secs.map(|u| u.to_string());
            let id = gc_model::id_for(&[
                Some("safety-disconnect"),
                at.as_deref(),
                Some(&d.cause),
                uptime.as_deref(),
            ]);
            let rec = Disconnect {
                id,
                at,
                what: plain_cause(&d.cause),
                code: d.cause,
                uptime_secs: d.uptime_secs,
                risk: (self.capture)(),
                ticked: Vec::new(),
                seen: false,
            };
            self.h.add(rec);
        }
    }
}
