//! Lines from current game builds that the JavaScript parser
//! (`functions/parser.js`) does not read.
//!
//! The rule table in `lib.rs` is a byte-for-byte port of the JS parser and
//! is checked against the golden files and by the upstream sync's
//! `golden_dump` comparison, so new readings are kept out of it. They live
//! here instead and run only on a line the port left as `log:notice`.
//! [`parse_line_current`] is what the app's engine uses; [`crate::parse_line`]
//! stays the faithful port.
//!
//! Each reading says which game builds it was checked on (see
//! `rust/PICKUP.md`, "Star Citizen 5.0 plan"); the same text is in the
//! line's `verifiedOn` field.

use std::sync::LazyLock;

use gc_model::ParsedLine;
use regex::Regex;
use serde_json::Value;

/// `<Vehicle Destroyed>`, the ship-loss line since SC 4.x (replaces
/// `<Vehicle Destruction>`, which last appeared in SC 4.3.0). It names the
/// ship, its class, the owner's and driver's player ids, a reason
/// (`Combat`, `Collision`, `SelfDestruct`, `GameRules`, `ShipItemCritical`,
/// `BoundaryViolation`, `Ejection`), the destroy level and the killer. No
/// zone, no position, no owner or driver name. `driver` is `[0]` on almost
/// every line, so "mine" means the owner id.
///
/// Verified on 4.10 only: 1,301 real lines in Neo's 4.10.0 logs (builds
/// 13165946 and later) all match. None in his 5.0 logs yet, so unverified
/// on 5.0.
const VEHICLE_DESTROYED_ON: &str = "4.10 (not yet seen on 5.0)";
static VEHICLE_DESTROYED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Vehicle '([^']+)' \[(\d+)\] class '([^']+)' \(owner player \[(\d+)\], driver \[(\d+)\]\) destroyed: reason \[([^\]]+)\] level \[(\d+)\] -> \[(\d+)\](?: flags \[\d+\])? killer '([^']*)' \[(\d+)\]",
    )
    .expect("valid pattern")
});

/// [`crate::parse_line`], then the readings in this module for a line the
/// port did not recognise.
pub fn parse_line_current(line: &str) -> Option<ParsedLine> {
    let p = crate::parse_line(line)?;
    Some(read(&p).unwrap_or(p))
}

/// The reading for a `log:notice` line, or `None` (also for every line the
/// port already recognised).
pub fn read(p: &ParsedLine) -> Option<ParsedLine> {
    if p.kind != "log:notice" {
        return None;
    }
    match p.tag.as_deref()? {
        "Vehicle Destroyed" => vehicle_destroyed(p),
        _ => None,
    }
}

fn with(p: &ParsedLine, kind: &str, on: &str, fields: &[(&str, &str)]) -> ParsedLine {
    let mut out = p.clone();
    out.kind = kind.to_string();
    out.fields.clear();
    for (k, v) in fields {
        out.fields.insert((*k).to_string(), Value::from(*v));
    }
    out.fields
        .insert("verifiedOn".into(), Value::from(on.to_string()));
    out
}

/// `vehicle:destroy` with the old rule's field names where they mean the
/// same (`vehicle`, `vehicleId`, `fromLevel`, `toLevel`, `cause`,
/// `attacker`, `attackerId`, `damageType`), plus `vehicleClass`, `ownerId`,
/// `driverId`, `reason` and `killer`. `attacker` is left out when the
/// killer is the ship itself (self-destruct) or unnamed.
fn vehicle_destroyed(p: &ParsedLine) -> Option<ParsedLine> {
    let m = VEHICLE_DESTROYED.captures(&p.rest)?;
    let g = |i: usize| m.get(i).map_or("", |x| x.as_str());
    let (vehicle, killer) = (g(1), g(9));
    let mut f = vec![
        ("vehicle", vehicle),
        ("vehicleId", g(2)),
        ("vehicleClass", g(3)),
        ("ownerId", g(4)),
        ("driverId", g(5)),
        ("reason", g(6)),
        ("cause", g(6)),
        ("damageType", g(6)),
        ("fromLevel", g(7)),
        ("toLevel", g(8)),
        ("killer", killer),
    ];
    if !killer.is_empty() && killer != vehicle && g(10) != "0" {
        f.push(("attacker", killer));
        f.push(("attackerId", g(10)));
    }
    Some(with(p, "vehicle:destroy", VEHICLE_DESTROYED_ON, &f))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shapes from real 4.10 lines; ids, ship numbers and names are placeholders.
    const COMBAT: &str = "<2026-11-13T04:22:29.395Z> [Notice] <Vehicle Destroyed> Vehicle 'RSI_Aurora_Mk2_900000000101' [900000000101] class 'RSI_Aurora_Mk2' (owner player [900000000001], driver [0]) destroyed: reason [Combat] level [0] -> [2] flags [4066] killer 'TestRaider' [900000000002] authority [0] [Team_CGP4][Vehicle]";
    const SELF: &str = "<2026-11-13T04:48:19.490Z> [Notice] <Vehicle Destroyed> Vehicle 'RSI_Hermes_900000000102' [900000000102] class 'RSI_Hermes' (owner player [900000000001], driver [0]) destroyed: reason [SelfDestruct] level [0] -> [2] flags [16482] killer 'RSI_Hermes_900000000102' [900000000102] authority [0] [Team_CGP4][Vehicle]";

    #[test]
    fn vehicle_destroyed_reads_owner_reason_and_killer() {
        let p = parse_line_current(COMBAT).unwrap();
        assert_eq!(p.kind, "vehicle:destroy");
        assert_eq!(p.str_field("vehicle"), Some("RSI_Aurora_Mk2_900000000101"));
        assert_eq!(p.str_field("vehicleClass"), Some("RSI_Aurora_Mk2"));
        assert_eq!(p.str_field("ownerId"), Some("900000000001"));
        assert_eq!(p.str_field("driverId"), Some("0"));
        assert_eq!(p.str_field("reason"), Some("Combat"));
        assert_eq!(p.str_field("toLevel"), Some("2"));
        assert_eq!(p.str_field("attacker"), Some("TestRaider"));
        assert_eq!(p.str_field("zone"), None);
        assert!(p.str_field("verifiedOn").unwrap().starts_with("4.10"));
    }

    #[test]
    fn self_destruct_names_no_attacker() {
        let p = parse_line_current(SELF).unwrap();
        assert_eq!(p.kind, "vehicle:destroy");
        assert_eq!(p.str_field("reason"), Some("SelfDestruct"));
        assert_eq!(p.str_field("attacker"), None);
    }

    #[test]
    fn the_port_itself_is_unchanged() {
        assert_eq!(crate::parse_line(COMBAT).unwrap().kind, "log:notice");
        assert!(crate::rules()
            .iter()
            .all(|r| r.tag != Some("Vehicle Destroyed")));
    }
}
