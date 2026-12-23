//! The board by location (PICKUP H2, Neo 2026-12-16: "flip the board view
//! to destination so I know how much I need to drop off/pickup by
//! location"): every open contract's pickups and drop-offs, grouped by
//! place.
//!
//! A place is the position on a stop's marker line (same position, same
//! place: verified on Neo's logs, see [`crate::parse::Pos`]). Its name
//! comes from the table learned on this PC ([`crate::known`]), else from
//! this contract's own delivery line or title, else it shows as "Unnamed
//! stop A". Stops with neither a position nor a name share one group.
//!
//! No distances: positions are local to their zone, so places are listed,
//! not ordered by how far apart they are.

use crate::board::{not_log_note, AmountFrom, Board, Mission};
use crate::known::{NameFrom, PlaceBook};
use crate::parse::{same_place, Pos};
use crate::places;

/// Where a place's name came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NameSource {
    /// A delivery line in the log named it.
    Delivery,
    /// The player typed the name in.
    Hand,
    /// Read from a screenshot of the contract screen.
    Shot,
    /// A contract title named it (inferred).
    Title,
    /// The log never named this position.
    Unnamed,
    /// The log gave neither a position nor a name.
    NotInLog,
}

impl NameSource {
    pub fn label(self) -> &'static str {
        match self {
            NameSource::Delivery => "Name from a delivery line in your game log.",
            NameSource::Hand => {
                "Named by you. A name from a delivery line in your game log replaces it."
            }
            NameSource::Shot => {
                "Name read from your contract screenshot. A name from a delivery line in your game log replaces it."
            }
            NameSource::Title => "Name from a contract title in your game log (inferred).",
            NameSource::Unnamed => {
                "The log has no name for this place. It is told apart by its map marker's \
                 position; it gets its name the first time a delivery line names it."
            }
            NameSource::NotInLog => {
                "The log gave no position or name for these stops. Resync re-reads the \
                 markers of open contracts."
            }
        }
    }
}

/// One line of work at a place: a contract's pickup, or one drop-off stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub mission_id: String,
    /// The drop-off's id (empty for a pickup row).
    pub drop_key: String,
    pub contract: String,
    pub commodity: Option<String>,
    /// `commodity` was read from a contract screenshot.
    pub cargo_shot: bool,
    /// SCU here, where known (a pickup: the sum of the contract's stops).
    pub scu: Option<u32>,
    /// How much of `scu` is not from the log (typed in, or read from a
    /// screenshot).
    pub scu_typed: u32,
    /// How much of `scu_typed` was read from a screenshot.
    pub scu_shot: u32,
    /// The amount a screenshot showed, when it differs from the one the
    /// player typed in (which is kept). Drop-off rows only.
    pub scu_seen: Option<u32>,
    /// Stops of this row with no amount in the log or typed in.
    pub no_amount: usize,
    pub done: bool,
    /// Pickup objectives completed and seen (pickup rows).
    pub progress: Option<(usize, usize)>,
    /// The game last touched this stop.
    pub tracked: bool,
    pub carried_over: bool,
}

impl Row {
    /// "75 SCU (from the log)", "75 SCU (typed in)", "SCU not in the log".
    pub fn amount_text(&self) -> String {
        let more = match self.no_amount {
            0 => String::new(),
            n if self.scu.is_some() => format!(" + {n} stop(s) with no amount"),
            _ => String::new(),
        };
        match self.scu {
            Some(s) if self.scu_typed == 0 => format!("{s} SCU (from the log){more}"),
            Some(s) if self.scu_typed >= s => {
                format!("{s} SCU ({}){more}", not_log_note(s, self.scu_shot))
            }
            Some(s) => format!(
                "{s} SCU ({} {}){more}",
                self.scu_typed,
                not_log_note(self.scu_typed, self.scu_shot)
            ),
            None => "SCU not in the log".to_string(),
        }
    }
}

/// SCU still to move on one side of a place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    /// Rows not done.
    pub open: usize,
    pub scu: u32,
    /// The part of `scu` not from the log.
    pub typed: u32,
    /// The part of `typed` read from screenshots.
    pub shot: u32,
    /// Open stops with no amount.
    pub no_amount: usize,
}

impl Totals {
    fn of(rows: &[Row]) -> Totals {
        let mut t = Totals::default();
        for r in rows.iter().filter(|r| !r.done) {
            t.open += 1;
            t.scu += r.scu.unwrap_or(0);
            t.typed += r.scu_typed;
            t.shot += r.scu_shot;
            t.no_amount += r.no_amount;
        }
        t
    }

    /// "150 SCU (75 typed in) + 1 stop(s) with no amount in the log", "all done".
    pub fn text(&self) -> String {
        if self.open == 0 {
            return "all done".to_string();
        }
        let mut s = match (self.scu, self.no_amount) {
            (0, 0) => "0 SCU".to_string(),
            (0, _) => String::new(),
            (n, _) => format!("{n} SCU"),
        };
        if self.typed > 0 {
            s.push_str(&format!(
                " ({} {})",
                self.typed,
                not_log_note(self.typed, self.shot)
            ));
        }
        if self.no_amount > 0 {
            if !s.is_empty() {
                s.push_str(" + ");
            }
            s.push_str(&format!(
                "{} stop(s) with no amount in the log",
                self.no_amount
            ));
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The name, or "Unnamed stop A".
    pub label: String,
    pub source: NameSource,
    pub body: Option<String>,
    pub pos: Option<Pos>,
    pub pickups: Vec<Row>,
    pub dropoffs: Vec<Row>,
}

impl Place {
    pub fn pickup_totals(&self) -> Totals {
        Totals::of(&self.pickups)
    }

    pub fn dropoff_totals(&self) -> Totals {
        Totals::of(&self.dropoffs)
    }

    /// Anything left to do here.
    pub fn open(&self) -> bool {
        self.pickup_totals().open + self.dropoff_totals().open > 0
    }
}

/// A stop's place as far as the log and the learned table tell.
struct Spot {
    pos: Option<Pos>,
    name: Option<(String, NameSource)>,
}

fn spot(book: &PlaceBook, pos: Option<Pos>, own: Option<(String, NameSource)>) -> Spot {
    let learned = pos.as_ref().and_then(|p| book.name(p)).map(|(n, f)| {
        let from = match f {
            NameFrom::Delivery => NameSource::Delivery,
            NameFrom::Title => NameSource::Title,
            NameFrom::Hand => NameSource::Hand,
            NameFrom::Shot => NameSource::Shot,
        };
        (n.to_string(), from)
    });
    // A delivery-line name beats a title name, whichever table it is in.
    let name = match (learned, own) {
        (Some(l), Some(o)) if o.1 < l.1 => Some(o),
        (Some(l), _) => Some(l),
        (None, o) => o,
    };
    Spot { pos, name }
}

fn slot<'a>(places: &'a mut Vec<Place>, book: &PlaceBook, s: Spot) -> &'a mut Place {
    let by_pos = s.pos.as_ref().and_then(|p| {
        places
            .iter()
            .position(|x| x.pos.as_ref().is_some_and(|q| same_place(p, q)))
    });
    let by_name = || {
        let (n, _) = s.name.as_ref()?;
        places.iter().position(|x| {
            x.source <= NameSource::Title
                && x.label.eq_ignore_ascii_case(n)
                // Two positions are two places, even under one name.
                && (x.pos.is_none() || s.pos.is_none())
        })
    };
    let nowhere = || {
        (s.pos.is_none() && s.name.is_none())
            .then(|| places.iter().position(|x| x.source == NameSource::NotInLog))
            .flatten()
    };
    if let Some(i) = by_pos.or_else(by_name).or_else(nowhere) {
        let p = &mut places[i];
        if p.pos.is_none() {
            p.pos = s.pos;
        }
        if let Some((n, src)) = s.name {
            if src < p.source {
                p.body = places::body_of_station(&n);
                p.label = n;
                p.source = src;
            }
        }
        return p;
    }
    let (label, source) = match (s.name, s.pos.as_ref()) {
        (Some((n, src)), _) => (n, src),
        (None, Some(p)) => (
            book.label(p).unwrap_or_else(|| "Unnamed stop".to_string()),
            NameSource::Unnamed,
        ),
        (None, None) => ("Place not in the log".to_string(), NameSource::NotInLog),
    };
    places.push(Place {
        body: (source <= NameSource::Title)
            .then(|| places::body_of_station(&label))
            .flatten(),
        label,
        source,
        pos: s.pos,
        pickups: Vec::new(),
        dropoffs: Vec::new(),
    });
    places.last_mut().expect("just pushed")
}

fn pickup_rows(board: &Board, book: &PlaceBook, m: &Mission, places: &mut Vec<Place>) {
    if m.pickups.is_empty() && m.pickup.is_none() {
        return;
    }
    // Distinct pickup positions; an objective with no marker of its own (a
    // one-pickup, two-drop contract has two pickup objectives and one
    // marker) counts at the first.
    let mut spots: Vec<Option<Pos>> = Vec::new();
    for p in m.pickup_pos.values() {
        if !spots.iter().flatten().any(|q| same_place(p, q)) {
            spots.push(Some(*p));
        }
    }
    if spots.is_empty() {
        spots.push(None);
    }
    let single = spots.len() == 1;
    let amounts: Vec<_> = m.parcels.values().map(|p| p.amount()).collect();
    let scu: u32 = amounts.iter().flatten().map(|a| a.0).sum();
    let typed: u32 = amounts
        .iter()
        .flatten()
        .filter(|a| a.1 != AmountFrom::Log)
        .map(|a| a.0)
        .sum();
    let shot: u32 = amounts
        .iter()
        .flatten()
        .filter(|a| a.1 == AmountFrom::Shot)
        .map(|a| a.0)
        .sum();
    let unknown = amounts.iter().filter(|a| a.is_none()).count();
    let cargo = m.parcels.values().find(|p| !p.commodity.is_empty());
    for (i, pos) in spots.iter().enumerate() {
        let here = |id: &String| match m.pickup_pos.get(id) {
            Some(p) => pos.as_ref().is_some_and(|q| same_place(p, q)),
            None => i == 0,
        };
        let seen = m.pickups.iter().filter(|(id, _)| here(id)).count();
        let done = m.pickups.iter().filter(|(id, d)| here(id) && **d).count();
        let from = if m.pickup_shot {
            NameSource::Shot
        } else {
            NameSource::Title
        };
        let own = m.pickup.clone().filter(|_| single).map(|n| (n, from));
        let row = Row {
            mission_id: m.mission_id.clone(),
            drop_key: String::new(),
            contract: m.contract_type(),
            commodity: cargo
                .map(|p| p.commodity.clone())
                .or_else(|| m.commodity.clone()),
            cargo_shot: cargo.is_some_and(|p| p.cargo_shot),
            // The log does not split a contract's cargo between pickups.
            scu: (single && scu > 0).then_some(scu),
            scu_typed: if single { typed } else { 0 },
            scu_shot: if single { shot } else { 0 },
            scu_seen: None,
            no_amount: if single {
                unknown.max(usize::from(amounts.is_empty()))
            } else {
                1
            },
            done: seen > 0 && done == seen,
            progress: Some((done, seen)),
            tracked: false,
            carried_over: board.carried_over(m),
        };
        slot(places, book, spot(book, *pos, own)).pickups.push(row);
    }
}

/// Every open contract's pickups and drop-offs by place: places with work
/// left first, named before unnamed, then by planet and name.
pub fn by_place(board: &Board, book: &PlaceBook) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::new();
    for m in board.missions.values().filter(|m| m.outcome().is_none()) {
        pickup_rows(board, book, m, &mut places);
        for p in m.parcels.values() {
            let own = p
                .station
                .clone()
                .filter(|s| !places::is_generic_system(s))
                .map(|s| (s, NameSource::Delivery))
                // The title's one destination stands for every stop the log
                // does not name (Neo, 2026-12-23), as on the Next card.
                // It is only shown: `Board` still learns a place's name
                // from the title of one-stop contracts alone.
                .or_else(|| Some((m.title_dropoff.clone()?, NameSource::Title)));
            let amount = p.amount();
            let row = Row {
                mission_id: m.mission_id.clone(),
                drop_key: p.drop_key.clone(),
                contract: m.contract_type(),
                commodity: Some(p.commodity.clone())
                    .filter(|c| !c.is_empty())
                    .or_else(|| m.commodity.clone()),
                cargo_shot: !p.commodity.is_empty() && p.cargo_shot,
                scu: amount.map(|a| a.0),
                scu_typed: amount.filter(|a| a.1 != AmountFrom::Log).map_or(0, |a| a.0),
                scu_shot: amount
                    .filter(|a| a.1 == AmountFrom::Shot)
                    .map_or(0, |a| a.0),
                scu_seen: p.shot_differs(),
                no_amount: usize::from(amount.is_none()),
                done: p.done(),
                progress: None,
                tracked: board
                    .tracked
                    .as_ref()
                    .is_some_and(|t| t.is_parcel(&m.mission_id, &p.drop_key)),
                carried_over: board.carried_over(m),
            };
            slot(&mut places, book, spot(book, p.pos, own))
                .dropoffs
                .push(row);
        }
    }
    places.sort_by(|a, b| {
        b.open()
            .cmp(&a.open())
            .then(a.source.cmp(&b.source))
            .then_with(|| places::rank(a.body.as_deref()).cmp(&places::rank(b.body.as_deref())))
            .then_with(|| a.label.cmp(&b.label))
    });
    places
}

/// The place label of each drop-off stop: (mission id, drop-off id) ->
/// label, so other views name a stop the same way.
pub fn stop_labels(places: &[Place]) -> std::collections::HashMap<(String, String), String> {
    places
        .iter()
        .filter(|p| p.source != NameSource::NotInLog)
        .flat_map(|p| {
            p.dropoffs
                .iter()
                .map(|r| ((r.mission_id.clone(), r.drop_key.clone()), p.label.clone()))
        })
        .collect()
}

/// The drop-off stops whose place a contract screenshot named:
/// (mission id, drop-off id).
pub fn shot_stops(places: &[Place]) -> std::collections::HashSet<(String, String)> {
    places
        .iter()
        .filter(|p| p.source == NameSource::Shot)
        .flat_map(|p| {
            p.dropoffs
                .iter()
                .map(|r| (r.mission_id.clone(), r.drop_key.clone()))
        })
        .collect()
}
