//! "Where you are", inferred from the live Game.log: the last place the
//! game named for you and whether you are in monitored space. Candidate
//! events for the Map tab and the planned last-ship-location item. The
//! game does not report your position in the log, so every value here is
//! labelled inferred on screen.
//!
//! Lines read (all verified present on 4.10 and 5.0, see `rust/PICKUP.md`
//! "U1 results"):
//! - `location:inventory` (`<RequestLocationInventory>`, read by
//!   `gc_parse::current`): the place whose inventory the game asked for,
//!   a station, city or outpost code. Shown through
//!   `gc_travel::names::location`.
//! - `hud:notification` "Entered Monitored Space" / "Exited Monitored
//!   Space" / "Monitored Space Restored" / "Monitored Space Down": no place
//!   name, only in or out.
//! - `quantum:select` then `quantum:arrive` for the same ship: arrived at
//!   that destination (named through `gc_travel::names::name`).
//!
//! Only the live log's new lines count (not replays or old logs), kept in
//! memory, never saved or sent anywhere. A new game launch clears it.

use gc_core::{LineObserver, ObservedBatch};
use gc_model::ParsedLine;
use std::sync::{Arc, Mutex};

/// One inferred fact and the log time it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen<T> {
    pub value: T,
    pub at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Here {
    /// Readable name of the last location inventory place.
    pub place: Option<Seen<String>>,
    /// Readable name of the last quantum arrival.
    pub arrived: Option<Seen<String>>,
    /// In monitored space (true) or out of it (false).
    pub monitored: Option<Seen<bool>>,
    /// Destination picked per ship, waiting for the arrival line.
    picked: Vec<(String, String)>,
}

impl Here {
    pub fn is_empty(&self) -> bool {
        self.place.is_none() && self.arrived.is_none() && self.monitored.is_none()
    }

    pub fn line(&mut self, l: &ParsedLine) {
        let at = l.timestamp.clone();
        match l.kind.as_str() {
            "session:start" => *self = Here::default(),
            "location:inventory" => {
                if let Some(code) = l.str_field("location") {
                    self.place = Some(Seen {
                        value: gc_travel::names::location(code).text,
                        at,
                    });
                }
            }
            "hud:notification" => {
                let t = l.str_field("text").unwrap_or("");
                let v = if t.starts_with("Entered Monitored Space")
                    || t.starts_with("Monitored Space Restored")
                {
                    Some(true)
                } else if t.starts_with("Exited Monitored Space")
                    || t.starts_with("Monitored Space Down")
                {
                    Some(false)
                } else {
                    None
                };
                if let Some(value) = v {
                    self.monitored = Some(Seen { value, at });
                }
            }
            "quantum:select" => {
                if let (Some(v), Some(d)) = (l.str_field("vehicle"), l.str_field("destination")) {
                    self.picked.retain(|(s, _)| s != v);
                    self.picked.push((v.to_string(), d.to_string()));
                    if self.picked.len() > 8 {
                        self.picked.remove(0);
                    }
                }
            }
            "quantum:arrive" => {
                let v = l.str_field("vehicle").unwrap_or("");
                if let Some(i) = self.picked.iter().position(|(s, _)| s == v) {
                    let (_, d) = self.picked.remove(i);
                    if gc_travel::names::learnable(&d) {
                        self.arrived = Some(Seen {
                            value: gc_travel::names::name(&d).text,
                            at,
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

/// Shared between the observer and the Map tab.
#[derive(Clone, Default)]
pub struct HereHandle(Arc<Mutex<Here>>);

impl HereHandle {
    pub fn get(&self) -> Here {
        self.0.lock().map(|h| h.clone()).unwrap_or_default()
    }

    pub fn observer(&self) -> HereObserver {
        HereObserver(self.clone())
    }
}

pub struct HereObserver(HereHandle);

impl LineObserver for HereObserver {
    fn name(&self) -> &str {
        "where-you-are"
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        if !b.live || b.replay {
            return;
        }
        if let Ok(mut h) = self.0 .0.lock() {
            for l in b.lines {
                h.line(l);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> ParsedLine {
        gc_parse::parse_line_current(s).unwrap()
    }

    #[test]
    fn place_monitored_space_and_arrival() {
        let mut h = Here::default();
        h.line(&p("<2026-12-19T05:00:00.000Z> [Notice] <RequestLocationInventory> Player[TestPilot] requested inventory for Location[Nyx_Levski] [Team_CoreGameplayFeatures][Inventory]"));
        assert_eq!(h.place.as_ref().unwrap().value, "Levski");
        h.line(&p("<2026-12-19T05:01:00.000Z> [Notice] <SHUDEvent_OnNotification> Added notification \"Exited Monitored Space: \" [3] to queue. New queue size: 1, MissionId: [00000000-0000-0000-0000-000000000000], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]"));
        assert!(!h.monitored.as_ref().unwrap().value);
        let ship = "ANVL_Asgard_900000000002[900000000002]";
        h.line(&p(&format!("<2026-12-19T05:02:00.000Z> [Notice] <Player Selected Quantum Target - Local> [ItemNavigation][CL][1] | NOT AUTH | {ship}|CSCItemNavigation::OnPlayerSelectedQuantumTarget|Player has selected point rs_ext_pyro2_l4 as their destination [Team_CGP4][QuantumTravel]")));
        h.line(&p(&format!("<2026-12-19T05:03:00.000Z> [Notice] <Quantum Drive Arrived - Arrived at Final Destination> [ItemNavigation][CL][1] | NOT AUTH | {ship}|CSCItemNavigation::OnQuantumDriveArrived| [Team_CGP4][QuantumTravel]")));
        assert_eq!(h.arrived.as_ref().unwrap().value, "Checkmate");
        h.line(&p(
            "<2026-12-19T06:00:00.000Z> Log started on Sat Dec 19 06:00:00 2026",
        ));
        assert!(h.is_empty());
    }
}
