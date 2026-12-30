//! A short list of what just happened, for the Cockpit's event log.
//!
//! Built from changes between snapshots and from the alerts that start. It
//! lives in memory only and holds the last [`KEPT`] entries: nothing here is
//! saved, sent or shared.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::{Alert, AlertKind, Severity, Snapshot};

/// How many entries are kept.
pub const KEPT: usize = 60;
/// The same words again this soon are one entry (a value on the line flickers).
const SAME: Duration = Duration::from_secs(10);

/// One line of the event log.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub at: Instant,
    pub text: String,
    /// `None` for good or plain news.
    pub severity: Option<Severity>,
}

/// What the last snapshot said, to compare with.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    place: Option<String>,
    armistice: bool,
    breathable: Option<bool>,
    vehicle: Option<String>,
    contract: Option<(String, u32)>,
}

impl Seen {
    fn of(s: &Snapshot) -> Seen {
        Seen {
            place: s.places.last().cloned(),
            armistice: s.armistice,
            breathable: s.vitals.as_ref().and_then(|v| v.breathable),
            vehicle: s
                .vehicle
                .as_ref()
                .map(|v| v.name.clone())
                .filter(|n| !n.is_empty()),
            contract: s
                .contract
                .as_ref()
                .map(|c| (c.title.clone(), c.objectives_completed)),
        }
    }
}

#[derive(Debug, Default)]
pub struct EventLog {
    events: VecDeque<Event>,
    seen: Option<Seen>,
}

impl EventLog {
    /// The link dropped: what comes next is not a change. The list stays.
    pub fn pause(&mut self) {
        self.seen = None;
    }

    /// The entries, newest first.
    pub fn newest_first(&self) -> Vec<Event> {
        self.events.iter().cloned().collect()
    }

    fn add(&mut self, at: Instant, severity: Option<Severity>, text: String) {
        let again = self
            .events
            .iter()
            .any(|e| e.text == text && at.duration_since(e.at) < SAME);
        if !again {
            self.events.push_front(Event { at, text, severity });
            self.events.truncate(KEPT);
        }
    }

    /// Compare with the last snapshot and take the alerts that just started.
    pub fn update(&mut self, s: &Snapshot, started: &[Alert], now: Instant) {
        if s.game_state != "In the universe" {
            self.pause();
            return;
        }
        for a in started {
            // Told below with the zone, also when that alert is switched off.
            if a.kind != AlertKind::LeftArmistice {
                self.add(now, Some(a.severity), a.text.clone());
            }
        }
        let new = Seen::of(s);
        let Some(old) = self.seen.replace(new.clone()) else {
            return;
        };
        if new.place != old.place {
            if let Some(p) = &new.place {
                self.add(now, None, format!("Arrived: {p}"));
            }
        }
        // While loading, the game names no place and no zone.
        if new.armistice != old.armistice && new.place.is_some() {
            if new.armistice {
                self.add(now, None, "Entered an armistice zone".into());
            } else {
                let notice = Some(Severity::Notice);
                self.add(now, notice, "Left the armistice zone".into());
            }
        }
        match (old.breathable, new.breathable) {
            (Some(true), Some(false)) => {
                self.add(now, Some(Severity::Warning), "No air to breathe".into())
            }
            (Some(false), Some(true)) => self.add(now, None, "Air is safe to breathe".into()),
            _ => {}
        }
        if new.vehicle != old.vehicle {
            match (&old.vehicle, &new.vehicle) {
                (_, Some(v)) => self.add(now, None, format!("Aboard {v}")),
                (Some(v), None) => self.add(now, None, format!("Left {v}")),
                _ => {}
            }
        }
        match (&old.contract, &new.contract) {
            (Some((a, was)), Some((b, done))) if a == b => {
                if done > was {
                    self.add(now, None, format!("Contract step done: {b}"));
                }
            }
            (_, Some((title, _))) => self.add(now, None, format!("Tracking: {title}")),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContractInfo, VehicleInfo, Vitals};

    fn snap(armistice: bool, air: bool) -> Snapshot {
        Snapshot {
            game_state: "In the universe",
            places: vec!["Placeholder City".into()],
            armistice,
            vitals: Some(Vitals {
                breathable: Some(air),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn texts(l: &EventLog) -> Vec<String> {
        l.newest_first().into_iter().map(|e| e.text).collect()
    }

    #[test]
    fn the_first_snapshot_is_not_news_and_changes_are() {
        let (mut l, t) = (EventLog::default(), Instant::now());
        l.update(&snap(true, true), &[], t);
        assert!(texts(&l).is_empty());
        l.update(&snap(false, false), &[], t);
        assert_eq!(texts(&l), ["No air to breathe", "Left the armistice zone"]);
        // Loading in between is not a change either.
        l.update(&Snapshot::default(), &[], t);
        l.update(&snap(true, true), &[], t + SAME);
        assert_eq!(l.newest_first().len(), 2);
    }

    #[test]
    fn ships_and_contract_steps_are_listed() {
        let (mut l, t) = (EventLog::default(), Instant::now());
        let mut s = snap(true, true);
        l.update(&s, &[], t);
        s.vehicle = Some(VehicleInfo {
            name: "Test Ship".into(),
            ..Default::default()
        });
        s.contract = Some(ContractInfo {
            title: "Test".into(),
            ..Default::default()
        });
        l.update(&s, &[], t);
        s.vehicle = None;
        s.contract.as_mut().unwrap().objectives_completed = 1;
        l.update(&s, &[], t);
        assert_eq!(
            texts(&l),
            [
                "Contract step done: Test",
                "Left Test Ship",
                "Tracking: Test",
                "Aboard Test Ship"
            ]
        );
    }

    #[test]
    fn a_flickering_value_is_one_entry_and_the_list_is_short() {
        let (mut l, t) = (EventLog::default(), Instant::now());
        for i in 0..6 {
            l.update(&snap(true, i % 2 == 0), &[], t);
        }
        assert_eq!(l.newest_first().len(), 2);
        for i in 0..200u64 {
            let alert = Alert {
                kind: AlertKind::TakingHits,
                severity: Severity::Warning,
                text: format!("Hit {i}"),
            };
            l.update(&snap(true, false), &[alert], t);
        }
        assert_eq!(l.newest_first().len(), KEPT);
    }
}
