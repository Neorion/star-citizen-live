//! Which planet or area a place is on, from its name or the log's location
//! token (port of `bodyFromStation` / `bodyFromToken` in the fork's
//! `functions/cargoRoute.js`, without the UEX snapshot: that data has no
//! redistribution grant, so only the name rules are kept).
//!
//! Inferred: the name rules are prefixes and landmarks, not a full catalog;
//! a place they do not know shows as "Unknown".

use regex::Regex;
use std::sync::LazyLock;

/// Bodies in route order: the fork's fixed circuit through Stanton, then
/// the asteroid bases, then Pyro.
pub const BODY_ORDER: &[&str] = &[
    "Hurston",
    "Crusader",
    "ArcCorp",
    "microTech",
    "Asteroid bases",
    "Pyro",
];

/// Sort rank of a body (unknown last).
pub fn rank(body: Option<&str>) -> usize {
    body.and_then(|b| BODY_ORDER.iter().position(|x| *x == b))
        .unwrap_or(90)
}

static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"^arc-|area ?18|baijini|riker|arccorp", "ArcCorp"),
        (r"^cru-|orison|seraphim|ambitious dream|crusader", "Crusader"),
        (r"^hur-|everus|hurston|hdpc-|lorville|teasa", "Hurston"),
        (r"^mic-|tressler|new babbage|microtech", "microTech"),
        (r"wikelo|collector", "Asteroid bases"),
        (
            r"pyro|ruin station|checkmate|rod'?s end|rat'?s nest|dudley|patch city|gaslight|orbituary|starlight|seer'?s canyon|rustville|shepherd'?s rest|bueno|last landing|ashland|chawla|canard|sacren|fallow field|sunset mesa|refinery ravine|megumi|endgame|terminus|feo |dunboro|prospect depot",
            "Pyro",
        ),
    ]
    .into_iter()
    .map(|(p, b)| (Regex::new(p).expect("place rule"), b))
    .collect()
});

static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(Stanton|Pyro)_?(\d)").expect("token rule"));

static GENERIC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(stanton|pyro|nyx)\s+system$").expect("system rule"));

/// A system, planet or numbered planet ("Pyro VI"), in lower case: too wide
/// to say which stop someone is at.
pub fn is_wide(name: &str) -> bool {
    static NUMBERED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(stanton|pyro|nyx)( [ivx]+)?$").expect("planet rule"));
    NUMBERED.is_match(name) || BODY_ORDER.iter().any(|b| b.eq_ignore_ascii_case(name))
}

/// The body a station or landing zone is on, from its name.
pub fn body_of_station(name: &str) -> Option<String> {
    let n = name.to_lowercase();
    RULES
        .iter()
        .find(|(re, _)| re.is_match(&n))
        .map(|(_, b)| b.to_string())
}

/// The body from a token such as `..._Stanton2` (Stanton 1 to 4 are
/// Hurston, Crusader, ArcCorp, microTech) or `..._Pyro5`.
pub fn body_of_token(token: &str) -> Option<String> {
    let m = TOKEN.captures(token)?;
    let n: u32 = m[2].parse().ok()?;
    if m[1].eq_ignore_ascii_case("stanton") {
        Some(
            match n {
                1 => "Hurston",
                2 => "Crusader",
                3 => "ArcCorp",
                4 => "microTech",
                _ => return Some(format!("Stanton {n}")),
            }
            .to_string(),
        )
    } else {
        // All of Pyro is one stop group on the circuit.
        Some("Pyro".to_string())
    }
}

/// True while a destination is still a bare `<System> System`.
pub fn is_generic_system(dest: &str) -> bool {
    GENERIC.is_match(dest.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_tokens() {
        assert_eq!(
            body_of_station("HUR-L2 Faithful Dream Station").as_deref(),
            Some("Hurston")
        );
        assert_eq!(
            body_of_station("Seraphim Station").as_deref(),
            Some("Crusader")
        );
        assert_eq!(body_of_station("Fallow Field").as_deref(), Some("Pyro"));
        assert_eq!(body_of_station("Somewhere New"), None);
        assert_eq!(
            body_of_token("TheCollectorsAsteriod_Stanton2").as_deref(),
            Some("Crusader")
        );
        assert_eq!(body_of_token("Pyro5b_Thing").as_deref(), Some("Pyro"));
        assert_eq!(body_of_token("nothing"), None);
        assert!(is_generic_system("Stanton System"));
        assert!(!is_generic_system("Stanton System Station"));
        assert!(rank(Some("Hurston")) < rank(Some("Pyro")));
        assert_eq!(rank(None), 90);
    }
}
