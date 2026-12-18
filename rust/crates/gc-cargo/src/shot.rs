//! Contract details from a screenshot of the game's contract screen
//! (cargo planner Phase 3, first slice; Neo's yes of 2026-12-17).
//!
//! The game writes amounts and place names to its log only for some
//! contracts; the contract screen always shows them. This module takes the
//! text lines a text reader found on a screenshot ([`crate::reader`]) and:
//!
//! - [`read`] picks out a contract's screen (accepted, or an offer) and
//!   its stops;
//! - [`merge`] folds screenshots of the same contract into one;
//! - [`find`] matches it to a contract already on the board, and
//!   [`find_all`] matches several at once, each helping to place the
//!   others;
//! - [`fill`] writes the amounts and place names in, marked "from
//!   screenshot", and the pickup when the log gives none (2026-12-18:
//!   one pickup place becomes the contract's pickup; several are kept
//!   as its list of pickups).
//!
//! A screenshot never adds a contract (Neo, 2026-12-17): the log decides
//! which contracts exist, so a contract cannot be duplicated from
//! screenshots. An amount from the log always wins over a screenshot's.
//! A stop that cannot be told apart yet is kept with the contract
//! ([`Mission::shot_loose`]) and placed by [`settle`] once it can.
//!
//! What tells look-alike contracts apart (second slice, 2026-12-17):
//!
//! - A contract filled from one screenshot is not a candidate for a
//!   screenshot that says something else (another amount, another place).
//! - One place name means one position (verified on Neo's logs,
//!   2026-12-16), so a screenshot stop named for a place the table has
//!   elsewhere cannot be a stop at another position.
//! - A screenshot of an offer taken just before accepting belongs to the
//!   contract accepted first after it, within [`OFFER_WINDOW_MS`].
//! - Screenshots that are certain (one candidate) are filled in on a
//!   scratch copy, and the others matched again against that
//!   ([`find_all`]).
//!
//! The log records neither which contract is tracked nor the payout, so
//! those are not used.

use crate::board::{log_ms, Board, Mission, Parcel};
use crate::known::{is_placeholder, NameFrom, PlaceBook};
use crate::parse::{same_place, Pos};
use crate::places;
use crate::reader::Rect;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::LazyLock;

/// An offer's screenshot fits a contract accepted at most this long after
/// it was taken.
pub const OFFER_WINDOW_MS: f64 = 120_000.0;
/// A screenshot's file time can be a moment later than the moment it
/// shows: an accept up to this long before the file time still counts as
/// after it.
pub const OFFER_SLACK_MS: f64 = 5_000.0;
/// Added to the score of an offer's fit: the time ties it to one accept,
/// which beats anything names and amounts can say.
pub const OFFER_SCORE: u32 = 100;

/// One "Deliver 0/95 SCU of Waste to Endgame ..." objective on the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShotStop {
    pub scu: u32,
    pub commodity: String,
    pub place: String,
}

/// Where the contract panel is on a screenshot: the file and the
/// rectangle to cut out ([`crate::reader::panel_rect`]). Kept in memory
/// only, never saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panel {
    pub file: PathBuf,
    pub rect: Rect,
}

/// One contract as a screenshot shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    /// The first "Collect Waste from Ruin Station" place: what tells
    /// screenshots of one contract apart from another's.
    pub pickup: Option<String>,
    /// Every pickup place the screen lists, without repeats, in screen
    /// order. A contract with several pickups ("Multi2ToSingle") lists
    /// one "Collect" line per place (seen on Neo's screenshots,
    /// 2026-12-18).
    pub pickups: Vec<String>,
    /// A "Collect" line could not be read (cut short or misread), so
    /// `pickups` may be missing a place.
    pub pickups_cut: bool,
    pub stops: Vec<ShotStop>,
    /// When the newest screenshot of it was taken (ms since 1970, UTC).
    pub taken_ms: Option<f64>,
    /// Screenshots folded into this one.
    pub files: usize,
    /// Those screenshots' keys in the already-read list
    /// ([`crate::reader::Seen`]).
    pub sources: Vec<String>,
    /// The screen showed an offer (no Abandon button), not an accepted
    /// contract: it is matched by when it was taken (see [`fit`]).
    pub offer: bool,
    /// The newest screenshot of it whose contract panel could be found,
    /// for the picture kept with the contract.
    pub panel: Option<Panel>,
    /// The newest screenshot of it, panel found or not: the whole
    /// screenshot can be shown on request. Kept in memory only.
    pub newest: Option<PathBuf>,
}

/// What a screenshot's text turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// Not the contract screen.
    Other,
    /// The contract screen of an offer (no Abandon button) whose
    /// objectives could not all be read.
    Offer,
    /// An accepted contract whose objectives could not all be read.
    Unclear,
    /// A contract whose objectives were read: accepted, or an offer
    /// ([`Shot::offer`]).
    Contract(Box<Shot>),
}

static DELIVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Deliver\s+(\S+?)\s*/\s*(\S+)\s+SCU\s+of\s+(.+?)\s+to\s+(.*)$").unwrap()
});
static COLLECT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Collect\s+.+?\s+from\s+(.+?)\.?\s*$").unwrap());
/// A pickup objective line, read or not.
static COLLECT_ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bCollect\b").unwrap());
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
    let offer = !lines
        .iter()
        .any(|l| l.trim().eq_ignore_ascii_case("ABANDON"));
    let mut shot = Shot {
        files: 1,
        offer,
        ..Shot::default()
    };
    let mut unclear = false;
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        match COLLECT.captures(l) {
            Some(c) => match Some(tidy_place(&c[1])).filter(|p| !is_placeholder(p)) {
                Some(p) => {
                    if !shot
                        .pickups
                        .iter()
                        .any(|q| same_name(q, &p) || key(q) == key(&p))
                    {
                        shot.pickups.push(p);
                    }
                }
                None => shot.pickups_cut = true,
            },
            None if COLLECT_ANY.is_match(l) => shot.pickups_cut = true,
            None => {}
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
    shot.pickup = shot.pickups.first().cloned();
    if unclear || shot.stops.is_empty() {
        if offer {
            Read::Offer
        } else {
            Read::Unclear
        }
    } else {
        Read::Contract(Box::new(shot))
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
///
/// An offer's screenshot is never folded with an accepted contract's:
/// the two are matched by different rules, and kept apart each is
/// matched on its own (they land on the same contract, and the second
/// then has nothing to add). Offers fold with each other only when taken
/// within [`OFFER_WINDOW_MS`]: the same offer looked at twice, not a
/// look-alike offered later.
pub fn merge(shots: Vec<Shot>) -> Vec<Shot> {
    let near = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= OFFER_WINDOW_MS,
        _ => true,
    };
    let mut out: Vec<Shot> = Vec::new();
    for s in shots {
        let same = |o: &&mut Shot| {
            o.offer == s.offer
                && fingerprint(o) == fingerprint(&s)
                && (!s.offer || near(o.taken_ms, s.taken_ms))
        };
        match out.iter_mut().find(same) {
            Some(o) => {
                o.files += s.files;
                o.sources.extend(s.sources);
                // The pickup list read in full, else the longer one.
                let fuller = (!s.pickups_cut, s.pickups.len()) > (!o.pickups_cut, o.pickups.len());
                if fuller {
                    o.pickups = s.pickups;
                    o.pickups_cut = s.pickups_cut;
                }
                // The newest screenshot's picture, when it has one.
                let newer = match (o.taken_ms, s.taken_ms) {
                    (Some(a), Some(b)) => b > a,
                    (a, _) => a.is_none(),
                };
                if s.panel.is_some() && (newer || o.panel.is_none()) {
                    o.panel = s.panel;
                }
                if s.newest.is_some() && (newer || o.newest.is_none()) {
                    o.newest = s.newest;
                }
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
    /// How much agrees (names and amounts the log or an earlier
    /// screenshot also has), plus [`OFFER_SCORE`] for an offer matched
    /// by its time.
    pub score: u32,
    /// How many amounts and place names it would add (a new note of a
    /// screenshot amount that differs from a typed one counts; replacing a
    /// typed one never happens).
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

/// The amount a stop is known to have: the log's, else one an earlier
/// screenshot filled in. 0 when neither says.
fn fixed(p: &Parcel) -> u32 {
    if p.scu_need > 0 {
        p.scu_need
    } else if p.shot && p.scu_shot {
        p.scu_typed.unwrap_or(0)
    } else {
        0
    }
}

/// True when the place table has `s`'s place name at a position that is
/// not `p`'s (and not at `p`'s). One place name means one position, so
/// `p` cannot be that stop. A name the player typed is not held against
/// it: it may be a nickname.
fn elsewhere(p: &Parcel, s: &ShotStop, book: &PlaceBook) -> bool {
    let Some(pos) = p.pos else { return false };
    if s.place.is_empty() {
        return false;
    }
    let mut known = false;
    for k in &book.places {
        let Some(name) = k.name.as_deref() else {
            continue;
        };
        if k.from == Some(NameFrom::Hand) || !same_name(name, &s.place) {
            continue;
        }
        if same_place(&k.pos, &pos) {
            return false;
        }
        known = true;
    }
    known
}

/// Pairs stops with screenshot stops: by name, then by a known amount
/// only one screenshot stop has, then the last one left with the last one
/// left. With `strict`, `None` when a stop that is named or sized (by the
/// log or an earlier screenshot) has no partner, or when a screenshot
/// stop is named for a place the table has at a position this contract
/// does not go to (the screenshot is of another contract). Without it
/// (placing kept stops later), such a stop is passed over and a name the
/// player typed counts too.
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
    let amount_ok = |p: &Parcel, s: &ShotStop| fixed(p) == 0 || fixed(p) == s.scu;
    let apart = |p: &Parcel, s: &ShotStop| strict && elsewhere(p, s, book);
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
            it.next().filter(|_| it.next().is_none() && fixed(p) > 0)
        };
        match hit {
            Some(si) => {
                score += 2 + u32::from(fixed(p) > 0) * 2;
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
        if paired(&pairs, pi) || fixed(p) == 0 {
            continue;
        }
        let mut same = (0..stops.len()).filter(|&si| {
            free(&pairs, si)
                && stops[si].scu == fixed(p)
                && cargo_ok(p, stops[si])
                && !apart(p, stops[si])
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
            if apart(parcels[*pi], stops[*si]) {
                return None;
            }
            pairs.push((*pi, *si));
        }
    } else if strict && left.len() >= open.len() {
        // Every stop still open is one of the stops left: each needs one
        // it could be.
        let nowhere = |si: &usize| {
            left.iter()
                .all(|&pi| elsewhere(parcels[pi], stops[*si], book))
        };
        if open.iter().any(nowhere) {
            return None;
        }
    }
    Some((pairs, score))
}

/// The same stop on two screenshots.
fn same_stop(a: &ShotStop, b: &ShotStop) -> bool {
    a.scu == b.scu
        && key(&a.commodity) == key(&b.commodity)
        && (key(&a.place) == key(&b.place) || same_name(&a.place, &b.place))
}

/// True when every stop kept from an earlier screenshot is on this one.
fn kept_agree(kept: &[ShotStop], stops: &[ShotStop]) -> bool {
    let mut used = vec![false; stops.len()];
    kept.iter().all(|k| {
        let hit = (0..stops.len()).find(|&i| !used[i] && same_stop(k, &stops[i]));
        hit.inspect(|&i| used[i] = true).is_some()
    })
}

/// What pairing `p` with `s` would add: an amount, a place name. An
/// amount the player typed in is never replaced, so it is no add; a note
/// that the screenshot shows a different one is, the first time.
fn adds(p: &Parcel, s: &ShotStop, book: &PlaceBook) -> usize {
    let amount = if p.typed_by_hand() {
        p.scu_typed != Some(s.scu) && p.scu_seen != Some(s.scu)
    } else {
        p.scu_need == 0 && p.scu_typed != Some(s.scu)
    };
    let named = p.pos.as_ref().is_some_and(|pos| book.name(pos).is_some());
    usize::from(amount) + usize::from(!named && p.pos.is_some() && !s.place.is_empty())
}

/// How `shot` fits the open contract `m`, or `None` when it cannot be it.
///
/// It cannot be it when the stop count, pickup or cargo differ, when a
/// stop the log (or an earlier screenshot) named or sized is not on it,
/// when it names a place the table has at a position the contract does
/// not go to, or by its time: an accepted contract's screenshot is not
/// taken before the accept; an offer's is taken before it, by at most
/// [`OFFER_WINDOW_MS`].
pub fn fit(m: &Mission, book: &PlaceBook, shot: &Shot) -> Option<Fit> {
    if m.outcome().is_some() {
        return None;
    }
    let n = m.parcels.len();
    if n > shot.stops.len() || (m.stops_known && n != shot.stops.len()) {
        return None;
    }
    let first = m.first_seen.as_deref().and_then(log_ms);
    let mut score = 0;
    if shot.offer {
        // An offer is looked at, then accepted: the contract's first log
        // line comes after the screenshot, and soon.
        let (Some(taken), Some(first)) = (shot.taken_ms, first) else {
            return None;
        };
        if first + OFFER_SLACK_MS < taken || first > taken + OFFER_WINDOW_MS {
            return None;
        }
        score += OFFER_SCORE;
    } else if let (Some(taken), Some(first)) = (shot.taken_ms, first) {
        // Taken before the contract was accepted: another contract's.
        if taken + 120_000.0 < first {
            return None;
        }
    }
    // Filled from a screenshot before: the stops kept from it must be on
    // this one, or this is another contract's.
    if !kept_agree(&m.shot_loose, &shot.stops) {
        return None;
    }
    let names = pickup_names(shot);
    if let Some(a) = m.pickup.as_deref().filter(|_| !names.is_empty()) {
        if !names.iter().any(|b| same_name(a, b)) {
            return None;
        }
        score += 1;
    }
    // Filled from a screenshot that listed several pickups: this one
    // lists the same places, or is another contract's.
    if !m.shot_pickups.is_empty() && !shot.pickups.is_empty() && !shot.pickups_cut {
        let within =
            |a: &[String], b: &[String]| a.iter().all(|x| b.iter().any(|y| same_name(x, y)));
        if !within(&m.shot_pickups, &shot.pickups) || !within(&shot.pickups, &m.shot_pickups) {
            return None;
        }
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
    // The pickup it would put on the contract (a dry run on a copy).
    let pickup = set_pickup(&mut m.clone(), shot);
    let adds = pairs
        .iter()
        .map(|&(pi, si)| adds(parcels[pi], stops[si], book))
        .sum::<usize>()
        + new_loose
        + usize::from(pickup);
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

/// The contracts `shot` may be of, as far as it alone can tell: every
/// open contract it fits, cut down to the best.
fn candidates(board: &Board, book: &PlaceBook, shot: &Shot) -> Vec<Fit> {
    let mut fits: Vec<Fit> = board
        .missions
        .values()
        .filter_map(|m| fit(m, book, shot))
        .collect();
    if shot.offer {
        // The contract accepted first after the offer was looked at.
        let first = |f: &Fit| {
            let m = board.missions.get(&f.mission_id)?;
            m.first_seen.as_deref().and_then(log_ms)
        };
        let earliest = fits.iter().filter_map(first).min_by(f64::total_cmp);
        fits.retain(|f| first(f) == earliest);
    }
    // Identical contracts look the same on screen, so their screenshots
    // are one draft. Each contract it would add nothing to accounts for
    // one of its screenshots; while screenshots are left over, they are
    // of the look-alikes still to fill.
    let done = fits.iter().filter(|f| f.adds == 0).count();
    if done < shot.files && done < fits.len() {
        fits.retain(|f| f.adds > 0);
    }
    let best = fits.iter().map(|f| f.score).max();
    fits.retain(|f| Some(f.score) == best);
    fits
}

/// Matches `shot` to the open contracts on the board.
pub fn find(board: &Board, book: &PlaceBook, shot: &Shot) -> Found {
    find_all(board, book, std::slice::from_ref(shot))
        .pop()
        .unwrap_or(Found::None)
}

/// Matches several screenshots' contracts to the open contracts on the
/// board at once; the answers are in the order of `shots`.
///
/// Each screenshot is first matched on its own. Then, one at a time
/// (offers first), each one with exactly one candidate is filled in on a
/// scratch copy of the board and the place table, and the others are
/// matched again against that copy. So what a certain screenshot says (a
/// stop's amount, the name of a place) tells the others apart exactly as
/// it will once the player fills it in. Besides, a contract one
/// screenshot is certain of is not a candidate for a screenshot of
/// another contract.
///
/// It only ever narrows, and never to nothing: a screenshot keeps its
/// candidates when the step would leave it none. Two different
/// screenshots certain of the same contract are both left as they are,
/// and neither is used to place the others (unless just one of them is an
/// offer, which then counts). Screenshots nothing tells apart stay
/// [`Found::Many`]: the player picks, and the next call places the rest.
///
/// The fits returned are against the real board, so `adds` and `pairs`
/// say what a fill would do now. Where several contracts fit and every
/// one has `adds == 0`, there is nothing left to fill in.
pub fn find_all(board: &Board, book: &PlaceBook, shots: &[Shot]) -> Vec<Found> {
    let prints: Vec<_> = shots.iter().map(fingerprint).collect();
    let (mut b, mut k) = (board.clone(), book.clone());
    let mut cands: Vec<Vec<Fit>> = shots.iter().map(|s| candidates(&b, &k, s)).collect();
    let mut looked = vec![false; shots.len()];
    // Contract id and the screenshot that is certain of it.
    let mut claimed: Vec<(String, usize)> = Vec::new();
    loop {
        let only = |i: usize| match cands[i].as_slice() {
            [f] => Some(f.mission_id.clone()),
            _ => None,
        };
        let next = (0..shots.len())
            .filter(|&i| !looked[i] && only(i).is_some())
            .min_by_key(|&i| (!shots[i].offer, i));
        let Some((i, id)) = next.and_then(|i| Some((i, only(i)?))) else {
            break;
        };
        looked[i] = true;
        // Another contract's screenshot certain of the same contract: in
        // doubt, unless this one is an offer and that one is not.
        let rival = (0..shots.len()).any(|j| {
            j != i
                && prints[j] != prints[i]
                && only(j).as_deref() == Some(id.as_str())
                && (shots[j].offer || !shots[i].offer)
        });
        if rival {
            continue;
        }
        let fit = cands[i][0].clone();
        if let Some(m) = b.missions.get_mut(&id) {
            fill(m, &mut k, &fit, &shots[i]);
        }
        for m in b.missions.values_mut() {
            settle(m, &mut k);
        }
        claimed.push((id, i));
        for j in (0..shots.len()).filter(|&j| !looked[j]) {
            let mut next = candidates(&b, &k, &shots[j]);
            next.retain(|f| {
                !claimed
                    .iter()
                    .any(|(id, by)| *id == f.mission_id && prints[*by] != prints[j])
            });
            if !next.is_empty() {
                cands[j] = next;
            }
        }
    }
    cands
        .into_iter()
        .zip(shots)
        .map(|(fits, s)| {
            // As the board is now, not as the scratch copy was.
            let mut fits: Vec<Fit> = fits
                .into_iter()
                .map(|f| {
                    let real = board.missions.get(&f.mission_id);
                    real.and_then(|m| fit(m, book, s)).unwrap_or(f)
                })
                .collect();
            match fits.len() {
                0 => Found::None,
                1 => Found::One(fits.remove(0)),
                _ => Found::Many(fits),
            }
        })
        .collect()
}

/// Writes one paired screenshot stop into its stop. True when it changed.
fn write(p: &mut Parcel, s: &ShotStop, book: &mut PlaceBook) -> bool {
    let mut changed = !p.shot;
    p.shot = true;
    if p.typed_by_hand() {
        // The player's own amount stays. One the screenshot shows that
        // differs is kept to show beside it.
        let seen = Some(s.scu).filter(|n| p.scu_typed != Some(*n));
        if p.scu_seen != seen {
            p.scu_seen = seen;
            changed = true;
        }
    } else if p.scu_need == 0 && p.scu_typed != Some(s.scu) {
        p.scu_typed = Some(s.scu);
        p.scu_shot = true;
        changed = true;
    }
    if p.commodity.is_empty() {
        p.commodity = s.commodity.clone();
        p.cargo_shot = !s.commodity.is_empty();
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
    changed |= set_pickup(m, shot);
    changed |= name_pickups(m, book, &pickup_names(shot), shot.pickups_cut);
    changed
}

/// The pickup places a screenshot names: its list, or for a screenshot
/// made without one its single pickup.
pub fn pickup_names(shot: &Shot) -> Vec<String> {
    if shot.pickups.is_empty() {
        shot.pickup.iter().cloned().collect()
    } else {
        shot.pickups.clone()
    }
}

/// Puts the screenshot's pickup on a contract the log gives none for
/// (Neo, 2026-12-18: the pickup stayed "not in log" after a fill). One
/// place: it becomes the contract's pickup, marked as from a screenshot,
/// unless the markers show more than one pickup place (a line was
/// missed). Several places: they are kept as the contract's list and the
/// pickup stays empty. A pickup from the log is never changed. True when
/// the contract changed.
fn set_pickup(m: &mut Mission, shot: &Shot) -> bool {
    if m.pickup.is_some() && !m.pickup_shot {
        return false;
    }
    let names = pickup_names(shot);
    let spots = m.pickup_spots().len();
    let before = (m.pickup.clone(), m.pickup_shot, m.shot_pickups.clone());
    match names.as_slice() {
        // A cut line may hide a second place, unless the markers show one.
        [one] if spots == 1 || (spots == 0 && !shot.pickups_cut) => {
            m.pickup = Some(one.clone());
            m.pickup_shot = true;
            m.shot_pickups.clear();
        }
        [_, _, ..] if !shot.pickups_cut && spots != 1 => {
            m.pickup = None;
            m.pickup_shot = false;
            m.shot_pickups = names;
        }
        _ => {}
    }
    before != (m.pickup.clone(), m.pickup_shot, m.shot_pickups.clone())
}

/// Names a contract's pickup places from the names a screenshot lists,
/// by the rules that place drop-off stops: a place the table already
/// names is that name, and the one place left is the one name left. Only
/// when the screen lists as many places as the markers show (a missed or
/// repeated line would pair the wrong ones), and never when the table
/// names a place the screen does not list, or has a listed name at
/// another position (the list is then not this contract's, or misread).
/// True when the table changed.
fn name_pickups(m: &Mission, book: &mut PlaceBook, names: &[String], cut: bool) -> bool {
    let spots = m.pickup_spots();
    if names.is_empty() || names.len() != spots.len() || (cut && spots.len() > 1) {
        return false;
    }
    if let ([pos], [name]) = (spots.as_slice(), names) {
        return book.learn(*pos, name, NameFrom::Shot);
    }
    let firm = |f: NameFrom| matches!(f, NameFrom::Delivery | NameFrom::Shot);
    let mut open_names: Vec<&String> = names.iter().collect();
    let mut open_spots: Vec<Pos> = Vec::new();
    for pos in spots {
        let held = book.name(&pos).map(|(n, _)| n.to_string());
        let hit = held
            .as_deref()
            .and_then(|n| open_names.iter().position(|x| same_name(n, x)));
        match hit {
            Some(i) => {
                open_names.remove(i);
            }
            None if book.name(&pos).is_some_and(|(_, f)| firm(f)) => return false,
            None => open_spots.push(pos),
        }
    }
    let known_elsewhere = |n: &str| {
        book.places
            .iter()
            .any(|k| k.from.is_some_and(firm) && k.name.as_deref().is_some_and(|x| same_name(x, n)))
    };
    if open_names.iter().any(|n| known_elsewhere(n)) {
        return false;
    }
    match (open_spots.as_slice(), open_names.as_slice()) {
        ([pos], [name]) => book.learn(*pos, name, NameFrom::Shot),
        _ => false,
    }
}

/// Places kept screenshot stops that can now be told apart (a place got
/// its name, or one stop is left), and names a pickup place a screenshot
/// listed once the others are named. True when anything changed.
pub fn settle(m: &mut Mission, book: &mut PlaceBook) -> bool {
    if m.outcome().is_some() {
        return false;
    }
    let names = m.shot_pickups.clone();
    let named = !names.is_empty() && name_pickups(m, book, &names, false);
    named | settle_stops(m, book)
}

fn settle_stops(m: &mut Mission, book: &mut PlaceBook) -> bool {
    if m.shot_loose.is_empty() {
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
