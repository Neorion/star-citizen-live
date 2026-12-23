//! The suggested route (port of `routeMissions` in the fork's
//! `functions/cargoRoute.js`): one stop group per pickup, its drop-offs
//! ordered by planet on a fixed circuit ([`places::BODY_ORDER`]), SCU
//! totals, and notes on what the log cannot tell.
//!
//! Inferred, not optimal: the log has no distances, so this is a sensible
//! grouping, not a shortest path.

use crate::board::{self, not_log_note, AmountFrom, Board, Outcome};
use crate::known::PlaceBook;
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
    /// The parcel's objective id (empty for an awaiting leg).
    pub drop_key: String,
    /// Known only from a marker line: no title or cargo in the log yet.
    pub details_unknown: bool,
    /// `scu` is not from the log: typed in, or read from a screenshot.
    pub typed: bool,
    /// `scu` was read from a screenshot.
    pub shot: bool,
}

/// One pickup and its drop-offs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hub {
    /// `None` when the log does not name the pickup.
    pub pickup: Option<String>,
    /// Every contract here has `pickup` from a contract screenshot only.
    pub pickup_shot: bool,
    /// Pickup places a contract screenshot listed, for contracts with
    /// several (`pickup` is then `None`).
    pub shot_pickups: Vec<String>,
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
    /// The part of `total_scu` not from the log.
    pub typed_scu: u32,
    /// The part of `typed_scu` read from screenshots.
    pub shot_scu: u32,
    pub carried_over: usize,
    pub awaiting: usize,
    /// Contracts known only from a marker line.
    pub details_unknown: usize,
}

impl Route {
    pub fn is_empty(&self) -> bool {
        self.hubs.is_empty() && self.done.is_empty()
    }
}

/// Builds the route. `ship_scu`: the hold size, to flag pickups that need
/// more than one load.
pub fn build(board: &Board, ship_scu: Option<u32>) -> Route {
    build_named(board, ship_scu, None)
}

/// [`build`], naming drop-offs the log does not name from the places
/// learned on this PC, or by their "Unnamed stop" label.
pub fn build_named(board: &Board, ship_scu: Option<u32>, book: Option<&PlaceBook>) -> Route {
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
        let same = |h: &Hub| h.pickup == m.pickup && h.shot_pickups == m.shot_pickups;
        let hub = match hubs.iter().position(same) {
            Some(i) => &mut hubs[i],
            None => {
                hubs.push(Hub {
                    pickup: m.pickup.clone(),
                    pickup_shot: true,
                    shot_pickups: m.shot_pickups.clone(),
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
        // The log confirms the name once any contract here has it.
        hub.pickup_shot &= m.pickup_shot;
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
            drop_key: String::new(),
            details_unknown: !m.details_known(),
            typed: false,
            shot: false,
        };
        if !m.details_known() {
            r.details_unknown += 1;
        }
        let open: Vec<_> = m.parcels.values().filter(|p| p.to_move() > 0).collect();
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
            let learned = || Some(book?.name(p.pos.as_ref()?)?.0.to_string());
            let label = || book?.label(p.pos.as_ref()?);
            let dropoff = p
                .station
                .clone()
                .or_else(learned)
                .or_else(|| m.title_dropoff.clone())
                .or_else(label);
            let body = p
                .body
                .clone()
                .or_else(|| dropoff.as_deref().and_then(places::body_of_station));
            let typed = p.scu_need == 0;
            hub.collect_scu += p.to_move();
            let shot = typed && p.scu_shot;
            if typed {
                r.typed_scu += p.to_move();
            }
            if shot {
                r.shot_scu += p.to_move();
            }
            hub.legs.push(Leg {
                dropoff,
                body,
                drop_key: p.drop_key.clone(),
                commodity: Some(p.commodity.clone())
                    .filter(|c| !c.is_empty())
                    .or_else(|| m.commodity.clone()),
                scu: Some(p.to_move()),
                typed,
                shot,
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
    if r.details_unknown > 0 {
        r.notes.push(format!(
            "{} active hauling contract(s) found from mission markers, but their accept line is not in this log (the app started mid-run, or the log was replaced). Details fill in from the next cargo line.",
            r.details_unknown
        ));
    }
    let d = board.diagnostics;
    if d.unreadable > 0 {
        r.notes.push(format!(
            "{} cargo line(s) could not be read this launch; a game update may have changed them. Check the contract manager in game, and use Mark delivered or Mark done if a card is stuck.",
            d.unreadable
        ));
    }
    if d.backwards > 0 {
        r.notes.push(format!(
            "{} older progress line(s) arrived after newer ones and were ignored.",
            d.backwards
        ));
    }
    let awaiting_known = r.awaiting.saturating_sub(r.details_unknown);
    if awaiting_known > 0 {
        r.notes.push(format!(
            "{} contract(s) have no amounts or drop-off places in the log: the game writes those for some contracts only. Their cards show the cargo and the number of stops; the places are in your contract manager.",
            awaiting_known
        ));
    }
    let no_pickup: usize = hubs
        .iter()
        .filter(|h| h.pickup.is_none() && h.shot_pickups.is_empty())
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

/// Where a contract is, from the log alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Accepted, no pickup completed yet.
    Accepted,
    /// A pickup objective completed, nothing delivered yet.
    Carrying,
    /// Some cargo delivered.
    PartlyDelivered,
    /// Ended in the log, or every parcel delivered.
    Done,
}

impl Stage {
    pub const ALL: [Stage; 4] = [
        Stage::Accepted,
        Stage::Carrying,
        Stage::PartlyDelivered,
        Stage::Done,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Accepted => "Accepted",
            Stage::Carrying => "Carrying",
            Stage::PartlyDelivered => "Partly delivered",
            Stage::Done => "Done",
        }
    }
}

/// One contract on the Plan board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub mission_id: String,
    pub stage: Stage,
    pub contract_type: String,
    pub reward: Option<String>,
    pub pickup: Option<String>,
    /// `pickup` was read from a contract screenshot.
    pub pickup_shot: bool,
    /// Pickup places a contract screenshot listed, when it listed several.
    pub shot_pickups: Vec<String>,
    /// Distinct pickup places by marker position (0 when the log has no
    /// pickup marker).
    pub pickup_places: usize,
    /// Drop-off places, in planet order, without repeats.
    pub dropoffs: Vec<String>,
    pub scu_done: u32,
    pub scu_total: u32,
    /// The cargo, from a delivery line or (inferred) the contract name.
    pub commodity: Option<String>,
    /// `commodity` was read from a contract screenshot.
    pub cargo_shot: bool,
    /// Stops delivered, and stops known (0 when the log lists none).
    pub stops_done: usize,
    pub stops_total: usize,
    /// Pickup objectives completed, and seen.
    pub pickups_done: usize,
    pub pickups_total: usize,
    pub outcome: Option<Outcome>,
    pub carried_over: bool,
    /// The outcome or a delivery was set by hand.
    pub set_by_you: bool,
    /// Marked done or abandoned by hand (and not ended by the log).
    pub hand_mark: bool,
    /// The log ended it (hand marks then no longer apply).
    pub ended_in_log: bool,
    /// False when known only from a marker line.
    pub details_known: bool,
    /// Minutes (log time) since the last line naming it, against the
    /// newest line the board read.
    pub quiet_minutes: Option<i64>,
    /// Open parcels: (mission id, drop key), for Mark delivered.
    pub open_parcels: Vec<(String, String)>,
    /// Every stop, in drop-off id order.
    pub stops: Vec<CardStop>,
    /// SCU typed in by the player for stops the log gives no amount for.
    pub scu_typed: u32,
    /// Stops read from a screenshot that are not matched to a stop yet:
    /// "93 SCU Waste to Megumi Refueling".
    pub loose: Vec<String>,
}

/// One drop-off stop of a contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardStop {
    pub drop_key: String,
    /// The station, when the log named it.
    pub station: Option<String>,
    /// The amount and whether the log or the player gave it.
    pub amount: Option<(u32, AmountFrom)>,
    pub done: bool,
    /// The amount a screenshot showed, when it differs from the one the
    /// player typed in (which is kept).
    pub seen: Option<u32>,
}

impl Card {
    /// Open and silent long enough to be worth checking in game.
    pub fn check_in_game(&self) -> bool {
        self.outcome.is_none()
            && self
                .quiet_minutes
                .is_some_and(|q| q >= crate::QUIET_CARD_MINUTES)
    }
}

/// Every contract as a card, by stage, then planet of first drop-off.
pub fn cards(board: &Board) -> Vec<Card> {
    let mut out: Vec<Card> = board
        .missions
        .values()
        .map(|m| {
            let outcome = m.outcome();
            let done: u32 = m.parcels.values().map(|p| p.scu_have.min(p.scu_need)).sum();
            let total: u32 = m.parcels.values().map(|p| p.scu_need).sum();
            let stops_done = m.parcels.values().filter(|p| p.done()).count();
            let (pickups_done, pickups_total) = m.pickups_done();
            // Delivery lines come at accept, so they say nothing about
            // what is on board: only a completed pickup means carrying.
            let stage = if outcome.is_some() {
                Stage::Done
            } else if done > 0 || stops_done > 0 {
                Stage::PartlyDelivered
            } else if pickups_done > 0 {
                Stage::Carrying
            } else {
                Stage::Accepted
            };
            let cargo = m.parcels.values().find(|p| !p.commodity.is_empty());
            let cargo_shot = cargo.is_some_and(|p| p.cargo_shot);
            let commodity = cargo
                .map(|p| p.commodity.clone())
                .or_else(|| m.commodity.clone());
            let mut drops: Vec<(usize, String)> = m
                .parcels
                .values()
                .filter_map(|p| {
                    let name = p.station.clone()?;
                    let body = p.body.clone().or_else(|| places::body_of_station(&name));
                    Some((places::rank(body.as_deref()), name))
                })
                .collect();
            if drops.is_empty() {
                if let Some(t) = &m.title_dropoff {
                    drops.push((
                        places::rank(places::body_of_station(t).as_deref()),
                        t.clone(),
                    ));
                }
            }
            drops.sort();
            drops.dedup_by(|a, b| a.1 == b.1);
            Card {
                mission_id: m.mission_id.clone(),
                stage,
                contract_type: m.contract_type(),
                reward: m.reward.clone(),
                pickup: m.pickup.clone(),
                pickup_shot: m.pickup_shot,
                shot_pickups: m.shot_pickups.clone(),
                pickup_places: m.pickup_spots().len(),
                dropoffs: drops.into_iter().map(|d| d.1).collect(),
                scu_done: done,
                scu_total: total,
                commodity,
                cargo_shot,
                stops_done,
                stops_total: m.parcels.len(),
                pickups_done,
                pickups_total,
                outcome,
                carried_over: board.carried_over(m),
                set_by_you: m.set_by_hand(),
                hand_mark: m.ended.is_none() && m.manual.is_some(),
                ended_in_log: m.ended.is_some(),
                details_known: m.details_known(),
                quiet_minutes: board::minutes_between(
                    m.last_seen.as_deref(),
                    board.latest.as_deref(),
                ),
                open_parcels: m
                    .parcels
                    .values()
                    .filter(|p| p.remaining() > 0)
                    .map(|p| (m.mission_id.clone(), p.drop_key.clone()))
                    .collect(),
                stops: m
                    .parcels
                    .values()
                    .map(|p| CardStop {
                        drop_key: p.drop_key.clone(),
                        station: p.station.clone(),
                        amount: p.amount(),
                        done: p.done(),
                        seen: p.shot_differs(),
                    })
                    .collect(),
                loose: m
                    .shot_loose
                    .iter()
                    .map(|s| format!("{} SCU {} to {}", s.scu, s.commodity, s.place))
                    .collect(),
                scu_typed: m
                    .parcels
                    .values()
                    .filter_map(|p| p.amount())
                    .filter(|a| a.1 != AmountFrom::Log)
                    .map(|a| a.0)
                    .sum(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        a.stage
            .cmp(&b.stage)
            .then(a.carried_over.cmp(&b.carried_over))
            .then_with(|| a.dropoffs.first().cmp(&b.dropoffs.first()))
    });
    out
}

/// What to do at a stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopKind {
    Pickup,
    Dropoff,
}

/// One place to fly to, in route order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub kind: StopKind,
    pub place: String,
    pub body: Option<String>,
    /// "7 SCU Iron", or the contract type when the SCU is not known yet.
    pub items: Vec<String>,
    /// SCU to load or unload here, where known.
    pub scu: u32,
    /// The game's tracked objective names this place.
    pub tracked: bool,
    /// Parcels to unload here: (mission id, drop key).
    pub parcels: Vec<(String, String)>,
    /// The place name was read from a contract screenshot.
    pub shot: bool,
}

/// Where the player is, from a live source: the game's telemetry, when the
/// player turned it on (gc-app fills it). Place names only, no coordinates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Position {
    /// Place names, widest first, e.g. Stanton, Crusader, Seraphim Station.
    pub places: Vec<String>,
    /// Where it came from, shown to the player, e.g. "game telemetry".
    pub source: String,
}

impl Position {
    /// True when this position is at `place` (case-insensitive, either name
    /// containing the other, so "Seraphim Station" matches "Seraphim").
    ///
    /// A system or planet only matches a stop of that very name: being in
    /// Pyro is not being at "Endgame at the L3 Lagrange of Pyro VI".
    pub fn at(&self, place: &str) -> bool {
        let full = place.trim().to_lowercase();
        // The stop's own name, without where it lies.
        let p = [" at the ", " above ", " on "]
            .iter()
            .filter_map(|w| full.find(w))
            .min()
            .map_or(full.as_str(), |i| full[..i].trim_end());
        if p.is_empty() {
            return false;
        }
        self.places.iter().enumerate().any(|(i, x)| {
            let x = x.trim().to_lowercase();
            if x.is_empty() {
                return false;
            }
            x == p
                || x == full
                || (i > 0 && !places::is_wide(&x) && (x.contains(p) || p.contains(&x)))
        })
    }
}

/// The stops still to fly, in route order: each pickup with cargo not yet
/// loaded, then its drop-offs (one stop per place). Unnamed places are left
/// out (the route view shows them).
pub fn stops(r: &Route) -> Vec<Stop> {
    stops_tracked(r, None)
}

/// [`stops`], marking the stop the game's tracked objective names.
pub fn stops_tracked(r: &Route, tracked: Option<&str>) -> Vec<Stop> {
    let mut out: Vec<Stop> = Vec::new();
    for h in r.hubs.iter().filter(|h| !h.carried_over) {
        let waiting: Vec<&Leg> = h.legs.iter().filter(|l| l.awaiting).collect();
        // One pickup, or each place a screenshot listed.
        let pickups: Vec<(String, bool)> = match &h.pickup {
            Some(p) => vec![(p.clone(), h.pickup_shot)],
            None => h.shot_pickups.iter().map(|p| (p.clone(), true)).collect(),
        };
        if !waiting.is_empty() {
            for (p, shot) in pickups {
                out.push(Stop {
                    kind: StopKind::Pickup,
                    body: places::body_of_station(&p),
                    place: p,
                    items: waiting.iter().map(|l| l.contract_type.clone()).collect(),
                    scu: 0,
                    tracked: false,
                    parcels: Vec::new(),
                    shot,
                });
            }
        }
        for l in &h.legs {
            let Some(place) = &l.dropoff else { continue };
            let item = match (l.scu, &l.commodity) {
                (Some(s), Some(c)) if l.typed => {
                    format!("{s} SCU {c} ({})", not_log_note(1, u32::from(l.shot)))
                }
                (Some(s), Some(c)) => format!("{s} SCU {c}"),
                _ => format!("{} (cargo not loaded yet)", l.contract_type),
            };
            let parcel =
                (!l.drop_key.is_empty()).then(|| (l.mission_id.clone(), l.drop_key.clone()));
            match out
                .iter_mut()
                .find(|s| s.kind == StopKind::Dropoff && &s.place == place)
            {
                Some(s) => {
                    s.items.push(item);
                    s.scu += l.scu.unwrap_or(0);
                    s.parcels.extend(parcel);
                }
                None => out.push(Stop {
                    kind: StopKind::Dropoff,
                    place: place.clone(),
                    body: l.body.clone(),
                    items: vec![item],
                    scu: l.scu.unwrap_or(0),
                    tracked: false,
                    parcels: parcel.into_iter().collect(),
                    shot: false,
                }),
            }
        }
    }
    if let Some(t) = tracked.map(str::to_lowercase).filter(|t| !t.is_empty()) {
        for s in out.iter_mut().filter(|s| s.kind == StopKind::Dropoff) {
            let p = s.place.to_lowercase();
            s.tracked = p == t || p.contains(&t) || t.contains(&p);
        }
    }
    out
}

/// The stop to show as "next": the one the player is at, if a position is
/// known and matches, else the one the game's tracked objective names (the
/// player chose it in game), else the first.
pub fn next_stop(stops: &[Stop], at: Option<&Position>) -> Option<usize> {
    if stops.is_empty() {
        return None;
    }
    at.and_then(|p| stops.iter().position(|s| p.at(&s.place)))
        .or_else(|| stops.iter().position(|s| s.tracked))
        .or(Some(0))
}

/// SCU picked up and not yet delivered (inferred: the log's cargo line
/// appears once cargo is picked up).
pub fn carrying_scu(r: &Route) -> u32 {
    r.hubs
        .iter()
        .flat_map(|h| &h.legs)
        .filter(|l| !l.awaiting)
        .filter_map(|l| l.scu)
        .sum()
}
