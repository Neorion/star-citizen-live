//! The suggested route (port of `routeMissions` in the fork's
//! `functions/cargoRoute.js`): one stop group per pickup, its drop-offs
//! ordered by planet on a fixed circuit ([`places::BODY_ORDER`]), SCU
//! totals, and notes on what the log cannot tell.
//!
//! Inferred, not optimal: the log has no distances, so this is a sensible
//! grouping, not a shortest path.

use crate::board::{Board, Outcome};
use crate::places;

/// One drop-off leg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leg {
    pub mission_id: String,
    pub contract_type: String,
    pub reward: Option<String>,
    /// `None` while the log has not named the place yet.
    pub dropoff: Option<String>,
    pub body: Option<String>,
    pub commodity: Option<String>,
    /// SCU still to deliver; `None` for a mission with no cargo line yet.
    pub scu: Option<u32>,
    /// Accepted, but no cargo picked up yet.
    pub awaiting: bool,
    pub carried_over: bool,
}

/// One pickup and its drop-offs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hub {
    /// `None` when the log does not name the pickup.
    pub pickup: Option<String>,
    pub body: Option<String>,
    pub collect_scu: u32,
    pub missions: usize,
    /// Every mission in it is carried over from an earlier launch.
    pub carried_over: bool,
    pub legs: Vec<Leg>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub mission_id: String,
    pub outcome: Outcome,
    pub contract_type: String,
    pub dropoff: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Route {
    pub hubs: Vec<Hub>,
    pub done: Vec<Done>,
    pub notes: Vec<String>,
    pub missions: usize,
    pub dropoffs: usize,
    pub total_scu: u32,
    pub carried_over: usize,
    pub awaiting: usize,
}

impl Route {
    pub fn is_empty(&self) -> bool {
        self.hubs.is_empty() && self.done.is_empty()
    }
}

/// Builds the route. `ship_scu`: the hold size, to flag pickups that need
/// more than one load.
pub fn build(board: &Board, ship_scu: Option<u32>) -> Route {
    let mut r = Route::default();
    let mut hubs: Vec<Hub> = Vec::new();
    for m in board.missions.values() {
        if let Some(outcome) = m.outcome() {
            r.done.push(Done {
                mission_id: m.mission_id.clone(),
                outcome,
                contract_type: m.contract_type(),
                dropoff: m
                    .title_dropoff
                    .clone()
                    .or_else(|| m.parcels.values().find_map(|p| p.station.clone())),
            });
            continue;
        }
        let carried = board.carried_over(m);
        if carried {
            r.carried_over += 1;
        }
        let hub = match hubs.iter().position(|h| h.pickup == m.pickup) {
            Some(i) => &mut hubs[i],
            None => {
                hubs.push(Hub {
                    pickup: m.pickup.clone(),
                    body: m.pickup.as_deref().and_then(places::body_of_station),
                    collect_scu: 0,
                    missions: 0,
                    carried_over: true,
                    legs: Vec::new(),
                });
                hubs.last_mut().expect("just pushed")
            }
        };
        hub.missions += 1;
        hub.carried_over &= carried;
        let base = Leg {
            mission_id: m.mission_id.clone(),
            contract_type: m.contract_type(),
            reward: m.reward.clone(),
            dropoff: None,
            body: None,
            commodity: None,
            scu: None,
            awaiting: false,
            carried_over: carried,
        };
        let open: Vec<_> = m.parcels.values().filter(|p| p.remaining() > 0).collect();
        if open.is_empty() {
            r.awaiting += 1;
            let dropoff = m.title_dropoff.clone();
            hub.legs.push(Leg {
                body: dropoff.as_deref().and_then(places::body_of_station),
                dropoff,
                awaiting: true,
                ..base
            });
            continue;
        }
        for p in open {
            let dropoff = p.station.clone().or_else(|| m.title_dropoff.clone());
            let body = p
                .body
                .clone()
                .or_else(|| dropoff.as_deref().and_then(places::body_of_station));
            hub.collect_scu += p.remaining();
            hub.legs.push(Leg {
                dropoff,
                body,
                commodity: Some(p.commodity.clone()),
                scu: Some(p.remaining()),
                ..base.clone()
            });
        }
    }
    for h in &mut hubs {
        h.legs.sort_by(|a, b| {
            places::rank(a.body.as_deref())
                .cmp(&places::rank(b.body.as_deref()))
                .then_with(|| a.dropoff.cmp(&b.dropoff))
        });
    }
    hubs.sort_by(|a, b| {
        a.carried_over
            .cmp(&b.carried_over)
            .then_with(|| b.pickup.is_some().cmp(&a.pickup.is_some()))
            .then_with(|| places::rank(a.body.as_deref()).cmp(&places::rank(b.body.as_deref())))
            .then_with(|| a.pickup.cmp(&b.pickup))
    });
    r.missions = hubs.iter().map(|h| h.missions).sum();
    r.dropoffs = hubs
        .iter()
        .map(|h| h.legs.iter().filter(|l| l.dropoff.is_some()).count())
        .sum();
    r.total_scu = hubs.iter().map(|h| h.collect_scu).sum();

    if let Some(hold) = ship_scu.filter(|s| *s > 0) {
        for h in hubs.iter().filter(|h| h.collect_scu > hold) {
            let loads = h.collect_scu.div_ceil(hold);
            let at = match &h.pickup {
                Some(p) => format!("Pickup at {p}"),
                None => "This batch".to_string(),
            };
            r.notes.push(format!(
                "{at} is {} SCU, more than your {hold} SCU hold: about {loads} loads.",
                h.collect_scu
            ));
        }
    }
    if r.carried_over > 0 {
        r.notes.push(format!(
            "{} contract(s) carried over from an earlier game launch. A crash or exit logs no end line, so check your contract manager and clear them if they are gone.",
            r.carried_over
        ));
    }
    if r.awaiting > 0 {
        r.notes.push(format!(
            "{} contract(s) accepted with no cargo line yet. The cargo shows once you pick it up in game.",
            r.awaiting
        ));
    }
    let no_pickup: usize = hubs
        .iter()
        .filter(|h| h.pickup.is_none())
        .map(|h| h.missions)
        .sum();
    if no_pickup > 0 {
        r.notes.push(format!(
            "{no_pickup} \"deliver to\" contract(s) do not log their pickup; the game shows it in your contract manager."
        ));
    }
    if hubs
        .iter()
        .any(|h| h.legs.iter().any(|l| l.dropoff.is_none()))
    {
        r.notes.push(
            "Some drop-offs are not named in the log yet; they fill in as the game assigns them."
                .into(),
        );
    }
    r.hubs = hubs;
    r
}
