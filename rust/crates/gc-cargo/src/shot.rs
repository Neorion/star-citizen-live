//! Contract details from a screenshot of the game's contract screen
//! (cargo planner Phase 3, first slice; Neo's yes of 2026-12-17).
//!
//! The game writes amounts and place names to its log only for some
//! contracts; the contract screen always shows them. This module takes the
//! text lines a text reader found on a screenshot ([`crate::reader`]) and:
//!
//! - [`read`] picks out an accepted contract's screen and its stops;
//! - [`merge`] folds screenshots of the same contract into one;
//! - [`find`] matches it to a contract already on the board;
//! - [`fill`] writes the amounts and place names in, marked "from
//!   screenshot".
//!
//! A screenshot never adds a contract (Neo, 2026-12-17): the log decides
//! which contracts exist, so a contract cannot be duplicated from
//! screenshots. An amount from the log always wins over a screenshot's.
//! A stop that cannot be told apart yet is kept with the contract
//! ([`Mission::shot_loose`]) and placed by [`settle`] once it can.

use crate::board::{log_ms, Board, Mission, Parcel};
use crate::known::{is_placeholder, NameFrom, PlaceBook};
use crate::places;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// One "Deliver 0/95 SCU of Waste to Endgame ..." objective on the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShotStop {
    pub scu: u32,
    pub commodity: String,
    pub place: String,
}

/// One accepted contract as a screenshot shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    /// "Collect Waste from Ruin Station".
    pub pickup: Option<String>,
    pub stops: Vec<ShotStop>,
    /// When the newest screenshot of it was taken (ms since 1970, UTC).
    pub taken_ms: Option<f64>,
    /// Screenshots folded into this one.
    pub files: usize,
    /// Those screenshots' keys in the already-read list
    /// ([`crate::reader::Seen`]).
    pub sources: Vec<String>,
}

/// What a screenshot's text turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// Not the contract screen.
    Other,
    /// The contract screen, but of an offer (no Abandon button).
    Offer,
    /// An accepted contract whose objectives could not all be read.
    Unclear,
    Contract(Shot),
}

static DELIVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Deliver\s+(\S+?)\s*/\s*(\S+)\s+SCU\s+of\s+(.+?)\s+to\s+(.*)$").unwrap()
});
static COLLECT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Collect\s+.+?\s+from\s+(.+?)\.?\s*$").unwrap());
static LAGRANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bL([IlS])\b").unwrap());
static NUMERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(Pyro|Stanton|Nyx|Terra) ([IVl1]{1,4})$").unwrap());

/// A number as the reader saw it: letters it mistakes for digits put back.
fn number(s: &str) -> Option<u32> {
    let fixed: String = s
        .chars()
        .map(|c| match c {
            'O' | 'o' | 'D' => '0',
            'I' | 'l' => '1',
            'Z' => '2',
            'S' => '5',
            'B' => '8',
            'g' => '9',
            c => c,
        })
        .collect();
    fixed.parse().ok()
}

/// A place name with the reader's usual slips put right: "LI Lagrange",
/// "LS Lagrange", "Pyro Ill".
fn tidy_place(s: &str) -> String {
    let s = s.trim().trim_end_matches('.').trim();
    let s = LAGRANGE.replace_all(
        s,
        |c: &regex::Captures<'_>| {
            if &c[1] == "S" {
                "L5"
            } else {
                "L1"
            }
        },
    );
    NUMERAL
        .replace(&s, |c: &regex::Captures<'_>| {
            format!("{} {}", &c[1], c[2].replace(['l', '1'], "I"))
        })
        .into_owned()
}

/// Reads one screenshot's text lines.
pub fn read(lines: &[String]) -> Read {
    let has = |what: &str| lines.iter().any(|l| l.to_uppercase().contains(what));
    if !has("PRIMARY OBJECTIVES") || !has("CONTRACTED BY") {
        return Read::Other;
    }
    if !lines
        .iter()
        .any(|l| l.trim().eq_ignore_ascii_case("ABANDON"))
    {
        return Read::Offer;
    }
    let mut shot = Shot {
        files: 1,
        ..Shot::default()
    };
    let mut unclear = false;
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        if shot.pickup.is_none() {
            if let Some(c) = COLLECT.captures(l) {
                shot.pickup = Some(tidy_place(&c[1])).filter(|p| !is_placeholder(p));
            }
        }
        let Some(c) = DELIVER.captures(l) else {
            i += 1;
            continue;
        };
        // A long place name wraps onto the next line or two.
        let mut place = c[4].to_string();
        let mut j = i + 1;
        while !place.trim_end().ends_with('.') && j < lines.len() && j < i + 3 {
            if lines[j].contains("Collect") || lines[j].contains("Deliver") {
                break;
            }
            place.push(' ');
            place.push_str(&lines[j]);
            j += 1;
        }
        let place = tidy_place(&place);
        let commodity = c[3].trim().to_string();
        match number(&c[2]) {
            Some(scu) if scu > 0 && !commodity.is_empty() => shot.stops.push(ShotStop {
                scu,
                commodity,
                // The game sometimes shows a blank or a placeholder here.
                place: Some(place)
                    .filter(|p| !is_placeholder(p))
                    .unwrap_or_default(),
            }),
            _ => unclear = true,
        }
        i = j;
    }
    if unclear || shot.stops.is_empty() {
        Read::Unclear
    } else {
        Read::Contract(shot)
    }
}

/// A name reduced to what the reader cannot get wrong: letters and digits,
/// lower case, with look-alikes (l, I, 1; O, 0; S, 5) made one.
pub fn key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| match c.to_ascii_lowercase() {
            'l' | '1' | 'i' => 'i',
            '0' | 'o' => 'o',
            '5' | 's' => 's',
            c => c,
        })
        .collect()
}

/// The same place: equal keys, or one the short form of the other
/// ("Ruin Station" and "Ruin Station above Pyro VI").
pub fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (key(a), key(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.len() >= 5 && long.starts_with(&short)
}

fn fingerprint(s: &Shot) -> (String, Vec<(u32, String, String)>) {
    let mut stops: Vec<_> = s
        .stops
        .iter()
        .map(|t| (t.scu, key(&t.commodity), key(&t.place)))
        .collect();
    stops.sort();
    (s.pickup.as_deref().map(key).unwrap_or_default(), stops)
}

/// Folds screenshots of the same contract (same pickup, and the same
/// cargo, amount and place at every stop) into one.
pub fn merge(shots: Vec<Shot>) -> Vec<Shot> {
    let mut out: Vec<Shot> = Vec::new();
    for s in shots {
        match out.iter_mut().find(|o| fingerprint(o) == fingerprint(&s)) {
            Some(o) => {
                o.files += s.files;
                o.sources.extend(s.sources);
                o.taken_ms = match (o.taken_ms, s.taken_ms) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            }
            None => out.push(s),
        }
    }
    out
}

/// How a screenshot fits one contract on the board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fit {
    pub mission_id: String,
    /// Drop-off id -> index of the screenshot stop that is that stop.
    pub pairs: Vec<(String, usize)>,
    /// Screenshot stops that cannot be told apart yet.
    pub loose: Vec<usize>,
    /// How much agrees (names and amounts the log also has).
    pub score: u32,
    /// How many amounts and place names it would add.
    pub adds: usize,
}

/// Names the log (or an earlier screenshot) gave a stop. A name typed in
/// by the player counts only with `hand`: it may be a nickname.
fn names<'a>(p: &'a Parcel, book: &'a PlaceBook, hand: bool) -> Vec<&'a str> {
    let learned = p
        .pos
        .as_ref()
        .and_then(|pos| book.name(pos))
        .filter(|(_, from)| hand || *from != NameFrom::Hand)
        .map(|(n, _)| n);
    [p.station.as_deref(), learned, Some(p.destination.as_str())]
        .into_iter()
        .flatten()
        .filter(|n| !n.is_empty() && !places::is_generic_system(n) && !is_placeholder(n))
        .collect()
}

/// Pairs stops with screenshot stops: by name, then by a log amount only
/// one screenshot stop has, then the last one left with the last one left.
/// With `strict`, `None` when a stop the log names or sizes has no
/// partner (the screenshot is of another contract). Without it (placing
/// kept stops later), such a stop is passed over and a name the player
/// typed counts too.
fn assign(
    parcels: &[&Parcel],
    stops: &[&ShotStop],
    book: &PlaceBook,
    strict: bool,
) -> Option<(Vec<(usize, usize)>, u32)> {
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut score = 0;
    let free = |pairs: &[(usize, usize)], s: usize| !pairs.iter().any(|(_, t)| *t == s);
    let cargo_ok =
        |p: &Parcel, s: &ShotStop| p.commodity.is_empty() || key(&p.commodity) == key(&s.commodity);
    let amount_ok = |p: &Parcel, s: &ShotStop| p.scu_need == 0 || p.scu_need == s.scu;
    for (pi, p) in parcels.iter().enumerate() {
        let known = names(p, book, !strict);
        if known.is_empty() {
            continue;
        }
        let hit = (0..stops.len()).find(|&si| {
            let s = stops[si];
            free(&pairs, si)
                && !s.place.is_empty()
                && known.iter().any(|n| same_name(n, &s.place))
                && amount_ok(p, s)
                && cargo_ok(p, s)
        });
        // A named stop may be the one whose name the screen left blank.
        let blank = || {
            let mut it = (0..stops.len()).filter(|&si| {
                free(&pairs, si) && stops[si].place.is_empty() && cargo_ok(p, stops[si])
            });
            it.next().filter(|_| it.next().is_none() && p.scu_need > 0)
        };
        match hit {
            Some(si) => {
                score += 2 + u32::from(p.scu_need > 0) * 2;
                pairs.push((pi, si));
            }
            None => match blank().filter(|&si| amount_ok(p, stops[si])) {
                Some(si) => {
                    score += 2;
                    pairs.push((pi, si));
                }
                None if strict => return None,
                None => {}
            },
        }
    }
    let paired = |pairs: &[(usize, usize)], pi: usize| pairs.iter().any(|(q, _)| *q == pi);
    for (pi, p) in parcels.iter().enumerate() {
        if paired(&pairs, pi) || p.scu_need == 0 {
            continue;
        }
        let mut same = (0..stops.len()).filter(|&si| {
            free(&pairs, si) && stops[si].scu == p.scu_need && cargo_ok(p, stops[si])
        });
        let Some(first) = same.next() else {
            if strict {
                return None;
            }
            continue;
        };
        if same.next().is_none() {
            score += 2;
            pairs.push((pi, first));
        }
    }
    let left: Vec<usize> = (0..parcels.len())
        .filter(|&pi| !paired(&pairs, pi))
        .collect();
    let open: Vec<usize> = (0..stops.len()).filter(|&si| free(&pairs, si)).collect();
    if let ([pi], [si]) = (left.as_slice(), open.as_slice()) {
        if cargo_ok(parcels[*pi], stops[*si]) {
            pairs.push((*pi, *si));
        }
    }
    Some((pairs, score))
}

/// What pairing `p` with `s` would add: an amount, a place name.
fn adds(p: &Parcel, s: &ShotStop, book: &PlaceBook) -> usize {
    let amount = p.scu_need == 0 && p.scu_typed != Some(s.scu);
    let named = p.pos.as_ref().is_some_and(|pos| book.name(pos).is_some());
    usize::from(amount) + usize::from(!named && p.pos.is_some() && !s.place.is_empty())
}

/// How `shot` fits the open contract `m`, or `None` when it cannot be it.
pub fn fit(m: &Mission, book: &PlaceBook, shot: &Shot) -> Option<Fit> {
    if m.outcome().is_some() {
        return None;
    }
    let n = m.parcels.len();
    if n > shot.stops.len() || (m.stops_known && n != shot.stops.len()) {
        return None;
    }
    // Taken before the contract was accepted: another contract's.
    if let (Some(taken), Some(first)) = (shot.taken_ms, m.first_seen.as_deref().and_then(log_ms)) {
        if taken + 120_000.0 < first {
            return None;
        }
    }
    let mut score = 0;
    if let (Some(a), Some(b)) = (m.pickup.as_deref(), shot.pickup.as_deref()) {
        if !same_name(a, b) {
            return None;
        }
        score += 1;
    }
    if let Some(c) = m.commodity.as_deref().filter(|c| !c.is_empty()) {
        if !shot.stops.iter().any(|s| key(&s.commodity) == key(c)) {
            return None;
        }
    }
    let parcels: Vec<&Parcel> = m.parcels.values().collect();
    let stops: Vec<&ShotStop> = shot.stops.iter().collect();
    let (pairs, s) = assign(&parcels, &stops, book, true)?;
    let loose: Vec<usize> = (0..stops.len())
        .filter(|si| !pairs.iter().any(|(_, t)| t == si))
        .collect();
    let new_loose = loose
        .iter()
        .filter(|&&si| !m.shot_loose.contains(stops[si]))
        .count();
    let adds = pairs
        .iter()
        .map(|&(pi, si)| adds(parcels[pi], stops[si], book))
        .sum::<usize>()
        + new_loose;
    Some(Fit {
        mission_id: m.mission_id.clone(),
        pairs: pairs
            .into_iter()
            .map(|(pi, si)| (parcels[pi].drop_key.clone(), si))
            .collect(),
        loose,
        score: score + s,
        adds,
    })
}

/// Where a screenshot belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// No open contract on the board fits.
    None,
    One(Fit),
    /// Several contracts fit equally well: the player picks.
    Many(Vec<Fit>),
}

/// Matches `shot` to the open contracts on the board.
pub fn find(board: &Board, book: &PlaceBook, shot: &Shot) -> Found {
    let mut fits: Vec<Fit> = board
        .missions
        .values()
        .filter_map(|m| fit(m, book, shot))
        .collect();
    let best = fits.iter().map(|f| f.score).max();
    fits.retain(|f| Some(f.score) == best);
    match fits.len() {
        0 => Found::None,
        1 => Found::One(fits.remove(0)),
        _ => Found::Many(fits),
    }
}

/// Writes one paired screenshot stop into its stop. True when it changed.
fn write(p: &mut Parcel, s: &ShotStop, book: &mut PlaceBook) -> bool {
    let mut changed = !p.shot;
    p.shot = true;
    if p.scu_need == 0 && p.scu_typed != Some(s.scu) {
        p.scu_typed = Some(s.scu);
        p.scu_shot = true;
        changed = true;
    }
    if p.commodity.is_empty() {
        p.commodity = s.commodity.clone();
        changed = true;
    }
    if let Some(pos) = p.pos {
        changed |= book.learn(pos, &s.place, NameFrom::Shot);
    }
    changed
}

/// Fills contract `m` from `shot` as `fit` paired them. Stops that could
/// not be paired are kept in [`Mission::shot_loose`]. True when anything
/// changed.
pub fn fill(m: &mut Mission, book: &mut PlaceBook, fit: &Fit, shot: &Shot) -> bool {
    let mut changed = false;
    for (drop_key, si) in &fit.pairs {
        if let (Some(p), Some(s)) = (m.parcels.get_mut(drop_key), shot.stops.get(*si)) {
            changed |= write(p, s, book);
        }
    }
    let loose: Vec<ShotStop> = fit
        .loose
        .iter()
        .filter_map(|si| shot.stops.get(*si).cloned())
        .collect();
    if m.shot_loose != loose {
        m.shot_loose = loose;
        changed = true;
    }
    // One pickup place: the screen names it.
    let mut spots = m.pickup_pos.values();
    if let (Some(pos), Some(name)) = (spots.next().copied(), shot.pickup.as_deref()) {
        if spots.all(|q| crate::parse::same_place(q, &pos)) {
            changed |= book.learn(pos, name, NameFrom::Shot);
        }
    }
    changed
}

/// Places kept screenshot stops that can now be told apart (a place got
/// its name, or one stop is left). True when anything changed.
pub fn settle(m: &mut Mission, book: &mut PlaceBook) -> bool {
    if m.shot_loose.is_empty() || m.outcome().is_some() {
        return false;
    }
    let loose = m.shot_loose.clone();
    let stops: Vec<&ShotStop> = loose.iter().collect();
    // Stops a screenshot has not filled yet.
    let keys: Vec<String> = m
        .parcels
        .values()
        .filter(|p| !p.shot)
        .map(|p| p.drop_key.clone())
        .collect();
    let parcels: Vec<&Parcel> = keys.iter().filter_map(|k| m.parcels.get(k)).collect();
    let Some((pairs, _)) = assign(&parcels, &stops, book, false) else {
        return false;
    };
    if pairs.is_empty() {
        return false;
    }
    let pairs: Vec<(String, usize)> = pairs
        .into_iter()
        .map(|(pi, si)| (keys[pi].clone(), si))
        .collect();
    for (k, si) in &pairs {
        if let Some(p) = m.parcels.get_mut(k) {
            write(p, &loose[*si], book);
        }
    }
    m.shot_loose = (0..loose.len())
        .filter(|si| !pairs.iter().any(|(_, t)| t == si))
        .map(|si| loose[si].clone())
        .collect();
    true
}
