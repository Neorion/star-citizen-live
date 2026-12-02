//! Names for the engine ids in a ledger row: the location-id grammar, the
//! seed dictionaries and their honest confidence labels (`exact`,
//! `inferred` with every candidate, `unresolved` with a reason). Never a
//! guessed name. Port of `decodeLocationId`, `resolveLocation`,
//! `resolveItem` and `resolveCommodity` (feat/ledger cc242ee).

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// Seed location dictionary (`data/ledger/locations-seed.json`).
pub const LOCATIONS_SEED: &str = include_str!("../data/ledger/locations-seed.json");
/// Seed item dictionary (`data/ledger/items-seed.json`).
pub const ITEMS_SEED: &str = include_str!("../data/ledger/items-seed.json");

/// One seed outpost entry: `name` pins one place; `candidates` lists real
/// places the shape could be.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outpost {
    #[serde(default)]
    pub body_token: String,
    #[serde(default)]
    pub function: String,
    #[serde(default)]
    pub faction: String,
    #[serde(default)]
    pub instance: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub candidates: Vec<String>,
}

/// Both seed dictionaries.
#[derive(Debug, Clone, Default)]
pub struct Seeds {
    /// bodyToken (`Pyro5d`) to display.
    pub bodies: BTreeMap<String, String>,
    pub outposts: Vec<Outpost>,
    /// Item class to display.
    pub items: BTreeMap<String, String>,
}

/// String values of a JSON object (skips `_comment` objects and the like).
fn string_map(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

impl Seeds {
    /// Parse seed files; a broken file gives an empty dictionary (the JS
    /// `loadJsonSafe` fallback).
    pub fn parse(locations: &str, items: &str) -> Seeds {
        let loc: Value = serde_json::from_str(locations).unwrap_or(Value::Null);
        let it: Value = serde_json::from_str(items).unwrap_or(Value::Null);
        let outposts = loc
            .get("outposts")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|o| serde_json::from_value::<Outpost>(o.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Seeds {
            bodies: string_map(loc.get("bodies")),
            outposts,
            items: string_map(it.get("items")),
        }
    }

    /// The seeds shipped with the crate.
    pub fn builtin() -> Seeds {
        Seeds::parse(LOCATIONS_SEED, ITEMS_SEED)
    }
}

/// A location id split by the grammar
/// `<system><planetDigit><moonLetter?>_<class>_<style>_<size>_<function>_<faction>_<instance>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub body_token: String,
    pub system: String,
    pub planet: String,
    pub moon: Option<String>,
    pub class: String,
    pub style: String,
    pub size: String,
    pub function: String,
    pub faction: String,
    pub instance: String,
}

const ROMAN: [&str; 13] = [
    "", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII",
];

/// Decode a location id, or `None` when it does not fit the grammar.
pub fn decode_location_id(id: &str) -> Option<Decoded> {
    let parts: Vec<&str> = id.split('_').collect();
    if parts.len() != 7 {
        return None;
    }
    let alnum = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric());
    if !parts[1..6].iter().all(|p| alnum(p)) {
        return None;
    }
    let instance = parts[6];
    if instance.is_empty() || !instance.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let body = parts[0].as_bytes();
    let l = body.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let d = body[l..].iter().take_while(|c| c.is_ascii_digit()).count();
    if l == 0 || d == 0 {
        return None;
    }
    let tail = &parts[0][l + d..];
    let moon = match tail.as_bytes() {
        [] => None,
        [c] if c.is_ascii_lowercase() => Some(tail.to_string()),
        _ => return None,
    };
    let system = &parts[0][..l];
    let digit = &parts[0][l..l + d];
    let planet = digit
        .parse::<usize>()
        .ok()
        .and_then(|n| ROMAN.get(n))
        .filter(|r| !r.is_empty())
        .map(|r| r.to_string())
        .unwrap_or_else(|| digit.to_string());
    Some(Decoded {
        body_token: parts[0].to_string(),
        system: system.to_string(),
        planet,
        moon,
        class: parts[1].to_string(),
        style: parts[2].to_string(),
        size: parts[3].to_string(),
        function: parts[4].to_string(),
        faction: parts[5].to_string(),
        instance: instance.to_string(),
    })
}

/// How sure a name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    Exact,
    Inferred,
    Unresolved,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Confidence::Exact => "exact",
            Confidence::Inferred => "inferred",
            Confidence::Unresolved => "unresolved",
        }
    }
}

/// A resolved (or honestly unresolved) location.
#[derive(Debug, Clone, PartialEq)]
pub struct LocationName {
    pub display: Option<String>,
    pub confidence: Confidence,
    pub candidates: Vec<String>,
    pub reason: Option<String>,
    pub system: Option<String>,
    /// `Some("catalog")` when a fallback named it.
    pub source: Option<&'static str>,
}

impl LocationName {
    fn unresolved(reason: String, system: Option<String>) -> Self {
        LocationName {
            display: None,
            confidence: Confidence::Unresolved,
            candidates: Vec::new(),
            reason: Some(reason),
            system,
            source: None,
        }
    }
}

/// Resolve a location id against the seed. Exact only when the seed pins
/// one named place for (body, function, faction[, instance]).
pub fn resolve_location(id: &str, seeds: &Seeds) -> LocationName {
    let Some(d) = decode_location_id(id) else {
        return LocationName::unresolved(
            "location id did not match the known grammar".into(),
            None,
        );
    };
    let body = seeds
        .bodies
        .get(&d.body_token)
        .cloned()
        .unwrap_or_else(|| d.body_token.clone());
    let cands: Vec<&Outpost> = seeds
        .outposts
        .iter()
        .filter(|o| {
            o.body_token == d.body_token
                && o.function == d.function
                && o.faction == d.faction
                && o.instance.as_ref().is_none_or(|i| *i == d.instance)
        })
        .collect();
    if cands.is_empty() {
        return LocationName::unresolved(
            format!(
                "no seed entry for {}/{}/{}",
                d.body_token, d.function, d.faction
            ),
            Some(d.system),
        );
    }
    let named: Vec<&&Outpost> = cands.iter().filter(|c| c.name.is_some()).collect();
    if named.len() == 1 && cands.len() == 1 {
        return LocationName {
            display: Some(format!(
                "{}, {body}",
                named[0].name.as_deref().unwrap_or("")
            )),
            confidence: Confidence::Exact,
            candidates: Vec::new(),
            reason: None,
            system: Some(d.system),
            source: None,
        };
    }
    let mut names: Vec<String> = Vec::new();
    for c in &cands {
        for n in c.name.iter().chain(c.candidates.iter()) {
            if !names.contains(n) {
                names.push(n.clone());
            }
        }
    }
    LocationName {
        display: Some(format!("{}, {body} (unconfirmed)", names.join(" or "))),
        confidence: Confidence::Inferred,
        candidates: names,
        reason: None,
        system: Some(d.system),
        source: None,
    }
}

/// Item class to display: exact from the seed, else the raw class.
pub fn resolve_item(class: &str, seeds: &Seeds) -> (Option<String>, Confidence) {
    match seeds.items.get(class) {
        Some(n) => (Some(n.clone()), Confidence::Exact),
        None => (
            (!class.is_empty()).then(|| class.to_string()),
            Confidence::Unresolved,
        ),
    }
}

/// Commodity GUID to a harvested name: never better than `inferred`.
pub fn resolve_commodity(
    guid: &str,
    learned: &BTreeMap<String, String>,
) -> (Option<String>, Confidence) {
    match learned.get(guid) {
        Some(n) => (Some(n.clone()), Confidence::Inferred),
        None => (None, Confidence::Unresolved),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEPOT: &str = "Pyro5d_Outpost_col_xs_dpt_otlw_001";

    #[test]
    fn decodes_the_grammar() {
        let d = decode_location_id(DEPOT).unwrap();
        assert_eq!(d.body_token, "Pyro5d");
        assert_eq!(d.system, "Pyro");
        assert_eq!(d.planet, "V");
        assert_eq!(d.moon.as_deref(), Some("d"));
        assert_eq!(d.function, "dpt");
        assert_eq!(d.faction, "otlw");
        assert_eq!(d.instance, "001");
        assert!(decode_location_id("not_a_location_id").is_none());
        assert!(decode_location_id("Pyro5constructor_Outpost_col_xs_dpt_otlw_001").is_none());
        assert!(decode_location_id("Stanton2_Orison").is_none());
        assert_eq!(
            decode_location_id("Nyx13_Outpost_a_b_c_d_1")
                .unwrap()
                .planet,
            "13"
        );
    }

    #[test]
    fn single_seed_match_is_exact() {
        let r = resolve_location(DEPOT, &Seeds::builtin());
        assert_eq!(r.confidence, Confidence::Exact);
        assert_eq!(
            r.display.as_deref(),
            Some("FEO Canyon Depot, Fairo (Pyro V d)")
        );
    }

    #[test]
    fn several_candidates_are_inferred() {
        let r = resolve_location("Pyro5a_Outpost_col_m_trdpst_otlw_001", &Seeds::builtin());
        assert_eq!(r.confidence, Confidence::Inferred);
        let mut c = r.candidates.clone();
        c.sort();
        assert_eq!(c, ["Ashland", "Kabir's Post"]);
        assert!(r.display.unwrap().ends_with("(unconfirmed)"));
    }

    #[test]
    fn no_seed_entry_is_unresolved_with_a_reason() {
        let r = resolve_location("Pyro4_Outpost_col_m_scrp_indy_001", &Seeds::builtin());
        assert_eq!(r.confidence, Confidence::Unresolved);
        assert_eq!(r.display, None);
        assert!(r.reason.is_some());
        assert_eq!(r.system.as_deref(), Some("Pyro"));
    }

    #[test]
    fn items_resolve_exactly_or_fall_back_to_the_class() {
        let s = Seeds::builtin();
        assert_eq!(
            resolve_item("crlf_consumable_healing_01", &s),
            (Some("Hemozal".into()), Confidence::Exact)
        );
        assert_eq!(
            resolve_item("some_unknown_class", &s),
            (Some("some_unknown_class".into()), Confidence::Unresolved)
        );
        // No prototype lookups in Rust, but keep the JS case.
        assert_eq!(resolve_item("constructor", &s).1, Confidence::Unresolved);
        assert_eq!(resolve_item("_comment", &s).1, Confidence::Unresolved);
    }
}
