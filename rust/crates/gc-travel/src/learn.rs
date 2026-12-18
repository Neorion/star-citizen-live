//! Pairs a quantum target selection with the next arrival of the same ship
//! into a [`Trip`]. One [`Learner`] per log file: nothing carries across
//! files (a new file is a new game launch).
//!
//! The rule (see `rust/DECISIONS.md`, 2026-12-18 travel times):
//! - A selection opens a trip for its ship; a later selection by the same
//!   ship replaces it (the last pick before the jump counts, which is the
//!   one closest to engaging the drive).
//! - The start (origin) is the readable name in the route line for the
//!   same ship and destination, written within [`ROUTE_WINDOW_MS`] of the
//!   selection, before or after it.
//! - The next arrival of that ship closes the trip. Arrivals with no open
//!   selection are ignored.
//! - Kept only when: the destination is a fixed place ([`names::learnable`]),
//!   the start is known and is not the destination's own name, and the time
//!   is from [`MIN_SECS`] to [`MAX_SECS`]. Anything longer almost surely
//!   includes time parked or away from the controls.
//!
//! The times overestimate: they include the time between picking the
//! target and engaging the drive (spool, aligning). The store keeps the
//! middle value per pair so a slow start now and then does not move it.

use crate::names;
use crate::parse::{self, QtLine};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Shortest trip kept, in seconds.
pub const MIN_SECS: f64 = 5.0;
/// Longest trip kept, in seconds (30 minutes).
pub const MAX_SECS: f64 = 1800.0;
/// How far apart a route line and its selection may be.
pub const ROUTE_WINDOW_MS: i64 = 10_000;

/// One timed quantum trip. No ship id, player or path: safe to keep on
/// the player's PC, never committed or shared.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trip {
    /// Arrival time as the log wrote it (also the trip's key).
    pub at: String,
    /// Start, as the game names it (`Checkmate`, `Stanton System`).
    pub origin: String,
    /// Destination id as the game names it (`rs_ext_pyro3_leo`).
    pub dest: String,
    /// Selection to arrival, seconds (one decimal).
    pub secs: f64,
    /// Ship model (`DRAK_Ironclad`).
    pub model: String,
}

/// Why an arrival did not become a trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dropped {
    /// Party member, nav point, mission beacon, rest stop in general.
    NotAPlace,
    /// No route line named the start.
    NoStart,
    /// Under [`MIN_SECS`] or over [`MAX_SECS`].
    Implausible,
    /// The start is the destination itself.
    SamePlace,
}

/// What one arrival gave.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Trip(Trip),
    Dropped(Dropped),
}

#[derive(Debug, Clone)]
struct Open {
    dest: String,
    t: i64,
    origin: Option<String>,
    model: String,
}

#[derive(Debug, Default)]
struct ShipState {
    open: Option<Open>,
    /// Latest route line per destination: start name and time.
    routes: HashMap<String, (String, i64)>,
}

/// Turns one file's lines into trips.
#[derive(Debug, Default)]
pub struct Learner {
    ships: HashMap<String, ShipState>,
}

impl Learner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one raw line. Returns something only for an arrival that
    /// closed an open selection.
    pub fn feed(&mut self, raw: &str) -> Option<Outcome> {
        let qt = parse::read(raw)?;
        let (t, ts) = parse::time(raw)?;
        let st = self.ships.entry(qt.ship().id.clone()).or_default();
        match qt {
            QtLine::Route { origin, dest, .. } => {
                if let Some(o) = st.open.as_mut() {
                    if o.dest == dest && o.origin.is_none() && (t - o.t).abs() <= ROUTE_WINDOW_MS {
                        o.origin = Some(origin.clone());
                    }
                }
                st.routes.insert(dest, (origin, t));
                None
            }
            QtLine::Selected { ship, dest } => {
                let origin = st
                    .routes
                    .get(&dest)
                    .filter(|(_, rt)| (t - rt).abs() <= ROUTE_WINDOW_MS)
                    .map(|(o, _)| o.clone());
                st.open = Some(Open {
                    dest,
                    t,
                    origin,
                    model: ship.model,
                });
                None
            }
            QtLine::Arrived { .. } => {
                let o = st.open.take()?;
                st.routes.clear();
                Some(judge(o, t, ts))
            }
        }
    }
}

fn judge(o: Open, t: i64, ts: &str) -> Outcome {
    if !names::learnable(&o.dest) {
        return Outcome::Dropped(Dropped::NotAPlace);
    }
    let Some(origin) = o.origin else {
        return Outcome::Dropped(Dropped::NoStart);
    };
    let secs = (t - o.t) as f64 / 1000.0;
    if !(MIN_SECS..=MAX_SECS).contains(&secs) {
        return Outcome::Dropped(Dropped::Implausible);
    }
    let dest_name = names::name(&o.dest).text;
    if origin.eq_ignore_ascii_case(&o.dest) || origin.eq_ignore_ascii_case(&dest_name) {
        return Outcome::Dropped(Dropped::SamePlace);
    }
    Outcome::Trip(Trip {
        at: ts.to_string(),
        origin,
        dest: o.dest,
        secs: (secs * 10.0).round() / 10.0,
        model: o.model,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Made-up lines in the verified shapes (placeholder ship ids).
    pub fn sel(ts: &str, ship: &str, dest: &str) -> String {
        format!("<{ts}> [Notice] <Player Selected Quantum Target - Local> [ItemNavigation][CL][1] | NOT AUTH | {ship}|CSCItemNavigation::OnPlayerSelectedQuantumTarget|Player has selected point {dest} as their destination, routing locally [Team_X][QuantumTravel]")
    }
    pub fn route(ts: &str, ship: &str, origin: &str, dest: &str) -> String {
        format!("<{ts}> [Notice] <Calculate Route> [ItemNavigation][CL][1] | NOT AUTH | {ship}|CSCItemNavigation::CalculateRoute|Projected Start Location is {origin} for route to destination {dest} [Team_X][QuantumTravel]")
    }
    pub fn arr(ts: &str, ship: &str) -> String {
        format!("<{ts}> [Notice] <Quantum Drive Arrived - Arrived at Final Destination> [ItemNavigation][CL][1] | NOT AUTH | {ship}|CSCItemNavigation::OnQuantumDriveArrived|Quantum Drive has arrived at final destination [Team_X][QuantumTravel]")
    }
    pub const SHIP: &str = "DRAK_Ironclad_1111[1111]";
    pub const OTHER: &str = "ANVL_Lightning_F8C_2222[2222]";

    fn run(lines: &[String]) -> Vec<Outcome> {
        let mut l = Learner::new();
        lines.iter().filter_map(|x| l.feed(x)).collect()
    }

    #[test]
    fn pairs_selection_route_and_arrival() {
        let out = run(&[
            sel("2030-01-01T10:00:00.000Z", SHIP, "rs_ext_pyro3_leo"),
            route(
                "2030-01-01T10:00:00.000Z",
                SHIP,
                "Checkmate",
                "rs_ext_pyro3_leo",
            ),
            arr("2030-01-01T10:02:16.400Z", SHIP),
        ]);
        assert_eq!(
            out,
            vec![Outcome::Trip(Trip {
                at: "2030-01-01T10:02:16.400Z".into(),
                origin: "Checkmate".into(),
                dest: "rs_ext_pyro3_leo".into(),
                secs: 136.4,
                model: "DRAK_Ironclad".into(),
            })]
        );
    }

    #[test]
    fn route_before_selection_counts_and_last_selection_wins() {
        let out = run(&[
            route(
                "2030-01-01T10:00:00.000Z",
                SHIP,
                "Checkmate",
                "levski_all-001",
            ),
            sel("2030-01-01T10:00:01.000Z", SHIP, "rs_ext_pyro3_leo"),
            route(
                "2030-01-01T10:00:30.000Z",
                SHIP,
                "Checkmate",
                "levski_all-001",
            ),
            sel("2030-01-01T10:00:31.000Z", SHIP, "levski_all-001"),
            arr("2030-01-01T10:01:31.000Z", SHIP),
        ]);
        let [Outcome::Trip(t)] = &out[..] else {
            panic!("{out:?}")
        };
        assert_eq!(t.dest, "levski_all-001");
        assert_eq!(t.secs, 60.0);
    }

    #[test]
    fn ships_are_kept_apart() {
        let out = run(&[
            sel("2030-01-01T10:00:00.000Z", SHIP, "pyro2"),
            route("2030-01-01T10:00:00.000Z", SHIP, "Checkmate", "pyro2"),
            arr("2030-01-01T10:00:50.000Z", OTHER),
            arr("2030-01-01T10:01:40.000Z", SHIP),
        ]);
        let [Outcome::Trip(t)] = &out[..] else {
            panic!("{out:?}")
        };
        assert_eq!(t.secs, 100.0);
    }

    #[test]
    fn drops_follow_the_rule() {
        let d = |lines: &[String]| run(lines);
        // Party member.
        assert_eq!(
            d(&[
                sel(
                    "2030-01-01T10:00:00.000Z",
                    SHIP,
                    "PartyMemberMarker_123456789012"
                ),
                route(
                    "2030-01-01T10:00:00.000Z",
                    SHIP,
                    "Checkmate",
                    "PartyMemberMarker_123456789012"
                ),
                arr("2030-01-01T10:01:00.000Z", SHIP),
            ]),
            vec![Outcome::Dropped(Dropped::NotAPlace)]
        );
        // No route line near the selection.
        assert_eq!(
            d(&[
                route("2030-01-01T09:00:00.000Z", SHIP, "Checkmate", "pyro2"),
                sel("2030-01-01T10:00:00.000Z", SHIP, "pyro2"),
                arr("2030-01-01T10:01:00.000Z", SHIP),
            ]),
            vec![Outcome::Dropped(Dropped::NoStart)]
        );
        // Too long, too short.
        for end in ["2030-01-01T10:40:00.000Z", "2030-01-01T10:00:02.000Z"] {
            assert_eq!(
                d(&[
                    sel("2030-01-01T10:00:00.000Z", SHIP, "pyro2"),
                    route("2030-01-01T10:00:00.000Z", SHIP, "Checkmate", "pyro2"),
                    arr(end, SHIP),
                ]),
                vec![Outcome::Dropped(Dropped::Implausible)]
            );
        }
        // Start is the destination.
        assert_eq!(
            d(&[
                sel("2030-01-01T10:00:00.000Z", SHIP, "levski_all-001"),
                route("2030-01-01T10:00:00.000Z", SHIP, "Levski", "levski_all-001"),
                arr("2030-01-01T10:01:00.000Z", SHIP),
            ]),
            vec![Outcome::Dropped(Dropped::SamePlace)]
        );
        // Arrival with nothing open: nothing.
        assert!(d(&[arr("2030-01-01T10:01:00.000Z", SHIP)]).is_empty());
    }

    #[test]
    fn one_arrival_closes_one_trip() {
        let out = run(&[
            sel("2030-01-01T10:00:00.000Z", SHIP, "pyro2"),
            route("2030-01-01T10:00:00.000Z", SHIP, "Checkmate", "pyro2"),
            arr("2030-01-01T10:01:00.000Z", SHIP),
            arr("2030-01-01T10:02:00.000Z", SHIP),
        ]);
        assert_eq!(out.len(), 1);
    }
}
