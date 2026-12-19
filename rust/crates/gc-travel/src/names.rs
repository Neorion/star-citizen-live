//! Readable names for the game's internal destination ids.
//!
//! The quantum target line names a destination by an internal id
//! (`rs_ext_pyro3_leo`, `levski_all-001`, `LOC_RR_S2_L4`). The route line
//! names the start by a readable name (`Checkmate`, `Seraphim Station`).
//! This small built-in table maps the common ids to the name a player knows.
//!
//! How sure each name is ([`Sureness`]):
//! - `FromId`: the place name is in the id itself (`OOC_Stanton_2c_Yela`).
//! - `Known`: from public game knowledge (the Star Citizen Wiki's lists of
//!   rest stops and stations), not checked in game by us.
//! - `FromLogs`: inferred from Neo's own logs (the start location the game
//!   reports right after arriving there), not checked in game.
//! - `GameText`: the game's own contract text names the station with its
//!   Lagrange point or orbit ("Endgame at the L3 Lagrange of Pyro VI",
//!   "Ruin Station above Pyro VI"), and the id names that same point
//!   (`rs_ext_pyro6_l3`, `rs_ext_pyro6_leo`, "leo" being low orbit). For
//!   Checkmate and Gaslight the start name the game gives after arriving
//!   agrees too (8 of 15 and 8 of 8 arrivals in Neo's logs). For the Nyx I
//!   sectors and settlements (5.0) the log itself writes the name in
//!   brackets beside the id.
//!
//! An id not in the table is tidied ([`tidy`]) and marked unnamed. The
//! game's long forms of a name are in [`aliases`].

/// How sure a built-in name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sureness {
    FromId,
    Known,
    FromLogs,
    GameText,
}

/// A destination's name for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub text: String,
    /// `None` when the id is not in the table: `text` is the tidied id.
    pub sure: Option<Sureness>,
}

impl Name {
    pub fn unnamed(&self) -> bool {
        self.sure.is_none()
    }
}

use Sureness::*;

/// Built-in table: id (compared without case), name, how sure.
const TABLE: &[(&str, &str, Sureness)] = &[
    // Stanton planets and moons.
    ("OOC_Stanton_1_Hurston", "Hurston", FromId),
    ("OOC_Stanton_1a_Ariel", "Ariel", FromId),
    ("OOC_Stanton_1b_Aberdeen", "Aberdeen", FromId),
    ("OOC_Stanton_1c_Magda", "Magda", FromId),
    ("OOC_Stanton_1d_Ita", "Ita", FromId),
    ("OOC_Stanton_2_Crusader", "Crusader", FromId),
    ("OOC_Stanton_2a_Cellin", "Cellin", FromId),
    ("OOC_Stanton_2b_Daymar", "Daymar", FromId),
    ("OOC_Stanton_2c_Yela", "Yela", FromId),
    ("OOC_Stanton_3_ArcCorp", "ArcCorp", FromId),
    ("OOC_Stanton_3a_Lyria", "Lyria", FromId),
    ("OOC_Stanton_3b_Wala", "Wala", FromId),
    ("OOC_Stanton_4_Microtech", "microTech", FromId),
    ("OOC_Stanton_4a_Calliope", "Calliope", FromId),
    ("OOC_Stanton_4b_Clio", "Clio", FromId),
    ("OOC_Stanton_4c_Euterpe", "Euterpe", FromId),
    // Stanton cities and stations.
    ("ObjectContainer_Lorville_City", "Lorville", FromId),
    ("Area18_City_objectContainer", "Area18", FromId),
    ("NewBabbage_LOC", "New Babbage", FromId),
    ("Orison_LOC", "Orison", FromId),
    ("GrimHEX_OC", "GrimHEX", FromId),
    ("OOC_CovalexShippingHub", "Covalex Shipping Hub", FromId),
    ("OOC_SecurityPostKareah", "Security Post Kareah", FromId),
    ("rs_ext_cru-leo1", "Seraphim Station", Known),
    // Stanton rest stops at the Lagrange points (S1 Hurston, S2 Crusader,
    // S3 ArcCorp, S4 microTech).
    ("LOC_RR_S1_L1", "HUR-L1 Green Glade Station", Known),
    ("LOC_RR_S1_L2", "HUR-L2 Faithful Dream Station", Known),
    ("LOC_RR_S1_L3", "HUR-L3 Thundering Express Station", Known),
    ("LOC_RR_S1_L4", "HUR-L4 Melodic Fields Station", Known),
    ("LOC_RR_S1_L5", "HUR-L5 High Course Station", Known),
    ("LOC_RR_S2_L1", "CRU-L1 Ambitious Dream Station", Known),
    ("LOC_RR_S2_L4", "CRU-L4 Shallow Fields Station", Known),
    ("LOC_RR_S2_L5", "CRU-L5 Beautiful Glen Station", Known),
    ("LOC_RR_S3_L1", "ARC-L1 Wide Forest Station", Known),
    ("LOC_RR_S3_L2", "ARC-L2 Lively Pathway Station", Known),
    ("LOC_RR_S3_L3", "ARC-L3 Modern Express Station", Known),
    ("LOC_RR_S3_L4", "ARC-L4 Faint Glen Station", Known),
    ("LOC_RR_S3_L5", "ARC-L5 Yellow Core Station", Known),
    ("LOC_RR_S4_L1", "MIC-L1 Shallow Frontier Station", Known),
    ("LOC_RR_S4_L2", "MIC-L2 Long Forest Station", Known),
    ("LOC_RR_S4_L3", "MIC-L3 Endless Odyssey Station", Known),
    ("LOC_RR_S4_L4", "MIC-L4 Red Crossroads Station", Known),
    ("LOC_RR_S4_L5", "MIC-L5 Modern Icarus Station", Known),
    // Jump point gateways (named for the system they lead to).
    ("LOC_rs_ext_stan-pyro_jp1", "Pyro Gateway (Stanton)", Known),
    (
        "LOC_rs_ext_stan-magnus_jp1",
        "Magnus Gateway (Stanton)",
        Known,
    ),
    (
        "LOC_rs_ext_stan-terra_jp1",
        "Terra Gateway (Stanton)",
        Known,
    ),
    ("rs_ext_pyro-stan_jp1", "Stanton Gateway (Pyro)", Known),
    ("rs_ext_pyro-nyx_jp", "Nyx Gateway (Pyro)", Known),
    ("rs_ext_nyx-pyro_jp1", "Nyx - Pyro Jump Point", FromId),
    ("rs_ext_nyx-castra_jp1", "Nyx - Castra Jump Point", FromId),
    // Pyro.
    ("pyro1", "Pyro I", FromId),
    ("pyro2", "Monox (Pyro II)", Known),
    ("pyro3", "Bloom (Pyro III)", Known),
    ("pyro4", "Pyro IV", FromId),
    ("pyro5", "Pyro V", FromId),
    ("pyro5c", "Adir", FromLogs),
    ("pyro5e", "Fuego", FromLogs),
    ("pyro6", "Terminus (Pyro VI)", Known),
    ("rs_ext_pyro2_l4", "Checkmate", GameText),
    ("rs_ext_pyro3_leo", "Orbituary", GameText),
    ("rs_ext_pyro5_l2", "Gaslight", GameText),
    ("rs_ext_pyro5_l4", "Rod's Fuel 'N Supplies", GameText),
    ("rs_ext_pyro5_l5", "Rat's Nest", Known),
    ("rs_ext_pyro6_leo", "Ruin Station", GameText),
    ("rs_ext_pyro6_l3", "Endgame", GameText),
    ("rs_ext_pyro6_l5", "Megumi Refueling", GameText),
    // Nyx.
    ("levski_all-001", "Levski", FromId),
    ("nyx1", "Nyx I", FromLogs),
    // Nyx I (new in 5.0). The game writes each name in brackets beside the
    // id ("sector_ht_a_swamp_001 (Planters Claim) ... in grid of nyx1",
    // Neo's 5.0 logs, build 13468618, 2026-12-18). Eight of the nine
    // sectors the patch notes name; the ninth was not in the logs yet.
    ("sector_ht_a_alpine_001", "Eastern Expanse", GameText),
    ("sector_ht_a_arctic_001", "Averson Region", GameText),
    ("sector_ht_a_beach_001", "Keern Region", GameText),
    (
        "sector_ht_a_desert_001",
        "Unified Autonomous Region",
        GameText,
    ),
    ("sector_ht_a_forest_001", "Western Expanse", GameText),
    ("sector_ht_a_grass_001", "Northern Reach", GameText),
    ("sector_ht_a_mountains_001", "Fenwick Territories", GameText),
    ("sector_ht_a_swamp_001", "Planters Claim", GameText),
    // Nyx I settlements and hubs, same source.
    (
        "cluster_ht_a_agriculture_l_002_hq_grass",
        "Steady Crossings",
        GameText,
    ),
    (
        "cluster_ht_a_agriculture_l_003_remote_low",
        "Royal Vista",
        GameText,
    ),
    ("cluster_ht_a_compound_l_001", "Peaceful Acres", GameText),
    (
        "cluster_ht_a_extraction_l_004_hq_high",
        "Stormy Park",
        GameText,
    ),
    (
        "cluster_ht_a_extraction_l_005_remote_desert",
        "Lucky Crest",
        GameText,
    ),
    (
        "cluster_ht_a_habitation_l_004_farming",
        "Rising Fields",
        GameText,
    ),
    (
        "cluster_ht_a_habitation_l_005_farmingmining_tree",
        "Keystone Hold",
        GameText,
    ),
    (
        "cluster_ht_a_habitation_l_007_remote_mining_high",
        "Winter Dale",
        GameText,
    ),
    (
        "cluster_ht_a_habitation_l_008_remote_farming_low",
        "Fiddler's Fields",
        GameText,
    ),
    (
        "cluster_ht_a_habitation_l_010_remote_miningscience_desert",
        "Noble Hold",
        GameText,
    ),
    (
        "cluster_ht_a_logistics_l_001",
        "Splintered Territory",
        GameText,
    ),
    ("cluster_ht_a_logistics_l_002_hq", "Stormy Fields", GameText),
    (
        "cluster_ht_a_logistics_l_003_low_beach",
        "Happy Crest",
        GameText,
    ),
    (
        "cluster_ht_a_surveyance_s_004_remote",
        "Monument Landings",
        GameText,
    ),
];

/// Ids that name a kind of place, not one place: every rest stop is
/// `ObjectContainer_RestStop` in the log, so a time to it says nothing
/// about which one.
const GENERIC: &[&str] = &["ObjectContainer_RestStop"];

/// Prefixes of ids that move or belong to one mission or one moment:
/// party members, dynamic nav points, mission beacons, parked ships.
const PASSING: &[&str] = &[
    "PartyMemberMarker_",
    "NavPoint_Dynamic_",
    "MISSION_QT_",
    "UnattendedVehicleMarker_",
];

/// Other names the game itself uses for a place in the table: the long form
/// in its contract and objective text. Matched whole, ignoring case, like
/// the main name, never in part. Each was read in Neo's logs (2026-12-18)
/// in lines such as "Deliver N SCU of Waste to Endgame at the L3 Lagrange of
/// Pyro VI".
const ALIASES: &[(&str, &str)] = &[
    ("rs_ext_pyro2_l4", "Checkmate at the L4 Lagrange of Pyro II"),
    ("rs_ext_pyro3_leo", "Orbituary above Pyro III"),
    ("rs_ext_pyro5_l2", "Gaslight at the L2 Lagrange of Pyro V"),
    (
        "rs_ext_pyro5_l4",
        "Rod's Fuel 'N Supplies at the L4 Lagrange of Pyro V",
    ),
    ("rs_ext_pyro6_leo", "Ruin Station above Pyro VI"),
    ("rs_ext_pyro6_l3", "Endgame at the L3 Lagrange of Pyro VI"),
    (
        "rs_ext_pyro6_l5",
        "Megumi Refueling at the L5 Lagrange of Pyro VI",
    ),
];

/// The game's other names for `id` ([`ALIASES`]).
pub fn aliases(id: &str) -> impl Iterator<Item = &'static str> + '_ {
    ALIASES
        .iter()
        .filter(move |(k, _)| k.eq_ignore_ascii_case(id))
        .map(|&(_, a)| a)
}

/// The table name for one of the game's long forms ([`ALIASES`]):
/// `Ruin Station above Pyro VI` gives `Ruin Station`. `None` for anything
/// else.
pub fn short_of(long: &str) -> Option<&'static str> {
    let long = long.trim();
    ALIASES
        .iter()
        .find(|(_, a)| a.eq_ignore_ascii_case(long))
        .and_then(|(id, _)| lookup(id))
        .map(|(n, _)| n)
}

/// The built-in name for an id, or `None`.
pub fn lookup(id: &str) -> Option<(&'static str, Sureness)> {
    TABLE
        .iter()
        .find(|(k, _, _)| k.eq_ignore_ascii_case(id))
        .map(|&(_, n, s)| (n, s))
}

/// The name to show for a destination id.
pub fn name(id: &str) -> Name {
    match lookup(id) {
        Some((n, s)) => Name {
            text: n.to_string(),
            sure: Some(s),
        },
        None => Name {
            text: tidy(id),
            sure: None,
        },
    }
}

/// Location codes as `<RequestLocationInventory>` names them
/// (`Location[Stanton3_Area18]`, `RR_P2_L4`, `Nyx_Levski`): fixed names
/// first, then the rest stop and gateway patterns, then the code tidied.
/// Codes read in Neo's 4.10 and 5.0 logs (2026-12-18).
const LOCATIONS: &[(&str, &str, Sureness)] = &[
    ("GrimHEX", "GrimHEX", FromId),
    ("Nyx_Levski", "Levski", FromId),
    ("RR_HUR_LEO", "Everus Harbor", Known),
    ("RR_CRU_LEO", "Seraphim Station", Known),
    ("RR_ARC_LEO", "Baijini Point", Known),
    ("RR_MIC_LEO", "Port Tressler", Known),
];

/// The readable name of a location code (see [`LOCATIONS`]).
pub fn location(code: &str) -> Name {
    let code = code.trim();
    let named = |n: &str, s| Name {
        text: n.to_string(),
        sure: Some(s),
    };
    if let Some(&(_, n, s)) = LOCATIONS
        .iter()
        .find(|(k, _, _)| k.eq_ignore_ascii_case(code))
    {
        return named(n, s);
    }
    if let Some((n, s)) = lookup(code) {
        return named(n, s);
    }
    if let Some(r) = code.strip_prefix("RR_") {
        let mut parts = r.split('_');
        match (parts.next(), parts.next(), parts.next()) {
            // Jump point gateways: `RR_JP_StantonPyro` is the Pyro gateway
            // in Stanton.
            (Some("JP"), Some(pair), None) => {
                let up: Vec<usize> = pair
                    .char_indices()
                    .filter(|(i, c)| *i > 0 && c.is_ascii_uppercase())
                    .map(|(i, _)| i)
                    .collect();
                if let [i] = up[..] {
                    let text = format!("{} Gateway ({})", &pair[i..], &pair[..i]);
                    return Name {
                        text,
                        sure: Some(FromId),
                    };
                }
            }
            // Pyro stations: `RR_P2_L4` is the station at Pyro II's L4,
            // the same place as the quantum id `rs_ext_pyro2_l4`.
            (Some(p), Some(pt), None) if p.len() == 2 && p.starts_with('P') => {
                let id = format!("rs_ext_pyro{}_{}", &p[1..], pt.to_ascii_lowercase());
                if let Some((n, s)) = lookup(&id) {
                    return named(n, s);
                }
                return Name {
                    text: tidy(&id),
                    sure: None,
                };
            }
            // Stanton rest stops: `RR_CRU_L1` is `LOC_RR_S2_L1`.
            (Some(body), Some(pt), None) => {
                let n = ["HUR", "CRU", "ARC", "MIC"]
                    .iter()
                    .position(|b| b.eq_ignore_ascii_case(body));
                if let Some(n) = n {
                    if let Some((t, s)) = lookup(&format!("LOC_RR_S{}_{pt}", n + 1)) {
                        return named(t, s);
                    }
                }
            }
            _ => {}
        }
    }
    // `Stanton3_Area18`, `Stanton4_NewBabbage`, `Pyro1_Outpost_...`:
    // drop the body prefix and split the words.
    let rest = match code.split_once('_') {
        Some((body, rest))
            if body.len() > 1
                && body.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && body.chars().any(|c| c.is_ascii_digit())
                && ["Stanton", "Pyro", "Nyx"]
                    .iter()
                    .any(|s| body.starts_with(s)) =>
        {
            rest
        }
        _ => code,
    };
    let mut text = String::new();
    let mut prev: Option<char> = None;
    for c in rest.chars() {
        if c == '_' {
            text.push(' ');
        } else {
            if c.is_ascii_uppercase() && prev.is_some_and(|p| p.is_ascii_lowercase()) {
                text.push(' ');
            }
            text.push(c);
        }
        prev = Some(c);
    }
    Name {
        text: text.split_whitespace().collect::<Vec<_>>().join(" "),
        sure: None,
    }
}

/// True when trips to this id are worth learning: a fixed, single place.
/// Not party members, dynamic nav points, mission beacons, parked ships,
/// rest stops in general, or ids that are only a number.
pub fn learnable(id: &str) -> bool {
    let id = id.trim();
    if id.is_empty() || id.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if GENERIC.iter().any(|g| g.eq_ignore_ascii_case(id)) {
        return false;
    }
    if PASSING.iter().any(|p| id.starts_with(p)) {
        return false;
    }
    // Anything else ending in a long number is a runtime object.
    !ends_in_long_number(id)
}

fn ends_in_long_number(id: &str) -> bool {
    match id.rsplit_once('_') {
        Some((_, n)) => n.len() >= 6 && n.bytes().all(|b| b.is_ascii_digit()),
        None => false,
    }
}

/// A readable form of an id the table does not know. Drops the GUID and
/// file ending of outpost ids, the `LOC_`/`OOC_`/`rs_ext_` markers and
/// underscores; writes Lagrange stations the way the game's own labels do
/// (`rs_ext_pyro4_l1` -> `PYR4 L1 station`).
pub fn tidy(id: &str) -> String {
    let mut s = id.trim();
    if let Some(i) = s.find("_{") {
        s = &s[..i];
    }
    s = s.strip_suffix(".socpak").unwrap_or(s);
    for p in ["LOC_", "OOC_"] {
        s = s.strip_prefix(p).unwrap_or(s);
    }
    if let Some(r) = s.strip_prefix("rs_ext_") {
        if let Some((body, point)) = r.split_once('_') {
            if let Some(n) = body.strip_prefix("pyro") {
                if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
                    let up = point.to_ascii_uppercase();
                    return if up == "LEO" {
                        format!("Pyro {n} orbit station")
                    } else {
                        format!("PYR{n} {up} station")
                    };
                }
            }
        }
        s = r;
    }
    let t = s.replace(['_', '-'], " ");
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        id.to_string()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_codes_get_names() {
        assert_eq!(location("Nyx_Levski").text, "Levski");
        assert_eq!(location("RR_P2_L4").text, "Checkmate");
        assert_eq!(location("RR_CRU_L1").text, "CRU-L1 Ambitious Dream Station");
        assert_eq!(location("RR_CRU_LEO").text, "Seraphim Station");
        assert_eq!(location("RR_JP_StantonPyro").text, "Pyro Gateway (Stanton)");
        assert_eq!(location("RR_JP_NyxCastra").text, "Castra Gateway (Nyx)");
        let a = location("Stanton3_Area18");
        assert_eq!(a.text, "Area18");
        assert!(a.unnamed());
        assert_eq!(location("Stanton4_NewBabbage").text, "New Babbage");
        assert_eq!(location("sector_ht_a_swamp_001").text, "Planters Claim");
        assert_eq!(name("SECTOR_HT_A_GRASS_001").text, "Northern Reach");
        assert_eq!(name("nyx1").text, "Nyx I");
    }

    #[test]
    fn known_ids_get_names() {
        assert_eq!(name("rs_ext_pyro3_leo").text, "Orbituary");
        assert_eq!(name("LEVSKI_ALL-001").text, "Levski");
        assert!(!name("levski_all-001").unnamed());
        assert_eq!(name("OOC_Stanton_2c_Yela").sure, Some(Sureness::FromId));
        assert_eq!(name("rs_ext_pyro6_l3").text, "Endgame");
        assert_eq!(name("rs_ext_pyro6_l3").sure, Some(Sureness::GameText));
        assert_eq!(
            name("rs_ext_nyx-castra_jp1").text,
            "Nyx - Castra Jump Point"
        );
    }

    #[test]
    fn aliases_belong_to_table_ids_and_spell_their_point() {
        for (id, alias) in ALIASES {
            let (n, _) = lookup(id).unwrap_or_else(|| panic!("{id} not in the table"));
            // The long form starts with the short name.
            assert!(alias.starts_with(n), "{id}: {alias}");
        }
        assert_eq!(
            aliases("RS_EXT_PYRO6_LEO").collect::<Vec<_>>(),
            ["Ruin Station above Pyro VI"]
        );
        assert_eq!(aliases("levski_all-001").count(), 0);
    }

    #[test]
    fn unknown_ids_are_tidied() {
        let n = name("rs_ext_pyro4_l1");
        assert!(n.unnamed());
        assert_eq!(n.text, "PYR4 L1 station");
        assert_eq!(tidy("rs_ext_pyro1_leo"), "Pyro 1 orbit station");
        assert_eq!(
            tidy("hurdyn_cluster_001_sand_red_{F7C6FE12-A504-4AAD-910F-CC9DD059B7E6}.socpak"),
            "hurdyn cluster 001 sand red"
        );
        assert_eq!(tidy("ab_mine_stanton2_med_008"), "ab mine stanton2 med 008");
        assert_eq!(tidy("OOC_Stanton1b_CommArray"), "Stanton1b CommArray");
    }

    #[test]
    fn passing_and_generic_ids_are_not_learned() {
        for id in [
            "PartyMemberMarker_123456789012",
            "NavPoint_Dynamic_123456789012",
            "MISSION_QT_Quantum_Beacon_123456789012",
            "UnattendedVehicleMarker_123456789012",
            "ObjectContainer_RestStop",
            "123456789012",
            "Something_Else_123456789012",
            "",
        ] {
            assert!(!learnable(id), "{id}");
        }
        for id in [
            "rs_ext_pyro3_leo",
            "levski_all-001",
            "LOC_RR_S2_L4",
            "pyro5c",
        ] {
            assert!(learnable(id), "{id}");
        }
    }

    #[test]
    fn table_has_no_duplicates() {
        for (i, (a, _, _)) in TABLE.iter().enumerate() {
            for (b, _, _) in &TABLE[i + 1..] {
                assert!(!a.eq_ignore_ascii_case(b), "{a}");
            }
        }
    }
}
