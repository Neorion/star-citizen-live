//! Every contract of this game launch, of every family (bounty, salvage,
//! delivery, mining, hauling and the rest), as the log reports it.
//!
//! Lines read (checked against Neo's own logs on 2026-12-17, builds 4.5 to
//! 5.0; the tests use the same shapes with placeholder ids and made-up
//! titles):
//!
//! - `Contract Accepted: <title> <EM4>[N Rep] [BP]</EM4>` notification,
//!   with `MissionId` on the same line (every one of 3,453): the title,
//!   the offered reputation and the `[BP]` tag. Offered, never earned:
//!   the log does not say what was earned, nor the payout.
//! - The mission marker line (`CLocalMissionPhaseMarker::CreateMarker`):
//!   the generator and the contract name. Difficulty and system are read
//!   off the contract name (inferred).
//! - `New Objective: <text>` notification, with `MissionId` and
//!   `ObjectiveId` on the same line (every one of 3,505): the objective's
//!   text, tied to its id.
//! - `<ObjectiveUpserted>` with `mission_id`, `objective_id` and `state`:
//!   the objective's state (in progress, completed, withdrawn, failed,
//!   expired). `phase_` objectives and objectives flagged `Hidden` (the
//!   game's internal steps) are not listed.
//! - `Objective Withdrawn: <text>` notification (ids on the same line).
//!   `Objective Complete:` and `Objective Failed:` are written over two
//!   lines with the ids on the second, so they are not read; the state
//!   line says the same.
//! - `<EndMission>` with `CompletionType` (Complete, Fail, Abandon,
//!   Deactivate) and `Reason`; `Contract Complete:` and `Contract Failed:`
//!   notifications when the end line was missed.
//!
//! Rules, as on the Cargo board ([`crate::board`]):
//!
//! - A game launch is one session, keyed by its `Log started` time. On a
//!   new launch, finished contracts of earlier launches leave the board;
//!   open ones stay and are "carried over" until a line names them again.
//! - Lines from old logs and from a replay only update contracts already
//!   on the board; they never add one or start a session.
//! - The log's end line beats a hand mark; a removed contract never comes
//!   back from later lines (it can be restored).
//! - An objective only moves forward: once completed, withdrawn, failed or
//!   expired, a later "in progress" for it is ignored.
//!
//! Applying a line twice changes nothing.

use crate::board::{later, log_ms, log_secs, minutes_between, Manual, OldestOpen, Source};
use crate::parse::ZERO_GUID;
use gc_model::ParsedLine;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Version 1: the first.
pub const BOARD_VERSION: u32 = 1;

static NOTICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"Added notification "(Contract Accepted|Contract Complete|Contract Failed|New Objective|Objective Complete|Objective Withdrawn|Objective Failed):([^"]*)".*?MissionId:\s*\[([0-9a-fA-F-]+)\](?:,\s*ObjectiveId:\s*\[([^\]]*)\])?"#,
    )
    .expect("notice pattern")
});
static UPSERT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"mission_id ([0-9a-fA-F-]+) - objective_id (\S+) - state MISSION_OBJECTIVE_STATE_([A-Z_]+)(?: - created \d+ - flags=(\S*))?",
    )
    .expect("upsert pattern")
});
static CONTRACT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"contract \[([^\]]+)\]").expect("contract pattern"));
static EM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<EM\d+>(.*?)</EM\d+>").expect("em pattern"));
static REP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]]*\bRep)\]").expect("rep pattern"));

const NOTIFY_TAG: &str = "SHUDEvent_OnNotification";
const UPSERT_TAG: &str = "<ObjectiveUpserted>";

/// How a contract ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum End {
    Complete,
    Failed,
    Abandoned,
    /// `Deactivate`, or a completion type the game adds later.
    Ended,
}

impl End {
    /// "Complete", "Failed", "Abandoned", "Ended".
    pub fn label(self) -> &'static str {
        match self {
            End::Complete => "Complete",
            End::Failed => "Failed",
            End::Abandoned => "Abandoned",
            End::Ended => "Ended",
        }
    }

    /// From the end line's `CompletionType`.
    pub fn from_completion(c: &str) -> End {
        match c.trim().to_ascii_lowercase().as_str() {
            "complete" | "completed" => End::Complete,
            "fail" | "failed" => End::Failed,
            "abandon" | "abandoned" => End::Abandoned,
            _ => End::Ended,
        }
    }
}

/// An objective's state, as the game gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ObjState {
    #[default]
    InProgress,
    Completed,
    Withdrawn,
    Failed,
    Expired,
}

impl ObjState {
    /// "in progress", "done", ...
    pub fn label(self) -> &'static str {
        match self {
            ObjState::InProgress => "in progress",
            ObjState::Completed => "done",
            ObjState::Withdrawn => "withdrawn",
            ObjState::Failed => "failed",
            ObjState::Expired => "expired",
        }
    }

    fn from_log(s: &str) -> Option<ObjState> {
        Some(match s {
            "INPROGRESS" => ObjState::InProgress,
            "COMPLETED" => ObjState::Completed,
            "WITHDRAWN" => ObjState::Withdrawn,
            "FAILED" => ObjState::Failed,
            "EXPIRED" => ObjState::Expired,
            _ => return None,
        })
    }
}

/// One objective of a contract.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Objective {
    pub id: String,
    /// From its `New Objective:` notice, when the log has one.
    pub text: Option<String>,
    pub state: ObjState,
    /// Log time it was first seen.
    pub seen: Option<String>,
    /// Log time its state last changed.
    pub at: Option<String>,
}

/// One contract.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Contract {
    pub mission_id: String,
    /// From the accept line, tags taken off.
    pub title: Option<String>,
    /// The reputation the title offers, e.g. `300 Rep` (offered only).
    pub rep: Option<String>,
    /// The title has a `[BP]` tag.
    pub bp: bool,
    /// The mission generator, from a marker line.
    pub generator: Option<String>,
    /// The game's contract name, from a marker line.
    pub contract: Option<String>,
    /// Log time of the accept line.
    pub accepted: Option<String>,
    /// Log time of the first line seen for it.
    pub first_seen: Option<String>,
    /// Log time of the newest line naming it.
    pub last_seen: Option<String>,
    /// In the order first seen.
    pub objectives: Vec<Objective>,
    /// The log's end.
    pub ended: Option<End>,
    /// The end line's `Reason`, e.g. `Player left`.
    pub end_reason: Option<String>,
    /// Log time of the end.
    pub ended_at: Option<String>,
    /// A hand mark (the log's end wins over it).
    pub manual: Option<Manual>,
    /// The session this contract was last seen in (live lines only).
    pub session: u32,
}

/// Objective counts of a contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    /// Objectives not withdrawn.
    pub total: usize,
}

impl Contract {
    /// The log's end, else a hand mark.
    pub fn outcome(&self) -> Option<End> {
        self.ended.or(match self.manual {
            Some(Manual::Done) => Some(End::Complete),
            Some(Manual::Abandoned) => Some(End::Abandoned),
            None => None,
        })
    }

    /// The outcome was set by hand, not by the log.
    pub fn set_by_hand(&self) -> bool {
        self.ended.is_none() && self.manual.is_some()
    }

    /// The title, or a stand-in when the accept line was missed.
    pub fn title_or_default(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| format!("{} contract (title not in the log)", self.family().0))
    }

    /// The family and whether it is this app's own reading of the
    /// contract name (inferred). See [`family`].
    pub fn family(&self) -> (String, bool) {
        family(self.generator.as_deref(), self.contract.as_deref())
    }

    /// The client, from the generator name (inferred).
    pub fn client(&self) -> Option<String> {
        self.generator
            .as_deref()
            .map(|g| gc_parse::mission_faction(Some(g)))
            .filter(|c| c != "Unknown")
    }

    /// Difficulty read off the contract name (inferred).
    pub fn difficulty(&self) -> Option<String> {
        self.contract.as_deref().and_then(difficulty_of)
    }

    /// Star system read off the contract name (inferred).
    pub fn system(&self) -> Option<&'static str> {
        self.contract.as_deref().and_then(system_of)
    }

    /// Objectives done of those not withdrawn.
    pub fn progress(&self) -> Progress {
        let live = self
            .objectives
            .iter()
            .filter(|o| o.state != ObjState::Withdrawn);
        Progress {
            done: live
                .clone()
                .filter(|o| o.state == ObjState::Completed)
                .count(),
            total: live.count(),
        }
    }

    /// The newest objective in progress with a text.
    pub fn current(&self) -> Option<&Objective> {
        self.objectives
            .iter()
            .filter(|o| o.state == ObjState::InProgress && o.text.is_some())
            .max_by(|a, b| {
                let key = |o: &Objective| o.at.clone().or_else(|| o.seen.clone());
                key(a).cmp(&key(b))
            })
    }

    /// Minutes from accept (or first line) to the end, or to `now` (log
    /// time) while open.
    pub fn minutes(&self, now: Option<&str>) -> Option<i64> {
        let from = self.accepted.as_deref().or(self.first_seen.as_deref());
        let to = match self.outcome() {
            Some(_) => self.ended_at.as_deref().or(self.last_seen.as_deref()),
            None => now,
        };
        minutes_between(from, to).filter(|m| *m >= 0)
    }

    fn objective(&mut self, id: &str, ts: Option<&str>) -> &mut Objective {
        let i = match self.objectives.iter().position(|o| o.id == id) {
            Some(i) => i,
            None => {
                self.objectives.push(Objective {
                    id: id.to_string(),
                    seen: ts.map(str::to_string),
                    at: ts.map(str::to_string),
                    ..Objective::default()
                });
                self.objectives.len() - 1
            }
        };
        &mut self.objectives[i]
    }

    fn set_state(&mut self, id: &str, state: ObjState, ts: Option<&str>) {
        let o = self.objective(id, ts);
        // Only forward: a finished objective stays finished.
        if o.state == state || (state == ObjState::InProgress && o.state != ObjState::InProgress) {
            return;
        }
        o.state = state;
        o.at = ts.map(str::to_string);
    }
}

/// The whole board, as saved in `contracts/board.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContractBoard {
    pub version: u32,
    /// Game launches seen (0 before the first `Log started`).
    pub session: u32,
    /// The current session's `Log started` time.
    pub session_key: Option<String>,
    pub contracts: BTreeMap<String, Contract>,
    /// Removed by hand; lines for these ids are ignored until restored.
    pub removed: BTreeMap<String, Contract>,
    /// Newest log time of any live line the board used.
    pub latest: Option<String>,
}

fn lower(id: &str) -> Option<String> {
    let id = id.trim().to_ascii_lowercase();
    (!id.is_empty() && id != ZERO_GUID).then_some(id)
}

/// Text off a notice: trailing spaces and one trailing colon go.
fn clean(text: &str) -> String {
    let t = text.trim();
    t.strip_suffix(':').unwrap_or(t).trim().to_string()
}

/// What an accept line's title says: the title itself, the reputation
/// tag and the `[BP]` tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Title {
    pub title: String,
    pub rep: Option<String>,
    pub bp: bool,
}

/// Reads the text after `Contract Accepted:`, e.g.
/// `  Placeholder Run <EM4>[300 Rep] [BP]*</EM4>: `.
///
/// An emphasis tag holding a word, not a bracketed tag, is part of the
/// title: `Experienced | <EM3>DIRECT</EM3> Stellar Large Haul` keeps
/// "DIRECT" (seen on Neo's log, 2026-12-18). Bracketed tags may follow it.
pub fn read_title(raw: &str) -> Title {
    let tags: String = EM
        .captures_iter(raw)
        .map(|m| m[1].to_string())
        .filter(|t| t.trim_start().starts_with('['))
        .collect::<Vec<_>>()
        .join(" ");
    let kept = EM.replace_all(raw, |m: &regex::Captures<'_>| {
        if m[1].trim_start().starts_with('[') {
            String::new()
        } else {
            format!(" {} ", &m[1])
        }
    });
    let title = clean(&kept.split_whitespace().collect::<Vec<_>>().join(" "));
    Title {
        title,
        rep: REP.captures(&tags).map(|m| m[1].trim().to_string()),
        bp: tags.contains("[BP]"),
    }
}

const SYSTEMS: &[&str] = &["Stanton", "Pyro", "Nyx", "Castra", "Terra"];

/// The star system in a contract name: a part that is a system's name,
/// or a system's name and a number (`Stanton2`). Inferred.
pub fn system_of(contract: &str) -> Option<&'static str> {
    contract.split('_').find_map(|part| {
        SYSTEMS.iter().copied().find(|s| {
            part.len() >= s.len()
                && part[..s.len()].eq_ignore_ascii_case(s)
                && part[s.len()..].chars().all(|c| c.is_ascii_digit())
        })
    })
}

const DIFFICULTIES: &[(&str, &str)] = &[
    ("veryeasy", "Very easy"),
    ("easy", "Easy"),
    ("medium", "Medium"),
    ("moderate", "Moderate"),
    ("hard", "Hard"),
    ("veryhard", "Very hard"),
    ("super", "Super"),
    ("extreme", "Extreme"),
    ("intro", "Intro"),
];

/// The difficulty in a contract name (`..._Easy`, `..._VeryHard_2`,
/// `..._Rank1_...`). Inferred.
pub fn difficulty_of(contract: &str) -> Option<String> {
    contract.split('_').find_map(|part| {
        let p = part.to_ascii_lowercase();
        if let Some(n) = p.strip_prefix("rank") {
            if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
                return Some(format!("Rank {n}"));
            }
        }
        DIFFICULTIES
            .iter()
            .find(|(k, _)| *k == p)
            .map(|(_, v)| (*v).to_string())
    })
}

/// Words in a contract name that mean "take goods somewhere".
const DELIVERY_WORDS: &[&str] = &[
    "bulk",
    "courier",
    "haul",
    "cargo",
    "deliver",
    "system-to-system",
    "medicalsupplies",
    "moldtreatment",
    "moldsample",
    "cryopods",
    "ventfilters",
];

/// The family of a contract: `gc_parse::mission_type` of the generator,
/// except where that misleads (Neo's survey of 2026-12-17: CleanAir is
/// typed "Event" yet mostly deliveries, Shubin mining is mine and
/// deliver). Then the contract name decides, and the second value is true
/// (this app's reading, inferred):
///
/// - "Salvage" for any name with salvage in it;
/// - for generators typed Other, Event or Mining: "Mining delivery" for
///   mining or resource-gathering names, "Delivery" for names with a
///   delivery word (not a recovery), else the name's own type when it has
///   one.
pub fn family(generator: Option<&str>, contract: Option<&str>) -> (String, bool) {
    let base = gc_parse::mission_type(generator.or(contract));
    let name = contract.unwrap_or("").to_ascii_lowercase();
    let gen = generator.unwrap_or("").to_ascii_lowercase();
    if name.contains("salvage") || gen.contains("salvage") {
        return ("Salvage".into(), true);
    }
    if matches!(base, "Other" | "Event" | "Mining") && !name.is_empty() {
        if name.contains("mining") || name.contains("resourcegathering") {
            return ("Mining delivery".into(), true);
        }
        if !name.contains("recover") && DELIVERY_WORDS.iter().any(|w| name.contains(w)) {
            return ("Delivery".into(), true);
        }
        if base != "Mining" {
            let t = gc_parse::mission_type(contract);
            if !matches!(t, "Other" | "Event") {
                return (t.into(), true);
            }
        }
    }
    (base.into(), false)
}

impl ContractBoard {
    /// True when the contract was not seen in the current session.
    pub fn carried_over(&self, c: &Contract) -> bool {
        self.session > 0 && c.session < self.session
    }

    /// When the oldest open contract was first seen.
    pub fn oldest_open(&self) -> OldestOpen {
        let mut oldest = OldestOpen::NoneOpen;
        for c in self.contracts.values().filter(|c| c.outcome().is_none()) {
            let Some(t) = c.first_seen.as_deref().and_then(log_ms) else {
                return OldestOpen::Unknown;
            };
            oldest = match oldest {
                OldestOpen::At(o) => OldestOpen::At(o.min(t)),
                _ => OldestOpen::At(t),
            };
        }
        oldest
    }

    /// Drops contracts not seen in this game launch; returns them.
    pub fn clear_carried_over(&mut self) -> Vec<Contract> {
        let now = self.session;
        self.take_where(|c| now > 0 && c.session < now)
    }

    /// Drops finished contracts; returns them.
    pub fn clear_finished(&mut self) -> Vec<Contract> {
        self.take_where(|c| c.outcome().is_some())
    }

    fn take_where(&mut self, f: impl Fn(&Contract) -> bool) -> Vec<Contract> {
        let ids: Vec<String> = self
            .contracts
            .values()
            .filter(|c| f(c))
            .map(|c| c.mission_id.clone())
            .collect();
        ids.iter()
            .filter_map(|id| self.contracts.remove(id))
            .collect()
    }

    /// Minutes since the contract's newest line, in log time.
    pub fn quiet_minutes(&self, c: &Contract) -> Option<i64> {
        minutes_between(c.last_seen.as_deref(), self.latest.as_deref())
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
                let Some(id) = l.str_field("missionId").and_then(lower) else {
                    return false;
                };
                let end = l.str_field("completionType").map(End::from_completion);
                let reason = l.str_field("reason").map(str::to_string);
                return self.update(&id, ts, live, false, |c| {
                    if end.is_some() {
                        c.ended = end;
                        c.end_reason = reason;
                        c.ended_at = ts.map(str::to_string);
                    }
                });
            }
            "mission:marker" => {
                let Some(id) = l.str_field("missionId").and_then(lower) else {
                    return false;
                };
                let generator = l.str_field("generator").map(str::to_string);
                let contract = CONTRACT.captures(&l.raw).map(|m| m[1].to_string());
                return self.update(&id, ts, live, true, |c| {
                    if c.generator.is_none() {
                        c.generator = generator;
                    }
                    if c.contract.is_none() {
                        c.contract = contract;
                    }
                });
            }
            "mission:start" | "mission:objective:marker" => {
                return match l.str_field("missionId").and_then(lower) {
                    Some(id) => self.update(&id, ts, live, false, |_| {}),
                    None => false,
                };
            }
            _ => {}
        }
        if l.raw.contains(UPSERT_TAG) {
            return self.upsert(&l.raw, ts, live);
        }
        if l.raw.contains(NOTIFY_TAG) {
            if let Some(changed) = self.notice(&l.raw, ts, live) {
                return changed;
            }
            // Any other notice for a known contract keeps it fresh.
            if let Some(id) = l.str_field("missionId").and_then(lower) {
                return self.update(&id, ts, live, false, |_| {});
            }
        }
        false
    }

    /// The contract notices; `None` for any other line.
    fn notice(&mut self, raw: &str, ts: Option<&str>, live: bool) -> Option<bool> {
        let m = NOTICE.captures(raw)?;
        let id = lower(&m[3])?;
        let text = m[2].to_string();
        let obj = m.get(4).map(|o| o.as_str().trim().to_ascii_lowercase());
        let obj = obj.filter(|o| !o.is_empty());
        Some(match &m[1] {
            "Contract Accepted" => {
                let t = read_title(&text);
                self.update(&id, ts, live, true, |c| {
                    if !t.title.is_empty() {
                        c.title = Some(t.title);
                    }
                    if t.rep.is_some() {
                        c.rep = t.rep;
                    }
                    c.bp |= t.bp;
                    if c.accepted.is_none() {
                        c.accepted = ts.map(str::to_string);
                    }
                })
            }
            "Contract Complete" | "Contract Failed" => {
                let end = if &m[1] == "Contract Complete" {
                    End::Complete
                } else {
                    End::Failed
                };
                self.update(&id, ts, live, false, |c| {
                    // The end line, when read, already said.
                    if c.ended.is_none() {
                        c.ended = Some(end);
                        c.ended_at = ts.map(str::to_string);
                    }
                })
            }
            kind => {
                let Some(obj) = obj else {
                    return Some(self.update(&id, ts, live, false, |_| {}));
                };
                let state = match kind {
                    "Objective Complete" => Some(ObjState::Completed),
                    "Objective Withdrawn" => Some(ObjState::Withdrawn),
                    "Objective Failed" => Some(ObjState::Failed),
                    _ => None,
                };
                let text = clean(&text);
                // A new objective may add the contract: the app started
                // after the accept line.
                self.update(&id, ts, live, state.is_none(), |c| {
                    let o = c.objective(&obj, ts);
                    if o.text.is_none() && !text.is_empty() {
                        o.text = Some(text);
                    }
                    if let Some(s) = state {
                        c.set_state(&obj, s, ts);
                    }
                })
            }
        })
    }

    /// The objective-state line. It never adds a contract.
    fn upsert(&mut self, raw: &str, ts: Option<&str>, live: bool) -> bool {
        let Some(m) = UPSERT.captures(raw) else {
            return false;
        };
        let Some(id) = lower(&m[1]) else {
            return false;
        };
        let obj = m[2].to_ascii_lowercase();
        let state = ObjState::from_log(&m[3]);
        let flags = m.get(4).map_or("", |f| f.as_str());
        let shown = flags.contains("ShowInLog") && !flags.contains("Hidden");
        self.update(&id, ts, live, false, |c| {
            if obj.starts_with("phase_") {
                return;
            }
            let known = c.objectives.iter().any(|o| o.id == obj);
            if let Some(s) = state.filter(|_| known || shown) {
                c.set_state(&obj, s, ts);
            }
        })
    }

    /// Runs `f` on contract `id`, adding it first when the line is live and
    /// `may_add`; stamps it seen. Removed contracts are left alone. True
    /// when anything changed.
    fn update(
        &mut self,
        id: &str,
        ts: Option<&str>,
        live: bool,
        may_add: bool,
        f: impl FnOnce(&mut Contract),
    ) -> bool {
        if self.removed.contains_key(id) {
            return false;
        }
        let session = self.session;
        if !self.contracts.contains_key(id) {
            if !(live && may_add) {
                return false;
            }
            self.contracts.insert(
                id.to_string(),
                Contract {
                    mission_id: id.to_string(),
                    first_seen: ts.map(str::to_string),
                    session,
                    ..Contract::default()
                },
            );
        }
        let Some(c) = self.contracts.get_mut(id) else {
            return false;
        };
        let before = c.clone();
        f(c);
        if live {
            c.session = session;
        }
        later(&mut c.last_seen, ts);
        let changed = before != *c;
        if live {
            later(&mut self.latest, ts);
        }
        changed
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
        later(&mut self.latest, l.timestamp.as_deref());
        // Finished contracts and removed ones of earlier launches leave.
        let now = self.session;
        self.contracts
            .retain(|_, c| c.outcome().is_none() || c.session >= now);
        self.removed.clear();
        true
    }

    /// Contracts, newest first (by accept time, else first line).
    pub fn newest_first(&self) -> Vec<&Contract> {
        let mut v: Vec<&Contract> = self.contracts.values().collect();
        let key = |c: &Contract| {
            c.accepted
                .as_deref()
                .or(c.first_seen.as_deref())
                .and_then(log_secs)
                .unwrap_or(i64::MIN)
        };
        v.sort_by(|a, b| key(b).cmp(&key(a)).then(a.mission_id.cmp(&b.mission_id)));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_titles_with_rep_and_bp_tags() {
        let t = read_title("  Placeholder Ore Order <EM4>[300 Rep] [BP]*</EM4>: ");
        assert_eq!(t.title, "Placeholder Ore Order");
        assert_eq!(t.rep.as_deref(), Some("300 Rep"));
        assert!(t.bp);
        let t = read_title("  Placeholder Run <EM4>[50/100/200 Rep]</EM4>: ");
        assert_eq!(t.rep.as_deref(), Some("50/100/200 Rep"));
        assert!(!t.bp);
        let t = read_title("  Placeholder Aid: Large Scale: ");
        assert_eq!(
            t,
            Title {
                title: "Placeholder Aid: Large Scale".into(),
                rep: None,
                bp: false
            }
        );
        let t = read_title(" X <EM4>[BP]</EM4>: ");
        assert_eq!((t.rep, t.bp), (None, true));
    }

    #[test]
    fn a_word_in_an_emphasis_tag_stays_in_the_title() {
        // The shape of a "DIRECT" haul (Neo's log, 2026-12-18), made-up places.
        let t = read_title(
            "  Experienced | <EM3>DIRECT</EM3> Stellar Large Haul | Placeholder Yard > Placeholder Station <EM4>[50/100 Rep]</EM4>: ",
        );
        assert_eq!(
            t.title,
            "Experienced | DIRECT Stellar Large Haul | Placeholder Yard > Placeholder Station"
        );
        // The tier tag after it is still read.
        assert_eq!(t.rep.as_deref(), Some("50/100 Rep"));
        let t = read_title("  Experienced | <EM3>DIRECT</EM3> Stellar Large Haul | A > B: ");
        assert_eq!(t.title, "Experienced | DIRECT Stellar Large Haul | A > B");
        assert_eq!(t.rep, None);
    }

    #[test]
    fn reads_difficulty_and_system_off_contract_names() {
        assert_eq!(system_of("InterSec_Bounty_Nyx_Easy"), Some("Nyx"));
        assert_eq!(
            difficulty_of("InterSec_Bounty_Nyx_Easy").as_deref(),
            Some("Easy")
        );
        assert_eq!(
            difficulty_of("Guild_Bounty_Pyro_VeryHard_2").as_deref(),
            Some("Very hard")
        );
        assert_eq!(system_of("X_RG_ShipMining_Stanton2_Rank1"), Some("Stanton"));
        assert_eq!(
            difficulty_of("X_RG_ShipMining_Stanton2_Rank1").as_deref(),
            Some("Rank 1")
        );
        assert_eq!(
            system_of("CleanAir_Bulk_MedicalSupplies_System-To-System"),
            None
        );
        assert_eq!(difficulty_of("CleanAir_Bulk_MedicalSupplies_0"), None);
        assert_eq!(system_of("Pyrotechnic_Thing"), None);
    }

    #[test]
    fn families_from_generator_and_contract_name() {
        let f = |g: &str, c: &str| family(Some(g), Some(c));
        assert_eq!(
            f("InterSec_KillShip", "InterSec_Bounty_Nyx_Easy"),
            ("Bounty".into(), false)
        );
        assert_eq!(
            f("CleanAir", "CleanAir_Bulk_MedicalSupplies_0"),
            ("Delivery".into(), true)
        );
        assert_eq!(
            f(
                "Shubin_ResourceGathering_ShipMining",
                "Shubin_RG_Discovery_ShipMining_Nyx_Rank0_Local_Choice"
            ),
            ("Mining delivery".into(), true)
        );
        assert_eq!(
            f(
                "Adagio_ResourceGathering_ShipSalvage",
                "Adagio_RG_ShipSalvage_Stanton_Rank1_RMC_CMats"
            ),
            ("Salvage".into(), true)
        );
        assert_eq!(
            f("CleanAir", "CleanAir_Killship_Easy"),
            ("Bounty".into(), true)
        );
        assert_eq!(
            f("Covalex_Hauling", "Covalex_HaulCargo_AToB_Stanton"),
            ("Hauling".into(), false)
        );
        assert_eq!(family(None, None), ("Other".into(), false));
    }
}
