//! Record ids, bit-exact with `idFor` in `functions/cumulativeHistory.js`.

use sha2::{Digest, Sha256};

/// `hex(sha256(parts.join("|")))[0..32]`. `None` parts become the empty
/// string, exactly like JS `null`/`undefined` in the original.
///
/// Inputs per record type (store.md section 2):
/// - death: `death | player | ts | bodyId`
/// - incap: `incap | player | ts | text`
/// - crimestat: `crimestat | player | ts | rating | delta`
/// - quantum: `quantum | phase | player | ts | destination | vehicle`
/// - mission: `mission | player | ts | completionType | missionId | type`
/// - session: `session | <absolute file path> | <first session:start ts> | player`
pub fn id_for(parts: &[Option<&str>]) -> String {
    let joined = parts
        .iter()
        .map(|p| p.unwrap_or(""))
        .collect::<Vec<_>>()
        .join("|");
    let digest = Sha256::digest(joined.as_bytes());
    hex::encode(digest)[..32].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_js_death_id() {
        // From rust/golden/expected/sample-missions.history.json
        let id = id_for(&[
            Some("death"),
            Some("TestPilot"),
            Some("2026-06-17T07:49:59.187Z"),
            Some("200128671231"),
        ]);
        assert_eq!(id, "e6d10701db451878756f4c9e55f7dc83");
    }
}
