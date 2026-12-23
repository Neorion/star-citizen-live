//! Derived moments: the few things worth passing on from the stream of
//! snapshots. You left a pilot seat; the place you are changed; the tracked
//! contract changed; one minute of server health passed.
//!
//! The reader hands each one to the app's [`MomentSink`] from its own
//! thread, so they arrive while the window is minimised. Raw frames are
//! never passed on, and nothing here writes to disk itself.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{ContractInfo, Snapshot, VehicleInfo};

/// Called from the reader's thread. Keep it quick.
pub type MomentSink = Arc<dyn Fn(Moment) + Send + Sync>;

/// How much time one [`HealthMinute`] covers.
pub const HEALTH_EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub enum Moment {
    /// The player got out of a pilot seat.
    LeftShip(LeftShip),
    /// The star map names of where the player is, outermost first; empty
    /// when not known any more (menu, game closed, telemetry off).
    Place(Vec<String>),
    /// The tracked contract, or `None` when nothing is tracked.
    Contract(Option<ContractInfo>),
    /// One minute of server and network figures (only while the game's
    /// Debug Info option is on).
    Health(HealthMinute),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeftShip {
    pub vehicle: VehicleInfo,
    pub places: Vec<String>,
    pub jurisdiction: Option<String>,
    pub shard: Option<String>,
    pub landed: bool,
}

/// Averages over about a minute, from what the game showed at each look.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HealthMinute {
    pub shard: Option<String>,
    pub server_fps: Option<f32>,
    /// The lowest server frame rate the game reported in the minute.
    pub server_fps_low: Option<f32>,
    /// The highest hitch count the game reported in the minute.
    pub hitches: Option<u32>,
    pub ping_ms: Option<f32>,
    /// The worst packet loss seen in the minute.
    pub packet_loss_percent: Option<f32>,
    pub client_fps: Option<f32>,
}

#[derive(Default)]
struct Mean {
    sum: f64,
    n: u32,
}

impl Mean {
    fn add(&mut self, v: Option<f32>) {
        if let Some(v) = v.filter(|v| v.is_finite()) {
            self.sum += f64::from(v);
            self.n += 1;
        }
    }
    fn get(&self) -> Option<f32> {
        (self.n > 0).then(|| (self.sum / f64::from(self.n)) as f32)
    }
}

#[derive(Default)]
struct Minute {
    started: Option<Instant>,
    shard: Option<String>,
    server: Mean,
    low: Option<f32>,
    hitches: Option<u32>,
    ping: Mean,
    loss: Option<f32>,
    client: Mean,
}

impl Minute {
    fn finish(self) -> HealthMinute {
        HealthMinute {
            shard: self.shard,
            server_fps: self.server.get(),
            server_fps_low: self.low,
            hitches: self.hitches,
            ping_ms: self.ping.get(),
            packet_loss_percent: self.loss,
            client_fps: self.client.get(),
        }
    }
}

/// Turns snapshots into moments. Pure: time comes in from the caller.
#[derive(Default)]
pub struct MomentTracker {
    /// The last snapshot in a pilot seat, until the seat is left.
    flying: Option<LeftShip>,
    place: Vec<String>,
    contract: Option<ContractInfo>,
    minute: Minute,
}

impl MomentTracker {
    pub fn update(&mut self, s: &Snapshot, now: Instant) -> Vec<Moment> {
        let mut out = Vec::new();
        let playing = s.game_state == "In the universe";

        if playing && s.is_piloting() {
            if let Some(v) = &s.vehicle {
                self.flying = Some(LeftShip {
                    vehicle: v.clone(),
                    places: s.places.clone(),
                    jurisdiction: s.jurisdiction.clone(),
                    shard: s.shard.clone(),
                    landed: s.ship.as_ref().is_some_and(|x| x.landed),
                });
            }
        } else if !playing {
            // Back to the menu or a loading screen: not a seat exit.
            self.flying = None;
        } else if s.locomotion.is_some() && s.crew_role != Some("Pilot") {
            // The game says where the player is now, and it is not that
            // seat. A frame without that says nothing either way.
            if let Some(mut left) = self.flying.take() {
                if left.places.is_empty() {
                    left.places = s.places.clone();
                }
                out.push(Moment::LeftShip(left));
            }
        }

        let place = if playing { &s.places[..] } else { &[] };
        if self.place != place {
            self.place = place.to_vec();
            out.push(Moment::Place(self.place.clone()));
        }
        if self.contract != s.contract {
            self.contract = s.contract.clone();
            out.push(Moment::Contract(s.contract.clone()));
        }

        if playing && (s.server_fps.is_some() || s.ping_ms.is_some()) {
            // A new server starts a new minute.
            if self.minute.started.is_some() && self.minute.shard != s.shard {
                self.minute = Minute::default();
            }
            let m = &mut self.minute;
            let started = *m.started.get_or_insert(now);
            m.shard = s.shard.clone();
            m.server.add(s.server_fps);
            m.low = min(m.low, s.server_fps);
            m.hitches = m.hitches.max(s.server_hitches);
            m.ping.add(s.ping_ms);
            m.loss = max(m.loss, s.packet_loss_percent);
            m.client.add(s.client_fps);
            if now.duration_since(started) >= HEALTH_EVERY {
                out.push(Moment::Health(std::mem::take(m).finish()));
            }
        } else {
            self.minute = Minute::default();
        }
        out
    }

    /// The stream ended: what was shown is no longer known.
    pub fn reset(&mut self) -> Vec<Moment> {
        let mut out = Vec::new();
        if !self.place.is_empty() {
            out.push(Moment::Place(Vec::new()));
        }
        if self.contract.is_some() {
            out.push(Moment::Contract(None));
        }
        *self = MomentTracker::default();
        out
    }
}

fn min(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        _ => a.or(b),
    }
}

fn max(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShipPanel;

    fn piloting() -> Snapshot {
        Snapshot {
            game_state: "In the universe",
            places: vec!["Placeholder System".into(), "Placeholder Port".into()],
            locomotion: Some("Seated"),
            crew_role: Some("Pilot"),
            vehicle: Some(VehicleInfo {
                name: "Placeholder Ship".into(),
                class_name: "PLACEHOLDER_Ship".into(),
                manufacturer: String::new(),
            }),
            ship: Some(ShipPanel {
                landed: true,
                ..Default::default()
            }),
            ..Default::default()
        }
    }
    fn on_foot() -> Snapshot {
        Snapshot {
            locomotion: Some("On foot"),
            crew_role: None,
            vehicle: None,
            ship: None,
            ..piloting()
        }
    }
    fn left(m: &[Moment]) -> Option<&LeftShip> {
        m.iter().find_map(|m| match m {
            Moment::LeftShip(l) => Some(l),
            _ => None,
        })
    }

    #[test]
    fn standing_up_from_the_pilot_seat_is_told_once() {
        let mut t = MomentTracker::default();
        let now = Instant::now();
        let first = t.update(&piloting(), now);
        assert!(left(&first).is_none());
        assert!(matches!(&first[..], [Moment::Place(p)] if p.len() == 2));
        // A frame that says nothing about the player is not an exit.
        let blank = Snapshot {
            game_state: "In the universe",
            places: piloting().places,
            ..Default::default()
        };
        assert!(t.update(&blank, now).is_empty());
        let m = t.update(&on_foot(), now);
        let l = left(&m).expect("left the ship");
        assert_eq!(l.vehicle.class_name, "PLACEHOLDER_Ship");
        assert_eq!(l.places.last().unwrap(), "Placeholder Port");
        assert!(l.landed);
        assert!(t.update(&on_foot(), now).is_empty());
    }

    #[test]
    fn quitting_to_the_menu_is_not_leaving_the_ship() {
        let mut t = MomentTracker::default();
        let now = Instant::now();
        t.update(&piloting(), now);
        let menu = Snapshot {
            game_state: "Main menu",
            ..on_foot()
        };
        let m = t.update(&menu, now);
        assert_eq!(m, vec![Moment::Place(Vec::new())]);
        assert!(left(&t.update(&on_foot(), now)).is_none());
    }

    #[test]
    fn a_contract_is_told_when_it_changes_and_cleared_at_the_end() {
        let mut t = MomentTracker::default();
        let now = Instant::now();
        let mut s = on_foot();
        s.contract = Some(ContractInfo {
            title: "Placeholder haul".into(),
            ..Default::default()
        });
        assert!(t
            .update(&s, now)
            .contains(&Moment::Contract(s.contract.clone())));
        assert!(t.update(&s, now).is_empty());
        assert_eq!(
            t.reset(),
            vec![Moment::Place(Vec::new()), Moment::Contract(None)]
        );
        assert!(t.reset().is_empty());
    }

    #[test]
    fn a_minute_of_health_is_averaged_per_server() {
        let mut t = MomentTracker::default();
        let t0 = Instant::now();
        let at = |fps: f32, shard: &str| Snapshot {
            server_fps: Some(fps),
            server_hitches: Some(fps as u32),
            ping_ms: Some(100.0),
            shard: Some(shard.into()),
            ..on_foot()
        };
        // The first server's half minute is dropped, not mixed in.
        t.update(&at(5.0, "one"), t0);
        t.update(&at(30.0, "two"), t0 + Duration::from_secs(30));
        t.update(&at(20.0, "two"), t0 + Duration::from_secs(60));
        let m = t.update(&at(10.0, "two"), t0 + Duration::from_secs(90));
        let [Moment::Health(h)] = &m[..] else {
            panic!("{m:?}");
        };
        assert_eq!(h.shard.as_deref(), Some("two"));
        assert_eq!((h.server_fps, h.server_fps_low), (Some(20.0), Some(10.0)));
        assert_eq!((h.hitches, h.ping_ms), (Some(30), Some(100.0)));
        assert_eq!(h.packet_loss_percent, None);
        // Without the Debug Info option there is nothing to tell.
        let mut t = MomentTracker::default();
        t.update(&on_foot(), t0);
        assert!(t.update(&on_foot(), t0 + HEALTH_EVERY * 2).is_empty());
    }
}
