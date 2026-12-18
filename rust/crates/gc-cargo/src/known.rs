//! Place names learned on this PC (PICKUP H2/H3).
//!
//! Most hauling contracts have no place name in the log, but every pickup
//! and drop-off marker line carries a position, and the same place has the
//! same position in every session (see [`Pos`]). So a place is known by its
//! position, and its name is learned whenever the player's own log names
//! it:
//!
//! - a delivery line ("Deliver 0/7 SCU of Iron to <Place>") names the
//!   position of the marker with the same mission and drop-off id
//!   (verified join: same ids on both lines);
//! - a contract title "... | from <Place>" names the contract's pickup
//!   position, "... | to <Place>" its drop-off position, and
//!   "... | <Place> > <Place>" both, when that side of the contract has
//!   exactly one position (inferred: the title does not carry an id, so a
//!   delivery-line name replaces it).
//!
//! The table is saved in `data_dir/cargo/places.json`. Local only: it is
//! built from the player's own logs, never shipped in the repo and never
//! sent anywhere. It holds positions and place names, nothing about the
//! player.
//!
//! A place the log never named gets a neutral label, "Unnamed stop A", kept
//! with its position so the same place has the same label next week.

use crate::parse::{self, same_place, Line, Pos, Side};
use crate::places;
use gc_model::ParsedLine;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// The saved table.
pub const FILE_NAME: &str = "places.json";
pub const BOOK_VERSION: u32 = 1;

/// What named a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NameFrom {
    /// A delivery line with the marker's own ids.
    Delivery,
    /// A contract title (inferred).
    Title,
    /// Typed in by the player ("named by you").
    Hand,
    /// Read from a screenshot of the contract screen.
    Shot,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Known {
    pub pos: Pos,
    pub name: Option<String>,
    pub from: Option<NameFrom>,
    /// The number behind "Unnamed stop A", given while it had no name.
    pub tag: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlaceBook {
    pub version: u32,
    pub places: Vec<Known>,
    pub next_tag: u32,
}

/// True for text the game writes where a place name should be but is not
/// (seen on Neo's logs, 2026-12-16: "Destinationname" for Stanton Gateway).
pub fn is_placeholder(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    n == "destinationname" || n == "locationname" || n.contains(['~', '@', '<', '>', '=', '['])
}

/// 0 -> A, 25 -> Z, 26 -> AA.
pub fn letters(mut n: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (n % 26) as u8);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

impl PlaceBook {
    pub fn find(&self, pos: &Pos) -> Option<&Known> {
        self.places.iter().find(|k| same_place(&k.pos, pos))
    }

    fn find_mut(&mut self, pos: &Pos) -> Option<&mut Known> {
        self.places.iter_mut().find(|k| same_place(&k.pos, pos))
    }

    /// The learned name of the place at `pos`.
    pub fn name(&self, pos: &Pos) -> Option<(&str, NameFrom)> {
        let k = self.find(pos)?;
        Some((k.name.as_deref()?, k.from?))
    }

    /// "Unnamed stop A" for a place with a label and no name.
    pub fn label(&self, pos: &Pos) -> Option<String> {
        let k = self.find(pos)?;
        Some(format!("Unnamed stop {}", letters(k.tag?)))
    }

    /// Names learned so far.
    pub fn named(&self) -> usize {
        self.places.iter().filter(|k| k.name.is_some()).count()
    }

    /// Takes a name for `pos`; true when the table changed. The first
    /// delivery-line name stays, a title name only fills a gap, and the
    /// short form of the name held replaces it ("Checkmate" for "Checkmate
    /// at the L4 Lagrange of Pyro II": the game uses both for one place).
    pub fn learn(&mut self, pos: Pos, name: &str, from: NameFrom) -> bool {
        let name = name.trim();
        if name.is_empty() || places::is_generic_system(name) || is_placeholder(name) {
            return false;
        }
        // "Checkmate at the L4 Lagrange of Pyro II" is the long form of
        // "Checkmate".
        let long_of = |long: &str, short: &str| {
            long.len() > short.len()
                && long.is_char_boundary(short.len())
                && long[..short.len()].eq_ignore_ascii_case(short)
                && long[short.len()..].starts_with(' ')
        };
        match self.find_mut(&pos) {
            Some(k) => {
                let held = k.name.clone().unwrap_or_default();
                let (name, from) = match (k.from, from) {
                    (None, _) => (name, from),
                    // A delivery line confirms a title's name, or corrects it.
                    // It does the same for a name typed in by the player.
                    (
                        Some(NameFrom::Title | NameFrom::Hand | NameFrom::Shot),
                        NameFrom::Delivery,
                    ) if long_of(name, &held) || held.eq_ignore_ascii_case(name) => {
                        (held.as_str(), from)
                    }
                    (
                        Some(NameFrom::Title | NameFrom::Hand | NameFrom::Shot),
                        NameFrom::Delivery,
                    ) => (name, from),
                    // A screenshot's name beats a title's (inferred).
                    (Some(NameFrom::Title), NameFrom::Shot) if long_of(name, &held) => {
                        (held.as_str(), from)
                    }
                    (Some(NameFrom::Title), NameFrom::Shot) => (name, from),
                    // A title never changes a name the player typed.
                    (Some(NameFrom::Hand), _) => return false,
                    (Some(f), _) if long_of(&held, name) => (name, f),
                    _ => return false,
                };
                let better = k.name.as_deref() != Some(name) || k.from != Some(from);
                if better {
                    k.name = Some(name.to_string());
                    k.from = Some(from);
                }
                better
            }
            None => {
                self.places.push(Known {
                    pos,
                    name: Some(name.to_string()),
                    from: Some(from),
                    tag: None,
                });
                true
            }
        }
    }

    /// Names the place at `pos` by hand, or with `None` (or an empty name)
    /// takes a hand name away again. False when a delivery line already
    /// named the place, or nothing changes.
    pub fn name_by_hand(&mut self, pos: Pos, name: Option<&str>) -> bool {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        match (self.find_mut(&pos), name) {
            (Some(k), _) if k.from == Some(NameFrom::Delivery) => false,
            (Some(k), Some(n)) => {
                let same = k.name.as_deref() == Some(n) && k.from == Some(NameFrom::Hand);
                k.name = Some(n.to_string());
                k.from = Some(NameFrom::Hand);
                !same
            }
            (Some(k), None) if k.from == Some(NameFrom::Hand) => {
                k.name = None;
                k.from = None;
                true
            }
            (Some(_), None) | (None, None) => false,
            (None, Some(n)) => {
                self.places.push(Known {
                    pos,
                    name: Some(n.to_string()),
                    from: Some(NameFrom::Hand),
                    tag: None,
                });
                true
            }
        }
    }

    /// Puts back what the table held for `pos` (undo).
    pub fn put_back(&mut self, pos: Pos, was: Option<Known>) {
        self.places.retain(|k| !same_place(&k.pos, &pos));
        self.places.extend(was);
    }

    /// Gives an unnamed place its label number; true when the table changed.
    pub fn tag(&mut self, pos: Pos) -> bool {
        let next = self.next_tag;
        match self.find_mut(&pos) {
            Some(k) if k.name.is_some() || k.tag.is_some() => return false,
            Some(k) => k.tag = Some(next),
            None => self.places.push(Known {
                pos,
                tag: Some(next),
                ..Known::default()
            }),
        }
        self.next_tag += 1;
        true
    }
}

/// One name learned: where, what, and from which kind of line.
pub type Learned = (Pos, String, NameFrom);

/// Joins marker positions to names inside one game launch. Fed every line,
/// live or from an old log; cheap for lines that are not hauling lines.
/// Forgets everything at `Log started`: ids are not joined across launches.
#[derive(Debug, Default)]
pub struct Learner {
    /// (mission, objective id) -> marker position.
    pos: HashMap<(String, String), Pos>,
    /// (mission, drop-off id) -> place named by its delivery line.
    named: HashMap<(String, String), String>,
    /// mission -> each side and place its title names (an
    /// "<Place> > <Place>" title names both).
    title: HashMap<String, Vec<(bool, String)>>,
    /// (mission, is pickup) -> distinct positions on that side.
    sides: HashMap<(String, bool), Vec<Pos>>,
    /// Missions whose title rule should be looked at again.
    touched: BTreeSet<String>,
    out: Vec<Learned>,
}

/// More joins than one launch can hold: start over rather than grow.
const LEARNER_CAP: usize = 20_000;

impl Learner {
    pub fn line(&mut self, l: &ParsedLine) {
        match l.kind.as_str() {
            "session:start" => {
                self.settle();
                self.forget();
            }
            "mission:marker" => {
                let Some(id) = l
                    .str_field("missionId")
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty() && s != parse::ZERO_GUID)
                else {
                    return;
                };
                let Some(k) = parse::marker(&l.raw) else {
                    return;
                };
                let Some(pos) = k.pos else { return };
                let pickup = k.side == Side::Pickup;
                let side = self.sides.entry((id.clone(), pickup)).or_default();
                if !side.iter().any(|p| same_place(p, &pos)) {
                    side.push(pos);
                }
                let key = (id.clone(), k.key);
                if let Some(name) = self.named.get(&key) {
                    self.out.push((pos, name.clone(), NameFrom::Delivery));
                }
                self.pos.insert(key, pos);
                self.touched.insert(id);
            }
            // Accept and delivery lines are HUD notifications.
            _ if !l.raw.contains("<SHUDEvent_OnNotification>") => return,
            _ => match parse::line(&l.raw) {
                Some(Line::Deliver(d)) => {
                    if places::is_generic_system(&d.destination) || is_placeholder(&d.destination) {
                        return;
                    }
                    let key = (d.mission_id, d.drop_key);
                    if let Some(pos) = self.pos.get(&key) {
                        self.out
                            .push((*pos, d.destination.clone(), NameFrom::Delivery));
                    }
                    self.named.insert(key, d.destination);
                }
                Some(Line::Accept(a)) => {
                    let named: Vec<(bool, String)> = [(true, a.pickup), (false, a.dropoff)]
                        .into_iter()
                        .filter_map(|(side, n)| Some((side, n?)))
                        .collect();
                    if !named.is_empty() {
                        self.title.insert(a.mission_id.clone(), named);
                        self.touched.insert(a.mission_id);
                    }
                }
                _ => {}
            },
        }
        if self.pos.len() + self.named.len() > LEARNER_CAP {
            self.settle();
            self.forget();
        }
    }

    fn forget(&mut self) {
        self.pos.clear();
        self.named.clear();
        self.title.clear();
        self.sides.clear();
        self.touched.clear();
    }

    /// The title rule, for missions touched since the last call. Run at the
    /// end of a batch of lines, so every marker written at accept is in.
    fn settle(&mut self) {
        for id in std::mem::take(&mut self.touched) {
            let Some(named) = self.title.get(&id) else {
                continue;
            };
            for (pickup, name) in named {
                if let Some([pos]) = self.sides.get(&(id.clone(), *pickup)).map(Vec::as_slice) {
                    self.out.push((*pos, name.clone(), NameFrom::Title));
                }
            }
        }
    }

    /// What was learned since the last call.
    pub fn flush(&mut self) -> Vec<Learned> {
        self.settle();
        std::mem::take(&mut self.out)
    }
}
