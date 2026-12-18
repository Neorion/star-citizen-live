//! The route strip (part 2 of `rust/docs/cargo-load-planner.md`): the open
//! places in visiting order, what to pick up and drop at each, and the hold
//! between stops. It needs no distances. Its order is the drop order the
//! load plan uses: the last stop's cargo goes deepest.
//!
//! The order is the player's when he dragged one (saved by place label in
//! the preference [`PREF_ORDER`]); places he has not placed follow in the
//! suggested order: places in the same area (planet or moon) together,
//! areas in the board's planet order, and a pickup before the stops that
//! drop its cargo where that can be kept.

use crate::location::Place;
use std::collections::{HashMap, HashSet};

/// Preference: the player's stop order, a list of place labels.
pub const PREF_ORDER: &str = "cargo.stopOrder";

/// One contract's cargo moved at a stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub mission_id: String,
    /// The drop-off's id (empty for a pickup).
    pub drop_key: String,
    pub contract: String,
    pub commodity: Option<String>,
    /// SCU, where known (a pickup: the open drop-offs of its contract).
    pub scu: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripStop {
    /// The place label, also the key of the saved order.
    pub label: String,
    /// The area (planet, moon or system part).
    pub body: Option<String>,
    pub pickups: Vec<Move>,
    pub drops: Vec<Move>,
    /// SCU aboard after this stop.
    pub load_after: u32,
    /// Moves aboard after this stop whose amount is not known.
    pub unknown_after: usize,
    /// Contracts dropped here before their pickup in this order.
    pub early: Vec<String>,
}

impl StripStop {
    pub fn pickup_scu(&self) -> u32 {
        self.pickups.iter().filter_map(|m| m.scu).sum()
    }
    pub fn drop_scu(&self) -> u32 {
        self.drops.iter().filter_map(|m| m.scu).sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Strip {
    pub stops: Vec<StripStop>,
    /// SCU aboard before the first stop (cargo already picked up).
    pub start_load: u32,
    pub start_unknown: usize,
    /// Some stops are in the player's own order.
    pub custom: bool,
}

impl Strip {
    /// The stop index each drop-off is dropped at: (mission, drop key).
    pub fn drop_rank(&self) -> HashMap<(String, String), usize> {
        self.stops
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                s.drops
                    .iter()
                    .map(move |d| ((d.mission_id.clone(), d.drop_key.clone()), i))
            })
            .collect()
    }

    /// The most aboard at once.
    pub fn peak(&self) -> u32 {
        self.stops
            .iter()
            .map(|s| s.load_after)
            .chain(std::iter::once(self.start_load))
            .max()
            .unwrap_or(0)
    }

    /// The order as saved: place labels.
    pub fn labels(&self) -> Vec<String> {
        self.stops.iter().map(|s| s.label.clone()).collect()
    }
}

/// Places in suggested order: one area at a time (areas in the order they
/// first appear, which is the board's planet order), and within that a
/// place whose drop-offs' pickups are all earlier comes first.
fn suggested(open: &[&Place]) -> Vec<usize> {
    let mut areas: Vec<Option<&str>> = Vec::new();
    for p in open {
        if !areas.contains(&p.body.as_deref()) {
            areas.push(p.body.as_deref());
        }
    }
    let mut base: Vec<usize> = Vec::new();
    for a in &areas {
        base.extend((0..open.len()).filter(|i| open[*i].body.as_deref() == *a));
    }
    // Where each contract is picked up (open pickups only).
    let mut pickup_at: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, p) in open.iter().enumerate() {
        for r in p.pickups.iter().filter(|r| !r.done) {
            pickup_at.entry(r.mission_id.as_str()).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    let mut taken = HashSet::new();
    while out.len() < base.len() {
        let ready = base.iter().copied().find(|i| {
            !taken.contains(i)
                && open[*i].dropoffs.iter().filter(|r| !r.done).all(|r| {
                    pickup_at
                        .get(r.mission_id.as_str())
                        .is_none_or(|at| at.iter().all(|j| taken.contains(j) || j == i))
                })
        });
        let next = ready.unwrap_or_else(|| {
            *base
                .iter()
                .find(|i| !taken.contains(*i))
                .expect("a place is left")
        });
        taken.insert(next);
        out.push(next);
    }
    out
}

/// The strip for the open places, in `order` (place labels) where given.
pub fn build(places: &[Place], order: &[String]) -> Strip {
    let open: Vec<&Place> = places.iter().filter(|p| p.open()).collect();
    let suggested = suggested(&open);
    let mut idx: Vec<usize> = order
        .iter()
        .filter_map(|l| open.iter().position(|p| &p.label == l))
        .collect();
    idx.dedup();
    let custom = !idx.is_empty();
    for i in suggested {
        if !idx.contains(&i) {
            idx.push(i);
        }
    }
    // Open drop-offs per contract, for what a pickup loads.
    let mut drops_of: HashMap<&str, Vec<Option<u32>>> = HashMap::new();
    for p in &open {
        for r in p.dropoffs.iter().filter(|r| !r.done) {
            drops_of
                .entry(r.mission_id.as_str())
                .or_default()
                .push(r.scu);
        }
    }
    let open_pickup: HashSet<&str> = open
        .iter()
        .flat_map(|p| p.pickups.iter().filter(|r| !r.done))
        .map(|r| r.mission_id.as_str())
        .collect();
    let sum = |v: &[Option<u32>]| -> (u32, usize) {
        (
            v.iter().flatten().sum(),
            v.iter().filter(|s| s.is_none()).count(),
        )
    };
    // Already aboard: open drop-offs of contracts with no open pickup.
    let (mut load, mut unknown) = (0u32, 0usize);
    for (m, v) in &drops_of {
        if !open_pickup.contains(m) {
            let (s, u) = sum(v);
            load += s;
            unknown += u;
        }
    }
    let (start_load, start_unknown) = (load, unknown);
    let mut loaded: HashSet<String> = HashSet::new();
    let mut stops = Vec::new();
    for i in idx {
        let p = open[i];
        let mut pickups = Vec::new();
        for r in p.pickups.iter().filter(|r| !r.done) {
            // A contract with pickups at several places loads at the first.
            if !loaded.insert(r.mission_id.clone()) {
                continue;
            }
            let v = drops_of
                .get(r.mission_id.as_str())
                .cloned()
                .unwrap_or_default();
            let (s, u) = sum(&v);
            load += s;
            unknown += u;
            pickups.push(Move {
                mission_id: r.mission_id.clone(),
                drop_key: String::new(),
                contract: r.contract.clone(),
                commodity: r.commodity.clone(),
                scu: (u == 0).then_some(s).or(r.scu),
            });
        }
        let mut drops = Vec::new();
        let mut early = Vec::new();
        for r in p.dropoffs.iter().filter(|r| !r.done) {
            if open_pickup.contains(r.mission_id.as_str()) && !loaded.contains(&r.mission_id) {
                early.push(r.contract.clone());
            }
            match r.scu {
                Some(s) => load = load.saturating_sub(s),
                None => unknown = unknown.saturating_sub(1),
            }
            drops.push(Move {
                mission_id: r.mission_id.clone(),
                drop_key: r.drop_key.clone(),
                contract: r.contract.clone(),
                commodity: r.commodity.clone(),
                scu: r.scu,
            });
        }
        stops.push(StripStop {
            label: p.label.clone(),
            body: p.body.clone(),
            pickups,
            drops,
            load_after: load,
            unknown_after: unknown,
            early,
        });
    }
    Strip {
        stops,
        start_load,
        start_unknown,
        custom,
    }
}

/// `order` with the stop at `from` moved to sit at `to` (indexes into the
/// strip). Returns the new order of labels.
pub fn moved(strip: &Strip, from: usize, to: usize) -> Vec<String> {
    let mut l = strip.labels();
    if from < l.len() {
        let s = l.remove(from);
        l.insert(to.min(l.len()), s);
    }
    l
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::location::{NameSource, Row};

    pub(crate) fn row(m: &str, key: &str, scu: Option<u32>, done: bool) -> Row {
        Row {
            mission_id: m.into(),
            drop_key: key.into(),
            contract: format!("Haul {m}"),
            commodity: Some("Iron".into()),
            cargo_shot: false,
            scu,
            scu_typed: 0,
            scu_shot: 0,
            scu_seen: None,
            no_amount: usize::from(scu.is_none()),
            done,
            progress: None,
            tracked: false,
            carried_over: false,
        }
    }

    pub(crate) fn place(label: &str, body: &str, pickups: Vec<Row>, dropoffs: Vec<Row>) -> Place {
        Place {
            label: label.into(),
            source: NameSource::Delivery,
            body: Some(body.into()),
            pos: None,
            pickups,
            dropoffs,
        }
    }

    fn sample() -> Vec<Place> {
        vec![
            // Listed drop-off first, to see the pickup moved before it.
            place(
                "Drop A",
                "Hurston",
                vec![],
                vec![row("m1", "d1", Some(10), false)],
            ),
            place(
                "Drop B",
                "Crusader",
                vec![],
                vec![row("m1", "d2", Some(6), false)],
            ),
            place(
                "Depot",
                "Hurston",
                vec![row("m1", "", Some(16), false)],
                vec![row("m2", "d3", Some(4), false)],
            ),
            place(
                "Done",
                "Hurston",
                vec![],
                vec![row("m3", "d4", Some(9), true)],
            ),
        ]
    }

    #[test]
    fn suggested_order_picks_up_first_groups_areas_and_tracks_the_hold() {
        let s = build(&sample(), &[]);
        assert_eq!(s.labels(), ["Depot", "Drop A", "Drop B"]);
        assert!(!s.custom);
        // m2 has no open pickup: aboard from the start.
        assert_eq!(s.start_load, 4);
        assert_eq!(s.stops[0].pickup_scu(), 16);
        assert_eq!(s.stops[0].drop_scu(), 4);
        assert_eq!(
            s.stops.iter().map(|x| x.load_after).collect::<Vec<_>>(),
            [16, 6, 0]
        );
        assert_eq!(s.peak(), 16);
        assert!(s.stops.iter().all(|x| x.early.is_empty()));
        let rank = s.drop_rank();
        assert_eq!(rank[&("m1".to_string(), "d2".to_string())], 2);
    }

    #[test]
    fn the_players_order_wins_and_a_drop_before_its_pickup_is_flagged() {
        let order = vec!["Drop A".to_string(), "Gone".to_string()];
        let s = build(&sample(), &order);
        assert!(s.custom);
        assert_eq!(s.labels(), ["Drop A", "Depot", "Drop B"]);
        assert_eq!(s.stops[0].early, ["Haul m1"]);
        let again = moved(&s, 0, 2);
        assert_eq!(again, ["Depot", "Drop B", "Drop A"]);
        assert_eq!(build(&sample(), &again).stops[2].label, "Drop A");
    }

    #[test]
    fn unknown_amounts_are_counted_not_guessed() {
        let places = vec![
            place("P", "Hurston", vec![row("m1", "", None, false)], vec![]),
            place("Q", "Hurston", vec![], vec![row("m1", "d1", None, false)]),
        ];
        let s = build(&places, &[]);
        assert_eq!(s.stops[0].unknown_after, 1);
        assert_eq!(s.stops[0].pickups[0].scu, None);
        assert_eq!(s.stops[1].unknown_after, 0);
        assert_eq!(s.peak(), 0);
    }
}
