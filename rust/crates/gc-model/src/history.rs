//! Cumulative history, as `history.json` stores it today (store.md section 1).
//!
//! gc-store keeps this in SQLite with running counters; these types are the
//! import/export shape and what the compatibility HTTP routes return.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `'local'` for this machine's own log, otherwise a peer id.
pub type Source = String;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mission {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub faction: String,
    pub outcome: String,
    pub player: String,
    pub ts: String,
    pub mission_id: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Death {
    pub id: String,
    pub player: String,
    pub ts: String,
    pub body_id: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub player: String,
    /// Sessions are kept even without a timestamp.
    pub ts: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quantum {
    pub id: String,
    /// `select` or `arrive`.
    pub phase: String,
    pub player: String,
    pub ts: String,
    pub destination: Option<String>,
    pub vehicle: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Incap {
    pub id: String,
    pub player: String,
    pub ts: String,
    pub text: Option<String>,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Crimestat {
    pub id: String,
    pub player: String,
    pub ts: String,
    pub rating: Option<serde_json::Number>,
    pub delta: Option<serde_json::Number>,
    pub source: Source,
}

/// The persisted history, minus `meta` (which is per-machine bookkeeping).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    pub missions: Vec<Mission>,
    pub deaths: Vec<Death>,
    pub sessions: Vec<Session>,
    pub quantum: Vec<Quantum>,
    pub incap: Vec<Incap>,
    pub crimestat: Vec<Crimestat>,
    /// `"<YYYY-MM>|<dow 0=Mon..6=Sun>|<hour>"` -> count. Local time in the JS;
    /// the golden files pin UTC.
    pub heat: BTreeMap<String, u64>,
    /// Unique handles in first-seen order.
    pub players: Vec<String>,
}

/// `cumulativeCounts()` (store.md section 4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub missions: u64,
    pub deaths: u64,
    pub sessions: u64,
    pub players: u64,
    pub quantum: u64,
    pub quantum_select: u64,
    pub quantum_arrive: u64,
    pub incap: u64,
    pub crimestat: u64,
    pub completed: u64,
    pub abandoned: u64,
    pub failed: u64,
    pub deactivated: u64,
}

impl Counts {
    /// Recompute from a full history (the slow O(n) way the JS does it).
    /// gc-store keeps running counters and tests them against this.
    pub fn from_history(h: &History) -> Self {
        let outcome = |o: &str| h.missions.iter().filter(|m| m.outcome == o).count() as u64;
        let phase = |p: &str| h.quantum.iter().filter(|q| q.phase == p).count() as u64;
        Counts {
            missions: h.missions.len() as u64,
            deaths: h.deaths.len() as u64,
            sessions: h.sessions.len() as u64,
            players: h.players.len() as u64,
            quantum: h.quantum.len() as u64,
            quantum_select: phase("select"),
            quantum_arrive: phase("arrive"),
            incap: h.incap.len() as u64,
            crimestat: h.crimestat.len() as u64,
            completed: outcome("Complete"),
            abandoned: outcome("Abandon"),
            failed: outcome("Fail"),
            deactivated: outcome("Deactivate"),
        }
    }
}

/// One `rust/golden/expected/<name>.history.json` file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDoc {
    pub counts: Counts,
    pub history: History,
    /// The fixed path the fixture was ingested from (session ids hash it).
    pub ingest_path: String,
    /// Time zone the heat buckets were computed in.
    pub tz: String,
}
