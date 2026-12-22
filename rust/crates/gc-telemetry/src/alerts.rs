//! Alerts from the game's telemetry (U3, item T2).
//!
//! The reader runs [`AlertEngine::update`] each time it rebuilds the
//! snapshot and keeps the alerts that just started for the app, which shows
//! them and plays a sound. Alerts only show or sound: nothing here presses,
//! triggers or changes anything in the game (Developer Terms, section 4).
//!
//! Each alert starts when its condition is met and ends when the condition
//! has cleared past a margin (so a value hovering at the line doesn't
//! flicker). An alert that ended can start again only after a short rest.
//! The thresholds are this app's own choices, not the game's (inferred
//! sensible values; the player can switch each alert off).

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::Snapshot;

/// How long an alert must have been over before it can sound again.
const REST: Duration = Duration::from_secs(4);

/// Every alert the app knows, in the order Settings lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AlertKind {
    IncomingMissile,
    TakingHits,
    ShieldFaceDown,
    HullCritical,
    PullUp,
    LowHydrogen,
    LowQuantumFuel,
    LowOxygen,
    LowHealth,
    CrimeStat,
    LeftArmistice,
}

/// How urgent an alert is: it picks the sound and whether the window edge
/// pulses red.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Worth knowing (left an armistice zone).
    Notice,
    /// Act soon (low fuel, taking hits).
    Warning,
    /// Act now (incoming missile, hull critical, pull up).
    Danger,
}

impl AlertKind {
    pub const ALL: [AlertKind; 11] = [
        AlertKind::IncomingMissile,
        AlertKind::TakingHits,
        AlertKind::ShieldFaceDown,
        AlertKind::HullCritical,
        AlertKind::PullUp,
        AlertKind::LowHydrogen,
        AlertKind::LowQuantumFuel,
        AlertKind::LowOxygen,
        AlertKind::LowHealth,
        AlertKind::CrimeStat,
        AlertKind::LeftArmistice,
    ];

    /// The stable id kept in settings.
    pub fn id(self) -> &'static str {
        match self {
            AlertKind::IncomingMissile => "incoming_missile",
            AlertKind::TakingHits => "taking_hits",
            AlertKind::ShieldFaceDown => "shield_face_down",
            AlertKind::HullCritical => "hull_critical",
            AlertKind::PullUp => "pull_up",
            AlertKind::LowHydrogen => "low_hydrogen",
            AlertKind::LowQuantumFuel => "low_quantum_fuel",
            AlertKind::LowOxygen => "low_oxygen",
            AlertKind::LowHealth => "low_health",
            AlertKind::CrimeStat => "crimestat",
            AlertKind::LeftArmistice => "left_armistice",
        }
    }

    pub fn from_id(id: &str) -> Option<AlertKind> {
        AlertKind::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The Settings label.
    pub fn label(self) -> &'static str {
        match self {
            AlertKind::IncomingMissile => "Incoming missile",
            AlertKind::TakingHits => "Taking hits",
            AlertKind::ShieldFaceDown => "A shield face is down (under 10 %)",
            AlertKind::HullCritical => "Hull critical (under 30 %)",
            AlertKind::PullUp => "Pull up (under 150 m and falling fast)",
            AlertKind::LowHydrogen => "Low hydrogen fuel (under 15 %)",
            AlertKind::LowQuantumFuel => "Low quantum fuel (under 15 %)",
            AlertKind::LowOxygen => "Low oxygen (under 25 %)",
            AlertKind::LowHealth => "Low health (under 30 %)",
            AlertKind::CrimeStat => "Your CrimeStat went up",
            AlertKind::LeftArmistice => "You left an armistice zone",
        }
    }

    pub fn severity(self) -> Severity {
        match self {
            AlertKind::IncomingMissile
            | AlertKind::HullCritical
            | AlertKind::PullUp
            | AlertKind::LowOxygen
            | AlertKind::LowHealth => Severity::Danger,
            AlertKind::TakingHits
            | AlertKind::ShieldFaceDown
            | AlertKind::LowHydrogen
            | AlertKind::LowQuantumFuel
            | AlertKind::CrimeStat => Severity::Warning,
            AlertKind::LeftArmistice => Severity::Notice,
        }
    }

    fn index(self) -> usize {
        AlertKind::ALL.iter().position(|k| *k == self).unwrap_or(0)
    }
}

/// One alert that just started.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub kind: AlertKind,
    pub severity: Severity,
    /// What the banner says, such as "Incoming missile" or "Front shield
    /// down".
    pub text: String,
}

/// Which alerts the player switched off. Everything else is on.
pub type AlertsOff = BTreeSet<AlertKind>;

/// Tracks which alerts are on and decides which just started.
#[derive(Debug, Default)]
pub struct AlertEngine {
    active: [bool; AlertKind::ALL.len()],
    ended_at: [Option<Instant>; AlertKind::ALL.len()],
    last_crime: Option<u32>,
    last_armistice: Option<bool>,
}

/// A condition with an entry line and a clearing line.
fn latch(active: bool, value: Option<f32>, enter_below: f32, clear_above: f32) -> bool {
    match value {
        None => false,
        Some(v) if active => v <= clear_above,
        Some(v) => v < enter_below,
    }
}

impl AlertEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget everything (the connection dropped).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The alerts on right now, most urgent first.
    pub fn active(&self) -> Vec<AlertKind> {
        let mut v: Vec<AlertKind> = AlertKind::ALL
            .into_iter()
            .filter(|k| self.active[k.index()])
            .collect();
        v.sort_by_key(|k| std::cmp::Reverse(k.severity()));
        v
    }

    /// Check the snapshot; return the alerts that just started and are not
    /// switched off.
    pub fn update(&mut self, s: &Snapshot, now: Instant, off: &AlertsOff) -> Vec<Alert> {
        let mut started = Vec::new();
        let in_game = s.game_state == "In the universe";
        let ship = s.ship.as_ref().filter(|_| in_game);
        let vitals = s.vitals.as_ref().filter(|_| in_game);

        // Steady conditions.
        let mut cond = [false; AlertKind::ALL.len()];
        let mut texts: [Option<String>; AlertKind::ALL.len()] = Default::default();
        let was = self.active;
        let on = |k: AlertKind| was[k.index()];

        if let Some(p) = ship {
            cond[AlertKind::IncomingMissile.index()] = p.light("MISL").is_warning();
            cond[AlertKind::TakingHits.index()] = p.light("HIT").is_warning();

            let n = p.shield_faces.len();
            let low_face = p
                .shield_faces
                .iter()
                .enumerate()
                .find(|(_, f)| latch(on(AlertKind::ShieldFaceDown), Some(**f), 0.10, 0.25));
            // Shields that are switched off are not "down" in a fight.
            let shields_on = p.power.is_none_or(|pw| pw[7] || pw[8]);
            if let (Some((i, _)), true) = (low_face, shields_on) {
                cond[AlertKind::ShieldFaceDown.index()] = true;
                texts[AlertKind::ShieldFaceDown.index()] =
                    Some(format!("{} shield down", crate::ShipPanel::face_name(n, i)));
            }

            cond[AlertKind::HullCritical.index()] =
                latch(on(AlertKind::HullCritical), p.health, 0.30, 0.40);

            let falling = p.vertical_speed.unwrap_or(0.0);
            let low = p.radar_altitude.unwrap_or(f32::MAX);
            cond[AlertKind::PullUp.index()] = !p.landed
                && if on(AlertKind::PullUp) {
                    falling < -10.0 && low < 300.0
                } else {
                    falling < -25.0 && low > 0.5 && low < 150.0
                };

            cond[AlertKind::LowHydrogen.index()] =
                latch(on(AlertKind::LowHydrogen), p.hydrogen_fuel, 0.15, 0.20);
            cond[AlertKind::LowQuantumFuel.index()] =
                latch(on(AlertKind::LowQuantumFuel), p.quantum_fuel, 0.15, 0.20);
        }
        if let Some(v) = vitals {
            cond[AlertKind::LowOxygen.index()] =
                latch(on(AlertKind::LowOxygen), v.oxygen, 0.25, 0.35);
            cond[AlertKind::LowHealth.index()] =
                latch(on(AlertKind::LowHealth), v.health, 0.30, 0.40);
        }

        for k in AlertKind::ALL {
            let i = k.index();
            // A switched-off alert is never on: no card, no red edge.
            cond[i] &= !off.contains(&k);
            if cond[i] && !self.active[i] {
                let rested = self.ended_at[i].is_none_or(|t| now.duration_since(t) >= REST);
                if rested {
                    started.push(Alert {
                        kind: k,
                        severity: k.severity(),
                        text: texts[i].take().unwrap_or_else(|| short(k).to_string()),
                    });
                }
            } else if !cond[i] && self.active[i] {
                self.ended_at[i] = Some(now);
            }
            self.active[i] = cond[i];
        }

        // One-shot changes.
        if in_game {
            if let Some(prev) = self.last_crime {
                if s.crime_stat > prev && !off.contains(&AlertKind::CrimeStat) {
                    started.push(Alert {
                        kind: AlertKind::CrimeStat,
                        severity: Severity::Warning,
                        text: format!("CrimeStat {}", s.crime_stat),
                    });
                }
            }
            self.last_crime = Some(s.crime_stat);
            // Only with a known place both times, so loading in doesn't count.
            if !s.places.is_empty() {
                if self.last_armistice == Some(true)
                    && !s.armistice
                    && !off.contains(&AlertKind::LeftArmistice)
                {
                    started.push(Alert {
                        kind: AlertKind::LeftArmistice,
                        severity: Severity::Notice,
                        text: "Left the armistice zone".into(),
                    });
                }
                self.last_armistice = Some(s.armistice);
            }
        }

        started.sort_by_key(|a| std::cmp::Reverse(a.severity));
        started
    }
}

fn short(k: AlertKind) -> &'static str {
    match k {
        AlertKind::IncomingMissile => "Incoming missile",
        AlertKind::TakingHits => "Taking hits",
        AlertKind::ShieldFaceDown => "Shield down",
        AlertKind::HullCritical => "Hull critical",
        AlertKind::PullUp => "Pull up",
        AlertKind::LowHydrogen => "Low hydrogen fuel",
        AlertKind::LowQuantumFuel => "Low quantum fuel",
        AlertKind::LowOxygen => "Low oxygen",
        AlertKind::LowHealth => "Low health",
        AlertKind::CrimeStat => "CrimeStat up",
        AlertKind::LeftArmistice => "Left the armistice zone",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Light, ShipPanel, Vitals};

    fn ship() -> Snapshot {
        Snapshot {
            game_state: "In the universe",
            places: vec!["Placeholder System".into()],
            ship: Some(ShipPanel {
                hydrogen_fuel: Some(0.8),
                quantum_fuel: Some(0.8),
                health: Some(1.0),
                shield_faces: vec![1.0, 1.0, 1.0, 1.0],
                radar_altitude: Some(5000.0),
                vertical_speed: Some(0.0),
                lights: Some([Light::Nominal; 10]),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn kinds(a: &[Alert]) -> Vec<AlertKind> {
        a.iter().map(|a| a.kind).collect()
    }

    #[test]
    fn a_missile_light_starts_one_alert_until_it_ends() {
        let mut e = AlertEngine::new();
        let off = AlertsOff::new();
        let t0 = Instant::now();
        assert!(e.update(&ship(), t0, &off).is_empty());
        let mut s = ship();
        s.ship.as_mut().unwrap().lights.as_mut().unwrap()[9] = Light::Major { flashing: true };
        let a = e.update(&s, t0, &off);
        assert_eq!(kinds(&a), vec![AlertKind::IncomingMissile]);
        assert_eq!(a[0].severity, Severity::Danger);
        // Still on: no second alert.
        assert!(e
            .update(&s, t0 + Duration::from_millis(250), &off)
            .is_empty());
        assert_eq!(e.active(), vec![AlertKind::IncomingMissile]);
        // Over, then back within the rest time: quiet.
        e.update(&ship(), t0 + Duration::from_secs(1), &off);
        assert!(e.update(&s, t0 + Duration::from_secs(2), &off).is_empty());
        // Over and back after the rest: sounds again.
        e.update(&ship(), t0 + Duration::from_secs(3), &off);
        let a = e.update(&s, t0 + Duration::from_secs(8), &off);
        assert_eq!(kinds(&a), vec![AlertKind::IncomingMissile]);
    }

    #[test]
    fn switched_off_alerts_stay_quiet() {
        let mut e = AlertEngine::new();
        let off: AlertsOff = [AlertKind::IncomingMissile].into_iter().collect();
        let mut s = ship();
        s.ship.as_mut().unwrap().lights.as_mut().unwrap()[9] = Light::Minor { flashing: false };
        let t = Instant::now();
        assert!(e.update(&s, t, &off).is_empty());
        assert!(e.active().is_empty(), "off means no card and no red edge");
        // Turned back on while the light still shows: it starts now.
        let t2 = t + Duration::from_secs(5);
        assert_eq!(
            kinds(&e.update(&s, t2, &AlertsOff::new())),
            vec![AlertKind::IncomingMissile]
        );
    }

    #[test]
    fn fuel_uses_a_margin_so_it_does_not_flicker() {
        let mut e = AlertEngine::new();
        let off = AlertsOff::new();
        let t = Instant::now();
        let mut s = ship();
        s.ship.as_mut().unwrap().hydrogen_fuel = Some(0.14);
        assert_eq!(kinds(&e.update(&s, t, &off)), vec![AlertKind::LowHydrogen]);
        // 16 %: above the entry line but under the clearing line: still on.
        s.ship.as_mut().unwrap().hydrogen_fuel = Some(0.16);
        e.update(&s, t, &off);
        assert!(e.active().contains(&AlertKind::LowHydrogen));
        s.ship.as_mut().unwrap().hydrogen_fuel = Some(0.5);
        e.update(&s, t, &off);
        assert!(e.active().is_empty());
    }

    #[test]
    fn names_the_shield_face_that_is_down() {
        let mut e = AlertEngine::new();
        let mut s = ship();
        s.ship.as_mut().unwrap().shield_faces = vec![1.0, 1.0, 0.05, 1.0];
        let a = e.update(&s, Instant::now(), &AlertsOff::new());
        assert_eq!(a[0].text, "Left shield down");
    }

    #[test]
    fn switched_off_shields_are_not_down() {
        let mut e = AlertEngine::new();
        let mut s = ship();
        let p = s.ship.as_mut().unwrap();
        p.shield_faces = vec![0.0, 0.0];
        p.power = Some([true, true, true, true, true, true, true, false, false]);
        assert!(e.update(&s, Instant::now(), &AlertsOff::new()).is_empty());
    }

    #[test]
    fn pull_up_needs_low_and_falling_fast() {
        let mut e = AlertEngine::new();
        let off = AlertsOff::new();
        let mut s = ship();
        let p = s.ship.as_mut().unwrap();
        p.radar_altitude = Some(100.0);
        p.vertical_speed = Some(-5.0);
        assert!(e.update(&s, Instant::now(), &off).is_empty());
        s.ship.as_mut().unwrap().vertical_speed = Some(-40.0);
        assert_eq!(
            kinds(&e.update(&s, Instant::now(), &off)),
            vec![AlertKind::PullUp]
        );
        // Landed ships never get it.
        let mut e = AlertEngine::new();
        s.ship.as_mut().unwrap().landed = true;
        assert!(e.update(&s, Instant::now(), &off).is_empty());
    }

    #[test]
    fn crimestat_and_armistice_changes_are_one_shot() {
        let mut e = AlertEngine::new();
        let off = AlertsOff::new();
        let t = Instant::now();
        let mut s = ship();
        s.armistice = true;
        // The first frame only sets the baseline.
        assert!(e.update(&s, t, &off).is_empty());
        s.armistice = false;
        s.crime_stat = 1;
        let a = e.update(&s, t, &off);
        assert_eq!(
            kinds(&a),
            vec![AlertKind::CrimeStat, AlertKind::LeftArmistice]
        );
        assert_eq!(a[0].text, "CrimeStat 1");
        assert!(e.update(&s, t, &off).is_empty());
    }

    #[test]
    fn vitals_alerts_work_on_foot_and_nothing_fires_in_menus() {
        let mut e = AlertEngine::new();
        let s = Snapshot {
            game_state: "In the universe",
            vitals: Some(Vitals {
                oxygen: Some(0.1),
                health: Some(0.9),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            kinds(&e.update(&s, Instant::now(), &AlertsOff::new())),
            vec![AlertKind::LowOxygen]
        );
        let mut e = AlertEngine::new();
        let mut menu = s.clone();
        menu.game_state = "Main menu";
        assert!(e
            .update(&menu, Instant::now(), &AlertsOff::new())
            .is_empty());
    }

    #[test]
    fn ids_round_trip() {
        for k in AlertKind::ALL {
            assert_eq!(AlertKind::from_id(k.id()), Some(k));
        }
    }
}
