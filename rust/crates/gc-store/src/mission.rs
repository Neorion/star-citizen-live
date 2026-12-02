//! `missionType` and `missionFaction` from the end of `functions/parser.js`,
//! ported privately so gc-store does not depend on gc-parse.

/// A needle and whether it must start at a JS `\b` word boundary.
type Pat = (&'static str, bool);

/// `MISSION_TYPES`, first match wins. All JS patterns are case-insensitive
/// substrings; `\bhunt` and `\bfps` also need a boundary before them.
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

fn matches(hay: &str, (needle, boundary): Pat) -> bool {
    if !boundary {
        return hay.contains(needle);
    }
    hay.match_indices(needle)
        .any(|(i, _)| i == 0 || !is_word(hay.as_bytes()[i - 1]))
}

/// `missionType(name)`.
pub(crate) fn mission_type(name: Option<&str>) -> &'static str {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return "Other";
    };
    // JS `/i` without the `u` flag folds ASCII letters only.
    let lower = name.to_ascii_lowercase();
    for (pats, cat) in MISSION_TYPES {
        if pats.iter().any(|p| matches(&lower, *p)) {
            return cat;
        }
    }
    let fac = name.split('_').next().unwrap_or("").to_lowercase();
    FACTION_TYPES
        .iter()
        .find(|(k, _)| *k == fac)
        .map_or("Other", |(_, v)| v)
}

/// `missionFaction(name)`: the first `_` token with CamelCase spaced out.
pub(crate) fn mission_faction(name: Option<&str>) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_follow_js_table_order() {
        assert_eq!(mission_type(None), "Other");
        assert_eq!(mission_type(Some("")), "Other");
        assert_eq!(mission_type(Some("Foo_KillShip_Easy")), "Bounty");
        assert_eq!(mission_type(Some("Covalex_Hauling")), "Hauling");
        assert_eq!(mission_type(Some("X_RecoverCargo")), "Hauling");
        assert_eq!(
            mission_type(Some("HockrowAgency_MissingPerson")),
            "Recovery"
        );
        assert_eq!(mission_type(Some("Adagio_Generator")), "Recovery");
        assert_eq!(mission_type(Some("Vaughn_Generator")), "Bounty");
        assert_eq!(mission_type(Some("Acme_Generator")), "Other");
        // `\bhunt` needs a non-word char before it; `_` is a word char.
        assert_eq!(mission_type(Some("Acme_hunt")), "Other");
        assert_eq!(mission_type(Some("Acme-Hunt")), "Bounty");
        assert_eq!(mission_type(Some("hunt")), "Bounty");
        assert_eq!(mission_type(Some("Acme fps")), "FPS/Facility");
    }

    #[test]
    fn factions_are_prettified() {
        assert_eq!(mission_faction(None), "Unknown");
        assert_eq!(
            mission_faction(Some("HockrowAgency_MissingPerson")),
            "Hockrow Agency"
        );
        assert_eq!(mission_faction(Some("Adagio_Generator")), "Adagio");
        assert_eq!(mission_faction(Some("a1B2C")), "a1 B2 C");
        assert_eq!(mission_faction(Some("_x")), "Unknown");
    }
}
