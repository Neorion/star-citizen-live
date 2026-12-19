//! Game.log line parser: a port of `functions/parser.js` (base parser only).
//!
//! The gate is `tests/golden.rs`: every fixture line must parse to exactly
//! the JSON in `rust/golden/expected/*.parse.jsonl`.
//!
//! JS regex semantics differ from the Rust `regex` crate in a few ways, so
//! every pattern goes through [`translate`] first: `.` excludes the four JS
//! line terminators, `\d \w \b` are ASCII only and `\s` is the JS whitespace
//! set. Rule R11 (`mission:notification`) needs a negative lookahead and is
//! the only rule compiled with `fancy-regex`.

use std::sync::LazyLock;

use gc_model::ParsedLine;

pub mod current;
mod helpers;
pub mod stability;
pub use current::parse_line_current;
pub use helpers::{
    is_npc, mission_faction, mission_type, rules, session_info, ship_name, RuleInfo,
};
use serde_json::{Map, Value};

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/parse.md";

/// JS `\s` code points, as the inside of a character class.
const WS: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
/// JS `.` (no `s` flag): anything but a line terminator.
const DOT: &str = r"[^\n\r\x{2028}\x{2029}]";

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

/// JS `String.prototype.trim`.
fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// Rewrite a JS regex source so the Rust engines match it byte-for-byte.
fn translate(src: &str) -> String {
    let mut out = String::with_capacity(src.len() * 2);
    let mut in_class = false;
    let mut it = src.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => {
                let n = it.next().expect("dangling backslash in pattern");
                match (n, in_class) {
                    ('d', false) => out.push_str("[0-9]"),
                    ('d', true) => out.push_str("0-9"),
                    ('w', false) => out.push_str("[A-Za-z0-9_]"),
                    ('w', true) => out.push_str("A-Za-z0-9_"),
                    ('s', false) => {
                        out.push('[');
                        out.push_str(WS);
                        out.push(']');
                    }
                    ('s', true) => out.push_str(WS),
                    ('S', false) => {
                        out.push_str("[^");
                        out.push_str(WS);
                        out.push(']');
                    }
                    ('b', false) => out.push_str("(?-u:\\b)"),
                    _ => {
                        out.push('\\');
                        out.push(n);
                    }
                }
            }
            '[' if in_class => out.push_str("\\["),
            '[' => {
                in_class = true;
                out.push(c);
            }
            ']' if in_class => {
                in_class = false;
                out.push(c);
            }
            '.' if !in_class => out.push_str(DOT),
            _ => out.push(c),
        }
    }
    out
}

enum Matcher {
    Std(regex::Regex),
    Fancy(fancy_regex::Regex),
}

impl Matcher {
    fn new(pattern: &str, fancy: bool) -> Self {
        let p = translate(pattern);
        if fancy {
            Matcher::Fancy(fancy_regex::Regex::new(&p).expect("valid fancy pattern"))
        } else {
            Matcher::Std(regex::Regex::new(&p).expect("valid pattern"))
        }
    }

    /// Capture groups of the first match (group 0 included), like JS `match`.
    fn groups<'a>(&self, s: &'a str) -> Option<Vec<Option<&'a str>>> {
        match self {
            Matcher::Std(r) => r
                .captures(s)
                .map(|c| c.iter().map(|g| g.map(|m| m.as_str())).collect()),
            Matcher::Fancy(r) => r
                .captures(s)
                .ok()
                .flatten()
                .map(|c| c.iter().map(|g| g.map(|m| m.as_str())).collect()),
        }
    }
}

/// How one output field is derived from a match.
enum F {
    /// `m[i]` as a string.
    G(&'static str, usize),
    /// `m[i].trim()`.
    Trim(&'static str, usize),
    /// `m[i].toLowerCase()`.
    Lower(&'static str, usize),
    /// A constant string.
    Lit(&'static str, &'static str),
    /// `m[i] || null`.
    OrNull(&'static str, usize),
    /// `(m[1] || '').trim()` stored under the key.
    Text(&'static str, usize, bool),
    /// CrimeStat `delta`: 1 if group 1 contains "Increased", else -1.
    Delta,
}

struct RuleDef {
    kind: &'static str,
    tag: Option<&'static str>,
    pattern: &'static str,
    fancy: bool,
    fields: &'static [F],
}

struct Rule {
    def: &'static RuleDef,
    re: Matcher,
}

fn grp<'a>(m: &[Option<&'a str>], i: usize) -> &'a str {
    m.get(i).copied().flatten().unwrap_or("")
}

fn apply(def: &RuleDef, m: &[Option<&str>], out: &mut Map<String, Value>) {
    for f in def.fields {
        let (k, v) = match *f {
            F::G(k, i) => (k, Value::from(grp(m, i))),
            F::Trim(k, i) => (k, Value::from(js_trim(grp(m, i)))),
            F::Lower(k, i) => (k, Value::from(grp(m, i).to_lowercase())),
            F::Lit(k, s) => (k, Value::from(s)),
            F::OrNull(k, i) => match m.get(i).copied().flatten() {
                Some(s) if !s.is_empty() => (k, Value::from(s)),
                _ => (k, Value::Null),
            },
            F::Text(k, i, trim) => {
                let s = grp(m, i);
                (k, Value::from(if trim { js_trim(s) } else { s }))
            }
            F::Delta => (
                "delta",
                Value::from(if grp(m, 1).contains("Increased") {
                    1
                } else {
                    -1
                }),
            ),
        };
        out.insert(k.to_string(), v);
    }
}

/// Rule table, in the exact order of `RULES` in `functions/parser.js`.
/// Order is semantic: the first hit wins (R11 < R12 < R13 < R14 < R15).
static RULE_DEFS: &[RuleDef] = &[
    // R1
    RuleDef { kind: "player:login", tag: Some("Legacy login response"), pattern: r##"User Login Success - Handle\[([^\]]+)\]"##, fancy: false, fields: &[F::G("handle", 1)] },
    // R2
    RuleDef { kind: "character:status", tag: Some("AccountLoginCharacterStatus_Character"), pattern: r##"geid (\d+)"##, fancy: false, fields: &[F::G("geid", 1)] },
    // R3
    RuleDef { kind: "session:gamemode", tag: None, pattern: r##"SeedGameRulesAndMode(?: Success)?>.*GameMode\[([^\]]+)\]"##, fancy: false, fields: &[F::G("gameMode", 1)] },
    // R4
    RuleDef { kind: "session:level", tag: None, pattern: r##"Loading level (\w+)"##, fancy: false, fields: &[F::G("level", 1)] },
    // R5
    RuleDef { kind: "session:start", tag: None, pattern: r##"Log started on (.+?)\s*$"##, fancy: false, fields: &[F::G("startedOn", 1)] },
    // R6
    RuleDef { kind: "mission:contract", tag: Some("GenerateLocationProperty"), pattern: r##"contract:\s*(\S+)"##, fancy: false, fields: &[F::G("contract", 1)] },
    // R7
    RuleDef { kind: "mission:marker", tag: Some("CLocalMissionPhaseMarker::CreateMarker"), pattern: r##"missionId \[([0-9a-fA-F-]+)\].*?generator name \[([^\]]+)\]"##, fancy: false, fields: &[F::G("missionId", 1), F::G("generator", 2)] },
    // R8
    RuleDef { kind: "mission:start", tag: Some("CSCPlayerMissionLog::MissionStartCommsNotification"), pattern: r##"ContractId:\s*\[([0-9a-fA-F-]+)\]\.\s*MissionId:\s*([0-9a-fA-F-]+)"##, fancy: false, fields: &[F::G("contractId", 1), F::G("missionId", 2)] },
    // R9
    RuleDef { kind: "mission:end", tag: Some("EndMission"), pattern: r##"MissionId\[([0-9a-fA-F-]+)\] Player\[([^\]]+)\] PlayerId\[(\d+)\] CompletionType\[([^\]]+)\] Reason\[([^\]]+)\]"##, fancy: false, fields: &[F::G("missionId", 1), F::G("player", 2), F::G("playerId", 3), F::G("completionType", 4), F::G("reason", 5)] },
    // R10
    RuleDef { kind: "mission:objective", tag: Some("CMissionLogEntry::UpdateActiveObjective"), pattern: r##"id=([0-9a-fA-F-]+).*?\[Text=([^\]]*)\]"##, fancy: false, fields: &[F::G("objectiveId", 1), F::G("text", 2)] },
    // R11
    RuleDef { kind: "mission:notification", tag: Some("SHUDEvent_OnNotification"), pattern: r##"Added notification "([^"]*)".*?MissionId:\s*\[(?!00000000-0000-0000-0000-000000000000\])([0-9a-fA-F-]+)\].*?ObjectiveId:\s*\[([^\]]*)\]"##, fancy: true, fields: &[F::G("text", 1), F::G("missionId", 2), F::G("objectiveId", 3)] },
    // R12
    RuleDef { kind: "player:incap", tag: Some("SHUDEvent_OnNotification"), pattern: r##"Added notification "(Incapacitated:[^"]*)""##, fancy: false, fields: &[F::G("text", 1)] },
    // R13
    RuleDef { kind: "player:crimestat", tag: Some("SHUDEvent_OnNotification"), pattern: r##"Added notification "(CrimeStat Rating (?:Increased|Decreased):\s*)"\s*\[(\d+)\]"##, fancy: false, fields: &[F::Text("text", 1, true), F::Delta, F::G("rating", 2)] },
    // R14
    RuleDef { kind: "player:death", tag: Some("Adding non kept item [CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement]"), pattern: r##"Item 'body_01_noMagicPocket_(\d+)"##, fancy: false, fields: &[F::G("bodyId", 1)] },
    // R15
    RuleDef { kind: "hud:notification", tag: Some("SHUDEvent_OnNotification"), pattern: r##"Added notification "([^"]*)"##, fancy: false, fields: &[F::G("text", 1)] },
    // R16
    RuleDef { kind: "quantum:select", tag: Some("Player Selected Quantum Target - Local"), pattern: r##"([A-Z]{3,5}_[A-Za-z0-9_]+\[\d+\])\|CSCItemNavigation::OnPlayerSelectedQuantumTarget\|Player has selected point ([^\s]+) as their destination"##, fancy: false, fields: &[F::G("vehicle", 1), F::G("destination", 2)] },
    // R17
    RuleDef { kind: "quantum:arrive", tag: Some("Quantum Drive Arrived - Arrived at Final Destination"), pattern: r##"([A-Z]{3,5}_[A-Za-z0-9_]+\[\d+\])\|CSCItemNavigation::OnQuantumDriveArrived\|"##, fancy: false, fields: &[F::G("vehicle", 1)] },
    // R18
    RuleDef { kind: "quantum:route", tag: Some("Calculate Route"), pattern: r##"([A-Z]{3,5}_[A-Za-z0-9_]+\[\d+\])\|CSCItemNavigation::CalculateRoute\|Projected Start Location is (.+?) for route to destination ([^\s\[]+)"##, fancy: false, fields: &[F::G("vehicle", 1), F::Trim("origin", 2), F::G("destination", 3)] },
    // R19
    RuleDef { kind: "session:disconnect", tag: Some("Channel Disconnected"), pattern: r##"cause=(\d+)\s+reason="([^"]*)".*hostType="([^"]+)".*nickname="([^"]*)".*playerGEID=(\d+)"##, fancy: false, fields: &[F::G("cause", 1), F::G("reason", 2), F::G("hostType", 3), F::G("nickname", 4), F::G("playerGeid", 5)] },
    // R20
    RuleDef { kind: "mission:objective:marker", tag: Some("CObjectiveMarkerComponent::AddToPlayerDataBank"), pattern: r##"Player:\s*([^\[]+)\[(\d+)\].*missionId\[([0-9a-fA-F-]+)\],\s*objectiveId\[([0-9a-fA-F-]+)\]"##, fancy: false, fields: &[F::Lit("action", "add"), F::Trim("player", 1), F::G("playerId", 2), F::G("missionId", 3), F::G("objectiveId", 4)] },
    // R21
    RuleDef { kind: "mission:objective:marker", tag: Some("CObjectiveMarkerComponent::RemoveFromPlayerDataBank"), pattern: r##"Player:\s*([^\[]+)\[(\d+)\].*missionId\[([0-9a-fA-F-]+)\],\s*objectiveId\[([0-9a-fA-F-]+)\]"##, fancy: false, fields: &[F::Lit("action", "remove"), F::Trim("player", 1), F::G("playerId", 2), F::G("missionId", 3), F::G("objectiveId", 4)] },
    // R22
    RuleDef { kind: "vehicle:control", tag: Some("Vehicle Control Flow"), pattern: r##"CVehicleMovementBase::ClearDriver: Local client node \[\d+\] releasing control token for '([^']+)' \[(\d+)\]"##, fancy: false, fields: &[F::Lit("action", "clear"), F::G("vehicle", 1), F::G("vehicleId", 2)] },
    // R23
    RuleDef { kind: "vehicle:stow", tag: Some("LandingArea_UnregisterFromExternalSystems_StowingVehicle"), pattern: r##"Attempting to stow current vehicle \[(\d+)\]"##, fancy: false, fields: &[F::G("vehicleId", 1)] },
    // R24
    RuleDef { kind: "party:marker", tag: Some("CPartyMarkerComponent RWES"), pattern: r##"(?i)Streamed (in|out) party marker id (\d+)\.?\s*TrackedEntityId:\s*(\d+)"##, fancy: false, fields: &[F::Lower("action", 1), F::G("markerId", 2), F::G("entityId", 3)] },
    // R25
    RuleDef { kind: "mission:objective:state", tag: Some("ObjectiveUpserted"), pattern: r##"mission_id ([0-9a-fA-F-]+) - objective_id ([0-9a-fA-F-]+) - state ([A-Z_]+) - created (\d+) - flags=([^\[]+)"##, fancy: false, fields: &[F::G("missionId", 1), F::G("objectiveId", 2), F::G("state", 3), F::G("created", 4), F::Trim("flags", 5)] },
    // R26
    RuleDef { kind: "hud:notification:update", tag: Some("UpdateNotificationItem"), pattern: r##"Notification "([^"]*)"##, fancy: false, fields: &[F::G("text", 1)] },
    // R27
    RuleDef { kind: "inventory:attachment", tag: Some("AttachmentReceived"), pattern: r##"Player\[([^\]]+)\] Attachment\[([^,\]]+),\s*([^,\]]+),\s*(\d+)\] Status\[([^\]]+)\] Port\[([^\]]+)\]"##, fancy: false, fields: &[F::G("player", 1), F::G("itemId", 2), F::G("itemClass", 3), F::G("entityId", 4), F::G("status", 5), F::G("port", 6)] },
    // R28
    RuleDef { kind: "inventory:query:start", tag: Some("Query Inventory"), pattern: r##"Request\[(\d+)\]\s+Inventory\[([^\]]+)\]"##, fancy: false, fields: &[F::G("requestId", 1), F::G("inventory", 2)] },
    // R29
    RuleDef { kind: "inventory:query:elapsed", tag: Some("Query Inventory"), pattern: r##"Request\[(\d+)\]\s+Elapsed\[([0-9.]+)\].*AsyncQueryInventoryData"##, fancy: false, fields: &[F::G("requestId", 1), F::G("elapsed", 2)] },
    // R30
    RuleDef { kind: "inventory:query:api-elapsed", tag: Some("Query Inventory"), pattern: r##"Elapsed\[([0-9.]+)\] for IInventoryAPI::AsyncQueryInventory"##, fancy: false, fields: &[F::G("elapsed", 1)] },
    // R31
    RuleDef { kind: "inventory:request", tag: Some("InventoryManagementRequest"), pattern: r##"(?:Attempting queuing of |Queued )Request\[(\d+)\] Type\[([^\]]+)\] for '([^']+)' \[(\d+)\]"##, fancy: false, fields: &[F::G("requestId", 1), F::G("requestType", 2), F::G("player", 3), F::G("playerId", 4)] },
    // R32
    RuleDef { kind: "inventory:request:processing", tag: Some("InventoryManagementRequest"), pattern: r##"Processing Request\[(\d+)\] Type\[([^\]]+)\] for '([^']+)' \[(\d+)\]"##, fancy: false, fields: &[F::G("requestId", 1), F::G("requestType", 2), F::G("player", 3), F::G("playerId", 4)] },
    // R33
    RuleDef { kind: "inventory:personal", tag: Some("Request Personal Inventory Data"), pattern: r##"Inventory data Request\[(\d+)\] (sent|completed) for Player\[([^\]]+)\](?: Result\[([^\]]+)\])?"##, fancy: false, fields: &[F::G("requestId", 1), F::G("phase", 2), F::G("player", 3), F::OrNull("result", 4)] },
    // R34
    RuleDef { kind: "inventory:token", tag: Some("Inventory Token Flow"), pattern: r##"Requesting access token for User\[([^,\]]+),\s*(\d+)\] on Inventory\[([^,\]]+),\s*(\d+)\]"##, fancy: false, fields: &[F::Lit("action", "request"), F::G("player", 1), F::G("playerId", 2), F::G("inventoryName", 3), F::G("inventoryId", 4)] },
    // R35
    RuleDef { kind: "inventory:token", tag: Some("Inventory Token Flow"), pattern: r##"Relinquishing access token\[granted:\s*(\d+)\] for User\[(\d+)\] on Entity\[([^,\]]+),\s*(\d+)\]"##, fancy: false, fields: &[F::Lit("action", "relinquish"), F::G("granted", 1), F::G("playerId", 2), F::G("entityName", 3), F::G("entityId", 4)] },
    // R36
    RuleDef { kind: "inventory:move:add", tag: Some("Add Inventory Management Move"), pattern: r##"New request\[(\d+)\] Player\[([^\]]+)\] Type\[([^\]]+)\] SourceInventory\[([^\]]+)\] TargetInventory\[([^\]]+)\]"##, fancy: false, fields: &[F::G("requestId", 1), F::G("player", 2), F::G("requestType", 3), F::G("sourceInventory", 4), F::G("targetInventory", 5)] },
    // R37
    RuleDef { kind: "inventory:request:completed", tag: Some("Inventory Request Completed"), pattern: r##"Request\[(\d+)\] Player\[([^\]]+)\] Result\[([^\]]+)\] Elapsed\[([0-9.]+)\] PendingMoves\[(\d+)\]"##, fancy: false, fields: &[F::G("requestId", 1), F::G("player", 2), F::G("result", 3), F::G("elapsed", 4), F::G("pendingMoves", 5)] },
    // R38
    RuleDef { kind: "inventory:access:terminate", tag: Some("Request Terminate Access To Inventory"), pattern: r##"Player\[([^\]]+)\] terminating access to \[([^\]]+)\]"##, fancy: false, fields: &[F::G("player", 1), F::G("inventory", 2)] },
    // R39
    RuleDef { kind: "inventory:ui:remove", tag: Some("Remove Inventory Container UI"), pattern: r##"Player\[([^\]]+)\] inventory \[([^\]]+)\] removed from UI"##, fancy: false, fields: &[F::G("player", 1), F::G("inventory", 2)] },
    // R40
    RuleDef { kind: "inventory:player:request:complete", tag: Some("Player Inventory Request Complete"), pattern: r##"Request\[(\d+)\] for '([^']+)' \[(\d+)\] Type\[([^\]]+)\] Result\[([^\]]+)\]"##, fancy: false, fields: &[F::G("requestId", 1), F::G("player", 2), F::G("playerId", 3), F::G("requestType", 4), F::G("result", 5)] },
    // R41
    RuleDef { kind: "vehicle:list:request", tag: Some("OnRequestFetchVehicles"), pattern: r##"Fetching player vehicle list"##, fancy: false, fields: &[F::Lit("phase", "fetch")] },
    // R42
    RuleDef { kind: "vehicle:list:request", tag: Some("OnRequestFetchVehicles"), pattern: r##"Querying (location|hangar) inventory for player \[(\d+)\] at location \[(\d+)\]"##, fancy: false, fields: &[F::Lit("phase", "query-inventory"), F::G("scope", 1), F::G("playerId", 2), F::G("locationId", 3)] },
    // R43
    RuleDef { kind: "vehicle:list:result", tag: Some("VehicleListQuery"), pattern: r##"player (\d+) completed\. Retrieved (\d+) entitlements out of (\d+) vehicules"##, fancy: false, fields: &[F::G("playerId", 1), F::G("entitlements", 2), F::G("total", 3)] },
    // R44
    RuleDef { kind: "social:group-cache", tag: Some("Update group cache"), pattern: r##"^(Start|Success)\b"##, fancy: false, fields: &[F::Lower("phase", 1)] },
    // R45
    RuleDef { kind: "social:player-instance", tag: Some("Get player instance info"), pattern: r##"player (\d+)"##, fancy: false, fields: &[F::G("playerId", 1)] },
    // R46
    RuleDef { kind: "comms:connection", tag: Some("Connection Flow"), pattern: r##"Update bubble (created|removed).*for ([^[]+) \[(\d+)\].*partner ([^[]+) \[(\d+)\]"##, fancy: false, fields: &[F::G("action", 1), F::Trim("player", 2), F::G("playerId", 3), F::Trim("partner", 4), F::G("partnerId", 5)] },
    // R47
    RuleDef { kind: "grpc:stream:start", tag: Some("Stream started"), pattern: r##"Result:\s*([A-Z]+)\(([-\d]+)\)"##, fancy: false, fields: &[F::G("result", 1), F::G("code", 2)] },
    // R48
    RuleDef { kind: "grpc:channel:create", tag: Some("CreateChannel"), pattern: r##"for '([^']+)' to endpoint ([^\s]+) \(transport security: (\d+)\)"##, fancy: false, fields: &[F::G("service", 1), F::G("endpoint", 2), F::G("transportSecurity", 3)] },
    // R49
    RuleDef { kind: "grpc:channel:reuse", tag: Some("ReuseChannel"), pattern: r##"for '([^']+)' to endpoint ([^\s]+) \(transport security: (\d+)\)"##, fancy: false, fields: &[F::G("service", 1), F::G("endpoint", 2), F::G("transportSecurity", 3)] },
    // R50
    RuleDef { kind: "session:channel:connected", tag: Some("Channel Connection Complete"), pattern: r##"map="([^"]+)".*gamerules="([^"]+)".*hostType="([^"]+)".*nickname="([^"]+)".*playerGEID=(\d+)"##, fancy: false, fields: &[F::G("map", 1), F::G("gameRules", 2), F::G("hostType", 3), F::G("nickname", 4), F::G("playerGeid", 5)] },
    // R51
    RuleDef { kind: "session:universe:register", tag: Some("RegisterUniverseHierarchy_Begin"), pattern: r##"nodeCount="(\d+)".*commonDataPrecached="([^"]+)""##, fancy: false, fields: &[F::Lit("phase", "begin"), F::G("nodeCount", 1), F::G("commonDataPrecached", 2)] },
    // R52
    RuleDef { kind: "session:universe:register", tag: Some("RegisterUniverseHierarchy_Mid"), pattern: r##"$"##, fancy: false, fields: &[F::Lit("phase", "mid")] },
    // R53
    RuleDef { kind: "session:universe:register", tag: Some("RegisterUniverseHierarchy_End"), pattern: r##"$"##, fancy: false, fields: &[F::Lit("phase", "end")] },
    // R54
    RuleDef { kind: "kill", tag: Some("Actor Death"), pattern: r##"CActor::Kill: '([^']+)' \[(\d+)\] in zone '([^']+)' killed by '([^']+)' \[(\d+)\] using '([^']+)' \[Class ([^\]]+)\] with damage type '([^']+)' from direction x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+)"##, fancy: false, fields: &[F::G("victim", 1), F::G("victimId", 2), F::G("zone", 3), F::G("killer", 4), F::G("killerId", 5), F::G("weapon", 6), F::G("weaponClass", 7), F::G("damageType", 8), F::G("dirX", 9), F::G("dirY", 10), F::G("dirZ", 11)] },
    // R55
    RuleDef { kind: "vehicle:destroy", tag: Some("Vehicle Destruction"), pattern: r##"Vehicle '([^']+)' \[(\d+)\] in zone '([^']+)' \[pos x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+) vel x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+)\] driven by '([^']+)' \[(\d+)\] advanced from destroy level (\d+) to (\d+) caused by '([^']+)' \[(\d+)\] with '([^']+)'"##, fancy: false, fields: &[F::G("vehicle", 1), F::G("vehicleId", 2), F::G("zone", 3), F::G("driver", 10), F::G("driverId", 11), F::G("fromLevel", 12), F::G("toLevel", 13), F::G("attacker", 14), F::G("cause", 14), F::G("attackerId", 15), F::G("damageType", 16)] },
];

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    RULE_DEFS
        .iter()
        .map(|def| Rule {
            def,
            re: Matcher::new(def.pattern, def.fancy),
        })
        .collect()
});

/// `^<([^>]+)>\s*(?:\[(\w+)\]\s*)?(?:<([^>]+)>)?\s*(.*)$`
static LINE: LazyLock<Matcher> = LazyLock::new(|| {
    Matcher::new(
        r"^<([^>]+)>\s*(?:\[(\w+)\]\s*)?(?:<([^>]+)>)?\s*(.*)$",
        false,
    )
});

/// Parse one log line. Mirrors JS `parseLine`; always returns `Some` (JS
/// never returns null for a string input).
pub fn parse_line(line: &str) -> Option<ParsedLine> {
    let (timestamp, channel, tag, rest) = match LINE.groups(line) {
        Some(m) => (
            m[1].map(str::to_string),
            m[2].filter(|s| !s.is_empty()).map(str::to_string),
            m[3].filter(|s| !s.is_empty()).map(str::to_string),
            m[4].unwrap_or("").to_string(),
        ),
        None => (None, None, None, line.to_string()),
    };

    let mut out = ParsedLine {
        line: None,
        kind: String::new(),
        channel,
        tag,
        timestamp,
        raw: line.to_string(),
        rest,
        verified: true,
        fields: Map::new(),
    };

    for rule in RULES.iter() {
        if let Some(t) = rule.def.tag {
            if out.tag.as_deref() != Some(t) {
                continue;
            }
        }
        let hit = rule.re.groups(&out.rest).or_else(|| rule.re.groups(line));
        if let Some(m) = hit {
            out.kind = rule.def.kind.to_string();
            apply(rule.def, &m, &mut out.fields);
            return Some(out);
        }
    }
    out.kind = if out.tag.is_some() {
        "log:notice"
    } else {
        "log:raw"
    }
    .to_string();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZERO: &str = "00000000-0000-0000-0000-000000000000";
    const REAL: &str = "11111111-2222-3333-4444-555555555555";

    fn notif(body: &str) -> String {
        format!("<2026-01-01T00:00:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification {body}")
    }

    #[test]
    fn zero_mission_id_falls_through_to_hud_notification() {
        let l = notif(&format!(
            "\"Hello\": MissionId: [{ZERO}] Something ObjectiveId: [x]"
        ));
        let p = parse_line(&l).unwrap();
        assert_eq!(p.kind, "hud:notification");
        assert_eq!(p.str_field("text"), Some("Hello"));
    }

    #[test]
    fn lookahead_backtracks_to_a_later_real_mission_id() {
        let l = notif(&format!(
            "\"Hi\" MissionId: [{ZERO}] and MissionId: [{REAL}] ObjectiveId: [obj]"
        ));
        let p = parse_line(&l).unwrap();
        assert_eq!(p.kind, "mission:notification");
        assert_eq!(p.str_field("missionId"), Some(REAL));
        assert_eq!(p.str_field("objectiveId"), Some("obj"));
    }

    #[test]
    fn line_without_channel_or_tag() {
        let p = parse_line("<2026-01-01T00:00:00.000Z> Log started on Fri Jan 01 00:00:00 2026")
            .unwrap();
        assert_eq!(p.kind, "session:start");
        assert_eq!(p.channel, None);
        assert_eq!(p.tag, None);
        assert_eq!(p.str_field("startedOn"), Some("Fri Jan 01 00:00:00 2026"));
        let q = parse_line("not a log line").unwrap();
        assert_eq!(q.kind, "log:raw");
        assert_eq!(q.timestamp, None);
        assert_eq!(q.rest, "not a log line");
    }

    #[test]
    fn crimestat_delta_is_a_number_and_rating_a_string() {
        let p = parse_line(&notif("\"CrimeStat Rating Decreased: \" [2]")).unwrap();
        assert_eq!(p.kind, "player:crimestat");
        assert_eq!(p.fields["delta"], Value::from(-1));
        assert_eq!(p.fields["rating"], Value::from("2"));
        assert_eq!(p.str_field("text"), Some("CrimeStat Rating Decreased:"));
    }

    #[test]
    fn optional_group_becomes_null() {
        let l = "<2026-01-01T00:00:00.000Z> [Notice] <Request Personal Inventory Data> Inventory data Request[7] sent for Player[TestPilot]";
        let p = parse_line(l).unwrap();
        assert_eq!(p.kind, "inventory:personal");
        assert_eq!(p.fields["result"], Value::Null);
    }
}
