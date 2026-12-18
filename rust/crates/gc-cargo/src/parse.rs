//! The three hauling lines, read from the raw log line (the base parser
//! keeps upstream's kinds, so these come in as `mission:notification` and
//! `log:notice`; the board reads the raw text, as the ledger does).
//!
//! Patterns are the fork's (`feat/cargo-log-board` `functions/parser.js`,
//! from `feature/cargo-router` `CargoRouter.js`), marked `verified: true`
//! there against real 4.7 to 4.8.0 logs.
//!
//! Checked 2026-12-16 against Neo's own logs (650 files, builds 4.5 to
//! 4.10 and 1.0, with `examples/check_logs.rs`; the logs stay on his PC and
//! the tests here use the same shapes with placeholder ids):
//!
//! - Accept: verified, every line read.
//! - Deliver: verified, once the drop-off id may end in two numbers
//!   (`dropoff_<guid>_0_0`, build 4.6). These lines arrive when the contract
//!   is accepted and are not sent again as cargo is delivered: no parcel
//!   ever reached its full amount this way.
//! - Dropoff created: never seen in those logs. Kept for logs that have
//!   it, unverified here.
//! - Objective state ([`Objective`], added 2026-12-16): verified on builds
//!   4.6, 4.8 and 4.10. This is the only line that says a stop is done.
//!
//! The `<guid>` in a drop-off id is not unique to a mission (one was shared
//! by 23 missions), so a parcel is always keyed by mission id and drop-off
//! id together.

use regex::Regex;
use std::sync::LazyLock;

/// The all-zero mission id the game uses for notifications that belong to
/// no mission.
pub const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";

const NOTIFY_TAG: &str = "SHUDEvent_OnNotification";
const DROPOFF_TAG: &str = "CreateHaulingObjectiveHandler";
const OBJECTIVE_TAG: &str = "<ObjectiveUpserted>";

static ACCEPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"Added notification "Contract Accepted:\s*(.+?)\s*(?:<EM\d+>\[([^\]]+)\]|:\s*")[\s\S]*?MissionId:\s*\[([0-9a-fA-F-]+)\]"#,
    )
    .expect("accept pattern")
});
static DELIVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"Deliver (\d+)/(\d+) SCU of (.+?) to ([^:"]+?):.*?MissionId:\s*\[([0-9a-fA-F-]+)\],\s*ObjectiveId:\s*\[(dropoff_[0-9a-fA-F-]+(?:_\d+)+)\]"#,
    )
    .expect("deliver pattern")
});
static DROPOFF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"Dropoff created.*?locationName:\s*(.+?)\s*\[([^\]]+)\].*?objectiveId:\s*(dropoff_[0-9a-fA-F-]+(?:_\d+)*)",
    )
    .expect("dropoff pattern")
});
static OBJECTIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"mission_id ([0-9a-fA-F-]+) - objective_id ((pickup|dropoff)_[0-9a-fA-F-]+(?:_\d+)+) - state MISSION_OBJECTIVE_STATE_([A-Z_]+)",
    )
    .expect("objective pattern")
});
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"contract \[([^\]]+)\].*?objectiveId \[((pickup|dropoff)_[0-9a-fA-F-]+(?:_\d+)+)\]")
        .expect("marker pattern")
});
static POSITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"position \[x:\s*(-?[0-9.]+),\s*y:\s*(-?[0-9.]+),\s*z:\s*(-?[0-9.]+)\]")
        .expect("position pattern")
});
static DIRECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\|\s*(from|to)\s+(.+?)\s*$").expect("direction pattern"));
/// "... | Orbituary > Ruin Station": a contract from one place to another
/// (seen on Neo's log, 2026-12-18, on a "DIRECT" haul).
static ROUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\|\s*([^|>]+?)\s*>\s*([^|>]+?)\s*$").expect("route pattern"));
/// The game's emphasis tags in a title, `<EM3>` and `</EM3>`.
static MARKUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"</?EM\d+>").expect("markup pattern"));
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

/// Which end of a haul an objective is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Pickup,
    Dropoff,
}

/// The state the game gives an objective.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    InProgress,
    Completed,
    /// Any other state name; kept so a new one is not an error.
    Other,
}

/// The game's own word that a pickup or drop-off is in progress or done:
/// `ObjectiveUpserted ... mission_id <id> - objective_id dropoff_<guid>_<n> - state MISSION_OBJECTIVE_STATE_COMPLETED`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Objective {
    pub mission_id: String,
    /// `pickup_<guid>_<n>` or `dropoff_<guid>_<n>[_<m>]`, as in [`Deliver`].
    pub key: String,
    pub side: Side,
    pub state: State,
}

/// What a mission marker line (`CLocalMissionPhaseMarker::CreateMarker`)
/// says beyond the mission id and generator the base parser reads: the
/// game's contract name and one pickup or drop-off objective of it. Every
/// hauling contract gets these lines at accept, whether or not the game
/// writes its delivery lines (verified on Neo's live log, 2026-12-16: six
/// contracts, delivery lines for one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    /// e.g. `RedWind_Pyro_..._RuinToStation_Waste_CargoHauling_SingleToMulti2`.
    pub contract: String,
    pub key: String,
    pub side: Side,
    /// Where the marker is, when the line says (see [`Pos`]).
    pub pos: Option<Pos>,
}

/// A marker's `position [x:, y:, z:]`, in whole metres. The same place has
/// the same position in every session (verified on Neo's logs, 2026-12-16:
/// each named place had one position to 1 m, the closest two places were
/// 9.5 km apart), so it identifies a place. It is measured from the
/// marker's own zone (a planet, a station's surroundings), not from one
/// origin: never compute a distance between two of them. The line's
/// `zoneHostId` changes per session and is not read.
pub type Pos = [i64; 3];

/// True when two positions are the same place (within 2 m on each axis).
pub fn same_place(a: &Pos, b: &Pos) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 2)
}

fn position(raw: &str) -> Option<Pos> {
    let m = POSITION.captures(raw)?;
    let n = |i: usize| {
        m[i].parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && v.abs() < 1e15)
            .map(|v| v.round() as i64)
    };
    Some([n(1)?, n(2)?, n(3)?])
}

/// Reads the contract name, objective id and position off a marker line.
pub fn marker(raw: &str) -> Option<Marker> {
    let m = MARKER.captures(raw)?;
    Some(Marker {
        contract: m[1].to_string(),
        key: m[2].to_ascii_lowercase(),
        side: if &m[3] == "pickup" {
            Side::Pickup
        } else {
            Side::Dropoff
        },
        pos: position(raw),
    })
}

/// The cargo a contract name gives away: the word before `CargoHauling`
/// (`..._Waste_CargoHauling_...`). Inferred from the name; `None` for
/// names in another shape.
pub fn commodity_of_contract(contract: &str) -> Option<String> {
    let mut prev = None;
    for part in contract.split('_') {
        if part.eq_ignore_ascii_case("CargoHauling") {
            return prev
                .filter(|p: &&str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphabetic()))
                .map(|p| p.to_string());
        }
        prev = Some(part);
    }
    None
}

/// One hauling line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Accept(Accept),
    Deliver(Deliver),
    Dropoff(Dropoff),
    Objective(Objective),
}

/// Reads a raw log line. Cheap for every other line: three substring
/// checks.
pub fn line(raw: &str) -> Option<Line> {
    if raw.contains(OBJECTIVE_TAG) {
        return objective(raw).map(Line::Objective);
    }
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
    let title = strip_markup(m.get(1)?.as_str());
    let (mut pickup, mut dropoff) = (None, None);
    if let Some(d) = DIRECTION.captures(&title) {
        let place = d[2].trim().to_string();
        if d[1].eq_ignore_ascii_case("from") {
            pickup = Some(place);
        } else {
            dropoff = Some(place);
        }
    } else if let Some(r) = ROUTE.captures(&title) {
        pickup = Some(r[1].trim().to_string());
        dropoff = Some(r[2].trim().to_string());
    }
    Some(Accept {
        mission_id,
        title,
        reward: m.get(2).map(|r| r.as_str().trim().to_string()),
        pickup,
        dropoff,
    })
}

/// A title with the game's emphasis tags taken out and their words kept:
/// "Experienced | <EM3>DIRECT</EM3> Stellar Large Haul" becomes
/// "Experienced | DIRECT Stellar Large Haul". Runs of spaces become one.
pub fn strip_markup(title: &str) -> String {
    MARKUP
        .replace_all(title, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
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

fn objective(raw: &str) -> Option<Objective> {
    let m = OBJECTIVE.captures(raw)?;
    let mission_id = m[1].to_ascii_lowercase();
    if mission_id == ZERO_GUID {
        return None;
    }
    Some(Objective {
        mission_id,
        key: m[2].to_ascii_lowercase(),
        side: if &m[3] == "pickup" {
            Side::Pickup
        } else {
            Side::Dropoff
        },
        state: match &m[4] {
            "INPROGRESS" => State::InProgress,
            "COMPLETED" => State::Completed,
            _ => State::Other,
        },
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
///
/// Not counted: build 4.6's "Objective Complete: Deliver ..." notice. The
/// game writes it over two lines, the ids on the second, so it can never be
/// read as one line; the stop's completion comes from [`Objective`].
pub fn looks_like_cargo(raw: &str) -> bool {
    (raw.contains(NOTIFY_TAG)
        && (raw.contains("Contract Accepted:")
            || (raw.contains("SCU of ") && !raw.contains("\"Objective Complete:"))))
        || (raw.contains(DROPOFF_TAG) && raw.contains("Dropoff created"))
        || (raw.contains(OBJECTIVE_TAG)
            && (raw.contains("objective_id dropoff_") || raw.contains("objective_id pickup_")))
}

/// The game's placeholder for an objective with no text of its own; every
/// hauling objective has it (Neo's logs, 2026-12-16).
pub const NO_OBJECTIVE_TEXT: &str = "<= UNINITIALIZED =>";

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
    fn reads_an_a_to_b_title_and_takes_the_emphasis_tags_out() {
        // The shape of a "DIRECT" haul on Neo's log (2026-12-18), made-up places.
        let raw = format!("<t> [Notice] <SHUDEvent_OnNotification> Added notification \"Contract Accepted:  Experienced | <EM3>DIRECT</EM3> Stellar Large Haul | Placeholder Yard > Placeholder Station <EM4>[50/100 Rep]</EM4>: \" [16] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: []");
        let Some(Line::Accept(a)) = line(&raw) else {
            panic!("no accept")
        };
        assert_eq!(
            a.title,
            "Experienced | DIRECT Stellar Large Haul | Placeholder Yard > Placeholder Station"
        );
        assert_eq!(a.pickup.as_deref(), Some("Placeholder Yard"));
        assert_eq!(a.dropoff.as_deref(), Some("Placeholder Station"));
        assert_eq!(a.reward.as_deref(), Some("50/100 Rep"));
        // With no tier tag, and a "from" title still reads as before.
        let bare = raw.replace(" <EM4>[50/100 Rep]</EM4>", "");
        let Some(Line::Accept(a)) = line(&bare) else {
            panic!("no accept")
        };
        assert_eq!(a.pickup.as_deref(), Some("Placeholder Yard"));
        assert_eq!(a.reward, None);
        // A ">" before the last part is not a route.
        let odd = raw.replace(
            "Placeholder Yard > Placeholder Station",
            "Placeholder Yard > Placeholder Station | Extra",
        );
        let Some(Line::Accept(a)) = line(&odd) else {
            panic!("no accept")
        };
        assert_eq!((a.pickup, a.dropoff), (None, None));
        assert_eq!(strip_markup(" A  <EM1>b</EM1>c "), "A b c");
        assert_eq!(strip_markup("Plain | title"), "Plain | title");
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
    fn reads_a_delivery_whose_id_ends_in_two_numbers() {
        // Build 4.6 shape; failed before 2026-12-16 (one number only).
        let raw = format!("<2026-02-20T11:42:30.122Z> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Deliver 0/616 SCU of Medical Supplies to Baijini Point: \" [682] to queue. New queue size: 2, MissionId: [{M1}], ObjectiveId: [dropoff_{G1}_0_0] [Team_CoreGameplayFeatures][Missions][Comms]");
        let Some(Line::Deliver(d)) = line(&raw) else {
            panic!("no deliver")
        };
        assert_eq!((d.scu_have, d.scu_need), (0, 616));
        assert_eq!(d.drop_key, format!("dropoff_{G1}_0_0"));
        assert_eq!(guid_of(&d.drop_key).as_deref(), Some(G1));
    }

    fn upsert(key: &str, state: &str) -> String {
        format!("<2026-12-06T07:57:37.433Z> [Notice] <ObjectiveUpserted> Received ObjectiveUpserted push message for: mission_id {M1} - objective_id {key} - state MISSION_OBJECTIVE_STATE_{state} - created 0 - flags=ShowInLog| [Team_GameServices][Missions]")
    }

    #[test]
    fn reads_the_objective_state_line() {
        let key = format!("dropoff_{G1}_0");
        let Some(Line::Objective(o)) = line(&upsert(&key, "COMPLETED")) else {
            panic!("no objective")
        };
        assert_eq!(o.mission_id, M1);
        assert_eq!(o.key, key);
        assert_eq!((o.side, o.state), (Side::Dropoff, State::Completed));

        let two = format!("dropoff_{G1}_0_0");
        let Some(Line::Objective(o)) = line(&upsert(&two, "INPROGRESS")) else {
            panic!("no objective")
        };
        assert_eq!((o.key, o.state), (two, State::InProgress));

        let Some(Line::Objective(o)) = line(&upsert(&format!("pickup_{G1}_1"), "COMPLETED")) else {
            panic!("no objective")
        };
        assert_eq!(o.side, Side::Pickup);

        let Some(Line::Objective(o)) = line(&upsert(&key, "SOMETHING_NEW")) else {
            panic!("no objective")
        };
        assert_eq!(o.state, State::Other);

        // Objectives that are not a pickup or drop-off are not hauling lines.
        assert_eq!(line(&upsert(&format!("phase_{G1}"), "COMPLETED")), None);
        assert_eq!(line(&upsert(G1, "COMPLETED")), None);
    }

    #[test]
    fn the_two_line_objective_complete_notice_is_not_a_format_change() {
        // Build 4.6 writes this notice over two lines; neither half counts.
        let first = "<2026-02-20T11:46:41.474Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Objective Complete: Deliver 616/616 SCU of Medical Supplies to Baijini Point";
        let second = format!("<2026-02-20T11:46:41.474Z> : \" [687] to queue. New queue size: 1, MissionId: [{M1}], ObjectiveId: [dropoff_{G1}_0_0] [Team_CoreGameplayFeatures][Missions][Comms]");
        for raw in [first, second.as_str()] {
            assert_eq!(line(raw), None);
            assert!(!looks_like_cargo(raw));
        }
        // A delivery line the rule cannot read still counts.
        assert!(looks_like_cargo("<t> [Notice] <SHUDEvent_OnNotification> Added notification \"New Objective: Haul 7 SCU of Iron somewhere\" [8]"));
        assert!(looks_like_cargo(&upsert("dropoff_", "COMPLETED")));
        assert_eq!(line(&upsert("dropoff_", "COMPLETED")), None);
    }

    #[test]
    fn reads_the_contract_and_objective_off_a_marker_line() {
        let raw = format!("<2026-12-16T19:35:35.000Z> [Notice] <CLocalMissionPhaseMarker::CreateMarker> Creating objective marker: missionId [{M1}], generator name [RedWind_Hauling], contract [RedWind_Pyro_SupplyGrade_Solar_CFP_RuinToStation_Waste_CargoHauling_SingleToMulti2], contractDefinitionId[{G1}], objectiveId [dropoff_{G1}_1], markerEntityId [1], zoneHostId [2], position [x: 1.0, y: 2.0, z: 3.0] [Team_MissionFeatures][Missions]");
        let m = marker(&raw).unwrap();
        assert_eq!(m.key, format!("dropoff_{G1}_1"));
        assert_eq!(m.side, Side::Dropoff);
        assert_eq!(m.pos, Some([1, 2, 3]));
        // Whole metres; a marker with no readable position still reads.
        let far = raw.replace("x: 1.0, y: 2.0", "x: -250000.452214, y: 310000.57");
        assert_eq!(marker(&far).unwrap().pos, Some([-250000, 310001, 3]));
        assert_eq!(
            marker(&raw.replace("position [x:", "position [q:"))
                .unwrap()
                .pos,
            None
        );
        assert!(same_place(&[10, 10, 10], &[12, 8, 10]));
        assert!(!same_place(&[10, 10, 10], &[13, 10, 10]));
        assert_eq!(commodity_of_contract(&m.contract).as_deref(), Some("Waste"));
        assert_eq!(
            marker(&raw.replace("dropoff_", "pickup_")).unwrap().side,
            Side::Pickup
        );
        // Names in another shape give no cargo; lines without ids no marker.
        assert_eq!(
            commodity_of_contract("HaulCargo_SingleToMulti3_RefinedOre_Quartz_Stanton"),
            None
        );
        assert_eq!(commodity_of_contract("CargoHauling_X"), None);
        assert_eq!(marker("contract [x]"), None);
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
