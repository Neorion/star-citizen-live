//! "Where you left your ships": the last place each ship's pilot seat was
//! left, kept on this PC (`data_dir/travel/ships.json`).
//!
//! Two sources feed one list, and every row says which it came from:
//!
//! - **The game** ([`Source::Game`]): the app's telemetry reader reports the
//!   ship and the star map's own place names when you leave the seat.
//! - **Game.log** ([`Source::Log`]): `vehicle:control` (the seat was let go)
//!   plus the last place the log named ([`crate::here`]). The log never says
//!   where the ship is, so this place is inferred and shown with its age.
//!
//! `vehicle:stow` and `vehicle:destroy` for the same ship add "stored" or
//! "destroyed". Only the live log's new lines count. No player name, ship
//! entity id, coordinates or path is saved, and nothing is sent anywhere.

use crate::here::Here;
use egui::{RichText, Ui};
use gc_core::{LineObserver, ObservedBatch};
use gc_model::ParsedLine;
use gc_ui_kit::names::{friendly_entity, strip_instance_id};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// The file inside the app's `travel` folder.
pub const FILE_NAME: &str = "ships.json";
/// Oldest ships are dropped past this many.
const MAX_SHIPS: usize = 60;
/// The log and the game report the same exit moments apart; within this
/// long the game's own report is kept.
const SAME_EXIT_MS: i64 = 120_000;

/// Who said where the ship is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Inferred from Game.log.
    Log,
    /// Reported by the game's telemetry.
    Game,
}

/// What became of the ship after you left it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fate {
    #[default]
    Left,
    Stored,
    Destroyed,
}

/// The last known spot of one ship.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShipSpot {
    /// The ship's class (`ANVL_Asgard`), the list's key.
    pub class: String,
    /// The name to show.
    pub name: String,
    /// Place, widest first where the game gave the whole chain.
    pub place: Option<String>,
    /// When the log named that place (log source only; can be earlier).
    #[serde(default)]
    pub place_at: Option<String>,
    /// When the seat was left (UTC, as `2026-12-22T08:00:00.000Z`).
    pub at: String,
    pub source: Source,
    #[serde(default)]
    pub fate: Fate,
    /// The game said the ship was landed.
    #[serde(default)]
    pub landed: Option<bool>,
    /// The law that applies there, as the game names it.
    #[serde(default)]
    pub jurisdiction: Option<String>,
    /// The server's name, when the game's Debug Info option is on.
    #[serde(default)]
    pub shard: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    version: u32,
    ships: Vec<ShipSpot>,
}

type Repaint = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    path: Option<PathBuf>,
    ships: Vec<ShipSpot>,
    error: Option<String>,
    repaint: Option<Repaint>,
}

impl State {
    fn changed(&mut self) {
        self.ships.sort_by(|a, b| b.at.cmp(&a.at));
        self.ships.truncate(MAX_SHIPS);
        self.error = self
            .save()
            .err()
            .map(|e| format!("Could not save ship places: {e}"));
        if let Some(f) = &self.repaint {
            f();
        }
    }

    /// Temporary file, then rename, so a crash never leaves half a file.
    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let body = serde_json::to_vec_pretty(&File {
            version: 1,
            ships: self.ships.clone(),
        })
        .map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, path)
    }
}

/// Cheap to clone; every clone sees the same ships.
#[derive(Clone, Default)]
pub struct ShipsHandle(Arc<Mutex<State>>);

impl ShipsHandle {
    /// In memory only (tests).
    pub fn memory() -> Self {
        Self::default()
    }

    /// Open the list under `dir` (the app's `data_dir/travel`). A file that
    /// can't be read is kept aside as `ships.json.bad`.
    pub fn open(dir: &Path) -> Self {
        let path = dir.join(FILE_NAME);
        let mut st = State::default();
        if let Ok(b) = std::fs::read(&path) {
            match serde_json::from_slice::<File>(&b) {
                Ok(f) => st.ships = f.ships,
                Err(e) => {
                    let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                    st.error = Some(format!("Ship places could not be read: {e}"));
                }
            }
        }
        st.path = Some(path);
        ShipsHandle(Arc::new(Mutex::new(st)))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called after each change, to ask the window for one repaint.
    pub fn set_repaint(&self, f: impl Fn() + Send + Sync + 'static) {
        self.lock().repaint = Some(Box::new(f));
    }

    /// Every ship, last left first.
    pub fn ships(&self) -> Vec<ShipSpot> {
        self.lock().ships.clone()
    }

    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// Keep where a ship was left. An older report never replaces a newer
    /// one, and the log's guess never replaces the game's own report of the
    /// same exit.
    pub fn record(&self, spot: ShipSpot) {
        let mut st = self.lock();
        match st
            .ships
            .iter_mut()
            .find(|s| s.class.eq_ignore_ascii_case(&spot.class))
        {
            Some(old) => {
                let apart = match (ms(&spot.at), ms(&old.at)) {
                    (Some(a), Some(b)) => a - b,
                    _ => 0,
                };
                let same = apart.abs() <= SAME_EXIT_MS;
                let keep_old = match (old.source, spot.source) {
                    (Source::Game, Source::Log) if same => true,
                    (Source::Log, Source::Game) if same => false,
                    _ => spot.at <= old.at,
                };
                if keep_old {
                    return;
                }
                *old = spot;
            }
            None => st.ships.push(spot),
        }
        st.changed();
    }

    /// The ship of `class` was stored or destroyed at `at`.
    pub fn set_fate(&self, class: &str, fate: Fate, at: &str) {
        let mut st = self.lock();
        let Some(s) = st
            .ships
            .iter_mut()
            .find(|s| s.class.eq_ignore_ascii_case(class) && s.at.as_str() <= at)
        else {
            return;
        };
        if s.fate == fate {
            return;
        }
        s.fate = fate;
        st.changed();
    }

    pub fn forget(&self, class: &str) {
        let mut st = self.lock();
        let n = st.ships.len();
        st.ships.retain(|s| s.class != class);
        if st.ships.len() != n {
            st.changed();
        }
    }

    pub fn observer(&self) -> ShipsObserver {
        ShipsObserver {
            h: self.clone(),
            log: LogShips::default(),
        }
    }
}

/// Milliseconds since 1970 of a UTC stamp (`2026-12-22T08:00:00.000Z`).
pub fn ms(at: &str) -> Option<i64> {
    let n = |a: usize, b: usize| at.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi, s) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    // Days from the civil date (Howard Hinnant's method).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((days * 86_400 + h * 3600 + mi * 60 + s) * 1000 + n(20, 23).unwrap_or(0))
}

/// [`ms`] the other way.
pub fn stamp(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    let s = rest / 1000;
    format!(
        "{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        s / 3600,
        s / 60 % 60,
        s % 60,
        rest % 1000
    )
}

/// The current time as a log-style stamp.
pub fn now_stamp() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    stamp(d.as_millis() as i64)
}

/// What the log lines add up to: the last named place, and which ship each
/// runtime id is (ids are kept in memory only).
#[derive(Default)]
struct LogShips {
    here: Here,
    class_of: HashMap<String, String>,
}

enum Heard {
    Left(ShipSpot),
    Fate(String, Fate, String),
}

impl LogShips {
    fn line(&mut self, l: &ParsedLine) -> Option<Heard> {
        self.here.line(l);
        let at = l.timestamp.clone();
        match l.kind.as_str() {
            "session:start" => {
                self.class_of.clear();
                None
            }
            "vehicle:control" => {
                let raw = l.str_field("vehicle")?;
                let class = strip_instance_id(raw).to_string();
                if let Some(id) = l.str_field("vehicleId") {
                    self.class_of.insert(id.to_string(), class.clone());
                }
                // The newer of the last inventory place and quantum arrival.
                let seen = [&self.here.place, &self.here.arrived]
                    .into_iter()
                    .flatten()
                    .max_by(|a, b| a.at.cmp(&b.at));
                Some(Heard::Left(ShipSpot {
                    name: friendly_entity(raw),
                    class,
                    place: seen.map(|s| s.value.clone()),
                    place_at: seen.and_then(|s| s.at.clone()),
                    at: at?,
                    source: Source::Log,
                    fate: Fate::Left,
                    landed: None,
                    jurisdiction: None,
                    shard: None,
                }))
            }
            "vehicle:stow" | "vehicle:destroy" => {
                let class = self.class_of.get(l.str_field("vehicleId")?)?.clone();
                let fate = if l.kind == "vehicle:stow" {
                    Fate::Stored
                } else {
                    Fate::Destroyed
                };
                Some(Heard::Fate(class, fate, at?))
            }
            _ => None,
        }
    }
}

pub struct ShipsObserver {
    h: ShipsHandle,
    log: LogShips,
}

impl LineObserver for ShipsObserver {
    fn name(&self) -> &str {
        "ship-places"
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        if !b.live || b.replay {
            return;
        }
        for l in b.lines {
            match self.log.line(l) {
                Some(Heard::Left(s)) => self.h.record(s),
                Some(Heard::Fate(c, f, at)) => self.h.set_fate(&c, f, &at),
                None => {}
            }
        }
    }
}

/// `3 min`, `2 h 5 min`, `4 days`.
fn age(ms: i64) -> String {
    let m = ms.max(0) / 60_000;
    match m {
        0 => "under a minute".into(),
        1..=59 => format!("{m} min"),
        60..=2879 => format!("{} h {} min", m / 60, m % 60),
        _ => format!("{} days", m / 1440),
    }
}

/// One plain line about a ship's place, `now` in [`ms`].
pub fn place_text(s: &ShipSpot, now: i64) -> String {
    let left = ms(&s.at).map_or_else(String::new, |t| format!(", left {} ago", age(now - t)));
    let place = s.place.as_deref().unwrap_or("place not known");
    match s.source {
        Source::Game => format!("{place}{left}"),
        Source::Log => {
            // How old the place name already was when the seat was left.
            let old = match (ms(&s.at), s.place_at.as_deref().and_then(ms)) {
                (Some(a), Some(b)) if a - b >= 60_000 => {
                    format!(" (the log named it {} earlier)", age(a - b))
                }
                _ => String::new(),
            };
            let near = if s.place.is_some() { "near " } else { "" };
            format!("{near}{place}{old}{left}")
        }
    }
}

/// The "Where you left your ships" panel: pick a ship, or see them all.
#[derive(Default)]
pub struct ShipsPanel {
    /// The class picked in the list; `None` shows every ship.
    pick: Option<String>,
    wake_set: bool,
}

/// Ships listed at once when none is picked.
const LISTED: usize = 8;

impl ShipsPanel {
    pub fn show(&mut self, ui: &mut Ui, h: &ShipsHandle, now: i64) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            h.set_repaint(move || ctx.request_repaint_of(egui::ViewportId::ROOT));
            self.wake_set = true;
        }
        let ships = h.ships();
        if self
            .pick
            .as_ref()
            .is_some_and(|p| !ships.iter().any(|s| &s.class == p))
        {
            self.pick = None;
        }
        panel(ui, "Where you left your ships", |ui| {
            ui.label(
                RichText::new(
                    "The last place you left each pilot seat. The game can move or remove a \
                     ship later. Kept on this PC only.",
                )
                .small()
                .color(theme::muted()),
            );
            if let Some(e) = h.error() {
                ui.colored_label(theme::hostile(), e);
            }
            if ships.is_empty() {
                ui.label(
                    RichText::new("No ship yet. Leave a pilot seat and it shows up here.")
                        .color(theme::muted()),
                );
                return;
            }
            let shown = self
                .pick
                .as_ref()
                .and_then(|p| ships.iter().find(|s| &s.class == p))
                .map_or("All ships", |s| s.name.as_str());
            egui::ComboBox::from_label("Ship")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.pick, None, "All ships");
                    for s in &ships {
                        ui.selectable_value(&mut self.pick, Some(s.class.clone()), &s.name);
                    }
                });
            ui.add_space(4.0);
            match self.pick.clone() {
                None => {
                    for s in ships.iter().take(LISTED) {
                        ship_row(ui, h, s, now, false);
                    }
                    if ships.len() > LISTED {
                        ui.label(
                            RichText::new(format!(
                                "{} more in the list above.",
                                ships.len() - LISTED
                            ))
                            .small()
                            .color(theme::muted()),
                        );
                    }
                }
                Some(p) => {
                    if let Some(s) = ships.iter().find(|s| s.class == p) {
                        ship_row(ui, h, s, now, true);
                    }
                }
            }
        });
    }
}

fn ship_row(ui: &mut Ui, h: &ShipsHandle, s: &ShipSpot, now: i64, detail: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&s.name).strong().color(theme::ink_strong()));
        match s.fate {
            Fate::Left => {}
            Fate::Stored => {
                ui.label(RichText::new("stored").color(theme::muted()));
            }
            Fate::Destroyed => {
                ui.label(RichText::new("destroyed").color(theme::hostile()));
            }
        }
        ui.label(place_text(s, now));
        let (src, color) = match s.source {
            Source::Game => ("reported by the game", theme::success()),
            Source::Log => ("inferred from your log", theme::muted()),
        };
        ui.label(RichText::new(src).small().color(color));
        let forget = ghost_button(ui, "Forget");
        forget.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Forget {}", s.name))
        });
        if forget.clicked() {
            h.forget(&s.class);
        }
    });
    if !detail {
        return;
    }
    let mut more = Vec::new();
    if let Some(l) = s.landed {
        more.push(if l { "Landed" } else { "Not landed" }.to_string());
    }
    if let Some(j) = &s.jurisdiction {
        more.push(format!("Law: {j}"));
    }
    more.push(match &s.shard {
        Some(x) => format!("Server: {x}"),
        None => "Server: not known (needs the game's Debug Info option)".into(),
    });
    ui.label(
        RichText::new(more.join(" \u{b7} "))
            .small()
            .color(theme::muted()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> ParsedLine {
        gc_parse::parse_line_current(s).unwrap()
    }
    fn left(t: &str) -> String {
        format!("<2026-12-19T{t}.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [900000000001] releasing control token for 'ANVL_Asgard_900000000002' [900000000002] [Team_CGP4][Vehicle]")
    }
    const PLACE: &str = "<2026-12-19T05:00:00.000Z> [Notice] <RequestLocationInventory> Player[TestPilot] requested inventory for Location[Nyx_Levski] [Team_CoreGameplayFeatures][Inventory]";

    fn feed(h: &ShipsHandle, lines: &[String], live: bool) {
        let lines: Vec<ParsedLine> = lines.iter().map(|l| p(l)).collect();
        h.observer().on_lines(&ObservedBatch {
            source: "Game.log",
            role: gc_model::LogRole::Live,
            live,
            lines: &lines,
            replay: false,
            end_of_file: false,
        });
    }
    fn game(at: &str) -> ShipSpot {
        ShipSpot {
            class: "ANVL_Asgard".into(),
            name: "Asgard".into(),
            place: Some("Nyx \u{203a} Levski".into()),
            place_at: None,
            at: at.into(),
            source: Source::Game,
            fate: Fate::Left,
            landed: Some(true),
            jurisdiction: Some("Placeholder law".into()),
            shard: None,
        }
    }

    #[test]
    fn leaving_the_seat_keeps_the_last_named_place_with_its_age() {
        let h = ShipsHandle::memory();
        feed(&h, &[PLACE.into(), left("05:12:00")], true);
        let s = &h.ships()[0];
        assert_eq!((s.class.as_str(), s.source), ("ANVL_Asgard", Source::Log));
        assert_eq!(s.place.as_deref(), Some("Levski"));
        let t = place_text(s, ms("2026-12-19T07:17:00.000Z").unwrap());
        assert_eq!(
            t,
            "near Levski (the log named it 12 min earlier), left 2 h 5 min ago"
        );
        // Old logs and re-reads do not move ships.
        let h = ShipsHandle::memory();
        feed(&h, &[PLACE.into(), left("05:12:00")], false);
        assert!(h.ships().is_empty());
    }

    #[test]
    fn stored_and_destroyed_follow_the_same_ship_only() {
        let h = ShipsHandle::memory();
        let stow = |id: &str| {
            format!("<2026-12-19T05:20:00.000Z> [Notice] <LandingArea_UnregisterFromExternalSystems_StowingVehicle> Attempting to stow current vehicle [{id}] [Team_CGP4][Vehicle]")
        };
        feed(&h, &[left("05:12:00"), stow("900000000009")], true);
        assert_eq!(h.ships()[0].fate, Fate::Left, "someone else's ship");
        let h = ShipsHandle::memory();
        feed(&h, &[left("05:12:00"), stow("900000000002")], true);
        assert_eq!(h.ships()[0].fate, Fate::Stored);
    }

    #[test]
    fn the_games_report_beats_the_logs_guess_of_the_same_exit() {
        for game_first in [true, false] {
            let h = ShipsHandle::memory();
            if game_first {
                h.record(game("2026-12-19T05:12:01.000Z"));
            }
            feed(&h, &[PLACE.into(), left("05:12:02")], true);
            if !game_first {
                h.record(game("2026-12-19T05:12:01.000Z"));
            }
            assert_eq!(h.ships().len(), 1);
            assert_eq!(h.ships()[0].source, Source::Game, "{game_first}");
        }
        // A later exit without telemetry is news again.
        let h = ShipsHandle::memory();
        h.record(game("2026-12-19T05:12:00.000Z"));
        feed(&h, &[left("08:00:00")], true);
        assert_eq!(h.ships()[0].source, Source::Log);
        // And an older line never replaces it.
        h.record(game("2026-12-19T04:00:00.000Z"));
        assert_eq!(h.ships()[0].at, "2026-12-19T08:00:00.000Z");
    }

    #[test]
    fn saves_reopens_and_forgets_without_ids_or_names() {
        let dir = tempfile::tempdir().unwrap();
        let h = ShipsHandle::open(dir.path());
        feed(&h, &[PLACE.into(), left("05:12:00")], true);
        let text = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        assert!(!text.contains("900000000002") && !text.contains("TestPilot"));
        let again = ShipsHandle::open(dir.path());
        assert_eq!(again.ships(), h.ships());
        again.forget("ANVL_Asgard");
        assert!(ShipsHandle::open(dir.path()).ships().is_empty());
        std::fs::write(dir.path().join(FILE_NAME), b"{ nope").unwrap();
        let bad = ShipsHandle::open(dir.path());
        assert!(bad.ships().is_empty() && bad.error().is_some());
        assert!(dir.path().join("ships.json.bad").exists());
    }

    #[test]
    fn stamps_round_trip() {
        for s in [
            "1970-01-01T00:00:00.000Z",
            "2024-02-29T23:59:59.999Z",
            "2026-12-22T08:01:02.003Z",
        ] {
            assert_eq!(stamp(ms(s).unwrap()), s);
        }
        assert_eq!(ms("2026-12-22T08:00:00.000Z").unwrap(), 1_797_926_400_000);
        assert_eq!(ms("nonsense"), None);
    }

    #[test]
    fn the_panel_labels_its_source() {
        use egui_kittest::kittest::Queryable;
        let h = ShipsHandle::memory();
        h.record(game("2026-12-19T05:12:00.000Z"));
        let mut pane = ShipsPanel::default();
        let now = ms("2026-12-19T05:15:00.000Z").unwrap();
        let mut themed = false;
        let mut t = egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 400.0))
            .build_ui(move |ui| {
                if !themed {
                    // Fonts load on the next frame.
                    gc_ui_kit::theme::apply(ui.ctx());
                    themed = true;
                    return;
                }
                pane.show(ui, &h, now);
            });
        t.run();
        t.get_by_label("Nyx \u{203a} Levski, left 3 min ago");
        t.get_by_label("reported by the game");
        t.get_by_label("Forget Asgard").click();
        t.run();
        t.get_by_label_contains("No ship yet");
    }
}
