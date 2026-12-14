//! The hauling board: missions and their parcels as the log reports them
//! (port of the fork's `services/CargoRouter.js`, `feat/cargo-log-board`).
//!
//! - A mission starts at its accept line (hauling titles only) or at its
//!   first delivery objective; each `dropoff_<guid>_<n>` objective is one
//!   parcel with SCU (standard cargo units) delivered and needed.
//! - A parcel whose destination is a bare `<System> System` takes its
//!   station from the drop-off line with the same id, whichever comes first.
//! - `mission:end` closes a mission; a mission with every parcel delivered
//!   counts as completed even before that line.
//! - A game launch is one session, keyed by its `Log started` time, so
//!   reading the same log again does not start a new one. Missions not
//!   seen in the current session are "carried over": a crash or exit logs
//!   no end line, so they may be gone in game.
//!
//! Everything is applied by value (set, not add), so a line read twice
//! changes nothing.

use crate::parse::{self, Line};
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
}

impl Parcel {
    pub fn remaining(&self) -> u32 {
        self.scu_need.saturating_sub(self.scu_have)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mission {
    pub mission_id: String,
    /// "<Rank> | <Contract type> | from/to <Place>".
    pub title: Option<String>,
    pub pickup: Option<String>,
    /// The drop-off a "to <Place>" title names.
    pub title_dropoff: Option<String>,
    pub reward: Option<String>,
    pub ended: Option<Outcome>,
    /// The session this mission was last seen in.
    pub session: u32,
    /// Log time of the first line seen for it.
    pub first_seen: Option<String>,
    pub parcels: BTreeMap<String, Parcel>,
}

impl Mission {
    fn fully_delivered(&self) -> bool {
        let mut need = self.parcels.values().filter(|p| p.scu_need > 0).peekable();
        need.peek().is_some() && need.all(|p| p.scu_have >= p.scu_need)
    }

    /// The log's outcome, else completed when every parcel is delivered.
    pub fn outcome(&self) -> Option<Outcome> {
        self.ended
            .or_else(|| self.fully_delivered().then_some(Outcome::Completed))
    }

    /// Title parts: rank, contract type, direction.
    pub fn title_parts(&self) -> Vec<&str> {
        self.title
            .as_deref()
            .unwrap_or("")
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    }

    pub fn contract_type(&self) -> String {
        let p = self.title_parts();
        match p.len() {
            0 => "Hauling contract".into(),
            1 => p[0].into(),
            _ => p[1].into(),
        }
    }

    pub fn rank(&self) -> Option<String> {
        let p = self.title_parts();
        (p.len() >= 3).then(|| p[0].to_string())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Station {
    pub station: String,
    pub body: Option<String>,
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
    /// Drop-off id -> named station.
    pub stations: BTreeMap<String, Station>,
}

pub const BOARD_VERSION: u32 = 1;

impl Board {
    /// True when the mission was not seen in the current session.
    pub fn carried_over(&self, m: &Mission) -> bool {
        self.session > 0 && m.session < self.session
    }

    /// Applies one parsed line; true when the board changed.
    pub fn apply(&mut self, l: &ParsedLine) -> bool {
        match l.kind.as_str() {
            "session:start" => return self.start_session(l),
            "mission:end" => {
                let (Some(id), Some(c)) = (l.str_field("missionId"), l.str_field("completionType"))
                else {
                    return false;
                };
                let Some(m) = self.missions.get_mut(&id.to_ascii_lowercase()) else {
                    return false;
                };
                let o = Some(Outcome::from_completion(c));
                if m.ended == o {
                    return false;
                }
                m.ended = o;
                return true;
            }
            _ => {}
        }
        match parse::line(&l.raw) {
            Some(Line::Accept(a)) => self.accept(a, l.timestamp.as_deref()),
            Some(Line::Deliver(d)) => self.deliver(d, l.timestamp.as_deref()),
            Some(Line::Dropoff(d)) => self.dropoff(d),
            None => false,
        }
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
        // Finished missions of earlier launches leave the board.
        let now = self.session;
        self.missions
            .retain(|_, m| m.outcome().is_none() || m.session >= now);
        true
    }

    fn mission(&mut self, id: &str, ts: Option<&str>) -> &mut Mission {
        let session = self.session;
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
        m
    }

    fn accept(&mut self, a: parse::Accept, ts: Option<&str>) -> bool {
        if !parse::is_haul_title(&a.title) && !self.missions.contains_key(&a.mission_id) {
            return false;
        }
        let before = self.missions.get(&a.mission_id).cloned();
        let m = self.mission(&a.mission_id, ts);
        m.title = Some(a.title);
        if a.reward.is_some() {
            m.reward = a.reward;
        }
        if a.pickup.is_some() {
            m.pickup = a.pickup;
        }
        if a.dropoff.is_some() {
            m.title_dropoff = a.dropoff;
        }
        before.as_ref() != Some(m)
    }

    fn deliver(&mut self, d: parse::Deliver, ts: Option<&str>) -> bool {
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
        let m = self.mission(&d.mission_id, ts);
        m.parcels.insert(
            d.drop_key.clone(),
            Parcel {
                drop_key: d.drop_key,
                guid,
                commodity: d.commodity,
                scu_have: d.scu_have,
                scu_need: d.scu_need,
                destination: d.destination,
                station,
                body,
            },
        );
        before.as_ref() != Some(m)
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

    /// Drops missions not seen in this game launch.
    pub fn clear_carried_over(&mut self) -> usize {
        let now = self.session;
        let before = self.missions.len();
        self.missions.retain(|_, m| now == 0 || m.session >= now);
        before - self.missions.len()
    }

    /// Drops finished missions.
    pub fn clear_finished(&mut self) -> usize {
        let before = self.missions.len();
        self.missions.retain(|_, m| m.outcome().is_none());
        before - self.missions.len()
    }
}
