//! The live monitor's in-memory buffers (store.md section 5): a port of
//! `handleLogChange`, `_rememberSession`, `_indexMission` and `recordPlayer`
//! in `services/LiveRelay.js`. Nothing here touches the database; every
//! buffer is capped like the JS so memory stays bounded.

use gc_model::{id_for, kinds, ParsedLine};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock};

/// `recent[]` cap (LR:10673).
pub const RECENT_CAP: usize = 500;
/// `flagged[]` cap (LR:10677).
pub const FLAGGED_CAP: usize = 2000;
/// `SESSION_LOG_CAP` for `logs` and `activities`.
pub const SESSION_LOG_CAP: usize = 2000;
/// `SESSION_EVENT_CAP` for the classified collections.
pub const SESSION_EVENT_CAP: usize = 4000;
/// `sessions[]` cap.
pub const SESSIONS_CAP: usize = 50;
/// `MONITOR_MISSION_CAP`.
pub const MONITOR_MISSION_CAP: usize = 250;
/// Notifications kept per mission group.
pub const GROUP_NOTIFICATIONS_CAP: usize = 100;

const ZERO_MISSION: &str = "00000000-0000-0000-0000-000000000000";

static INTEREST_HINTS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(?-u:\b)(kill|killed|death|died|destroy|destruct|destruction|incap|corpse|fatal|eject|defeat|defeated|hostile|objective|mission|contract|bounty)(?-u:\b)",
    )
    .expect("interest regex")
});

static COMBAT_OBJECTIVE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(?-u:\b)(defeat|defeated|destroy|destroyed|eliminate|eliminated|hostile|wave|waves|bounty|kill)(?-u:\b)",
    )
    .expect("combat regex")
});

/// `idFor(content)` of LiveRelay.js: one-part `id_for`.
fn id_of(content: &str) -> String {
    id_for(&[Some(content)])
}

/// Insertion-ordered map with a cap: `_rememberSession`. Re-setting an
/// existing id keeps its place; the oldest id is evicted over the cap.
#[derive(Debug)]
pub struct Bucket<T> {
    cap: usize,
    order: VecDeque<String>,
    map: HashMap<String, T>,
}

impl<T> Bucket<T> {
    pub fn new(cap: usize) -> Self {
        Bucket {
            cap,
            order: VecDeque::new(),
            map: HashMap::new(),
        }
    }

    pub fn insert(&mut self, id: String, value: T) {
        if !self.map.contains_key(&id) {
            self.order.push_back(id.clone());
            while self.order.len() > self.cap {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
        }
        self.map.insert(id, value);
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Oldest first (JS `Object.values`).
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + '_ {
        self.order.iter().filter_map(|id| self.map.get(id))
    }

    /// JS `arr.slice(-n).reverse()`.
    pub fn newest(&self, n: usize) -> impl Iterator<Item = &T> + '_ {
        self.iter().rev().take(n)
    }
}

/// One `recent[]` / `flagged[]` row.
#[derive(Debug)]
pub struct RecentRow {
    pub seq: u64,
    pub kind: String,
    pub tag: Option<String>,
    pub verified: bool,
    pub timestamp: Option<String>,
    pub recognized: bool,
    pub raw: String,
}

impl RecentRow {
    pub fn to_json(&self) -> Value {
        json!({
            "seq": self.seq,
            "kind": self.kind,
            "tag": self.tag,
            "verified": self.verified,
            "timestamp": self.timestamp,
            "recognized": self.recognized,
            "raw": self.raw,
        })
    }
}

#[derive(Debug, Clone)]
struct Objective {
    id: String,
    first_seen: Option<String>,
    last_seen: Option<String>,
    updates: u64,
    text: Option<String>,
    combat: bool,
}

impl Objective {
    fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), Value::from(self.id.clone()));
        m.insert("firstSeen".into(), opt(&self.first_seen));
        m.insert("updates".into(), Value::from(self.updates));
        if let Some(t) = &self.text {
            m.insert("text".into(), Value::from(t.clone()));
        }
        m.insert("lastSeen".into(), opt(&self.last_seen));
        if self.combat {
            m.insert("combat".into(), Value::Bool(true));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone)]
pub struct MissionGroup {
    pub id: String,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    pub generator: Option<String>,
    pub started_at: Option<String>,
    pub contract_id: Option<String>,
    pub ended_at: Option<String>,
    pub outcome: Option<String>,
    pub reason: Option<String>,
    pub player: Option<String>,
    objective_ids: Vec<String>,
    objective_set: HashSet<String>,
    notifications: VecDeque<Value>,
}

fn opt(v: &Option<String>) -> Value {
    v.clone().map(Value::String).unwrap_or(Value::Null)
}

/// A kind-specific field as JSON, `None` when the JS value is `undefined`.
fn field<'a>(ev: &'a ParsedLine, key: &str) -> Option<&'a Value> {
    ev.fields.get(key)
}

/// A kind-specific field when it is a non-empty string (JS truthy string).
fn truthy<'a>(ev: &'a ParsedLine, key: &str) -> Option<&'a str> {
    ev.str_field(key).filter(|s| !s.is_empty())
}

/// Copy `key` from the event when defined (JS omits `undefined` keys).
fn put(m: &mut Map<String, Value>, key: &str, ev: &ParsedLine) {
    if let Some(v) = field(ev, key) {
        m.insert(key.to_string(), v.clone());
    }
}

fn ts(ev: &ParsedLine) -> Value {
    opt(&ev.timestamp)
}

#[derive(Debug, Clone)]
struct PlayerRow {
    id: String,
    name: String,
    first_seen: Option<String>,
    last_seen: Option<String>,
    logins: u64,
}

/// All live buffers. One per engine; the engine thread writes, the API reads.
#[derive(Debug)]
pub struct Monitor {
    /// Bumped on every line; caches key on it.
    pub generation: u64,
    seq: u64,
    pub recent: VecDeque<Arc<RecentRow>>,
    pub flagged: VecDeque<Arc<RecentRow>>,
    pub logs: Bucket<ParsedLine>,
    pub activities: Bucket<Value>,
    pub kills: Bucket<Value>,
    pub incaps: Bucket<Value>,
    pub deaths: Bucket<Value>,
    pub vehicles: Bucket<Value>,
    pub missionlog: Bucket<Value>,
    pub notifications: Bucket<Value>,
    pub logins: Bucket<Value>,
    pub combatlog: Bucket<Value>,
    players: Vec<PlayerRow>,
    player_idx: HashMap<String, usize>,
    objectives: HashMap<String, Objective>,
    groups: Vec<MissionGroup>,
    group_idx: HashMap<String, usize>,
    detached_session: Map<String, Value>,
    session_in_list: bool,
    sessions: VecDeque<Map<String, Value>>,
    /// `_sessionHandle`: the handle of the last `player:login`.
    pub session_handle: Option<String>,
    /// `this.channel` (stamped into new sessions).
    pub channel: Option<String>,
}

impl Monitor {
    pub fn new(channel: Option<String>) -> Self {
        Monitor {
            generation: 0,
            seq: 0,
            recent: VecDeque::with_capacity(RECENT_CAP + 1),
            flagged: VecDeque::new(),
            logs: Bucket::new(SESSION_LOG_CAP),
            activities: Bucket::new(SESSION_LOG_CAP),
            kills: Bucket::new(SESSION_EVENT_CAP),
            incaps: Bucket::new(SESSION_EVENT_CAP),
            deaths: Bucket::new(SESSION_EVENT_CAP),
            vehicles: Bucket::new(SESSION_EVENT_CAP),
            missionlog: Bucket::new(SESSION_EVENT_CAP),
            notifications: Bucket::new(SESSION_EVENT_CAP),
            logins: Bucket::new(SESSION_EVENT_CAP),
            combatlog: Bucket::new(SESSION_EVENT_CAP),
            players: Vec::new(),
            player_idx: HashMap::new(),
            objectives: HashMap::new(),
            groups: Vec::new(),
            group_idx: HashMap::new(),
            detached_session: Map::new(),
            session_in_list: false,
            sessions: VecDeque::new(),
            session_handle: None,
            channel,
        }
    }

    /// The current game session object (`this.session`).
    pub fn session(&self) -> Value {
        let m = if self.session_in_list {
            self.sessions.back().unwrap_or(&self.detached_session)
        } else {
            &self.detached_session
        };
        Value::Object(m.clone())
    }

    fn session_mut(&mut self) -> &mut Map<String, Value> {
        if self.session_in_list {
            if let Some(s) = self.sessions.back_mut() {
                return s;
            }
        }
        &mut self.detached_session
    }

    /// `sessions[]`, oldest to newest.
    pub fn sessions(&self) -> Value {
        Value::Array(
            self.sessions
                .iter()
                .map(|m| Value::Object(m.clone()))
                .collect(),
        )
    }

    pub fn sessions_len(&self) -> usize {
        self.sessions.len()
    }

    /// `handleLogChange(entry)` minus the history and emit side effects.
    pub fn handle(&mut self, ev: &ParsedLine) {
        self.generation += 1;
        let entry = ev.raw.as_str();
        let id = id_of(entry);

        if let Some((key, value)) = gc_parse::session_info(entry) {
            self.session_mut()
                .insert(key.to_string(), Value::String(value));
        }

        self.logs.insert(id.clone(), ev.clone());
        let activity = json!({
            "type": "StarCitizenLogEntry",
            "id": id,
            "kind": ev.kind,
            "timestamp": ev.timestamp,
            "object": { "id": id, "content": entry },
            "target": "/logs",
        });
        self.activities.insert(id.clone(), activity);

        let recognized = !(ev.kind == kinds::LOG_RAW || ev.kind == kinds::LOG_NOTICE);
        self.seq += 1;
        let rec = Arc::new(RecentRow {
            seq: self.seq,
            kind: ev.kind.clone(),
            tag: ev.tag.clone(),
            verified: ev.verified,
            timestamp: ev.timestamp.clone(),
            recognized,
            raw: entry.to_string(),
        });
        self.recent.push_back(Arc::clone(&rec));
        if self.recent.len() > RECENT_CAP {
            self.recent.pop_front();
        }
        let tracked = ev.kind == kinds::KILL
            || ev.kind == kinds::VEHICLE_DESTROY
            || ev.kind.starts_with("mission:");
        if tracked || INTEREST_HINTS.is_match(entry) {
            self.flagged.push_back(rec);
            if self.flagged.len() > FLAGGED_CAP {
                self.flagged.pop_front();
            }
        }

        match ev.kind.as_str() {
            kinds::KILL => {
                let handle = self.session_handle.as_deref();
                let killer = ev.str_field("killer");
                let victim = ev.str_field("victim");
                let involves = if killer.is_some() && killer == handle {
                    "kill"
                } else if victim.is_some() && victim == handle {
                    "death"
                } else {
                    "other"
                };
                let mut k = Map::new();
                k.insert("id".into(), Value::from(id.clone()));
                for key in [
                    "killer",
                    "victim",
                    "weapon",
                    "weaponClass",
                    "zone",
                    "damageType",
                    "killerId",
                    "victimId",
                ] {
                    put(&mut k, key, ev);
                }
                k.insert("killerNpc".into(), Value::Bool(gc_parse::is_npc(killer)));
                k.insert("victimNpc".into(), Value::Bool(gc_parse::is_npc(victim)));
                k.insert("involves".into(), Value::from(involves));
                k.insert("timestamp".into(), ts(ev));
                k.insert("raw".into(), Value::from(entry));
                self.kills.insert(id, Value::Object(k));
            }
            kinds::PLAYER_LOGIN => {
                let handle = ev.str_field("handle").map(str::to_string);
                self.session_handle.clone_from(&handle);
                self.record_player(handle.as_deref(), ev.timestamp.as_deref());
            }
            kinds::PLAYER_INCAP => {
                let mut m = Map::new();
                m.insert("id".into(), Value::from(id.clone()));
                m.insert("kind".into(), Value::from(ev.kind.clone()));
                m.insert("player".into(), self.handle_value());
                put(&mut m, "text", ev);
                m.insert("timestamp".into(), ts(ev));
                m.insert("raw".into(), Value::from(entry));
                self.incaps.insert(id, Value::Object(m));
            }
            kinds::PLAYER_DEATH => {
                let mut m = Map::new();
                m.insert("id".into(), Value::from(id.clone()));
                m.insert("kind".into(), Value::from(ev.kind.clone()));
                m.insert("player".into(), self.handle_value());
                put(&mut m, "bodyId", ev);
                m.insert("timestamp".into(), ts(ev));
                m.insert("raw".into(), Value::from(entry));
                self.deaths.insert(id, Value::Object(m));
            }
            kinds::VEHICLE_DESTROY => {
                let mut m = Map::new();
                m.insert("id".into(), Value::from(id.clone()));
                put(&mut m, "vehicle", ev);
                m.insert(
                    "vehicleName".into(),
                    gc_parse::ship_name(ev.str_field("vehicle"))
                        .map(Value::String)
                        .unwrap_or(Value::Null),
                );
                for key in ["cause", "attacker", "fromLevel", "toLevel"] {
                    put(&mut m, key, ev);
                }
                m.insert("timestamp".into(), ts(ev));
                m.insert("raw".into(), Value::from(entry));
                self.vehicles.insert(id, Value::Object(m));
            }
            kinds::MISSION_CONTRACT
            | kinds::MISSION_OBJECTIVE
            | kinds::MISSION_NOTIFICATION
            | kinds::MISSION_MARKER
            | kinds::MISSION_START
            | kinds::MISSION_END => {
                let mut m = Map::new();
                m.insert("id".into(), Value::from(id.clone()));
                m.insert("kind".into(), Value::from(ev.kind.clone()));
                m.insert("timestamp".into(), ts(ev));
                for key in [
                    "contract",
                    "generator",
                    "text",
                    "objectiveId",
                    "missionId",
                    "contractId",
                    "completionType",
                    "reason",
                    "player",
                ] {
                    put(&mut m, key, ev);
                }
                m.insert("raw".into(), Value::from(entry));
                self.missionlog.insert(id, Value::Object(m));
                self.index_mission(ev);
            }
            kinds::HUD_NOTIFICATION => {
                let mut m = Map::new();
                m.insert("id".into(), Value::from(id.clone()));
                m.insert("kind".into(), Value::from(ev.kind.clone()));
                put(&mut m, "text", ev);
                m.insert("timestamp".into(), ts(ev));
                m.insert("raw".into(), Value::from(entry));
                self.notifications.insert(id, Value::Object(m));
            }
            kinds::SESSION_START => {
                let mut s = Map::new();
                if let Some(v) = field(ev, "startedOn") {
                    s.insert("startedOn".into(), v.clone());
                }
                s.insert("detectedAt".into(), ts(ev));
                s.insert("channel".into(), opt(&self.channel));
                self.sessions.push_back(s);
                if self.sessions.len() > SESSIONS_CAP {
                    self.sessions.pop_front();
                }
                self.session_in_list = true;
            }
            _ => {}
        }
    }

    fn handle_value(&self) -> Value {
        match self.session_handle.as_deref() {
            Some(h) if !h.is_empty() => Value::from(h),
            _ => Value::Null,
        }
    }

    /// `recordPlayer(name, timestamp)`.
    fn record_player(&mut self, name: Option<&str>, timestamp: Option<&str>) {
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            return;
        };
        let key = name.to_lowercase();
        let ts = timestamp.map(str::to_string);
        match self.player_idx.get(&key) {
            Some(&i) => {
                let p = &mut self.players[i];
                p.name = name.to_string();
                p.last_seen.clone_from(&ts);
                p.logins += 1;
            }
            None => {
                self.player_idx.insert(key.clone(), self.players.len());
                self.players.push(PlayerRow {
                    id: key,
                    name: name.to_string(),
                    first_seen: ts.clone(),
                    last_seen: ts.clone(),
                    logins: 1,
                });
            }
        }
        // JS: `name + '|' + timestamp`, so a missing timestamp is "null".
        let login_id = id_of(&format!("{name}|{}", timestamp.unwrap_or("null")));
        let login = json!({ "id": login_id, "name": name, "timestamp": ts });
        self.logins.insert(login_id, login);
    }

    /// `_indexMission(ev)`.
    fn index_mission(&mut self, ev: &ParsedLine) {
        let text = truthy(ev, "text");
        let objective_id = truthy(ev, "objectiveId");
        if let Some(oid) = objective_id {
            let o = self
                .objectives
                .entry(oid.to_string())
                .or_insert_with(|| Objective {
                    id: oid.to_string(),
                    first_seen: ev.timestamp.clone(),
                    last_seen: None,
                    updates: 0,
                    text: None,
                    combat: false,
                });
            if let Some(t) = text {
                o.text = Some(t.to_string());
            }
            o.last_seen.clone_from(&ev.timestamp);
            o.updates += 1;
        }
        if let Some(mid) = truthy(ev, "missionId").filter(|m| *m != ZERO_MISSION) {
            let i = match self.group_idx.get(mid) {
                Some(&i) => i,
                None => {
                    self.group_idx.insert(mid.to_string(), self.groups.len());
                    self.groups.push(MissionGroup {
                        id: mid.to_string(),
                        first_seen: ev.timestamp.clone(),
                        last_seen: None,
                        generator: None,
                        started_at: None,
                        contract_id: None,
                        ended_at: None,
                        outcome: None,
                        reason: None,
                        player: None,
                        objective_ids: Vec::new(),
                        objective_set: HashSet::new(),
                        notifications: VecDeque::new(),
                    });
                    self.groups.len() - 1
                }
            };
            let m = &mut self.groups[i];
            m.last_seen.clone_from(&ev.timestamp);
            if let Some(g) = truthy(ev, "generator") {
                m.generator = Some(g.to_string());
            }
            if ev.kind == kinds::MISSION_START {
                if m.started_at.is_none() {
                    m.started_at.clone_from(&ev.timestamp);
                }
                if let Some(c) = truthy(ev, "contractId") {
                    m.contract_id = Some(c.to_string());
                }
            }
            if ev.kind == kinds::MISSION_END {
                m.ended_at.clone_from(&ev.timestamp);
                m.outcome = ev.str_field("completionType").map(str::to_string);
                m.reason = ev.str_field("reason").map(str::to_string);
                if let Some(p) = truthy(ev, "player") {
                    m.player = Some(p.to_string());
                }
            }
            if ev.kind == kinds::MISSION_NOTIFICATION {
                m.notifications.push_back(json!({
                    "text": field(ev, "text").cloned().unwrap_or(Value::Null),
                    "objectiveId": objective_id,
                    "timestamp": ev.timestamp,
                }));
                if m.notifications.len() > GROUP_NOTIFICATIONS_CAP {
                    m.notifications.pop_front();
                }
            }
            if let Some(oid) = objective_id {
                if m.objective_set.insert(oid.to_string()) {
                    m.objective_ids.push(oid.to_string());
                }
            }
        }
        if let Some(t) = text.filter(|t| COMBAT_OBJECTIVE.is_match(t)) {
            if let Some(o) = objective_id.and_then(|oid| self.objectives.get_mut(oid)) {
                o.combat = true;
            }
            let ts_str = ev.timestamp.as_deref().unwrap_or("null");
            let cid = id_of(&format!("{t}|{ts_str}"));
            let c = json!({
                "id": cid,
                "text": t,
                "missionId": truthy(ev, "missionId"),
                "objectiveId": objective_id,
                "timestamp": ev.timestamp,
            });
            self.combatlog.insert(cid, c);
        }
    }

    /// `_formatMissionGroup(m)`.
    fn format_group(&self, m: &MissionGroup) -> Value {
        let objectives: Vec<Value> = m
            .objective_ids
            .iter()
            .filter_map(|oid| self.objectives.get(oid))
            .map(Objective::to_json)
            .collect();
        let title = m
            .notifications
            .back()
            .and_then(|n| n.get("text").cloned())
            .unwrap_or(Value::Null);
        let truthy_opt = |v: &Option<String>| match v.as_deref() {
            Some(s) if !s.is_empty() => Value::from(s),
            _ => Value::Null,
        };
        let status = match m.outcome.as_deref() {
            Some(o) if !o.is_empty() => Value::from(o),
            _ if m.started_at.as_deref().is_some_and(|s| !s.is_empty()) => Value::from("Active"),
            _ => Value::Null,
        };
        json!({
            "id": m.id,
            "title": title,
            "generator": truthy_opt(&m.generator),
            "type": gc_parse::mission_type(m.generator.as_deref()),
            "firstSeen": m.first_seen,
            "lastSeen": m.last_seen,
            "startedAt": truthy_opt(&m.started_at),
            "endedAt": truthy_opt(&m.ended_at),
            "outcome": truthy_opt(&m.outcome),
            "reason": truthy_opt(&m.reason),
            "status": status,
            "contractId": truthy_opt(&m.contract_id),
            "player": truthy_opt(&m.player),
            "objectives": objectives,
            "notifications": m.notifications.iter().cloned().collect::<Vec<_>>(),
        })
    }

    /// `missionGroups` getter: every group, insertion order.
    pub fn mission_groups(&self) -> Value {
        Value::Array(self.groups.iter().map(|m| self.format_group(m)).collect())
    }

    /// `_missionGroupsSnapshot(limit)`.
    pub fn mission_groups_snapshot(&self, limit: usize) -> Value {
        let cap = if limit > 0 {
            limit
        } else {
            MONITOR_MISSION_CAP
        };
        if self.groups.len() <= cap {
            return self.mission_groups();
        }
        let mut refs: Vec<&MissionGroup> = self.groups.iter().collect();
        // Stable sort, newest lastSeen first (ISO strings compare as text).
        refs.sort_by(|a, b| {
            b.last_seen
                .as_deref()
                .unwrap_or("")
                .cmp(a.last_seen.as_deref().unwrap_or(""))
        });
        Value::Array(
            refs.into_iter()
                .take(cap)
                .map(|m| self.format_group(m))
                .collect(),
        )
    }

    pub fn mission_group_count(&self) -> usize {
        self.groups.len()
    }

    /// Started missions without an outcome (merged into analytics).
    pub fn active_groups(&self) -> impl Iterator<Item = &MissionGroup> + '_ {
        self.groups.iter().filter(|m| {
            m.started_at.as_deref().is_some_and(|s| !s.is_empty())
                && !m.outcome.as_deref().is_some_and(|s| !s.is_empty())
        })
    }

    /// `missionStats()`.
    pub fn mission_stats(&self) -> Value {
        let (mut accepted, mut completed, mut abandoned, mut failed, mut deactivated, mut active) =
            (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
        for m in &self.groups {
            let started = m.started_at.as_deref().is_some_and(|s| !s.is_empty());
            if started {
                accepted += 1;
            }
            match m.outcome.as_deref() {
                Some("Complete") => completed += 1,
                Some("Abandon") => abandoned += 1,
                Some("Fail") => failed += 1,
                Some("Deactivate") => deactivated += 1,
                _ => {
                    if started {
                        active += 1
                    }
                }
            }
        }
        json!({
            "accepted": accepted, "completed": completed, "abandoned": abandoned,
            "failed": failed, "deactivated": deactivated, "active": active,
        })
    }

    /// `_sessionCounts()`.
    pub fn session_counts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        for (k, n) in [
            ("activities", self.activities.len()),
            ("players", self.players.len()),
            ("logins", self.logins.len()),
            ("vehicles", self.vehicles.len()),
            ("kills", self.kills.len()),
            ("incaps", self.incaps.len()),
            ("deaths", self.deaths.len()),
            ("missionlog", self.missionlog.len()),
            ("missions", self.groups.len()),
            ("notifications", self.notifications.len()),
            ("combat", self.combatlog.len()),
            ("logs", self.logs.len()),
            ("flagged", self.flagged.len()),
        ] {
            m.insert(k.into(), Value::from(n as u64));
        }
        m
    }

    /// `players` getter: distinct handles seen live.
    pub fn players_json(&self) -> Value {
        Value::Array(
            self.players
                .iter()
                .map(|p| {
                    json!({
                        "id": p.id, "name": p.name, "firstSeen": p.first_seen,
                        "lastSeen": p.last_seen, "logins": p.logins,
                    })
                })
                .collect(),
        )
    }

    pub fn player_names(&self) -> impl Iterator<Item = &str> + '_ {
        self.players.iter().map(|p| p.name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &str) -> ParsedLine {
        gc_parse::parse_line(s).unwrap()
    }

    #[test]
    fn bucket_keeps_first_insert_order_and_cap() {
        let mut b = Bucket::new(2);
        b.insert("a".into(), 1);
        b.insert("b".into(), 2);
        b.insert("a".into(), 3);
        assert_eq!(b.iter().copied().collect::<Vec<_>>(), vec![3, 2]);
        b.insert("c".into(), 4);
        assert_eq!(b.iter().copied().collect::<Vec<_>>(), vec![2, 4]);
        assert_eq!(b.newest(1).copied().collect::<Vec<_>>(), vec![4]);
    }

    #[test]
    fn the_current_vehicle_destroyed_line_is_a_ship_loss() {
        // Shape of a real 4.10 line; placeholder ids and names.
        let raw = "<2026-11-13T04:22:29.395Z> [Notice] <Vehicle Destroyed> Vehicle 'RSI_Aurora_Mk2_900000000101' [900000000101] class 'RSI_Aurora_Mk2' (owner player [900000000001], driver [0]) destroyed: reason [Combat] level [0] -> [2] flags [4066] killer 'TestRaider' [900000000002] authority [0] [Team_CGP4][Vehicle]";
        let mut m = Monitor::new(None);
        m.handle(&gc_parse::parse_line_current(raw).unwrap());
        let v = m.vehicles.iter().next().expect("one ship loss");
        assert_eq!(v["cause"], "Combat");
        assert_eq!(v["attacker"], "TestRaider");
        assert_eq!(m.flagged.len(), 1);
    }

    #[test]
    fn recent_and_flagged_are_capped() {
        let mut m = Monitor::new(None);
        for i in 0..(RECENT_CAP + 10) {
            m.handle(&line(&format!(
                "<2026-01-01T00:00:00.000Z> [Notice] <X> mission thing {i}"
            )));
        }
        assert_eq!(m.recent.len(), RECENT_CAP);
        assert_eq!(m.flagged.len(), RECENT_CAP + 10);
        assert_eq!(m.recent.back().unwrap().seq, (RECENT_CAP + 10) as u64);
    }

    #[test]
    fn mission_lifecycle_groups_and_stats() {
        let mid = "11111111-2222-3333-4444-555555555555";
        let mut m = Monitor::new(Some("LIVE".into()));
        m.handle(&line("<2026-01-01T00:00:00.000Z> [Notice] <Legacy login response> [CIG-net] User Login Success - Handle[TestPilot] - Time[1]"));
        m.handle(&line(&format!("<2026-01-01T00:00:01.000Z> [Notice] <CSCPlayerMissionLog::MissionStartCommsNotification> ContractId: [aaaa]. MissionId: {mid}")));
        m.handle(&line(&format!("<2026-01-01T00:00:02.000Z> [Notice] <EndMission> MissionId[{mid}] Player[TestPilot] PlayerId[1] CompletionType[Complete] Reason[Done]")));
        let s = m.mission_stats();
        assert_eq!(s["accepted"], 1);
        assert_eq!(s["completed"], 1);
        let g = m.mission_groups();
        assert_eq!(g[0]["status"], "Complete");
        assert_eq!(g[0]["player"], "TestPilot");
        assert_eq!(m.session_counts()["players"], 1);
        assert_eq!(m.session_counts()["missionlog"], 2);
    }
}
