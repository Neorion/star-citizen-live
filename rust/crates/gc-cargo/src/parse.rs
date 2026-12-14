//! The three hauling lines, read from the raw log line (the base parser
//! keeps upstream's kinds, so these come in as `mission:notification` and
//! `log:notice`; the board reads the raw text, as the ledger does).
//!
//! Patterns are the fork's (`feat/cargo-log-board` `functions/parser.js`,
//! from `feature/cargo-router` `CargoRouter.js`), marked `verified: true`
//! there against real 4.7 to 4.8.0 logs. Not re-checked against a log in
//! this repo: the tests use lines in the same shape with placeholder ids.

use regex::Regex;
use std::sync::LazyLock;

/// The all-zero mission id the game uses for notifications that belong to
/// no mission.
pub const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";

const NOTIFY_TAG: &str = "SHUDEvent_OnNotification";
const DROPOFF_TAG: &str = "CreateHaulingObjectiveHandler";

static ACCEPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"Added notification "Contract Accepted:\s*(.+?)\s*(?:<EM\d+>\[([^\]]+)\]|:\s*")[\s\S]*?MissionId:\s*\[([0-9a-fA-F-]+)\]"#,
    )
    .expect("accept pattern")
});
static DELIVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"Deliver (\d+)/(\d+) SCU of (.+?) to ([^:"]+?):.*?MissionId:\s*\[([0-9a-fA-F-]+)\],\s*ObjectiveId:\s*\[(dropoff_[0-9a-fA-F-]+_\d+)\]"#,
    )
    .expect("deliver pattern")
});
static DROPOFF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Dropoff created.*?locationName:\s*(.+?)\s*\[([^\]]+)\].*?objectiveId:\s*(dropoff_[0-9a-fA-F-]+(?:_\d+)*)",
    )
    .expect("dropoff pattern")
});
static DIRECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\|\s*(from|to)\s+(.+?)\s*$").expect("direction pattern"));
static GUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"dropoff_([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})",
    )
    .expect("guid pattern")
});

/// "Contract Accepted: <Rank> | <Type> | from/to <Place>".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accept {
    pub mission_id: String,
    pub title: String,
    /// The reputation tier text, e.g. `50/100 Rep`.
    pub reward: Option<String>,
    pub pickup: Option<String>,
    pub dropoff: Option<String>,
}

/// "New Objective: Deliver 0/7 SCU of Iron to <Place>: ".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deliver {
    pub mission_id: String,
    /// `dropoff_<guid>_<n>`: one parcel of the mission.
    pub drop_key: String,
    pub scu_have: u32,
    pub scu_need: u32,
    pub commodity: String,
    /// A station, or a bare `<System> System` until the game names one.
    pub destination: String,
}

/// "Dropoff created ... locationName: <Station> [<Token>] ... objectiveId:".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropoff {
    pub station: String,
    pub token: String,
    pub objective_id: String,
}

/// One hauling line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Accept(Accept),
    Deliver(Deliver),
    Dropoff(Dropoff),
}

/// Reads a raw log line. Cheap for every other line: two substring checks.
pub fn line(raw: &str) -> Option<Line> {
    if raw.contains(NOTIFY_TAG) {
        if raw.contains("Contract Accepted:") {
            return accept(raw).map(Line::Accept);
        }
        if raw.contains("SCU of ") {
            return deliver(raw).map(Line::Deliver);
        }
        return None;
    }
    if raw.contains(DROPOFF_TAG) {
        return dropoff(raw).map(Line::Dropoff);
    }
    None
}

fn accept(raw: &str) -> Option<Accept> {
    let m = ACCEPT.captures(raw)?;
    let mission_id = m.get(3)?.as_str().to_ascii_lowercase();
    if mission_id == ZERO_GUID {
        return None;
    }
    let title = m.get(1)?.as_str().trim().to_string();
    let (mut pickup, mut dropoff) = (None, None);
    if let Some(d) = DIRECTION.captures(&title) {
        let place = d[2].trim().to_string();
        if d[1].eq_ignore_ascii_case("from") {
            pickup = Some(place);
        } else {
            dropoff = Some(place);
        }
    }
    Some(Accept {
        mission_id,
        title,
        reward: m.get(2).map(|r| r.as_str().trim().to_string()),
        pickup,
        dropoff,
    })
}

fn deliver(raw: &str) -> Option<Deliver> {
    let m = DELIVER.captures(raw)?;
    Some(Deliver {
        scu_have: m[1].parse().ok()?,
        scu_need: m[2].parse().ok()?,
        commodity: m[3].trim().to_string(),
        destination: m[4].trim().to_string(),
        mission_id: m[5].to_ascii_lowercase(),
        drop_key: m[6].to_ascii_lowercase(),
    })
}

fn dropoff(raw: &str) -> Option<Dropoff> {
    let m = DROPOFF.captures(raw)?;
    Some(Dropoff {
        station: m[1].trim().to_string(),
        token: m[2].to_string(),
        objective_id: m[3].to_ascii_lowercase(),
    })
}

/// The drop-off id inside `dropoff_<guid>_<n>[_<m>]`, which joins a parcel
/// to the line naming its station.
pub fn guid_of(key: &str) -> Option<String> {
    GUID.captures(key).map(|m| m[1].to_ascii_lowercase())
}

/// True for a line that looks like one of the three hauling lines; when
/// [`line`] cannot read such a line, the game may have changed its format.
pub fn looks_like_cargo(raw: &str) -> bool {
    (raw.contains(NOTIFY_TAG) && (raw.contains("Contract Accepted:") || raw.contains("SCU of ")))
        || (raw.contains(DROPOFF_TAG) && raw.contains("Dropoff created"))
}

static TRACKED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Deliver (\d+)/(\d+) SCU of (.+?) to (.+?)\s*:?\s*$").expect("tracked pattern")
});

/// The game's active objective text, when it is a delivery: (have, need,
/// commodity, place). The objective line carries no mission id, so it only
/// marks a stop; it never changes progress.
pub fn tracked_delivery(text: &str) -> Option<(u32, u32, String, String)> {
    let m = TRACKED.captures(text.trim())?;
    Some((
        m[1].parse().ok()?,
        m[2].parse().ok()?,
        m[3].trim().to_string(),
        m[4].trim().to_string(),
    ))
}

/// True for a hauling contract title. Wider than the fork's `\bhaul`: it
/// also takes "Linehaul" and courier titles.
pub fn is_haul_title(title: &str) -> bool {
    let t = title.to_ascii_lowercase();
    ["haul", "cargo", "freight", "deliver", "courier"]
        .iter()
        .any(|w| t.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const M1: &str = "11111111-1111-4111-8111-111111111111";
    pub(crate) const G1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

    #[test]
    fn reads_an_accept_with_a_pickup_and_reward() {
        let raw = format!("<2026-06-28T18:17:37.836Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Junior | Stellar Small Haul | from Fallow Field <EM4>[50/100 Rep]</EM4>: \" [15] to queue. New queue size: 1, MissionId: [{M1}], ObjectiveId: []");
        let Some(Line::Accept(a)) = line(&raw) else {
            panic!("no accept")
        };
        assert_eq!(a.mission_id, M1);
        assert_eq!(a.title, "Junior | Stellar Small Haul | from Fallow Field");
        assert_eq!(a.reward.as_deref(), Some("50/100 Rep"));
        assert_eq!(a.pickup.as_deref(), Some("Fallow Field"));
        assert_eq!(a.dropoff, None);
    }

    #[test]
    fn reads_an_accept_with_a_dropoff_and_no_tier() {
        let raw = format!("<t> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Junior | Stellar Small Haul | to Ruin Station: \" [16] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: []");
        let Some(Line::Accept(a)) = line(&raw) else {
            panic!("no accept")
        };
        assert_eq!(a.dropoff.as_deref(), Some("Ruin Station"));
        assert_eq!(a.reward, None);
    }

    #[test]
    fn skips_the_zero_mission() {
        let raw = format!("<t> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  X | Haul | from Y: \" [1] to queue. MissionId: [{ZERO_GUID}], ObjectiveId: []");
        assert_eq!(line(&raw), None);
    }

    #[test]
    fn reads_a_delivery_objective() {
        let raw = format!("<2026-03-30T21:11:55.111Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 0/7 SCU of Iron to HUR-L2 Faithful Dream Station: \" [8] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: [dropoff_{G1}_0] [Team_CoreGameplayFeatures][Missions][Comms]");
        let Some(Line::Deliver(d)) = line(&raw) else {
            panic!("no deliver")
        };
        assert_eq!((d.scu_have, d.scu_need), (0, 7));
        assert_eq!(d.commodity, "Iron");
        assert_eq!(d.destination, "HUR-L2 Faithful Dream Station");
        assert_eq!(d.drop_key, format!("dropoff_{G1}_0"));
        assert_eq!(guid_of(&d.drop_key).as_deref(), Some(G1));
    }

    #[test]
    fn reads_the_dropoff_station_line() {
        let raw = format!("<2025-08-10T17:44:17.754Z> [Notice] <CreateHaulingObjectiveHandler> Dropoff created - [Cient] sourcename: X, missionId: {ZERO_GUID}, locationName: Placeholder Station [TheCollectorsAsteriod_Stanton2], locationHash: 1, objectiveId: dropoff_{G1}_0_0");
        let Some(Line::Dropoff(d)) = line(&raw) else {
            panic!("no dropoff")
        };
        assert_eq!(d.station, "Placeholder Station");
        assert_eq!(d.token, "TheCollectorsAsteriod_Stanton2");
        assert_eq!(guid_of(&d.objective_id).as_deref(), Some(G1));
    }

    #[test]
    fn other_lines_are_ignored() {
        assert_eq!(line("<t> [Notice] <SHUDEvent_OnNotification> Added notification \"Incapacitated: \" [1]"), None);
        assert_eq!(
            line("<t> [Notice] <Something> Deliver 1/2 SCU of X to Y:"),
            None
        );
    }

    #[test]
    fn haul_titles() {
        assert!(is_haul_title("Junior | Stellar Small Haul | from X"));
        assert!(is_haul_title("Senior | Interstellar Linehaul | to Y"));
        assert!(!is_haul_title("Bounty Assignment: Placeholder"));
    }
}
