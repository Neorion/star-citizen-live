//! The other exports of `functions/parser.js`: the rule table as the
//! dashboard sees it (`GET /rules`), `missionType`, `missionFaction`,
//! `isNPC`, `shipName` and `parseSessionInfo`. Added in Wave 2 for gc-core.

use std::sync::LazyLock;

use regex::Regex;

use crate::{translate, RULE_DEFS};

/// One parser rule with its JavaScript `RegExp` `source` and `flags`, so the
/// browser can compile it with `new RegExp(pattern, flags)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleInfo {
    pub kind: &'static str,
    pub tag: Option<&'static str>,
    /// JS `RegExp.prototype.source`.
    pub pattern: &'static str,
    /// JS `RegExp.prototype.flags` (`""` or `"i"`).
    pub flags: &'static str,
    /// Always true for the base rules.
    pub verified: bool,
}

/// The rule table in `RULES` order.
pub fn rules() -> Vec<RuleInfo> {
    RULE_DEFS
        .iter()
        .map(|d| {
            let (pattern, flags) = match d.pattern.strip_prefix("(?i)") {
                Some(p) => (p, "i"),
                None => (d.pattern, ""),
            };
            RuleInfo {
                kind: d.kind,
                tag: d.tag,
                pattern,
                flags,
                verified: true,
            }
        })
        .collect()
}

/// A needle and whether it must start at a JS `\b` word boundary.
type Pat = (&'static str, bool);

/// `MISSION_TYPES`, first match wins. Every JS pattern is a case-insensitive
/// alternation of literals; `\bhunt` and `\bfps` also need a boundary.
const MISSION_TYPES: &[(&[Pat], &str)] = &[
    (
        &[
            ("killship", false),
            ("killnpc", false),
            ("fpskill", false),
            ("bountyhunter", false),
            ("assassinat", false),
            ("stationassault", false),
            ("shipwaveattack", false),
            ("headhunters", false),
            ("hunt", true),
        ],
        "Bounty",
    ),
    (
        &[
            ("mercenary", false),
            ("enforcement", false),
            ("security", false),
            ("patrol", false),
            ("ambush", false),
            ("defend", false),
            ("escort", false),
            ("protect", false),
        ],
        "Mercenary/Defense",
    ),
    (
        &[
            ("haul", false),
            ("cargo", false),
            ("deliver", false),
            ("recovercargo", false),
            ("courier", false),
        ],
        "Hauling",
    ),
    (
        &[
            ("recoveritem", false),
            ("recoverdata", false),
            ("recover", false),
            ("investigat", false),
            ("salvage", false),
            ("missingperson", false),
        ],
        "Recovery",
    ),
    (
        &[
            ("mining", false),
            ("resourcegather", false),
            ("gather", false),
            ("extract", false),
        ],
        "Mining",
    ),
    (
        &[("facilitydelve", false), ("delve", false), ("fps", true)],
        "FPS/Facility",
    ),
    (
        &[
            ("destroyitems", false),
            ("sabotage", false),
            ("destroy", false),
        ],
        "Sabotage",
    ),
    (&[("collector", false)], "Event"),
];

/// `FACTION_TYPES`, keyed on the lowercased first `_` token.
const FACTION_TYPES: &[(&str, &str)] = &[
    ("cleanair", "Event"),
    ("vaughn", "Bounty"),
    ("intersec", "Mercenary/Defense"),
    ("foxwell", "Mercenary/Defense"),
    ("foxwellenforcement", "Mercenary/Defense"),
    ("headhunters", "Bounty"),
    ("citizensforprosperity", "Bounty"),
    ("roughandready", "Mercenary/Defense"),
    ("shubin", "Mining"),
    ("shubininterstellar", "Mining"),
    ("hockrow", "Recovery"),
    ("hockrowagency", "Recovery"),
    ("adagio", "Recovery"),
    ("tarpits", "Recovery"),
    ("ftl", "Hauling"),
    ("unitedwayfarersclub", "Support"),
    ("wayfarers", "Support"),
];

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn pat_matches(hay: &str, (needle, boundary): Pat) -> bool {
    if !boundary {
        return hay.contains(needle);
    }
    hay.match_indices(needle)
        .any(|(i, _)| i == 0 || !is_word(hay.as_bytes()[i - 1]))
}

/// `missionType(name)`: `Bounty`, `Hauling`, ... or `Other`.
pub fn mission_type(name: Option<&str>) -> &'static str {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return "Other";
    };
    // JS `/i` without the `u` flag folds ASCII letters only.
    let lower = name.to_ascii_lowercase();
    for (pats, cat) in MISSION_TYPES {
        if pats.iter().any(|p| pat_matches(&lower, *p)) {
            return cat;
        }
    }
    let fac = name.split('_').next().unwrap_or("").to_lowercase();
    FACTION_TYPES
        .iter()
        .find(|(k, _)| *k == fac)
        .map_or("Other", |(_, v)| v)
}

/// `missionFaction(name)`: the first `_` token with CamelCase spaced out, or
/// `Unknown`.
pub fn mission_faction(name: Option<&str>) -> String {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return "Unknown".to_string();
    };
    let head = name.split('_').next().unwrap_or("");
    let mut out = String::with_capacity(head.len() + 4);
    let mut prev: Option<char> = None;
    for ch in head.chars() {
        if ch.is_ascii_uppercase()
            && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            out.push(' ');
        }
        out.push(ch);
        prev = Some(ch);
    }
    let pretty = out.trim();
    if pretty.is_empty() {
        "Unknown".to_string()
    } else {
        pretty.to_string()
    }
}

const NPC_INDICATORS: &[&str] = &[
    "PU_Pilots",
    "PU_Human",
    "AI_CRIM",
    "AI_",
    "_NPC_",
    "NPC_Archetypes",
    "Kopion_",
    "Criminal-Pilot",
    "Security-",
    "Pirate-",
    "-Pilot_Light_",
    "-Pilot_Medium_",
    "-Pilot_Heavy_",
];

/// `isNPC(name)`.
pub fn is_npc(name: Option<&str>) -> bool {
    let Some(n) = name.filter(|n| !n.is_empty()) else {
        return false;
    };
    if NPC_INDICATORS.iter().any(|ind| n.contains(ind)) {
        return true;
    }
    // JS `length` counts UTF-16 code units.
    if n.encode_utf16().count() > 40 {
        return true;
    }
    n.matches('-').count() >= 3
}

const SHIP_PREFIXES: &[&str] = &[
    "ORIG", "AEGS", "ANVL", "CRUS", "MISC", "RSI", "DRAK", "ARGO", "ESPR", "KLWE", "GRIN", "XNAA",
    "XIAN", "BANU", "GAMA", "TMBL", "VNCL", "CNOU", "MRAI", "KRIG", "GAMA", "MIRAI", "AOPOA",
    "UBEE",
];

static SHIP_ID: LazyLock<Regex> = LazyLock::new(|| {
    let src = format!(r"(?:{})_([A-Za-z0-9_]+?)_\d{{6,}}", SHIP_PREFIXES.join("|"));
    Regex::new(&translate(&src)).expect("ship id regex")
});
static CAMEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("([a-z])([A-Z])").expect("camel regex"));

/// `shipName(id)`: `RSI_Aurora_Mk2_480167582679` -> `Aurora Mk2`.
pub fn ship_name(id: Option<&str>) -> Option<String> {
    let id = id.filter(|s| !s.is_empty())?;
    let m = SHIP_ID.captures(id)?;
    let spaced = m.get(1)?.as_str().replace('_', " ");
    let split = CAMEL.replace_all(&spaced, "$1 $2");
    Some(crate::js_trim(&split).to_string())
}

const SESSION_FIELDS: &[(&str, &str)] = &[
    ("fileVersion", r"FileVersion:\s*(.+?)\s*$"),
    ("branch", r"Branch:\s*(.+?)\s*$"),
    ("changelist", r"Changelist:\s*(\d+)"),
    ("builtOn", r"Built on\s*(.+?)\s*$"),
    ("cpu", r"Host CPU:\s*(.+?)\s*$"),
    ("cpuCores", r"Logical CPU Count:\s*(\d+)"),
    ("ramInstalledMB", r"(\d+)MB physical memory installed"),
    ("gpu", r"D3D Adapter: Description:\s*(.+?)\s*$"),
    ("gpuVramMB", r"DedicatedVidMem\w*\s*=\s*(\d+)"),
    ("hostname", r"network hostname:\s*(.+?)\s*$"),
];

static SESSION_RES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    SESSION_FIELDS
        .iter()
        .map(|(k, p)| (*k, Regex::new(&translate(p)).expect("session field regex")))
        .collect()
});

/// `parseSessionInfo(line)`: `(key, value)` for a build or hardware header
/// line, else `None`.
pub fn session_info(line: &str) -> Option<(&'static str, String)> {
    for (key, re) in SESSION_RES.iter() {
        if let Some(m) = re.captures(line) {
            return Some((key, m.get(1).map_or("", |g| g.as_str()).to_string()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_table_has_js_sources_and_flags() {
        let r = rules();
        assert_eq!(r.len(), 55);
        assert_eq!(r[0].pattern, r"User Login Success - Handle\[([^\]]+)\]");
        assert_eq!(r[0].flags, "");
        let party = r.iter().find(|x| x.kind == "party:marker").unwrap();
        assert_eq!(party.flags, "i");
        assert!(party.pattern.starts_with("Streamed (in|out)"));
    }

    #[test]
    fn mission_type_and_faction() {
        assert_eq!(mission_type(None), "Other");
        assert_eq!(mission_type(Some("Foo_KillShip_Easy")), "Bounty");
        assert_eq!(mission_type(Some("Adagio_Generator")), "Recovery");
        assert_eq!(mission_type(Some("Acme_hunt")), "Other");
        assert_eq!(
            mission_faction(Some("HockrowAgency_MissingPerson")),
            "Hockrow Agency"
        );
        assert_eq!(mission_faction(None), "Unknown");
    }

    #[test]
    fn npc_and_ship_names() {
        assert!(is_npc(Some("PU_Pilots-Human-Criminal")));
        assert!(is_npc(Some("a-b-c-d")));
        assert!(!is_npc(Some("TestPilot")));
        assert!(!is_npc(None));
        assert_eq!(
            ship_name(Some("RSI_Aurora_Mk2_480167582679")).as_deref(),
            Some("Aurora Mk2")
        );
        assert_eq!(
            ship_name(Some("AEGS_AvengerTitan_487288078845")).as_deref(),
            Some("Avenger Titan")
        );
        assert_eq!(ship_name(Some("nothing")), None);
    }

    #[test]
    fn session_header_fields() {
        assert_eq!(
            session_info("<x> Branch: sc-alpha-4.8.0  "),
            Some(("branch", "sc-alpha-4.8.0".to_string()))
        );
        assert_eq!(
            session_info("Changelist: 12345 extra"),
            Some(("changelist", "12345".to_string()))
        );
        assert_eq!(session_info("nothing here"), None);
    }
}
