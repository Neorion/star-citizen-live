//! `buildLiveFeed` from `functions/liveFeed.js`, for the local Game.log
//! buffers. Chat, mission broadcasts and inbox rows come from Fabric and are
//! left out (server.md section 1 degradation contract).

use crate::monitor::{Monitor, RecentRow};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::LazyLock;

/// `FEED_CATEGORIES`.
pub const CATEGORIES: [[&str; 2]; 9] = [
    ["chat", "Chat"],
    ["mission", "Missions"],
    ["combat", "Combat"],
    ["player", "Players"],
    ["quantum", "Quantum"],
    ["broadcast", "Broadcasts"],
    ["note", "Notes"],
    ["notify", "HUD"],
    ["log", "Other"],
];

/// `FEED_SOURCES`.
pub const SOURCES: [[&str; 2]; 3] = [["local", "Local"], ["peer", "Peers"], ["group", "Groups"]];

const STRUCTURED_KINDS: &[&str] = &[
    "kill",
    "player:death",
    "player:incap",
    "vehicle:destroy",
    "mission:contract",
    "mission:objective",
    "mission:notification",
    "mission:marker",
    "mission:start",
    "mission:end",
    "hud:notification",
    "player:login",
];

static RE_TS_PREFIX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^<\d{4}-\d{2}-\d{2}T[^>]+>\s*").unwrap());
static RE_CHANNEL_PREFIX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)^\[(Notice|Error|Warning|Display)\]\s*").unwrap());
static RE_TAG_PREFIX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^<[^>]+>\s*").unwrap());
static RE_QUOTED: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"'([^']{2,80})'").unwrap());
static RE_NICK: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"nickname="([^"]+)""#).unwrap());
static RE_LEVEL: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?i)Loading level\s+(\S+)").unwrap());
static RE_KIND_HEAD: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^[a-z]+:").unwrap());

fn is_js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JS `String#trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// JS `s.slice(0, n)` (UTF-16 units; never splits a character).
pub fn js_slice(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// A string field of a buffer row when JS-truthy (non-empty string).
fn st<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// `categoryForKind(kind)` for the kinds a local log produces.
pub fn category_for_kind(kind: &str) -> &'static str {
    let k = kind;
    if k == "ChatMessage" || k == "chat" {
        return "chat";
    }
    if k == "MissionBroadcast" || k == "broadcast" {
        return "broadcast";
    }
    if matches!(
        k,
        "NoteShare" | "NoteUpdate" | "IdentityNote" | "IdentityNoteUpdate"
    ) || k.starts_with("LocalGroup")
    {
        return "note";
    }
    if k.starts_with("mission:") || k.starts_with("Mission") {
        return "mission";
    }
    if matches!(
        k,
        "GroupChange"
            | "GroupOffer"
            | "GroupCreated"
            | "GroupIngest"
            | "GroupApplication"
            | "GroupApplicationDecision"
            | "FederationInvite"
            | "FederationInviteDecision"
            | "GroupChangeProposal"
            | "GroupChangeVote"
    ) {
        return "broadcast";
    }
    if matches!(
        k,
        "kill" | "player:death" | "player:incap" | "vehicle:destroy"
    ) {
        return "combat";
    }
    if k.starts_with("quantum:") {
        return "quantum";
    }
    if k == "hud:notification" {
        return "notify";
    }
    if k == "player:login" || k == "player:crimestat" || k.starts_with("session:") {
        return "player";
    }
    if k == "log:raw" || k == "log:notice" || k.is_empty() || k == "log" {
        return "log";
    }
    if k.starts_with("player:") {
        return "player";
    }
    "log"
}

/// `badge(kind, value, label)`.
fn badge(kind: &str, value: Option<&str>, label: &str) -> Option<Value> {
    let v = js_trim(value?);
    if v.is_empty() {
        return None;
    }
    Some(json!({ "kind": kind, "value": v, "label": if label.is_empty() { kind } else { label } }))
}

/// `badges(...list)`: drop empties, de-duplicate by `kind:value`.
fn badges(list: Vec<Option<Value>>) -> Value {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for b in list.into_iter().flatten() {
        let key = format!(
            "{}:{}",
            b["kind"].as_str().unwrap_or(""),
            b["value"].as_str().unwrap_or("")
        );
        if seen.insert(key) {
            out.push(b);
        }
    }
    Value::Array(out)
}

/// `humanizeKind(kind)`.
fn humanize_kind(kind: &str) -> String {
    let k = if kind.is_empty() { "event" } else { kind };
    let head = RE_KIND_HEAD.replace(k, |c: &regex::Captures<'_>| {
        let m = &c[0];
        format!("{} ", &m[..m.len() - 1])
    });
    head.replace(':', " · ").replace('_', " ")
}

/// `stripLogPrefix(raw)`.
fn strip_log_prefix(raw: &str) -> String {
    let s = js_trim(raw);
    let s = RE_TS_PREFIX.replace(s, "");
    let s = RE_CHANNEL_PREFIX.replace(&s, "").into_owned();
    let s = RE_TAG_PREFIX.replace(&s, "").into_owned();
    js_trim(&s).to_string()
}

fn first_quoted(raw: &str) -> Option<&str> {
    RE_QUOTED
        .captures(raw)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
}

fn or_else<'a>(s: &'a str, fallback: &'a str) -> &'a str {
    if s.is_empty() {
        fallback
    } else {
        s
    }
}

/// `summarizeRecent(ev)`.
fn summarize_recent(ev: &RecentRow) -> String {
    let kind = ev.kind.as_str();
    let raw = ev.raw.as_str();
    let rest = strip_log_prefix(raw);
    let q = first_quoted(raw);
    match kind {
        "quantum:select" => {
            return q.map_or("Selected a quantum target".into(), |q| {
                format!("Selected quantum target: {q}")
            })
        }
        "quantum:arrive" => {
            return q.map_or("Quantum drive arrived".into(), |q| {
                format!("Arrived at {q}")
            })
        }
        "quantum:route" => {
            return q.map_or("Calculating quantum route".into(), |q| {
                format!("Plotted route to {q}")
            })
        }
        "session:start" => return "Game session started".into(),
        "session:level" => {
            return RE_LEVEL
                .captures(&rest)
                .map_or("Loading level".into(), |c| format!("Loading {}", &c[1]));
        }
        "session:gamemode" => return "Game mode ready".into(),
        "session:disconnect" => {
            return RE_NICK
                .captures(raw)
                .map_or("Disconnected from server".into(), |c| {
                    format!("{} disconnected", &c[1])
                })
        }
        "player:crimestat" => {
            return match q {
                Some(q) => format!("CrimeStat: {q}"),
                None => or_else(js_slice(&rest, 140), "CrimeStat update").into(),
            }
        }
        "character:status" => {
            return q.map_or("Character status update".into(), |q| {
                format!("Character: {q}")
            })
        }
        _ => {}
    }
    if kind.starts_with("inventory:") {
        let h = humanize_kind(kind);
        return match h.strip_prefix("inventory ") {
            Some(r) => format!("Inventory · {r}"),
            None => h,
        };
    }
    if kind.starts_with("vehicle:") && kind != "vehicle:destroy" {
        let h = humanize_kind(kind);
        return q.map_or(h.clone(), |q| format!("{h}: {q}"));
    }
    if kind.starts_with("mission:") {
        if let Some(q) = q {
            return q.into();
        }
        let s = js_slice(&rest, 160);
        return if s.is_empty() {
            humanize_kind(kind)
        } else {
            s.into()
        };
    }
    if kind == "log:notice" {
        return or_else(js_slice(&rest, 160), "Game notice").into();
    }
    if kind == "log:raw" || !ev.recognized {
        return or_else(js_slice(&rest, 140), "Unrecognized log line").into();
    }
    let s = js_slice(&rest, 160);
    if s.is_empty() {
        humanize_kind(kind)
    } else {
        s.into()
    }
}

fn s_or_null(v: Option<&str>) -> Value {
    v.map(Value::from).unwrap_or(Value::Null)
}

fn ts_of(v: &Value) -> Value {
    s_or_null(st(v, "timestamp"))
}

#[allow(clippy::too_many_arguments)] // mirrors the JS item literal
fn local_item(
    id: String,
    ts: Value,
    category: &str,
    kind: &str,
    label: &str,
    who: Value,
    body: String,
    meta: Value,
    badges: Value,
    raw: Value,
) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("id".into(), Value::from(id));
    m.insert("ts".into(), ts);
    m.insert("category".into(), Value::from(category));
    m.insert("source".into(), Value::from("local"));
    m.insert("sourceId".into(), Value::Null);
    m.insert("kind".into(), Value::from(kind));
    m.insert("label".into(), Value::from(label));
    m.insert("who".into(), who);
    m.insert("body".into(), Value::from(body));
    m.insert("meta".into(), meta);
    m.insert("badges".into(), badges);
    m.insert("raw".into(), raw);
    m
}

fn item_from_kill(k: &Value) -> Map<String, Value> {
    let involves = st(k, "involves").unwrap_or("");
    let label = if involves == "death" { "death" } else { "kill" };
    let killer = st(k, "killer");
    let victim = st(k, "victim");
    let weapon = st(k, "weapon");
    let killer_npc = k["killerNpc"] == Value::Bool(true) || gc_parse::is_npc(killer);
    let victim_npc = k["victimNpc"] == Value::Bool(true) || gc_parse::is_npc(victim);
    let body = {
        let kr = killer.unwrap_or("Someone");
        let vc = victim.unwrap_or("someone");
        match involves {
            "death" => format!(
                "{vc} was killed by {kr}{}",
                weapon.map_or(String::new(), |w| format!(" ({w})"))
            ),
            "kill" => format!(
                "{kr} killed {vc}{}",
                weapon.map_or(String::new(), |w| format!(" with {w}"))
            ),
            _ => format!(
                "{kr} → {vc}{}{}",
                weapon.map_or(String::new(), |w| format!(" · {w}")),
                st(k, "damageType").map_or(String::new(), |d| format!(" · {d}"))
            ),
        }
    };
    local_item(
        format!("kill:{}", st(k, "id").unwrap_or("")),
        ts_of(k),
        "combat",
        "kill",
        label,
        Value::Null,
        body,
        s_or_null(st(k, "damageType")),
        badges(vec![
            badge("outcome", Some(label), "outcome"),
            badge("player", killer, "killer"),
            badge("player", victim, "victim"),
            badge("weapon", weapon, "weapon"),
            badge("type", st(k, "damageType"), "damage"),
            badge("zone", st(k, "zone"), "zone"),
            if killer_npc {
                badge("npc", Some("killer NPC"), "npc")
            } else {
                None
            },
            if victim_npc {
                badge("npc", Some("victim NPC"), "npc")
            } else {
                None
            },
        ]),
        s_or_null(st(k, "raw")),
    )
}

fn item_from_death(d: &Value) -> Map<String, Value> {
    let player = st(d, "player");
    let p = player.unwrap_or("You");
    let body = format!(
        "{p} died{}",
        if st(d, "bodyId").is_some() {
            " (corpse marked for recovery)"
        } else {
            ""
        }
    );
    local_item(
        format!("death:{}", st(d, "id").unwrap_or("")),
        ts_of(d),
        "combat",
        st(d, "kind").unwrap_or("player:death"),
        "death",
        s_or_null(player),
        body,
        Value::Null,
        badges(vec![
            badge("player", Some(p), "player"),
            badge("outcome", Some("death"), "outcome"),
            badge("zone", st(d, "zone").or(st(d, "location")), "zone"),
            if st(d, "bodyId").is_some() {
                badge("status", Some("corpse"), "status")
            } else {
                None
            },
        ]),
        s_or_null(st(d, "raw")),
    )
}

fn item_from_incap(d: &Value) -> Map<String, Value> {
    let player = st(d, "player");
    let p = player.unwrap_or("You");
    let body = match st(d, "text") {
        Some(t) => format!("{p} incapacitated — {t}"),
        None => format!("{p} incapacitated"),
    };
    local_item(
        format!("incap:{}", st(d, "id").unwrap_or("")),
        ts_of(d),
        "combat",
        st(d, "kind").unwrap_or("player:incap"),
        "down",
        s_or_null(player),
        body,
        Value::Null,
        badges(vec![
            badge("player", Some(p), "player"),
            badge("outcome", Some("incapacitated"), "outcome"),
            badge("zone", st(d, "zone").or(st(d, "location")), "zone"),
        ]),
        s_or_null(st(d, "raw")),
    )
}

fn item_from_vehicle(v: &Value) -> Map<String, Value> {
    let name = st(v, "vehicleName")
        .or(st(v, "vehicle"))
        .unwrap_or("Vehicle");
    let attacker = st(v, "attacker");
    let body = format!(
        "{name} destroyed{}{}",
        st(v, "cause").map_or(String::new(), |c| format!(" ({c})")),
        attacker.map_or(String::new(), |a| format!(" by {a}"))
    );
    local_item(
        format!("veh:{}", st(v, "id").unwrap_or("")),
        ts_of(v),
        "combat",
        "vehicle:destroy",
        "vehicle",
        s_or_null(attacker),
        body,
        Value::Null,
        badges(vec![
            badge("ship", Some(name), "ship"),
            badge("player", attacker, "attacker"),
            badge("type", st(v, "cause"), "cause"),
        ]),
        s_or_null(st(v, "raw")),
    )
}

fn mission_friendly_body(m: &Value) -> String {
    let kind = st(m, "kind").unwrap_or("");
    let text = st(m, "text").or(st(m, "contract")).or(st(m, "generator"));
    let with = |prefix: &str, fallback: &str| match text {
        Some(t) => format!("{prefix} — {t}"),
        None => fallback.to_string(),
    };
    match kind {
        "mission:start" => with("Mission started", "Mission started"),
        "mission:end" => {
            let outcome = st(m, "completionType")
                .or(st(m, "outcome"))
                .unwrap_or("ended")
                .to_lowercase();
            match text {
                Some(t) => format!("Mission {outcome} — {t}"),
                None => format!("Mission {outcome}"),
            }
        }
        "mission:objective" | "mission:objective:state" => with("Objective", "Objective updated"),
        "mission:objective:marker" => with("Objective marker", "Objective marker updated"),
        "mission:contract" => with("Contract", "Contract generated"),
        "mission:notification" => text.unwrap_or("Mission notification").to_string(),
        "mission:marker" => with("Mission marker", "Mission marker"),
        _ => match text {
            Some(t) => t.to_string(),
            None => humanize_kind(if kind.is_empty() { "mission" } else { kind }),
        },
    }
}

fn item_from_mission(m: &Value) -> Map<String, Value> {
    let title = st(m, "text").or(st(m, "contract")).or(st(m, "generator"));
    let type_name =
        gc_parse::mission_type(st(m, "generator").or(st(m, "contract")).or(st(m, "text")));
    let faction = gc_parse::mission_faction(st(m, "generator"));
    let outcome = st(m, "completionType").or(st(m, "outcome"));
    let kind = st(m, "kind").unwrap_or("mission");
    let label = {
        let l = kind.strip_prefix("mission:").unwrap_or(kind);
        if l.is_empty() {
            "mission"
        } else {
            l
        }
    };
    let mission_id = st(m, "missionId");
    local_item(
        format!("mission:{}", st(m, "id").unwrap_or("")),
        ts_of(m),
        "mission",
        kind,
        label,
        s_or_null(st(m, "player")),
        mission_friendly_body(m),
        s_or_null(mission_id.or(st(m, "objectiveId"))),
        badges(vec![
            badge("mission", title, "mission"),
            badge("type", (type_name != "Other").then_some(type_name), "type"),
            badge(
                "faction",
                (faction != "Unknown").then_some(faction.as_str()),
                "faction",
            ),
            badge("outcome", outcome, "outcome"),
            badge("player", st(m, "player"), "player"),
            badge(
                "status",
                st(m, "kind").map(|k| k.strip_prefix("mission:").unwrap_or(k)),
                "event",
            ),
            mission_id.and_then(|id| badge("mission", Some(id), "id")),
        ]),
        s_or_null(st(m, "raw")),
    )
}

fn item_from_notification(n: &Value) -> Map<String, Value> {
    let text = st(n, "text").unwrap_or("HUD notification");
    let detail = first_quoted(st(n, "raw").unwrap_or(text));
    local_item(
        format!("hud:{}", st(n, "id").unwrap_or("")),
        ts_of(n),
        "notify",
        st(n, "kind").unwrap_or("hud:notification"),
        "hud",
        Value::Null,
        text.to_string(),
        Value::Null,
        badges(vec![
            badge("type", st(n, "notificationType").or(st(n, "type")), "type"),
            badge("status", st(n, "severity"), "status"),
            detail.and_then(|d| badge("mission", Some(d), "detail")),
        ]),
        s_or_null(st(n, "raw")),
    )
}

fn item_from_login(l: &Value) -> Map<String, Value> {
    let name = st(l, "name").or(st(l, "handle")).unwrap_or("player");
    let id = match st(l, "id") {
        Some(id) => id.to_string(),
        None => format!(
            "{name}|{}",
            l.get("timestamp")
                .and_then(Value::as_str)
                .unwrap_or("undefined")
        ),
    };
    local_item(
        format!("login:{id}"),
        ts_of(l),
        "player",
        "player:login",
        "login",
        Value::from(name),
        format!("{name} logged in"),
        Value::Null,
        badges(vec![
            badge("player", Some(name), "player"),
            badge("status", Some("login"), "status"),
            badge(
                "zone",
                st(l, "zone").or(st(l, "location")).or(st(l, "server")),
                "zone",
            ),
        ]),
        s_or_null(st(l, "raw")),
    )
}

fn item_from_recent(ev: &RecentRow) -> Map<String, Value> {
    let recognized = ev.recognized;
    let kind = ev.kind.as_str();
    let category = if recognized {
        category_for_kind(kind)
    } else {
        "log"
    };
    let raw = ev.raw.as_str();
    let body = summarize_recent(ev);
    let q = first_quoted(raw);
    let nick = RE_NICK
        .captures(raw)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str());
    let level = RE_LEVEL
        .captures(raw)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str());
    let event_label = if recognized {
        let h = humanize_kind(kind);
        let first = h.split(" · ").next().unwrap_or("").to_string();
        js_slice(&first, 18).to_string()
    } else if kind == "log:notice" {
        "notice".to_string()
    } else {
        "log".to_string()
    };
    let is_quantum = kind.starts_with("quantum:");
    let mission_guess = if recognized && category == "mission" {
        let basis = q
            .map(str::to_string)
            .unwrap_or_else(|| strip_log_prefix(raw));
        Some(basis)
    } else {
        None
    };
    let mut list = vec![
        if recognized {
            badge("type", Some(&event_label), "event")
        } else {
            badge("status", Some("unrecognized"), "status")
        },
        if is_quantum {
            badge("destination", q, "destination")
        } else {
            None
        },
        if is_quantum {
            badge("status", kind.strip_prefix("quantum:"), "quantum")
        } else {
            None
        },
        badge("player", nick, "player"),
    ];
    if let Some(basis) = &mission_guess {
        list.push(badge(
            "type",
            Some(gc_parse::mission_type(Some(basis))),
            "type",
        ));
        let f = gc_parse::mission_faction(Some(basis));
        list.push(badge(
            "faction",
            (f != "Unknown").then_some(f.as_str()),
            "faction",
        ));
    }
    if kind == "session:level" {
        list.push(badge("zone", level.or(q), "level"));
    }
    if kind == "player:crimestat" {
        list.push(badge("status", Some(q.unwrap_or("CrimeStat")), "crimestat"));
    }
    if kind.starts_with("vehicle:") && kind != "vehicle:destroy" {
        list.push(badge("ship", q, "ship"));
    }
    if kind.starts_with("inventory:") {
        list.push(badge("type", kind.strip_prefix("inventory:"), "inventory"));
    }
    match kind {
        "session:disconnect" => list.push(badge("status", Some("disconnect"), "status")),
        "session:start" => list.push(badge("status", Some("session start"), "status")),
        "session:gamemode" => list.push(badge("status", Some("game mode"), "status")),
        _ => {}
    }
    let meta = ev.tag.as_deref().filter(|t| !t.is_empty()).map(|t| {
        let t = t.strip_prefix('<').unwrap_or(t);
        t.strip_suffix('>').unwrap_or(t).to_string()
    });
    let mut m = local_item(
        format!(
            "log:{}:{}:{}",
            ev.seq,
            ev.timestamp.as_deref().unwrap_or(""),
            kind
        ),
        s_or_null(ev.timestamp.as_deref().filter(|s| !s.is_empty())),
        category,
        if kind.is_empty() { "log:raw" } else { kind },
        &event_label,
        s_or_null(nick),
        body,
        meta.map(Value::String).unwrap_or(Value::Null),
        badges(list),
        s_or_null(Some(raw).filter(|r| !r.is_empty())),
    );
    m.insert("verified".into(), Value::Bool(ev.verified));
    m.insert("recognized".into(), Value::Bool(recognized));
    m
}

/// `finalizeItem`: `hasRaw`, `raw` null when it repeats the body, and the
/// local `provenance`.
fn finalize(mut m: Map<String, Value>) -> Map<String, Value> {
    let body = m.get("body").and_then(Value::as_str).unwrap_or("");
    let raw = m.get("raw").and_then(Value::as_str).unwrap_or("");
    let b = js_trim(body);
    let r = js_trim(raw);
    let has_raw = !r.is_empty() && r != b;
    let raw_is_body = !has_raw && !raw.is_empty() && r == b;
    m.insert("hasRaw".into(), Value::Bool(has_raw));
    if raw_is_body {
        m.insert("raw".into(), Value::Null);
    }
    m.insert(
        "provenance".into(),
        json!({
            "origin": "local",
            "peerId": null,
            "peerAlias": null,
            "label": "local",
            "detail": "This Game.log / node",
        }),
    );
    m
}

/// Collation weight of an ASCII character, close to ICU root order (what
/// `String#localeCompare` uses): punctuation and symbols, then digits, then
/// letters case-insensitively.
fn collate_key(c: char) -> (u8, u32) {
    if c.is_ascii_digit() {
        (1, c as u32)
    } else if c.is_alphabetic() {
        (2, c.to_lowercase().next().unwrap_or(c) as u32)
    } else {
        (0, c as u32)
    }
}

/// Approximation of `a.localeCompare(b)` for feed ids.
pub(crate) fn locale_compare(a: &str, b: &str) -> Ordering {
    let primary = a.chars().map(collate_key).cmp(b.chars().map(collate_key));
    // Tertiary: lowercase before uppercase.
    primary.then_with(|| {
        a.chars()
            .map(|c| c.is_uppercase())
            .cmp(b.chars().map(|c| c.is_uppercase()))
    })
}

/// `buildLiveFeed` over the local buffers. Each buffer is in log order, so
/// only its newest `limit` items can reach the newest-first result.
pub fn build(mon: &Monitor, limit: usize) -> Value {
    let limit = limit.clamp(1, 2000);
    let mut out: Vec<Map<String, Value>> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |m: Map<String, Value>| {
        let id = m
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if id.is_empty() || !seen.insert(id) {
            return;
        }
        out.push(finalize(m));
    };
    let newest_first = |b: &crate::monitor::Bucket<Value>| -> Vec<Value> {
        let mut v: Vec<Value> = b.newest(limit).cloned().collect();
        v.reverse();
        v
    };
    for k in newest_first(&mon.kills) {
        push(item_from_kill(&k));
    }
    for d in newest_first(&mon.deaths) {
        push(item_from_death(&d));
    }
    for d in newest_first(&mon.incaps) {
        push(item_from_incap(&d));
    }
    for v in newest_first(&mon.vehicles) {
        push(item_from_vehicle(&v));
    }
    for m in newest_first(&mon.missionlog) {
        push(item_from_mission(&m));
    }
    for n in newest_first(&mon.notifications) {
        push(item_from_notification(&n));
    }
    for l in newest_first(&mon.logins) {
        push(item_from_login(&l));
    }
    let mut recent: Vec<&RecentRow> = mon
        .recent
        .iter()
        .rev()
        .filter(|ev| !(ev.recognized && STRUCTURED_KINDS.contains(&ev.kind.as_str())))
        .take(limit)
        .map(|a| a.as_ref())
        .collect();
    recent.reverse();
    for ev in recent {
        push(item_from_recent(ev));
    }

    out.sort_by(|a, b| {
        let at = a.get("ts").and_then(Value::as_str).unwrap_or("");
        let bt = b.get("ts").and_then(Value::as_str).unwrap_or("");
        bt.cmp(at).then_with(|| {
            let ai = a.get("id").and_then(Value::as_str).unwrap_or("");
            let bi = b.get("id").and_then(Value::as_str).unwrap_or("");
            locale_compare(bi, ai)
        })
    });
    out.truncate(limit);
    json!({
        "items": out.into_iter().map(Value::Object).collect::<Vec<_>>(),
        "categories": CATEGORIES,
        "sources": SOURCES,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn humanize_matches_js() {
        assert_eq!(humanize_kind("quantum:select"), "quantum select");
        assert_eq!(
            humanize_kind("mission:objective:marker"),
            "mission objective · marker"
        );
        assert_eq!(
            humanize_kind("inventory:query:api-elapsed"),
            "inventory query · api-elapsed"
        );
        assert_eq!(humanize_kind(""), "event");
    }

    #[test]
    fn strip_prefix_and_quotes() {
        assert_eq!(
            strip_log_prefix("<2026-01-01T00:00:00.000Z> [Notice] <Tag> hello 'World X'"),
            "hello 'World X'"
        );
        assert_eq!(first_quoted("a 'bc' d"), Some("bc"));
        assert_eq!(first_quoted("a 'b' d"), None);
    }

    #[test]
    fn feed_orders_newest_first_and_dedupes() {
        let mut m = Monitor::new(None);
        for (i, l) in [
            "<2026-01-01T00:00:01.000Z> [Notice] <Legacy login response> [CIG-net] User Login Success - Handle[TestPilot] - Time[1]",
            "<2026-01-01T00:00:02.000Z> [Notice] <Something> plain notice",
            "<2026-01-01T00:00:03.000Z> [Notice] <Adding non kept item [CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement]> Item 'body_01_noMagicPocket_42' x",
        ]
        .iter()
        .enumerate()
        {
            let _ = i;
            m.handle(&gc_parse::parse_line(l).unwrap());
        }
        let f = build(&m, 10);
        let items = f["items"].as_array().unwrap();
        let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(items.len(), 3, "{ids:?}");
        assert!(ids[0].starts_with("death:"));
        assert!(ids[1].starts_with("log:"));
        assert!(ids[2].starts_with("login:"));
        assert_eq!(
            items[0]["body"],
            "TestPilot died (corpse marked for recovery)"
        );
        assert_eq!(items[0]["provenance"]["origin"], "local");
        assert_eq!(f["categories"][8][1], "Other");
    }
}
