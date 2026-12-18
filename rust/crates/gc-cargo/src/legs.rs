//! Travel times on the route strip (the last link of
//! `rust/docs/cargo-load-planner.md`): the time between consecutive stops
//! where the player has flown that leg (learned by `gc-travel`), and a
//! suggested order that cuts the known travel time.
//!
//! **Name matching.** `gc-travel` keys a trip by the game's start name (the
//! route line's readable "Projected Start Location", e.g. `Seraphim
//! Station`) and a destination id that it names from a built-in table
//! (`LOC_RR_S1_L2` is `HUR-L2 Faithful Dream Station`). A board place label
//! matches when it equals the start name, or the destination's id or
//! readable name (with or without the part in brackets), ignoring case.
//! Nothing looser: no partial words, no guessing. A place that matches no
//! learned trip is listed as unmatched on screen.
//!
//! **Unknown legs** are never given a value. The suggestion first keeps
//! the number of legs with no time as low as it can, then the sum of the
//! known times; the screen says how many legs were not counted.

use crate::location::Place;
use crate::strip::{self, Strip};

/// A leg's time and where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct LegTime {
    pub secs: f64,
    /// "yours" (your own trips' middle value) or "estimate".
    pub source: &'static str,
    /// Your trips behind it (0 for an estimate).
    pub trips: usize,
}

/// Where travel times come from: `gc-travel` in the app, a fake in tests.
pub trait Times: Send + Sync {
    /// The time from one board place to another, if one is known.
    fn time(&self, from: &str, to: &str) -> Option<LegTime>;
    /// True when this board place matches any learned trip's start or
    /// destination.
    fn knows(&self, place: &str) -> bool;
}

impl Times for gc_travel::TravelHandle {
    fn time(&self, from: &str, to: &str) -> Option<LegTime> {
        self.estimate(from, to).map(|e| LegTime {
            secs: e.secs,
            source: e.source.label(),
            trips: e.trips,
        })
    }

    fn knows(&self, place: &str) -> bool {
        let p = place.trim();
        self.pairs().iter().any(|pair| {
            pair.origin.eq_ignore_ascii_case(p) || gc_travel::store::dest_matches(&pair.dest, p)
        })
    }
}

/// "45 s", "1 min 47 s", "1 h 3 min".
pub fn words(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// The legs of one order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Legs {
    /// Leg `i` runs from stop `i` to stop `i + 1`.
    pub times: Vec<Option<LegTime>>,
    pub known_secs: f64,
    pub unknown: usize,
    /// Stops whose place matches no learned trip, in strip order.
    pub unmatched: Vec<String>,
}

impl Legs {
    fn score(&self) -> (usize, f64) {
        (self.unknown, self.known_secs)
    }
}

/// The legs of a strip.
pub fn legs(strip: &Strip, t: &dyn Times) -> Legs {
    let mut out = Legs::default();
    for w in strip.stops.windows(2) {
        let lt = t.time(&w[0].label, &w[1].label);
        match &lt {
            Some(x) => out.known_secs += x.secs,
            None => out.unknown += 1,
        }
        out.times.push(lt);
    }
    for s in &strip.stops {
        if !t.knows(&s.label) && !out.unmatched.contains(&s.label) {
            out.unmatched.push(s.label.clone());
        }
    }
    out
}

/// What "Suggest order" found.
#[derive(Debug, Clone, PartialEq)]
pub enum Suggestion {
    /// A better order: its labels and legs, and the current order's legs.
    Better {
        order: Vec<String>,
        legs: Legs,
        now: Legs,
    },
    /// The current order is already the quickest known one.
    AlreadyBest,
    /// No leg between these places has a time yet.
    NoTimes,
    /// Every order drops cargo before its pickup or overfills the hold.
    NoValidOrder,
    /// Fewer than two stops.
    TooFew,
}

/// Most areas tried in every order (8! = 40,320 orders); more areas keep
/// their order and only the first ones move.
const MAX_AREAS: usize = 8;

/// Orders the areas (stops in one area stay together, in their suggested
/// order) to have as few legs without a time as possible, then the least
/// known travel time. An order is allowed only when every pickup comes
/// before its drop-offs and, when `hold` is above 0, the known SCU aboard
/// never goes over it. Better means fewer unknown legs, or as many and at
/// least a second less known time, than `order`.
pub fn suggest(places: &[Place], order: &[String], hold: u32, t: &dyn Times) -> Suggestion {
    let base = strip::build(places, &[]);
    if base.stops.len() < 2 {
        return Suggestion::TooFew;
    }
    let mut areas: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for s in &base.stops {
        match areas.iter_mut().find(|a| a.0 == s.body) {
            Some(a) => a.1.push(s.label.clone()),
            None => areas.push((s.body.clone(), vec![s.label.clone()])),
        }
    }
    let now_strip = strip::build(places, order);
    let now = legs(&now_strip, t);
    let ok =
        |s: &Strip| s.stops.iter().all(|x| x.early.is_empty()) && (hold == 0 || s.peak() <= hold);
    let (head, tail) = areas.split_at(areas.len().min(MAX_AREAS));
    let mut idx: Vec<usize> = (0..head.len()).collect();
    let mut best: Option<(Vec<String>, Legs)> = None;
    let mut any_time = now.times.iter().any(Option::is_some);
    loop {
        let labels: Vec<String> = idx
            .iter()
            .flat_map(|&i| head[i].1.iter().cloned())
            .chain(tail.iter().flat_map(|a| a.1.iter().cloned()))
            .collect();
        let s = strip::build(places, &labels);
        if ok(&s) {
            let l = legs(&s, t);
            any_time |= l.times.iter().any(Option::is_some);
            let better = best.as_ref().is_none_or(|(_, b)| {
                let (u, k) = l.score();
                let (bu, bk) = b.score();
                u < bu || (u == bu && k < bk)
            });
            if better {
                best = Some((labels, l));
            }
        }
        if !next_perm(&mut idx) {
            break;
        }
    }
    if !any_time {
        return Suggestion::NoTimes;
    }
    let Some((labels, l)) = best else {
        return Suggestion::NoValidOrder;
    };
    let (u, k) = l.score();
    let (nu, nk) = now.score();
    let now_ok = ok(&now_strip);
    if labels == now_strip.labels() || (now_ok && (u > nu || (u == nu && k > nk - 1.0))) {
        return Suggestion::AlreadyBest;
    }
    Suggestion::Better {
        order: labels,
        legs: l,
        now,
    }
}

/// The next order in lexical order; false after the last.
fn next_perm(v: &mut [usize]) -> bool {
    let n = v.len();
    if n < 2 {
        return false;
    }
    let Some(i) = (0..n - 1).rev().find(|&i| v[i] < v[i + 1]) else {
        return false;
    };
    let j = (i + 1..n)
        .rev()
        .find(|&j| v[j] > v[i])
        .expect("one is larger");
    v.swap(i, j);
    v[i + 1..].reverse();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strip::tests::{place, row};
    use std::collections::HashMap;

    struct Fake(HashMap<(String, String), f64>);

    impl Fake {
        fn new(legs: &[(&str, &str, f64)]) -> Self {
            Fake(
                legs.iter()
                    .map(|(a, b, s)| ((a.to_string(), b.to_string()), *s))
                    .collect(),
            )
        }
    }

    impl Times for Fake {
        fn time(&self, from: &str, to: &str) -> Option<LegTime> {
            self.0
                .get(&(from.to_string(), to.to_string()))
                .map(|s| LegTime {
                    secs: *s,
                    source: "yours",
                    trips: 3,
                })
        }
        fn knows(&self, p: &str) -> bool {
            self.0.keys().any(|(a, b)| a == p || b == p)
        }
    }

    /// Pick up at Depot (Hurston), drop at Far (Crusader) and Near (ArcCorp).
    fn places() -> Vec<Place> {
        vec![
            place(
                "Depot",
                "Hurston",
                vec![
                    row("m1", "", Some(10), false),
                    row("m2", "", Some(6), false),
                ],
                vec![],
            ),
            place(
                "Far",
                "Crusader",
                vec![],
                vec![row("m1", "d1", Some(10), false)],
            ),
            place(
                "Near",
                "ArcCorp",
                vec![],
                vec![row("m2", "d2", Some(6), false)],
            ),
        ]
    }

    #[test]
    fn words_read_like_a_clock() {
        assert_eq!(words(45.2), "45 s");
        assert_eq!(words(107.0), "1 min 47 s");
        assert_eq!(words(3780.0), "1 h 3 min");
    }

    #[test]
    fn legs_count_known_times_and_list_unmatched_places() {
        let t = Fake::new(&[("Depot", "Far", 300.0)]);
        let s = strip::build(&places(), &[]);
        assert_eq!(s.labels(), ["Depot", "Far", "Near"]);
        let l = legs(&s, &t);
        assert_eq!(l.times.len(), 2);
        assert_eq!(l.known_secs, 300.0);
        assert_eq!(l.unknown, 1);
        assert_eq!(l.unmatched, ["Near"]);
    }

    #[test]
    fn the_suggestion_cuts_known_time_and_keeps_pickups_first() {
        let t = Fake::new(&[
            ("Depot", "Far", 300.0),
            ("Far", "Near", 300.0),
            ("Depot", "Near", 60.0),
            ("Near", "Far", 60.0),
            // Quick, but drops before the pickup: never suggested.
            ("Far", "Depot", 1.0),
            ("Near", "Depot", 1.0),
        ]);
        let Suggestion::Better { order, legs, now } = suggest(&places(), &[], 0, &t) else {
            panic!("expected a better order");
        };
        assert_eq!(order, ["Depot", "Near", "Far"]);
        assert_eq!(legs.known_secs, 120.0);
        assert_eq!(now.known_secs, 600.0);
        // Taking it, it is the best already.
        assert_eq!(suggest(&places(), &order, 0, &t), Suggestion::AlreadyBest);
    }

    #[test]
    fn fewer_unknown_legs_beat_a_shorter_known_sum() {
        // Depot-Near-Far: one leg known (500 s), one unknown.
        // Depot-Far-Near: both known (700 s in all): preferred.
        let t = Fake::new(&[
            ("Depot", "Near", 500.0),
            ("Depot", "Far", 400.0),
            ("Far", "Near", 300.0),
        ]);
        let order = vec!["Depot".to_string(), "Near".to_string(), "Far".to_string()];
        let Suggestion::Better { order, legs, .. } = suggest(&places(), &order, 0, &t) else {
            panic!("expected a better order");
        };
        assert_eq!(order, ["Depot", "Far", "Near"]);
        assert_eq!(legs.unknown, 0);
    }

    #[test]
    fn no_times_and_no_room_are_said_not_guessed() {
        let none = Fake::new(&[]);
        assert_eq!(suggest(&places(), &[], 0, &none), Suggestion::NoTimes);
        let t = Fake::new(&[("Depot", "Far", 300.0)]);
        // 16 SCU aboard after the depot in every order: a 10 SCU hold fits none.
        assert_eq!(suggest(&places(), &[], 10, &t), Suggestion::NoValidOrder);
    }

    #[test]
    fn permutations_cover_every_order() {
        let mut v = vec![0, 1, 2, 3];
        let mut n = 1;
        while next_perm(&mut v) {
            n += 1;
        }
        assert_eq!(n, 24);
    }
}
