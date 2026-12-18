//! The hauling board: missions and their parcels as the log reports them
//! (port of the fork's `services/CargoRouter.js`, `feat/cargo-log-board`),
//! with the rules that keep it in step with the game.
//!
//! - A mission starts at its accept line (hauling titles only), its first
//!   delivery objective, or a mission marker whose generator is hauling (the
//!   accept line was missed: app started mid-run, log rotated). Each
//!   `dropoff_<guid>_<n>` objective is one parcel with SCU (standard cargo
//!   units) delivered and needed.
//! - A parcel whose destination is a bare `<System> System` takes its
//!   station from the drop-off line with the same id, whichever comes first.
//!   (That line is in no log of Neo's, 2026-12-16; such parcels keep the
//!   system name.)
//! - A stop is done when the game says so: the objective-state line
//!   (`ObjectiveUpserted`) with state COMPLETED for its drop-off id. The
//!   delivery lines come at accept and never count up on real logs
//!   (verified on Neo's logs, 2026-12-16), so this is the only per-stop
//!   progress. The same line with state INPROGRESS marks the stop the game
//!   last touched ("tracked in game"); it never changes progress.
//! - The marker lines every hauling contract gets at accept name its
//!   contract, its cargo (from the contract's name, inferred) and each
//!   pickup and drop-off objective. The game writes delivery lines (amount
//!   and place) only for some contracts, so for the rest the markers are all
//!   the board has: how many stops, and which cargo.
//! - Cargo is picked up when the objective-state line says a pickup
//!   objective is COMPLETED. That, not the delivery lines, moves a contract
//!   to "Carrying".
//! - Progress only moves forward: an older "0/7" read after "4/7" is
//!   ignored and counted, and a stop the game completed stays completed.
//!   Once the log ends a mission, later lines never reopen it.
//! - Every line naming a known mission id (start, marker, objective state,
//!   objective marker, notification) stamps when it was last seen.
//! - A game launch is one session, keyed by its `Log started` time. Missions
//!   not seen in the current session are "carried over": a crash or exit
//!   logs no end line.
//! - Lines from old logs (archive) and from a Resync only update missions
//!   already on the board; they never add one or start a session. That is
//!   how a session played while the app was closed still closes contracts.
//! - Hand fixes (Neo, 2026-12-14): mark a stop delivered, mark a contract
//!   done or abandoned, remove it. The log's own end line beats a hand
//!   mark; a hand mark beats log progress; a removed contract never comes
//!   back from later lines (it can be restored).
//!
//! - Each stop keeps the position on its marker line. The same position
//!   is the same place in every session (verified on Neo's logs), which is
//!   how the board groups stops by location with no place name
//!   ([`crate::location`]).
//! - The player can type in the SCU of a stop whose amount is not in the
//!   log. It is kept apart from the log's amount, shown as "typed in", and
//!   dropped when a delivery line gives the real one.
//!
//! Applying a line twice changes nothing.

use crate::parse::{self, Line, Pos};
use crate::places;
use gc_model::ParsedLine;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a mission ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Completed,
    Abandoned,
    Failed,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Completed => "completed",
            Outcome::Abandoned => "abandoned",
            Outcome::Failed => "failed",
        }
    }

    /// From `mission:end` `completionType` (the fork's mapping:
    /// Deactivate counts as abandoned).
    pub fn from_completion(c: &str) -> Outcome {
        let c = c.to_ascii_lowercase();
        if c.contains("abandon") || c.contains("deactiv") {
            Outcome::Abandoned
        } else if c.contains("fail") {
            Outcome::Failed
        } else {
            Outcome::Completed
        }
    }
}

/// A hand mark on a whole contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Manual {
    Done,
    Abandoned,
}

/// Where a line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The live `Game.log`: may add missions and start sessions.
    Live,
    /// An old log or a Resync: updates known missions only.
    Archive,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Parcel {
    pub drop_key: String,
    pub guid: Option<String>,
    pub commodity: String,
    pub scu_have: u32,
    pub scu_need: u32,
    /// The destination text from the objective line.
    pub destination: String,
    /// The named station, once known.
    pub station: Option<String>,
    /// Planet or area, once known (see [`places`]).
    pub body: Option<String>,
    /// Marked delivered by hand.
    pub hand_delivered: bool,
    /// The game's objective-state line said this drop-off is completed.
    pub log_delivered: bool,
    /// Where the stop is, from its marker line (see [`parse::Pos`]).
    pub pos: Option<Pos>,
    /// The amount typed in by the player, for a stop whose amount is not in
    /// the log. An amount from the log (`scu_need`) always wins over it.
    pub scu_typed: Option<u32>,
    /// `scu_typed` was read from a contract screenshot, not typed.
    pub scu_shot: bool,
    /// A stop on a contract screenshot was matched to this stop.
    pub shot: bool,
    /// The amount a contract screenshot showed when it differs from the
    /// one the player typed in. The typed one is kept; this is only shown
    /// beside it (see [`Parcel::shot_differs`]).
    pub scu_seen: Option<u32>,
    /// `commodity` was read from a contract screenshot, not the log.
    pub cargo_shot: bool,
}

/// Where a stop's amount came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmountFrom {
    /// A delivery line in the game log.
    Log,
    /// Typed in by the player.
    Typed,
    /// Read from a screenshot of the contract screen, confirmed by the
    /// player.
    Shot,
}

/// How to describe `total` SCU that is not from the log, `shot` of it
/// read from screenshots: "typed in", "from screenshot", or both.
pub fn not_log_note(total: u32, shot: u32) -> &'static str {
    if shot == 0 {
        "typed in"
    } else if shot >= total {
        "from screenshot"
    } else {
        "typed in or from screenshot"
    }
}

impl AmountFrom {
    /// "typed in" or "from screenshot"; empty for the log.
    pub fn note(self) -> &'static str {
        match self {
            AmountFrom::Log => "",
            AmountFrom::Typed => "typed in",
            AmountFrom::Shot => "from screenshot",
        }
    }
}

impl Parcel {
    /// Delivered: by hand, by the game's word, or by its counted amount.
    pub fn done(&self) -> bool {
        self.hand_delivered
            || self.log_delivered
            || (self.scu_need > 0 && self.scu_have >= self.scu_need)
    }

    /// The stop's amount in SCU and where it came from: the log's, else
    /// the one typed in, else none.
    pub fn amount(&self) -> Option<(u32, AmountFrom)> {
        if self.scu_need > 0 {
            Some((self.scu_need, AmountFrom::Log))
        } else {
            let from = if self.scu_shot {
                AmountFrom::Shot
            } else {
                AmountFrom::Typed
            };
            self.scu_typed.filter(|s| *s > 0).map(|s| (s, from))
        }
    }

    /// SCU still to move for the route and the hold: what is left of the
    /// log's amount, else the amount typed in while the stop is not done.
    pub fn to_move(&self) -> u32 {
        if self.scu_need > 0 {
            self.remaining()
        } else if self.done() {
            0
        } else {
            self.scu_typed.unwrap_or(0)
        }
    }

    /// True when the stop's amount was typed in by the player: not from
    /// the log, not read from a screenshot.
    pub fn typed_by_hand(&self) -> bool {
        self.scu_need == 0 && self.scu_typed.is_some() && !self.scu_shot
    }

    /// The amount a screenshot showed, when it differs from the one the
    /// player typed in (which is kept).
    pub fn shot_differs(&self) -> Option<u32> {
        self.scu_seen
            .filter(|s| self.typed_by_hand() && self.scu_typed != Some(*s))
    }

    pub fn remaining(&self) -> u32 {
        if self.hand_delivered || self.log_delivered {
            0
        } else {
            self.scu_need.saturating_sub(self.scu_have)
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mission {
    pub mission_id: String,
    /// "<Rank> | <Contract type> | from/to <Place>".
    pub title: Option<String>,
    /// The pickup place: from a "from <Place>" or "<Place> > <Place>"
    /// title, else read from a contract screenshot ([`Mission::pickup_shot`]).
    pub pickup: Option<String>,
    /// `pickup` was read from a contract screenshot, not the log. A title
    /// naming the pickup replaces it.
    pub pickup_shot: bool,
    /// The pickup places a contract screenshot showed, when it showed more
    /// than one (then `pickup` stays empty).
    pub shot_pickups: Vec<String>,
    /// The drop-off a "to <Place>" or "<Place> > <Place>" title names.
    pub title_dropoff: Option<String>,
    pub reward: Option<String>,
    /// The log's end line.
    pub ended: Option<Outcome>,
    /// A hand mark (the log's end line wins over it).
    pub manual: Option<Manual>,
    /// The session this mission was last seen in (live lines only).
    pub session: u32,
    /// Log time of the first line seen for it.
    pub first_seen: Option<String>,
    /// Log time of the newest line naming it.
    pub last_seen: Option<String>,
    /// The mission generator, when it came from a marker line.
    pub generator: Option<String>,
    /// The game's contract name, from a marker line.
    pub contract: Option<String>,
    /// The cargo, read off the contract name (inferred).
    pub commodity: Option<String>,
    /// Pickup objectives seen (markers and state lines): id -> completed.
    pub pickups: BTreeMap<String, bool>,
    /// Pickup objective id -> where its marker is.
    pub pickup_pos: BTreeMap<String, Pos>,
    /// Marker lines listed this mission's drop-offs, so `parcels` holds
    /// every stop, including ones with no delivery line.
    pub stops_known: bool,
    pub parcels: BTreeMap<String, Parcel>,
    /// Stops read from a contract screenshot that cannot be told apart
    /// yet (see [`crate::shot`]).
    pub shot_loose: Vec<crate::shot::ShotStop>,
    /// File name (not a path) of the picture of this contract's panel,
    /// cut from the screenshot it was filled in from. The picture is in
    /// the `shots` folder beside the saved board.
    pub shot_image: Option<String>,
    /// Full path of the screenshot this contract was filled in from, so
    /// the whole screenshot can be shown on request. Saved only with the
    /// board in the local data folder; the screenshot itself is never
    /// copied.
    pub shot_source: Option<String>,
}

impl Mission {
    /// Every stop delivered. A stop with no amount counts only when the
    /// markers listed the stops: without them, one stop known done says
    /// nothing about stops the log has not named.
    fn fully_delivered(&self) -> bool {
        let stops = || {
            self.parcels
                .values()
                .filter(|p| self.stops_known || p.scu_need > 0)
        };
        stops().next().is_some() && stops().all(Parcel::done)
    }

    /// Pickup objectives completed, and seen.
    pub fn pickups_done(&self) -> (usize, usize) {
        (
            self.pickups.values().filter(|d| **d).count(),
            self.pickups.len(),
        )
    }

    /// The log's outcome, else a hand mark, else completed when every
    /// parcel is delivered.
    pub fn outcome(&self) -> Option<Outcome> {
        self.ended
            .or(match self.manual {
                Some(Manual::Done) => Some(Outcome::Completed),
                Some(Manual::Abandoned) => Some(Outcome::Abandoned),
                None => None,
            })
            .or_else(|| self.fully_delivered().then_some(Outcome::Completed))
    }

    /// True when the outcome or any delivered parcel was set by hand.
    pub fn set_by_hand(&self) -> bool {
        (self.ended.is_none() && self.manual.is_some())
            || self.parcels.values().any(|p| p.hand_delivered)
    }

    /// False for a mission known only from marker lines.
    pub fn details_known(&self) -> bool {
        self.title.is_some() || self.parcels.values().any(|p| p.scu_need > 0)
    }

    /// Title parts: rank, contract type, direction. The game's emphasis
    /// tags are taken out (a board saved before they were taken out at
    /// accept may still have them).
    pub fn title_parts(&self) -> Vec<String> {
        parse::strip_markup(self.title.as_deref().unwrap_or(""))
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn contract_type(&self) -> String {
        let mut p = self.title_parts();
        match p.len() {
            0 => "Hauling contract".into(),
            1 => p.remove(0),
            _ => p.remove(1),
        }
    }

    pub fn rank(&self) -> Option<String> {
        let mut p = self.title_parts();
        (p.len() >= 3).then(|| p.remove(0))
    }

    /// Distinct pickup places by marker position.
    pub fn pickup_spots(&self) -> Vec<Pos> {
        let mut spots: Vec<Pos> = Vec::new();
        for p in self.pickup_pos.values() {
            if !spots.iter().any(|q| parse::same_place(p, q)) {
                spots.push(*p);
            }
        }
        spots
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Station {
    pub station: String,
    pub body: Option<String>,
}

/// The objective the game last touched: a hauling drop-off the
/// objective-state line reported in progress, or the text of
/// `CMissionLogEntry::UpdateActiveObjective` for other missions (hauling
/// objectives carry only a placeholder text there).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tracked {
    pub text: String,
    pub at: Option<String>,
    /// The place, when it is a delivery.
    pub place: Option<String>,
    /// The parcel, when it came from the objective-state line.
    pub mission_id: Option<String>,
    pub drop_key: Option<String>,
}

impl Tracked {
    pub(crate) fn is_parcel(&self, mission_id: &str, drop_key: &str) -> bool {
        self.mission_id.as_deref() == Some(mission_id) && self.drop_key.as_deref() == Some(drop_key)
    }
}

/// Lines the board could not use, this session. Counts only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Diagnostics {
    /// Looked like hauling lines but did not match (format change?).
    pub unreadable: u32,
    /// Older progress read after newer progress (ignored).
    pub backwards: u32,
    /// Cargo lines for a mission the log had already ended (ignored).
    pub after_end: u32,
}

/// The whole board, as saved in `cargo/board.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Board {
    pub version: u32,
    /// Game launches seen (0 before the first `Log started`).
    pub session: u32,
    /// The current session's `Log started` time.
    pub session_key: Option<String>,
    pub missions: BTreeMap<String, Mission>,
    /// Removed by hand; lines for these ids are ignored until restored.
    pub removed: BTreeMap<String, Mission>,
    /// Drop-off id -> named station.
    pub stations: BTreeMap<String, Station>,
    /// The game's active objective, latest first seen this session.
    pub tracked: Option<Tracked>,
    /// Newest log time of any line the board used (live).
    pub latest: Option<String>,
    pub diagnostics: Diagnostics,
}

/// Version 2 adds hand marks, removed contracts, last-seen times, the
/// tracked objective and diagnostics; version 3 adds stops completed by the
/// game's objective-state line and the tracked parcel; version 4 adds the
/// contract name, cargo and stops from marker lines, and pickups; version 5
/// adds each stop's marker position and the amount typed in by the player;
/// version 6 adds amounts and loose stops from contract screenshots;
/// version 7 adds the name of the picture of the contract's panel;
/// version 8 adds the path of the screenshot a contract was filled from;
/// version 9 adds a pickup read from a screenshot (or several);
/// version 10 adds a screenshot's amount that differs from a typed one,
/// and cargo read from a screenshot.
/// Older files load with defaults (a Resync fills in the positions).
pub const BOARD_VERSION: u32 = 10;

pub(crate) fn later(a: &mut Option<String>, t: Option<&str>) {
    if let Some(t) = t {
        if a.as_deref().is_none_or(|x| x < t) {
            *a = Some(t.to_string());
        }
    }
}

fn lower(id: Option<&str>) -> Option<String> {
    id.map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != parse::ZERO_GUID)
}

/// What [`Board::oldest_open`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OldestOpen {
    /// No open contract.
    NoneOpen,
    /// Milliseconds since 1970 (UTC).
    At(f64),
    /// An open contract has no readable time, so no cut-off is safe.
    Unknown,
}

impl Board {
    /// When the oldest open contract was first seen.
    pub fn oldest_open(&self) -> OldestOpen {
        let mut oldest = OldestOpen::NoneOpen;
        for m in self.missions.values().filter(|m| m.outcome().is_none()) {
            let Some(t) = m.first_seen.as_deref().and_then(log_ms) else {
                return OldestOpen::Unknown;
            };
            oldest = match oldest {
                OldestOpen::At(o) => OldestOpen::At(o.min(t)),
                _ => OldestOpen::At(t),
            };
        }
        oldest
    }

    /// True when the mission was not seen in the current session.
    pub fn carried_over(&self, m: &Mission) -> bool {
        self.session > 0 && m.session < self.session
    }

    /// Applies one live line; true when the board changed.
    pub fn apply(&mut self, l: &ParsedLine) -> bool {
        self.apply_from(l, Source::Live)
    }

    /// Applies one line from `src`; true when the board changed.
    pub fn apply_from(&mut self, l: &ParsedLine, src: Source) -> bool {
        let live = src == Source::Live;
        let ts = l.timestamp.as_deref();
        match l.kind.as_str() {
            "session:start" => return live && self.start_session(l),
            "mission:end" => {
                let Some(id) = lower(l.str_field("missionId")) else {
                    return false;
                };
                let o = l.str_field("completionType").map(Outcome::from_completion);
                let Some(m) = self.missions.get_mut(&id) else {
                    return false;
                };
                if m.ended == o || o.is_none() {
                    return false;
                }
                m.ended = o;
                later(&mut m.last_seen, ts);
                return true;
            }
            "mission:objective" if live => {
                // Hauling objectives carry a placeholder here; their stop
                // comes from the objective-state line instead.
                let Some(text) = l
                    .str_field("text")
                    .map(str::trim)
                    .filter(|t| !t.is_empty() && *t != parse::NO_OBJECTIVE_TEXT)
                else {
                    return false;
                };
                let t = Tracked {
                    text: text.to_string(),
                    at: ts.map(str::to_string),
                    place: parse::tracked_delivery(text).map(|d| d.3),
                    ..Tracked::default()
                };
                if self.tracked.as_ref().map(|x| (&x.text, &x.place)) == Some((&t.text, &t.place)) {
                    return false;
                }
                self.tracked = Some(t);
                return true;
            }
            "mission:marker" => {
                let Some(id) = lower(l.str_field("missionId")) else {
                    return false;
                };
                let generator = l.str_field("generator");
                let hauling = gc_parse::mission_type(generator) == "Hauling";
                let mut changed = false;
                if live
                    && hauling
                    && !self.missions.contains_key(&id)
                    && !self.removed.contains_key(&id)
                {
                    let m = self.mission(&id, ts);
                    m.generator = generator.map(str::to_string);
                    changed = true;
                }
                changed |= self.stamp(&id, ts, live);
                if hauling {
                    changed |= self.marker_details(&id, &l.raw);
                }
                return changed;
            }
            "mission:start" | "mission:objective:state" | "mission:objective:marker" => {
                return match lower(l.str_field("missionId")) {
                    Some(id) => self.stamp(&id, ts, live),
                    None => false,
                };
            }
            _ => {}
        }
        match parse::line(&l.raw) {
            Some(Line::Accept(a)) => self.accept(a, ts, live),
            Some(Line::Deliver(d)) => self.deliver(d, ts, live),
            Some(Line::Dropoff(d)) => self.dropoff(d),
            Some(Line::Objective(o)) => self.objective(o, ts, live),
            None => {
                if live && parse::looks_like_cargo(&l.raw) {
                    self.diagnostics.unreadable += 1;
                    return true;
                }
                // Other notifications for a known mission keep it fresh.
                match lower(l.str_field("missionId")) {
                    Some(id) if l.kind == "mission:notification" => self.stamp(&id, ts, live),
                    _ => false,
                }
            }
        }
    }

    /// The contract name, cargo and one pickup or drop-off of a known, open
    /// hauling mission, from its marker line.
    fn marker_details(&mut self, id: &str, raw: &str) -> bool {
        let Some(m) = self.missions.get_mut(id).filter(|m| m.ended.is_none()) else {
            return false;
        };
        let Some(k) = parse::marker(raw) else {
            return false;
        };
        let before = m.clone();
        if m.commodity.is_none() {
            m.commodity = parse::commodity_of_contract(&k.contract);
        }
        if m.contract.is_none() {
            m.contract = Some(k.contract);
        }
        match k.side {
            parse::Side::Pickup => {
                if let Some(pos) = k.pos {
                    m.pickup_pos.entry(k.key.clone()).or_insert(pos);
                }
                m.pickups.entry(k.key).or_insert(false);
            }
            parse::Side::Dropoff => {
                m.stops_known = true;
                let commodity = m.commodity.clone().unwrap_or_default();
                let p = m.parcels.entry(k.key.clone()).or_insert_with(|| Parcel {
                    guid: parse::guid_of(&k.key),
                    drop_key: k.key,
                    commodity,
                    ..Parcel::default()
                });
                if p.pos.is_none() {
                    p.pos = k.pos;
                }
            }
        }
        before != *m
    }

    /// A line named a known mission: it is alive in this session.
    fn stamp(&mut self, id: &str, ts: Option<&str>, live: bool) -> bool {
        let session = self.session;
        let Some(m) = self.missions.get_mut(id) else {
            return false;
        };
        let before = (m.session, m.last_seen.clone());
        if live {
            m.session = session;
            later(&mut self.latest, ts);
        }
        later(&mut m.last_seen, ts);
        before != (m.session, m.last_seen.clone())
    }

    fn start_session(&mut self, l: &ParsedLine) -> bool {
        let key = l
            .timestamp
            .clone()
            .or_else(|| l.str_field("startedOn").map(str::to_string));
        if key.is_some() && key == self.session_key {
            return false;
        }
        self.session += 1;
        self.session_key = key;
        self.tracked = None;
        self.diagnostics = Diagnostics::default();
        later(&mut self.latest, l.timestamp.as_deref());
        // Finished missions of earlier launches leave the board.
        let now = self.session;
        self.missions
            .retain(|_, m| m.outcome().is_none() || m.session >= now);
        true
    }

    fn mission(&mut self, id: &str, ts: Option<&str>) -> &mut Mission {
        let session = self.session;
        later(&mut self.latest, ts);
        let m = self
            .missions
            .entry(id.to_string())
            .or_insert_with(|| Mission {
                mission_id: id.to_string(),
                session,
                first_seen: ts.map(str::to_string),
                ..Mission::default()
            });
        m.session = session;
        later(&mut m.last_seen, ts);
        m
    }

    /// The mission to update: live lines may add it; archive lines only
    /// find it. Removed and ended missions are left alone.
    fn target(
        &mut self,
        id: &str,
        ts: Option<&str>,
        live: bool,
        may_add: bool,
    ) -> Option<&mut Mission> {
        if self.removed.contains_key(id) {
            return None;
        }
        if let Some(m) = self.missions.get(id) {
            if m.ended.is_some() {
                if live {
                    self.diagnostics.after_end += 1;
                }
                return None;
            }
        } else if !(live && may_add) {
            return None;
        }
        if live {
            return Some(self.mission(id, ts));
        }
        let m = self.missions.get_mut(id)?;
        later(&mut m.last_seen, ts);
        Some(m)
    }

    fn accept(&mut self, a: parse::Accept, ts: Option<&str>, live: bool) -> bool {
        let is_haul = parse::is_haul_title(&a.title);
        let before = self.missions.get(&a.mission_id).cloned();
        let ended_before = self.diagnostics;
        let Some(m) = self.target(&a.mission_id, ts, live, is_haul) else {
            return self.diagnostics != ended_before;
        };
        m.title = Some(a.title);
        if a.reward.is_some() {
            m.reward = a.reward;
        }
        // The log's pickup replaces one read from a screenshot.
        if a.pickup.is_some() {
            m.pickup = a.pickup;
            m.pickup_shot = false;
            m.shot_pickups.clear();
        }
        if a.dropoff.is_some() {
            m.title_dropoff = a.dropoff;
        }
        before.as_ref() != Some(m)
    }

    fn deliver(&mut self, d: parse::Deliver, ts: Option<&str>, live: bool) -> bool {
        let guid = parse::guid_of(&d.drop_key);
        let named = !places::is_generic_system(&d.destination);
        let (station, body) = if named {
            (
                Some(d.destination.clone()),
                places::body_of_station(&d.destination),
            )
        } else {
            match guid.as_ref().and_then(|g| self.stations.get(g)) {
                Some(s) => (Some(s.station.clone()), s.body.clone()),
                None => (None, None),
            }
        };
        let before = self.missions.get(&d.mission_id).cloned();
        let diag_before = self.diagnostics;
        let Some(m) = self.target(&d.mission_id, ts, live, true) else {
            return self.diagnostics != diag_before;
        };
        let old = m.parcels.get(&d.drop_key);
        // The game sends a completed stop's "0/7" again after a relaunch;
        // that is expected, not an out-of-order line.
        let backwards = old.is_some_and(|o| {
            !o.log_delivered && o.scu_need == d.scu_need && d.scu_have < o.scu_have
        });
        if backwards {
            let changed = before.as_ref() != Some(m);
            if live {
                self.diagnostics.backwards += 1;
                return true;
            }
            return changed;
        }
        let hand = old.is_some_and(|o| o.hand_delivered);
        let pos = old.and_then(|o| o.pos);
        // The log's amount wins: a typed one is kept only while the log
        // gives none.
        let typed = old.and_then(|o| o.scu_typed).filter(|_| d.scu_need == 0);
        let scu_shot = typed.is_some() && old.is_some_and(|o| o.scu_shot);
        let scu_seen = old.and_then(|o| o.scu_seen).filter(|_| d.scu_need == 0);
        let shot = old.is_some_and(|o| o.shot);
        // A stop the game completed stays completed, whatever this line counts.
        let done = old.is_some_and(|o| o.log_delivered);
        let (station, body) = match (station, old) {
            (None, Some(o)) => (o.station.clone(), o.body.clone()),
            (s, _) => (s, body),
        };
        m.parcels.insert(
            d.drop_key.clone(),
            Parcel {
                drop_key: d.drop_key,
                guid,
                commodity: d.commodity,
                scu_have: if done { d.scu_need } else { d.scu_have },
                scu_need: d.scu_need,
                destination: d.destination,
                station,
                body,
                hand_delivered: hand,
                log_delivered: done,
                pos,
                scu_typed: typed,
                scu_shot,
                shot,
                scu_seen,
                // The delivery line names the cargo itself.
                cargo_shot: false,
            },
        );
        before.as_ref() != Some(m)
    }

    /// The game's objective-state line. It never adds a mission: a hauling
    /// mission is on the board from its marker, accept or delivery line
    /// before any objective changes state.
    fn objective(&mut self, o: parse::Objective, ts: Option<&str>, live: bool) -> bool {
        use parse::{Side, State};
        if !self.missions.contains_key(&o.mission_id) {
            return false;
        }
        let before = self.missions.get(&o.mission_id).cloned();
        let diag_before = self.diagnostics;
        let tracked_before = self.tracked.clone();
        let Some(m) = self.target(&o.mission_id, ts, live, false) else {
            return self.diagnostics != diag_before;
        };
        match (o.side, o.state) {
            (Side::Dropoff, State::Completed) => {
                let p = m.parcels.entry(o.key.clone()).or_insert_with(|| Parcel {
                    drop_key: o.key.clone(),
                    guid: parse::guid_of(&o.key),
                    ..Parcel::default()
                });
                p.log_delivered = true;
                p.scu_have = p.scu_have.max(p.scu_need);
                let changed = before.as_ref() != Some(m);
                if self
                    .tracked
                    .as_ref()
                    .is_some_and(|t| t.is_parcel(&o.mission_id, &o.key))
                {
                    self.tracked = None;
                }
                changed || self.tracked != tracked_before
            }
            (Side::Dropoff, State::InProgress) => {
                let changed = before.as_ref() != Some(&*m);
                // Any stop not yet done, with or without an amount in the log.
                let open = m.parcels.get(&o.key).filter(|p| !p.done());
                let Some(p) = open.filter(|_| live) else {
                    return changed;
                };
                let one_stop = m.parcels.len() == 1;
                let place = p.station.clone().or_else(|| {
                    m.title_dropoff
                        .clone()
                        .filter(|_| p.scu_need > 0 || one_stop)
                });
                let to = place
                    .as_deref()
                    .or(Some(p.destination.as_str()).filter(|d| !d.is_empty()))
                    .unwrap_or("a stop the log does not name");
                let what = if p.commodity.is_empty() {
                    "cargo"
                } else {
                    p.commodity.as_str()
                };
                let t = Tracked {
                    text: format!("Deliver {what} to {to}"),
                    at: ts.map(str::to_string),
                    place,
                    mission_id: Some(o.mission_id),
                    drop_key: Some(o.key),
                };
                let same = self.tracked.as_ref().is_some_and(|x| {
                    (&x.text, &x.place, &x.mission_id, &x.drop_key)
                        == (&t.text, &t.place, &t.mission_id, &t.drop_key)
                });
                if !same {
                    self.tracked = Some(t);
                }
                changed || !same
            }
            (Side::Pickup, state) => {
                let done = m.pickups.entry(o.key).or_insert(false);
                *done |= state == State::Completed;
                before.as_ref() != Some(m)
            }
            // Other states only show the mission is alive.
            _ => before.as_ref() != Some(m),
        }
    }

    fn dropoff(&mut self, d: parse::Dropoff) -> bool {
        let Some(guid) = parse::guid_of(&d.objective_id) else {
            return false;
        };
        let body = places::body_of_token(&d.token).or_else(|| places::body_of_station(&d.station));
        let st = Station {
            station: d.station,
            body,
        };
        let mut changed = self.stations.get(&guid) != Some(&st);
        for m in self.missions.values_mut() {
            for p in m.parcels.values_mut() {
                if p.guid.as_deref() == Some(guid.as_str()) && p.station.is_none() {
                    p.station = Some(st.station.clone());
                    p.body = st.body.clone();
                    changed = true;
                }
            }
        }
        self.stations.insert(guid, st);
        changed
    }

    /// Drops missions not seen in this game launch; returns them.
    pub fn clear_carried_over(&mut self) -> Vec<Mission> {
        let now = self.session;
        self.take_where(|m| now > 0 && m.session < now)
    }

    /// Drops finished missions; returns them.
    pub fn clear_finished(&mut self) -> Vec<Mission> {
        self.take_where(|m| m.outcome().is_some())
    }

    fn take_where(&mut self, f: impl Fn(&Mission) -> bool) -> Vec<Mission> {
        let ids: Vec<String> = self
            .missions
            .values()
            .filter(|m| f(m))
            .map(|m| m.mission_id.clone())
            .collect();
        ids.iter()
            .filter_map(|id| self.missions.remove(id))
            .collect()
    }
}

/// Seconds since 1970 for a log time `YYYY-MM-DDTHH:MM:SS...` (UTC).
pub fn log_secs(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let n = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, mi, s) = (n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3_600 + mi * 60 + s)
}

/// A log time as milliseconds since 1970 (UTC), if it reads.
pub fn log_ms(ts: &str) -> Option<f64> {
    log_secs(ts).map(|s| s as f64 * 1000.0)
}

/// Minutes between two log times (`to` later), if both read.
pub fn minutes_between(from: Option<&str>, to: Option<&str>) -> Option<i64> {
    Some((log_secs(to?)? - log_secs(from?)?) / 60)
}
