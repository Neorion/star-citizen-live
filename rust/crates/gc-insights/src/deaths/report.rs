//! Death report model (port of `functions/deathReport.js` and
//! `functions/deathReportView.js`): cause, headline, gear grouping,
//! timeline, list row and Markdown export.
//!
//! A report is inferred from one client's Game.log. `status` says how far
//! the evidence goes: `confirmed` (corpse or kill line) or `unconfirmed`
//! (a trigger with no corpse). Reports never carry raw log lines, GEIDs or
//! item instance ids.

use super::signals::{Collision, KillFields, Vec3, VehicleDestroyedFields};
use crate::time::{js_round, parse_iso_ms};
use gc_model::id_for;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Frame times above this (ms) at impact are flagged as a possible lag spike.
pub const LAG_SPIKE_MS: f64 = 100.0;

pub const CAUSES: [&str; 9] = [
    "vehicle_collision_pilot",
    "vehicle_collision_passenger",
    "vehicle_destroyed_combat",
    "killed_by_player",
    "killed_by_npc",
    "suicide",
    "environmental",
    "vehicle_destroyed_unknown",
    "unknown",
];

/// Short UI label for a cause code.
pub fn cause_label(cause: &str) -> &str {
    match cause {
        "vehicle_collision_pilot" => "Crash (pilot)",
        "vehicle_collision_passenger" => "Crash (passenger)",
        "vehicle_destroyed_combat" => "Ship destroyed",
        "killed_by_player" => "Killed by player",
        "killed_by_npc" => "Killed by NPC",
        "suicide" => "Self-respawn",
        "environmental" => "Environmental",
        "vehicle_destroyed_unknown" => "Ship destroyed (cause not logged)",
        "unknown" => "Unknown",
        other => other,
    }
}

const ENVIRONMENTAL_DAMAGE: [&str; 5] = ["Suffocation", "Bleed", "Crash", "Explosion", "Unknown"];

const CATEGORY_ORDER: [&str; 10] = [
    "armor",
    "backpack",
    "weapon",
    "magazine",
    "attachment",
    "grenade",
    "medical",
    "utility",
    "other",
    "character",
];

const ROMAN: [&str; 10] = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX"];

fn manufacturer(code: &str) -> Option<&'static str> {
    Some(match code {
        "AEGS" => "Aegis",
        "ANVL" => "Anvil",
        "AOPOA" => "Aopoa",
        "ARGO" => "Argo",
        "BANU" => "Banu",
        "CNOU" => "Consolidated Outland",
        "CRUS" => "Crusader",
        "DRAK" => "Drake",
        "ESPR" => "Esperia",
        "GAMA" => "Gatac",
        "GRIN" => "Greycat",
        "KRIG" => "Kruger",
        "MISC" => "MISC",
        "MRAI" | "MIRAI" => "Mirai",
        "ORIG" => "Origin",
        "RSI" => "RSI",
        "TMBL" => "Tumbril",
        "VNCL" => "Vanduul",
        "XIAN" | "XNAA" => "Aopoa",
        _ => return None,
    })
}

// ---- detector incident (input to build_report) ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IncidentStatus {
    #[default]
    Open,
    Confirmed,
    Unconfirmed,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct At {
    pub at: Option<String>,
    pub line: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollisionAt {
    pub at: Option<String>,
    pub line: u64,
    pub c: Collision,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActorDeadAt {
    pub at: Option<String>,
    pub line: u64,
    pub actor: String,
    pub geid: String,
    pub from_zone: String,
    pub to_zone: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KillAt {
    pub at: Option<String>,
    pub line: u64,
    pub k: KillFields,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VehicleDestroyedAt {
    pub at: Option<String>,
    pub line: u64,
    pub v: VehicleDestroyedFields,
}

/// A pre-death breadcrumb (timeline context only).
#[derive(Debug, Clone, PartialEq)]
pub struct ContextEntry {
    pub kind: &'static str,
    pub at: Option<String>,
    pub line: u64,
    pub vehicle: Option<String>,
    pub start: Option<String>,
    pub value: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentItem {
    pub item_class: String,
    pub port: String,
    pub class_guid: String,
    pub kept: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub line: u64,
    pub at: Option<String>,
    pub signal: String,
}

/// What the detector knows about one death (the JS `incident` object).
#[derive(Debug, Clone, Default)]
pub struct Incident {
    pub status: IncidentStatus,
    pub trigger_at: Option<String>,
    pub line_start: u64,
    pub line_end: u64,
    pub player: Option<String>,
    pub context: Vec<ContextEntry>,
    pub collision: Option<CollisionAt>,
    pub actor_dead: Option<ActorDeadAt>,
    pub kill: Option<KillAt>,
    pub vehicle_destroyed: Option<VehicleDestroyedAt>,
    pub control_released_at: Option<String>,
    pub incapacitated_at: Option<String>,
    pub incap_source: Option<&'static str>,
    pub incap_line: u64,
    pub confirmed_at: Option<String>,
    pub confirmed_line: u64,
    pub body_id: Option<String>,
    pub items: Vec<IncidentItem>,
    pub corpse_id: Option<String>,
    pub corpse_marker_at: Option<String>,
    pub corpse_marker_line: u64,
    pub respawned_at: Option<String>,
    pub respawn_line: u64,
    pub respawn_location_id: Option<String>,
    pub close_reason: Option<&'static str>,
    pub truncated: bool,
    pub evidence: Vec<Evidence>,
}

/// Report fields the detector supplies beside the incident.
#[derive(Debug, Clone, Default)]
pub struct ReportMeta {
    pub player: Option<String>,
    pub session_id: Option<String>,
    pub build: Option<String>,
    pub log_file: Option<String>,
}

// ---- the stored / shown report ----

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportItem {
    pub item_class: String,
    pub port: String,
    pub class_guid: Option<String>,
    pub category: String,
    pub kept: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineRow {
    pub at: String,
    pub kind: String,
    pub label: String,
    pub line: Option<u64>,
}

/// One death report (plain JSON, same field names as the JS).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub id: String,
    pub status: String,
    pub player: String,
    pub session_id: Option<String>,
    pub build: Option<String>,
    pub log_file: Option<String>,
    pub line_start: Option<u64>,
    pub line_end: Option<u64>,
    pub cause: String,
    pub summary: String,
    pub modifiers: Vec<String>,
    #[serde(default)]
    pub truncated: bool,
    pub trigger_at: Option<String>,
    pub incapacitated_at: Option<String>,
    pub incap_source: Option<String>,
    pub confirmed_at: Option<String>,
    pub respawned_at: Option<String>,
    pub zone: Option<String>,
    pub zone_name: Option<String>,
    pub pos: Option<Vec3>,
    pub vehicle: Option<String>,
    pub vehicle_name: Option<String>,
    pub was_pilot: Option<bool>,
    pub control_released_at: Option<String>,
    pub impact_part: Option<String>,
    pub impact_speed: Option<f64>,
    pub rel_vel: Option<Vec3>,
    pub collider: Option<String>,
    pub collider_entity: Option<String>,
    pub collider_distance: Option<f64>,
    pub last_frame_ms: Option<f64>,
    pub killer: Option<String>,
    pub weapon_class: Option<String>,
    pub damage_type: Option<String>,
    pub body_id: Option<String>,
    pub corpse_id: Option<String>,
    pub respawn_location_id: Option<String>,
    /// respawn | superseded | timeout | session-end | end-of-log (null while open).
    pub closed_by: Option<String>,
    pub items: Vec<ReportItem>,
    pub items_lost: usize,
    pub items_kept: usize,
    pub timeline: Vec<TimelineRow>,
    pub evidence: Vec<Evidence>,
    pub inferred: bool,
    /// `file` when line numbers count from the top of the file (rescan).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_basis: Option<String>,
}

impl Report {
    /// `confirmedAt || triggerAt` (the list sort key).
    pub fn when(&self) -> &str {
        self.confirmed_at
            .as_deref()
            .or(self.trigger_at.as_deref())
            .unwrap_or("")
    }
}

// ---- helpers ----

/// Stable report id. A confirmed death is keyed by its corpse body id so the
/// live tail and a rescan land on one record.
pub fn report_id(inc: &Incident, vehicle: Option<&str>, player: &str) -> String {
    if let Some(b) = inc.body_id.as_deref().filter(|b| !b.is_empty()) {
        return id_for(&[Some("deathreport"), Some("body"), Some(b)]);
    }
    let who = vehicle.filter(|v| !v.is_empty()).unwrap_or(player);
    id_for(&[
        Some("deathreport"),
        Some("trigger"),
        inc.trigger_at.as_deref(),
        Some(who),
    ])
}

/// Corpse item port -> gear category.
pub fn item_category(port: &str) -> &'static str {
    let p = port.to_ascii_lowercase();
    let starts = |s: &str| p.starts_with(s);
    if starts("armor_") {
        "armor"
    } else if starts("wep_") {
        "weapon"
    } else if starts("magazine_attach") {
        "magazine"
    } else if [
        "optics_attach",
        "barrel_attach",
        "underbarrel_attach",
        "module_attach",
    ]
    .iter()
    .any(|s| starts(s))
    {
        "attachment"
    } else if starts("grenade_attach") {
        "grenade"
    } else if starts("medpen_") || starts("oxypen_") {
        "medical"
    } else if starts("utility_attach") {
        "utility"
    } else if p == "backpack" {
        "backpack"
    } else if p.ends_with("_itemport") || p == "helmet_visor" || p == "mobiglas_attach" {
        "character"
    } else {
        "other"
    }
}

static TRAILING_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d{6,}$").expect("re"));
static OOC_BODY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^OOC_[A-Za-z]+_\d+[a-z]?_(.+)$").expect("re"));
static PLANET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([a-z]+)(\d)([a-z]?)$").expect("re"));

/// `ANVL_Asgard_123456789012` -> `Anvil Asgard`; falls back to the raw class.
pub fn vehicle_display_name(vehicle: Option<&str>) -> Option<String> {
    let v = vehicle.filter(|v| !v.is_empty())?;
    match gc_parse::ship_name(Some(v)).filter(|n| !n.is_empty()) {
        None => Some(TRAILING_ID.replace(v, "").into_owned()),
        Some(name) => {
            let maker = manufacturer(v.split('_').next().unwrap_or(""));
            Some(match maker {
                Some(m) => format!("{m} {name}"),
                None => name,
            })
        }
    }
}

/// `pyro4` -> `Pyro IV`, `OOC_Stanton_2b_Daymar` -> `Daymar`; else the raw zone.
pub fn zone_display_name(zone: Option<&str>) -> Option<String> {
    let z = zone.filter(|z| !z.is_empty())?;
    if let Some(c) = OOC_BODY.captures(z) {
        return Some(c[1].replace('_', " "));
    }
    if let Some(c) = PLANET.captures(z) {
        let name = &c[1];
        let mut out = name[..1].to_uppercase();
        out.push_str(&name[1..]);
        let d: usize = c[2].parse().unwrap_or(0);
        return Some(format!("{out} {}{}", ROMAN[d], &c[3]));
    }
    Some(z.to_string())
}

fn is_unknown_name(name: Option<&str>) -> bool {
    match name {
        None | Some("") => true,
        Some(n) => n.eq_ignore_ascii_case("unknown"),
    }
}

/// Cause code from the evidence collected for one incident. First match wins.
pub fn classify_cause(inc: &Incident, player: Option<&str>) -> &'static str {
    if let Some(c) = &inc.collision {
        return if c.c.player_pilot {
            "vehicle_collision_pilot"
        } else {
            "vehicle_collision_passenger"
        };
    }
    if let Some(vd) = &inc.vehicle_destroyed {
        let causer = vd.v.causer.as_deref();
        // The current line says why; only `Combat` means someone destroyed it.
        let combat = vd.v.reason.as_deref().is_none_or(|r| r == "Combat");
        if combat && !is_unknown_name(causer) && causer != player {
            return "vehicle_destroyed_combat";
        }
    }
    if let Some(k) = &inc.kill {
        let killer = k.k.killer.as_deref().filter(|s| !s.is_empty());
        if killer.is_some() && killer == k.k.victim.as_deref() {
            return "suicide";
        }
        if is_unknown_name(killer)
            && k.k
                .damage_type
                .as_deref()
                .is_some_and(|d| ENVIRONMENTAL_DAMAGE.contains(&d))
        {
            return "environmental";
        }
        if gc_parse::is_npc(killer) {
            return "killed_by_npc";
        }
        if killer.is_some() {
            return "killed_by_player";
        }
    }
    if inc.actor_dead.is_some() {
        return "vehicle_destroyed_unknown";
    }
    "unknown"
}

/// `17.8 m/s (64 km/h)`.
pub fn fmt_speed(ms: Option<f64>) -> Option<String> {
    let ms = ms.filter(|m| !m.is_nan())?;
    Some(format!("{ms:.1} m/s ({} km/h)", js_round(ms * 3.6)))
}

fn seconds_between(a: Option<&str>, b: Option<&str>) -> Option<i64> {
    let t0 = parse_iso_ms(a?)?;
    let t1 = parse_iso_ms(b?)?;
    Some(js_round((t1 - t0) as f64 / 1000.0) as i64)
}

/// One-sentence headline for a report.
pub fn headline(r: &Report) -> String {
    let zone = r
        .zone_name
        .as_deref()
        .or(r.zone.as_deref())
        .unwrap_or("an unknown location");
    let ship = r
        .vehicle_name
        .as_deref()
        .or(r.vehicle.as_deref())
        .unwrap_or("ship");
    let collider = r.collider.as_deref().unwrap_or("an unknown object");
    let dt = r.damage_type.as_deref();
    let mut text = match r.cause.as_str() {
        "vehicle_collision_pilot" => {
            let part = r
                .impact_part
                .as_deref()
                .filter(|p| !p.is_empty())
                .map(|p| format!("{}-first ", p.to_lowercase()))
                .unwrap_or_default();
            let speed = fmt_speed(r.impact_speed)
                .map(|s| format!(" at {s}"))
                .unwrap_or_default();
            format!("Crashed {ship} {part}into {collider} on {zone}{speed}")
        }
        "vehicle_collision_passenger" => {
            format!("Died as a passenger when {ship} hit {collider} on {zone}")
        }
        "vehicle_destroyed_combat" => format!(
            "{ship} destroyed by {}{} in {zone}",
            r.killer.as_deref().unwrap_or("unknown"),
            dt.map(|d| format!(" ({d})")).unwrap_or_default()
        ),
        "killed_by_player" => format!(
            "Killed by {} with {}{} in {zone}",
            r.killer.as_deref().unwrap_or(""),
            r.weapon_class.as_deref().unwrap_or("unknown weapon"),
            dt.map(|d| format!(" ({d})")).unwrap_or_default()
        ),
        "killed_by_npc" => format!(
            "Killed by an NPC ({}) in {zone}",
            r.killer.as_deref().unwrap_or("")
        ),
        "suicide" => "Respawned by choice (backspace)".to_string(),
        "environmental" => format!("{} in {zone}", dt.unwrap_or("Environmental damage")),
        "vehicle_destroyed_unknown" => format!(
            "Ejected from destroyed {ship} on {zone} \u{2014} what destroyed it is not in the log"
        ),
        _ => format!("Died in {zone} \u{2014} cause not identifiable from log"),
    };
    if r.status == "unconfirmed" {
        text.push_str(
            " \u{2014} no corpse logged (survived, revived, or the body was lost with the ship)",
        );
    }
    if r.modifiers.iter().any(|m| m == "ttd_expired") {
        text.push_str(" \u{2014} incapacitated, no revive");
        if let Some(s) = seconds_between(r.incapacitated_at.as_deref(), r.confirmed_at.as_deref()) {
            text.push_str(&format!(", died after {s} s"));
        }
    }
    text
}

fn context_label(c: &ContextEntry) -> String {
    match c.kind {
        "route" => {
            let mut s = format!(
                "Quantum route calculated from {}",
                c.start.as_deref().unwrap_or("undefined")
            );
            if let Some(v) = c.vehicle.as_deref().filter(|v| !v.is_empty()) {
                s.push_str(&format!(
                    " ({})",
                    vehicle_display_name(Some(v)).unwrap_or_default()
                ));
            }
            s
        }
        "quantum_target" => "Quantum target selected".into(),
        "no_route" => "Navigation: no route loaded (manual flight)".into(),
        "inventory_closed" => "Inventory closed".into(),
        "cvar_displayinfo" => format!(
            "cvar r_DisplayInfo = {} (FPS overlay toggled)",
            c.value.map(fmt_num).unwrap_or_default()
        ),
        "location" => "Inventory location changed".into(),
        other => other.to_string(),
    }
}

/// JS `String(number)` for the small numbers shown here.
fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn build_timeline(inc: &Incident, items_lost: usize, items_kept: usize) -> Vec<TimelineRow> {
    let mut rows: Vec<TimelineRow> = Vec::new();
    let mut push = |at: &Option<String>, kind: &str, label: String, line: u64| {
        if let Some(at) = at.as_deref().filter(|a| !a.is_empty()) {
            rows.push(TimelineRow {
                at: at.to_string(),
                kind: kind.to_string(),
                label,
                line: (line > 0).then_some(line),
            });
        }
    };
    for c in &inc.context {
        push(&c.at, "context", context_label(c), c.line);
    }
    if let Some(c) = &inc.collision {
        push(
            &c.at,
            "trigger",
            format!("FatalCollision \u{2014} {}, zone {}", c.c.part, c.c.zone),
            c.line,
        );
    }
    if let Some(v) = &inc.vehicle_destroyed {
        push(
            &v.at,
            "trigger",
            format!(
                "Vehicle destroyed \u{2014} {}",
                vehicle_display_name(v.v.vehicle.as_deref()).unwrap_or_else(|| "null".into())
            ),
            v.line,
        );
    }
    if let Some(a) = &inc.actor_dead {
        push(
            &a.at,
            "trigger",
            format!(
                "ActorState Dead \u{2014} ejected from {} to {}",
                vehicle_display_name(Some(&a.from_zone)).unwrap_or_else(|| "null".into()),
                a.to_zone
            ),
            a.line,
        );
    }
    if let Some(k) = &inc.kill {
        push(
            &k.at,
            "trigger",
            format!(
                "Actor Death \u{2014} {}",
                k.k.damage_type.as_deref().unwrap_or("unknown damage")
            ),
            k.line,
        );
    }
    push(
        &inc.incapacitated_at,
        "incapacitated",
        "HUD: Incapacitated".into(),
        inc.incap_line,
    );
    if inc.confirmed_at.is_some() {
        let label = if inc.items.is_empty() {
            "Death confirmed".to_string()
        } else {
            format!(
                "Corpse recorded \u{2014} {} items ({items_lost} lost, {items_kept} character-bound)",
                inc.items.len()
            )
        };
        push(&inc.confirmed_at, "confirmed", label, inc.confirmed_line);
    }
    push(
        &inc.corpse_marker_at,
        "confirmed",
        "Corpse marker detached".into(),
        inc.corpse_marker_line,
    );
    push(
        &inc.respawned_at,
        "respawn",
        "Spawned".into(),
        inc.respawn_line,
    );
    // Line order is the truth: Game.log timestamps are not strictly monotonic.
    rows.sort_by(|a, b| match (a.line, b.line) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.at.cmp(&b.at),
    });
    rows
}

fn round2(x: f64) -> f64 {
    js_round(x * 100.0) / 100.0
}

/// Build the stored / shown report from a detector incident.
pub fn build_report(inc: &Incident, meta: &ReportMeta) -> Report {
    let player = meta
        .player
        .clone()
        .or_else(|| inc.player.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "unknown".into());
    let c = inc.collision.as_ref().map(|c| &c.c);
    let k = inc.kill.as_ref().map(|k| &k.k);
    let vd = inc.vehicle_destroyed.as_ref().map(|v| &v.v);
    let nz = |s: Option<&str>| s.filter(|s| !s.is_empty()).map(str::to_string);
    let vehicle = nz(c.map(|c| c.vehicle.as_str()))
        .or_else(|| nz(inc.actor_dead.as_ref().map(|a| a.from_zone.as_str())))
        .or_else(|| nz(vd.and_then(|v| v.vehicle.as_deref())));
    let zone = nz(c.map(|c| c.zone.as_str()))
        .or_else(|| nz(inc.actor_dead.as_ref().map(|a| a.to_zone.as_str())))
        .or_else(|| nz(k.and_then(|k| k.zone.as_deref())))
        .or_else(|| nz(vd.and_then(|v| v.zone.as_deref())));

    let items: Vec<ReportItem> = inc
        .items
        .iter()
        .map(|i| ReportItem {
            item_class: i.item_class.clone(),
            port: i.port.clone(),
            class_guid: nz(Some(&i.class_guid)),
            category: item_category(&i.port).to_string(),
            kept: i.kept,
        })
        .collect();
    let items_kept = items.iter().filter(|i| i.kept).count();
    let items_lost = items.len() - items_kept;

    let mut modifiers = Vec::new();
    if inc.incapacitated_at.is_some() && inc.confirmed_at.is_some() {
        modifiers.push("ttd_expired".to_string());
    }
    if c.is_some_and(|c| c.frame_ms > LAG_SPIKE_MS) {
        modifiers.push("possible_lag_spike".to_string());
    }
    let terrain =
        c.is_some_and(|c| c.collider_id == -1.0 && is_unknown_name(Some(&c.collider_entity)));
    let collider = c.map(|c| {
        if terrain {
            "terrain".to_string()
        } else if is_unknown_name(Some(&c.hit_entity)) {
            nz(Some(&c.collider_name)).unwrap_or_else(|| "unknown object".into())
        } else {
            c.hit_entity.clone()
        }
    });
    let num = |v: f64| (!v.is_nan()).then_some(v);
    let mut r = Report {
        id: report_id(inc, vehicle.as_deref(), &player),
        status: match inc.status {
            IncidentStatus::Confirmed => "confirmed",
            IncidentStatus::Unconfirmed => "unconfirmed",
            IncidentStatus::Open => "open",
        }
        .into(),
        player: player.clone(),
        session_id: meta.session_id.clone(),
        build: meta.build.clone(),
        log_file: meta.log_file.clone(),
        line_start: (inc.line_start > 0).then_some(inc.line_start),
        line_end: (inc.line_end > 0).then_some(inc.line_end),
        cause: classify_cause(inc, Some(&player)).to_string(),
        summary: String::new(),
        modifiers,
        truncated: inc.truncated,
        trigger_at: inc.trigger_at.clone(),
        incapacitated_at: inc.incapacitated_at.clone(),
        incap_source: inc
            .incapacitated_at
            .as_ref()
            .map(|_| inc.incap_source.unwrap_or("during-incident").to_string()),
        confirmed_at: inc.confirmed_at.clone(),
        respawned_at: inc.respawned_at.clone(),
        zone_name: zone
            .as_deref()
            .map(|z| zone_display_name(Some(z)).unwrap_or_else(|| z.to_string())),
        zone,
        pos: c.map(|c| c.pos),
        vehicle_name: vehicle
            .as_deref()
            .map(|v| vehicle_display_name(Some(v)).unwrap_or_else(|| v.to_string())),
        vehicle,
        was_pilot: match c {
            Some(c) => Some(c.player_pilot),
            None => inc.control_released_at.as_ref().map(|_| true),
        },
        control_released_at: inc.control_released_at.clone(),
        impact_part: c.map(|c| c.part.clone()),
        impact_speed: c.and_then(|c| num(round2(c.speed))),
        rel_vel: c.map(|c| c.rel_vel),
        collider,
        collider_entity: c.map(|c| c.collider_entity.clone()),
        collider_distance: c.and_then(|c| num(c.distance)),
        last_frame_ms: c.and_then(|c| num(round2(c.frame_ms))),
        killer: nz(k.and_then(|k| k.killer.as_deref()))
            .or_else(|| nz(vd.and_then(|v| v.causer.as_deref()))),
        weapon_class: k.and_then(|k| k.weapon_class.clone()),
        damage_type: nz(k.and_then(|k| k.damage_type.as_deref()))
            .or_else(|| nz(vd.and_then(|v| v.damage_type.as_deref()))),
        body_id: nz(inc.body_id.as_deref()),
        corpse_id: nz(inc.corpse_id.as_deref()),
        respawn_location_id: nz(inc.respawn_location_id.as_deref()),
        closed_by: inc.close_reason.map(str::to_string),
        items,
        items_lost,
        items_kept,
        timeline: Vec::new(),
        evidence: inc.evidence.clone(),
        inferred: true,
        line_basis: None,
    };
    r.summary = headline(&r);
    r.timeline = build_timeline(inc, items_lost, items_kept);
    r
}

/// One gear group of a report.
#[derive(Debug, Clone, PartialEq)]
pub struct GearGroup {
    pub category: String,
    pub label: String,
    pub kept: bool,
    pub count: usize,
    /// `(itemClass, count)` in first-seen order.
    pub items: Vec<(String, usize)>,
}

/// Group a report's gear by category (lost first, character-bound last).
pub fn group_items(items: &[ReportItem]) -> Vec<GearGroup> {
    fn tally(rows: &[&ReportItem]) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for i in rows {
            match out.iter_mut().find(|(c, _)| *c == i.item_class) {
                Some((_, n)) => *n += 1,
                None => out.push((i.item_class.clone(), 1)),
            }
        }
        out
    }
    let lost: Vec<&ReportItem> = items.iter().filter(|i| !i.kept).collect();
    let kept: Vec<&ReportItem> = items.iter().filter(|i| i.kept).collect();
    let mut groups = Vec::new();
    for cat in CATEGORY_ORDER {
        let rows: Vec<&ReportItem> = lost.iter().copied().filter(|i| i.category == cat).collect();
        if !rows.is_empty() {
            // Lost items on character ports (visor, hat) are worn gear.
            let label = if cat == "character" { "worn" } else { cat };
            groups.push(GearGroup {
                category: cat.into(),
                label: label.into(),
                kept: false,
                count: rows.len(),
                items: tally(&rows),
            });
        }
    }
    if !kept.is_empty() {
        groups.push(GearGroup {
            category: "character-bound".into(),
            label: "not lost".into(),
            kept: true,
            count: kept.len(),
            items: tally(&kept),
        });
    }
    groups
}

/// Compact row for list views.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRow {
    pub id: String,
    pub status: String,
    pub player: String,
    pub at: Option<String>,
    pub confirmed_at: Option<String>,
    pub cause: String,
    pub summary: String,
    pub zone_name: Option<String>,
    pub vehicle_name: Option<String>,
    pub items_lost: usize,
    pub modifiers: Vec<String>,
}

pub fn list_row(r: &Report) -> ListRow {
    ListRow {
        id: r.id.clone(),
        status: r.status.clone(),
        player: r.player.clone(),
        at: r.confirmed_at.clone().or_else(|| r.trigger_at.clone()),
        confirmed_at: r.confirmed_at.clone(),
        cause: r.cause.clone(),
        summary: r.summary.clone(),
        zone_name: r.zone_name.clone(),
        vehicle_name: r.vehicle_name.clone(),
        items_lost: r.items_lost,
        modifiers: r.modifiers.clone(),
    }
}

fn clock(iso: &str) -> &str {
    iso.get(11..23).unwrap_or("")
}

/// Markdown export, same layout as the detail view.
pub fn to_markdown(r: &Report) -> String {
    let mut out: Vec<String> = Vec::new();
    out.push(format!("# Death report \u{2014} {}", r.status));
    out.push(String::new());
    out.push(format!("**{}**", r.summary));
    out.push(String::new());
    out.push(format!("- Pilot: {}", r.player));
    out.push(format!(
        "- When (UTC): {}",
        r.confirmed_at
            .as_deref()
            .or(r.trigger_at.as_deref())
            .unwrap_or("unknown")
    ));
    let mut cause = format!("- Cause: {}", r.cause);
    if !r.modifiers.is_empty() {
        cause.push_str(&format!(" \u{b7} modifiers: {}", r.modifiers.join(", ")));
    }
    out.push(cause);
    if let Some(part) = r.impact_part.as_deref().filter(|p| !p.is_empty()) {
        let v = r
            .rel_vel
            .map(|v| {
                format!(
                    " \u{b7} relative velocity ({:.2}, {:.2}, {:.2})",
                    v.x, v.y, v.z
                )
            })
            .unwrap_or_default();
        out.push(format!(
            "- Impact: part {part}{v} \u{2192} {}",
            fmt_speed(r.impact_speed).unwrap_or_else(|| "null".into())
        ));
    }
    if let Some(col) = &r.collider {
        let d = r
            .collider_distance
            .map(|d| format!(" \u{b7} distance {d:.1} m"))
            .unwrap_or_default();
        out.push(format!("- Collider: {col}{d}"));
    }
    if let Some(f) = r.last_frame_ms {
        out.push(format!(
            "- Frame time: {f:.1} ms ({})",
            if f > LAG_SPIKE_MS {
                "possible lag spike"
            } else {
                "normal \u{2014} no lag spike"
            }
        ));
    }
    if let Some(p) = r.was_pilot {
        out.push(format!("- Pilot seat: {}", if p { "yes" } else { "no" }));
    }
    if let Some(k) = &r.killer {
        let mut s = format!("- Killer: {k}");
        if let Some(w) = &r.weapon_class {
            s.push_str(&format!(" \u{b7} {w}"));
        }
        if let Some(d) = &r.damage_type {
            s.push_str(&format!(" \u{b7} {d}"));
        }
        out.push(s);
    }
    if let Some(z) = &r.zone {
        let p = r
            .pos
            .map(|p| {
                format!(
                    " \u{b7} x {:.2} \u{b7} y {:.2} \u{b7} z {:.2}",
                    p.x, p.y, p.z
                )
            })
            .unwrap_or_default();
        out.push(format!(
            "- Location: {z} ({}){p}",
            r.zone_name.as_deref().unwrap_or("null")
        ));
    }
    if let Some(v) = &r.vehicle_name {
        out.push(format!("- Ship: {v}"));
    }
    if let Some(b) = &r.build {
        out.push(format!("- Game build: {b}"));
    }
    out.push(String::new());
    out.push("## Timeline (UTC)".into());
    out.push(String::new());
    for t in &r.timeline {
        out.push(format!(
            "- `{}` **{}** \u{2014} {}",
            clock(&t.at),
            t.kind,
            t.label
        ));
    }
    out.push(String::new());
    out.push(format!("## Gear left on corpse ({})", r.items_lost));
    out.push(String::new());
    let groups = group_items(&r.items);
    if groups.is_empty() {
        out.push("_No corpse manifest in the log._".into());
    }
    for g in &groups {
        let names = g
            .items
            .iter()
            .map(|(c, n)| {
                if *n > 1 {
                    format!("{c} \u{d7}{n}")
                } else {
                    c.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        out.push(if g.kept {
            format!("- **Character-bound, not lost ({}):** {names}", g.count)
        } else {
            format!("- **{}** ({}): {names}", g.label, g.count)
        });
    }
    out.push(String::new());
    out.push("_Inferred from one client Game.log; not officer-validated._".into());
    out.push(String::new());
    out.join("\n")
}
