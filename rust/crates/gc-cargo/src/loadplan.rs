//! Where each contract's boxes go on the ship's grids (part 4 of
//! `rust/docs/cargo-load-planner.md`).
//!
//! Rules (suggested placement, the player can move boxes):
//! - the last drop-off goes deepest (furthest from the grid's loading side:
//!   the ramp by default, or the side the player picked for that grid:
//!   rear, front, port, starboard, top or below), the first nearest it:
//!   contracts are placed in reverse stop order, each box at the deepest
//!   free spot, lowest first;
//! - a box stacks only where it sits fully on boxes below (RSI design notes);
//!   a grid loaded from below fills from its top face down instead (our
//!   assumption, not checked in game);
//! - boxes are no bigger than the grid's largest box;
//! - a one-cell gap around each contract's load, unless that contract (or
//!   the whole ship) is set to "tight load";
//! - what does not fit is listed, with which contracts to leave for a
//!   second trip.
//!
//! Boxes already placed (an earlier plan, or moved by the player) stay where
//! they are while they still fit, so a delivery clears its boxes without
//! moving the others.
//!
//! Cells: 1 cell = 1 SCU. Box shapes (wiki, verified): 1 SCU 1x1x1, 2 SCU
//! 2x1x1, 8 SCU 2x2x2, 16 SCU 4x2x2, 24 SCU 6x2x2, 32 SCU 8x2x2. The 4 SCU
//! shape is not confirmed, so no 4 SCU box is planned.

use crate::layouts::{Layout, Ramp, Side};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// The saved plan, under `data_dir/cargo`.
pub const FILE_NAME: &str = "loadplan.json";

/// Box sizes planned, largest first.
pub const SIZES: [u32; 6] = [32, 24, 16, 8, 2, 1];

/// A box's shape: (long side, short side, height) in cells.
pub fn shape(scu: u32) -> (u32, u32, u32) {
    match scu {
        32 => (8, 2, 2),
        24 => (6, 2, 2),
        16 => (4, 2, 2),
        8 => (2, 2, 2),
        2 => (2, 1, 1),
        _ => (1, 1, 1),
    }
}

/// `scu` as boxes no bigger than `max_box`, largest first.
pub fn split(mut scu: u32, max_box: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for s in SIZES.iter().copied().filter(|s| *s <= max_box.max(1)) {
        while scu >= s {
            out.push(s);
            scu -= s;
        }
    }
    out
}

/// One contract's cargo for one drop-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub mission_id: String,
    pub drop_key: String,
    pub contract: String,
    pub commodity: Option<String>,
    pub scu: u32,
    /// The stop it is dropped at (0 = first).
    pub rank: usize,
    /// The drop-off's place label.
    pub stop: String,
}

/// A box in place. `x`, `y`, `z` are in the grid's own cells (across, up,
/// along); `dx`, `dy`, `dz` its size along those.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placed {
    pub mission_id: String,
    pub drop_key: String,
    /// The box's number within its drop-off (0 = largest).
    pub n: usize,
    pub scu: u32,
    pub grid: usize,
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub dx: u32,
    pub dy: u32,
    pub dz: u32,
    /// Moved by the player.
    #[serde(default)]
    pub moved: bool,
}

/// What the planner made of the load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub boxes: Vec<Placed>,
    /// Items with boxes that did not fit: (item index, SCU left over).
    pub short: Vec<(usize, u32)>,
    /// Contracts to leave for a second trip, in the order to leave them.
    pub leave: Vec<String>,
}

impl Plan {
    pub fn fits(&self) -> bool {
        self.short.is_empty()
    }
}

/// Cells taken, per grid: the contract (mission) index in each cell.
struct Space<'a> {
    layout: &'a Layout,
    cells: Vec<Vec<Option<usize>>>,
}

impl<'a> Space<'a> {
    fn new(layout: &'a Layout) -> Self {
        let cells = layout
            .grids
            .iter()
            .map(|g| vec![None; (g.w * g.l * g.h) as usize])
            .collect();
        Space { layout, cells }
    }

    fn at(&self, g: usize, x: i64, y: i64, z: i64) -> Option<Option<usize>> {
        let gr = &self.layout.grids[g];
        if x < 0 || y < 0 || z < 0 || x >= gr.w as i64 || y >= gr.h as i64 || z >= gr.l as i64 {
            return None;
        }
        let i = (y as u32 * gr.l * gr.w + z as u32 * gr.w + x as u32) as usize;
        Some(self.cells[g][i])
    }

    fn set(&mut self, b: &Placed, owner: Option<usize>) {
        let gr = &self.layout.grids[b.grid];
        for y in b.y..b.y + b.dy {
            for z in b.z..b.z + b.dz {
                for x in b.x..b.x + b.dx {
                    let i = (y * gr.l * gr.w + z * gr.w + x) as usize;
                    self.cells[b.grid][i] = owner;
                }
            }
        }
    }

    /// `b` fits: inside its grid, on free cells, fully supported, and (unless
    /// `tight`) no face touching another contract's box.
    fn fits(&self, b: &Placed, owner: usize, tight: &dyn Fn(usize) -> bool) -> bool {
        let Some(gr) = self.layout.grids.get(b.grid) else {
            return false;
        };
        if b.x + b.dx > gr.w || b.z + b.dz > gr.l || b.y + b.dy > gr.h {
            return false;
        }
        for y in b.y..b.y + b.dy {
            for z in b.z..b.z + b.dz {
                for x in b.x..b.x + b.dx {
                    if self.at(b.grid, x as i64, y as i64, z as i64) != Some(None) {
                        return false;
                    }
                }
            }
        }
        // Support: the deck or full boxes below; a grid loaded from below
        // hangs from its top face instead.
        let under = if self.layout.side(b.grid) == Side::Below {
            (b.y + b.dy < gr.h).then_some(b.y as i64 + b.dy as i64)
        } else {
            (b.y > 0).then_some(b.y as i64 - 1)
        };
        if let Some(sy) = under {
            for z in b.z..b.z + b.dz {
                for x in b.x..b.x + b.dx {
                    if !matches!(self.at(b.grid, x as i64, sy, z as i64), Some(Some(_))) {
                        return false;
                    }
                }
            }
        }
        if !tight(owner) {
            let (x0, y0, z0) = (b.x as i64, b.y as i64, b.z as i64);
            let (x1, y1, z1) = (x0 + b.dx as i64, y0 + b.dy as i64, z0 + b.dz as i64);
            let touches = |x: i64, y: i64, z: i64| matches!(self.at(b.grid, x, y, z), Some(Some(o)) if o != owner && !tight(o));
            for y in y0..y1 {
                for z in z0..z1 {
                    if touches(x0 - 1, y, z) || touches(x1, y, z) {
                        return false;
                    }
                }
                for x in x0..x1 {
                    if touches(x, y, z0 - 1) || touches(x, y, z1) {
                        return false;
                    }
                }
            }
            for z in z0..z1 {
                for x in x0..x1 {
                    if touches(x, y0 - 1, z) || touches(x, y1, z) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// The ship's extent: (max x, max z) over all grids, in cells.
pub fn extent(layout: &Layout) -> (u32, u32, u32) {
    let mx = layout.grids.iter().map(|g| g.x + g.w).max().unwrap_or(0);
    let my = layout.grids.iter().map(|g| g.y + g.h).max().unwrap_or(0);
    let mz = layout.grids.iter().map(|g| g.z + g.l).max().unwrap_or(0);
    (mx, my, mz)
}

/// How far a point (ship cells, doubled to keep halves whole) in grid `g`
/// is from that grid's loading side: larger is deeper.
fn depth(layout: &Layout, g: usize, x2: u32, y2: u32, z2: u32) -> i64 {
    let (mx, my, mz) = extent(layout);
    match layout.side(g) {
        Side::Rear => z2 as i64,
        Side::Front => (mz * 2) as i64 - z2 as i64,
        Side::Port => x2 as i64,
        Side::Starboard => (mx * 2) as i64 - x2 as i64,
        Side::Top => (my * 2) as i64 - y2 as i64,
        Side::Below => y2 as i64,
    }
}

/// Lowest first, or highest first in a grid that fills from its top face.
fn fill_key(layout: &Layout, b: &Placed) -> u32 {
    let h = layout.grids.get(b.grid).map_or(0, |g| g.h);
    if layout.side(b.grid) == Side::Below {
        h.saturating_sub(b.y + b.dy)
    } else {
        b.y
    }
}

/// Plans `items` on `layout`. `keep` are boxes placed before (kept while they
/// still fit); `tight` lists contracts packed with no gap; `all_tight`
/// packs the whole ship with no gap.
pub fn plan(
    layout: &Layout,
    items: &[Item],
    keep: &[Placed],
    tight: &HashSet<String>,
    all_tight: bool,
) -> Plan {
    let mut space = Space::new(layout);
    // Contracts by index, for the cells.
    let mut owners: Vec<String> = Vec::new();
    let owner = |m: &str, owners: &mut Vec<String>| -> usize {
        match owners.iter().position(|o| o == m) {
            Some(i) => i,
            None => {
                owners.push(m.to_string());
                owners.len() - 1
            }
        }
    };
    for it in items {
        owner(&it.mission_id, &mut owners);
    }
    let is_tight = |o: usize| all_tight || owners.get(o).is_some_and(|m| tight.contains(m));
    let max_box = layout.grids.iter().map(|g| g.max_box).max().unwrap_or(1);
    let mut out = Plan::default();
    // SCU already in place per item, and its next box number.
    let mut have: Vec<(u32, usize)> = vec![(0, 0); items.len()];
    // Boxes kept from before, lowest first so stacks find their support.
    let mut kept: Vec<&Placed> = keep.iter().collect();
    kept.sort_by_key(|b| fill_key(layout, b));
    for b in kept {
        let Some(i) = items
            .iter()
            .position(|it| it.mission_id == b.mission_id && it.drop_key == b.drop_key)
        else {
            continue;
        };
        if have[i].0 + b.scu > items[i].scu || b.scu > max_box {
            continue;
        }
        let o = owners.iter().position(|m| *m == b.mission_id).unwrap_or(0);
        // Kept boxes ignore the gap: the player put them there.
        if space.fits(b, o, &|_| true) {
            space.set(b, Some(o));
            have[i].0 += b.scu;
            have[i].1 = have[i].1.max(b.n + 1);
            out.boxes.push(b.clone());
        }
    }
    // The rest: last drop-off first, bigger loads first. A box with no
    // room is tried again as smaller boxes.
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|a, b| {
        items[*b]
            .rank
            .cmp(&items[*a].rank)
            .then(items[*b].scu.cmp(&items[*a].scu))
    });
    for i in order {
        let it = &items[i];
        let o = owners.iter().position(|m| *m == it.mission_id).unwrap_or(0);
        let mut left = 0;
        let mut n = have[i].1;
        let mut queue: std::collections::VecDeque<u32> =
            split(it.scu.saturating_sub(have[i].0), max_box).into();
        while let Some(scu) = queue.pop_front() {
            match best_spot(&space, layout, scu, o, &is_tight) {
                Some((g, x, y, z, dx, dy, dz)) => {
                    let b = Placed {
                        mission_id: it.mission_id.clone(),
                        drop_key: it.drop_key.clone(),
                        n,
                        scu,
                        grid: g,
                        x,
                        y,
                        z,
                        dx,
                        dy,
                        dz,
                        moved: false,
                    };
                    n += 1;
                    space.set(&b, Some(o));
                    out.boxes.push(b);
                }
                None => match SIZES.iter().copied().find(|s| *s < scu) {
                    Some(smaller) => {
                        for s in split(scu, smaller).into_iter().rev() {
                            queue.push_front(s);
                        }
                    }
                    None => left += scu,
                },
            }
        }
        if left > 0 {
            out.short.push((i, left));
        }
    }
    // Leave the contracts that did not fit, first-placed (deepest) last:
    // the ones dropped first are the cheapest to bring on a second trip.
    let mut leave: Vec<(usize, String)> = Vec::new();
    for (i, _) in &out.short {
        let c = &items[*i].contract;
        if !leave.iter().any(|(_, l)| l == c) {
            leave.push((items[*i].rank, c.clone()));
        }
    }
    leave.sort();
    out.leave = leave.into_iter().map(|(_, c)| c).collect();
    out
}

type Spot = (usize, u32, u32, u32, u32, u32, u32);

/// The deepest, lowest free spot for one box of `scu`, either way round.
fn best_spot(
    space: &Space<'_>,
    layout: &Layout,
    scu: u32,
    owner: usize,
    tight: &dyn Fn(usize) -> bool,
) -> Option<Spot> {
    let (long, short, h) = shape(scu);
    let mut best: Option<((i64, i64, i64, i64), Spot)> = None;
    for (g, gr) in layout.grids.iter().enumerate() {
        if gr.max_box < scu {
            continue;
        }
        let turns = if long == short {
            vec![(long, short)]
        } else {
            vec![(short, long), (long, short)]
        };
        for (dx, dz) in turns {
            if dx > gr.w || dz > gr.l || h > gr.h {
                continue;
            }
            for y in 0..=gr.h - h {
                for z in 0..=gr.l - dz {
                    for x in 0..=gr.w - dx {
                        let b = Placed {
                            mission_id: String::new(),
                            drop_key: String::new(),
                            n: 0,
                            scu,
                            grid: g,
                            x,
                            y,
                            z,
                            dx,
                            dy: h,
                            dz,
                            moved: false,
                        };
                        // Deepest (centre), then lowest (highest in a grid
                        // that fills from the top), then towards port.
                        let cx2 = (gr.x + x) * 2 + dx;
                        let cy2 = (gr.y + y) * 2 + h;
                        let cz2 = (gr.z + z) * 2 + dz;
                        let low = if layout.side(g) == Side::Below {
                            (gr.y + y) as i64
                        } else {
                            -((gr.y + y) as i64)
                        };
                        let score = (
                            depth(layout, g, cx2, cy2, cz2),
                            low,
                            -(cx2 as i64),
                            -(g as i64),
                        );
                        if best.as_ref().is_some_and(|(s, _)| *s >= score) {
                            continue;
                        }
                        if space.fits(&b, owner, tight) {
                            best = Some((score, (g, x, y, z, dx, h, dz)));
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, s)| s)
}

/// Moves box `key` to `(grid, x, z)` at the lowest height it can sit on,
/// keeping its size (turned when `turn`). Every other box stays. Returns the
/// boxes with the move, or why not.
pub fn move_box(
    layout: &Layout,
    boxes: &[Placed],
    key: (&str, &str, usize),
    to: (usize, u32, u32),
    turn: bool,
) -> Result<Vec<Placed>, &'static str> {
    let idx = boxes
        .iter()
        .position(|b| (b.mission_id.as_str(), b.drop_key.as_str(), b.n) == key)
        .ok_or("that box is not in the plan")?;
    let mut space = Space::new(layout);
    let mut owners: HashMap<&str, usize> = HashMap::new();
    let mut sorted: Vec<usize> = (0..boxes.len()).filter(|i| *i != idx).collect();
    sorted.sort_by_key(|i| fill_key(layout, &boxes[*i]));
    for i in sorted {
        let n = owners.len();
        let o = *owners.entry(boxes[i].mission_id.as_str()).or_insert(n);
        space.set(&boxes[i], Some(o));
    }
    let mut b = boxes[idx].clone();
    if turn {
        std::mem::swap(&mut b.dx, &mut b.dz);
    }
    b.grid = to.0;
    b.x = to.1;
    b.z = to.2;
    b.moved = true;
    let gr = layout.grids.get(to.0).ok_or("no such grid")?;
    if b.x + b.dx > gr.w || b.z + b.dz > gr.l {
        return Err("it does not fit inside the grid there");
    }
    if b.scu > gr.max_box {
        return Err("that grid does not take a box that big");
    }
    let n = owners.len();
    let o = *owners.entry(b.mission_id.as_str()).or_insert(n);
    let top = gr.h.saturating_sub(b.dy);
    let heights: Vec<u32> = if layout.side(to.0) == Side::Below {
        (0..=top).rev().collect()
    } else {
        (0..=top).collect()
    };
    for y in heights {
        b.y = y;
        if space.fits(&b, o, &|_| true) {
            let mut out = boxes.to_vec();
            out[idx] = b;
            return Ok(out);
        }
    }
    Err("there is no room there, or nothing under it to stand on")
}

/// Where a contract's boxes sit, in words: "Grid 1, rear, port side" or "by
/// the ramp".
pub fn where_words(layout: &Layout, boxes: &[&Placed]) -> Option<String> {
    let first = boxes.first()?;
    let (mx, my, mz) = extent(layout);
    let mut grids: Vec<usize> = boxes.iter().map(|b| b.grid).collect();
    grids.sort();
    grids.dedup();
    let n = boxes.len() as f64;
    let mean = |f: &dyn Fn(&Placed) -> f64| boxes.iter().map(|b| f(b)).sum::<f64>() / n;
    let cx = mean(&|b| (layout.grids[b.grid].x + b.x) as f64 + b.dx as f64 / 2.0);
    let cy = mean(&|b| (layout.grids[b.grid].y + b.y) as f64 + b.dy as f64 / 2.0);
    let cz = mean(&|b| (layout.grids[b.grid].z + b.z) as f64 + b.dz as f64 / 2.0);
    let third = |v: f64, max: u32| -> usize {
        if max == 0 {
            1
        } else {
            ((v / max as f64) * 3.0).floor().clamp(0.0, 2.0) as usize
        }
    };
    // Near the loading side: "by the ramp", "by the door", or "by the
    // loading side" when the player set it for this grid.
    let side = layout.side(first.grid);
    let by = match (layout.grids[first.grid].load_from, layout.ramp) {
        (None, Ramp::Stern | Ramp::Bow) => "by the ramp",
        (None, Ramp::Port | Ramp::Starboard) => "by the door",
        _ => "by the loading side",
    };
    let (tz, tx) = (third(cz, mz), third(cx, mx));
    let upper = my > 2 && cy > my as f64 / 2.0;
    let along = match (side, tz) {
        (Side::Rear, 0) => format!("{by} (rear)"),
        (Side::Front, 2) => format!("{by} (front)"),
        (_, 0) => "rear".into(),
        (_, 1) => "middle".into(),
        _ => "front".into(),
    };
    let across = match (side, tx) {
        (Side::Port, 0) => format!("port side, {by}"),
        (Side::Starboard, 2) => format!("starboard side, {by}"),
        (_, 0) => "port side".into(),
        (_, 1) => "centre".into(),
        _ => "starboard side".into(),
    };
    let up = match side {
        Side::Top if upper => format!(", upper, {by} (top)"),
        Side::Top if my <= 2 => format!(", {by} (top)"),
        Side::Below if my <= 2 => format!(", {by} (below)"),
        Side::Below if !upper => format!(", lower, {by} (below)"),
        _ if upper => ", upper".into(),
        _ => String::new(),
    };
    let grid = if grids.len() == 1 {
        format!("Grid {}", first.grid + 1)
    } else {
        format!(
            "Grids {}",
            grids
                .iter()
                .map(|g| (g + 1).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    Some(format!("{grid}, {along}, {across}{up}"))
}

/// The saved plan: the ship it is for, the boxes, the tight-load choices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub model: String,
    pub boxes: Vec<Placed>,
    pub tight: Vec<String>,
    pub all_tight: bool,
    /// The loading side picked per grid, by ship model (none: the ramp).
    pub sides: std::collections::BTreeMap<String, Vec<Option<Side>>>,
}

/// Commodity groups for box colours. Violet (screenshot) and amber (needs
/// you) are left out on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Waste,
    Metals,
    Gases,
    Food,
    Medical,
    Minerals,
    Chemicals,
    Other,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Waste => "waste and scrap",
            Kind::Metals => "metals",
            Kind::Gases => "gases",
            Kind::Food => "food and water",
            Kind::Medical => "medical",
            Kind::Minerals => "minerals and ore",
            Kind::Chemicals => "chemicals and farming",
            Kind::Other => "other goods",
        }
    }

    /// RGB.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Kind::Waste => [0x9a, 0x74, 0x4f],
            Kind::Metals => [0x6f, 0x9b, 0xd1],
            Kind::Gases => [0x3c, 0xc7, 0xd6],
            Kind::Food => [0x5c, 0xb8, 0x5c],
            Kind::Medical => [0xe0, 0x6a, 0x6a],
            Kind::Minerals => [0x8f, 0xa8, 0xa0],
            Kind::Chemicals => [0xa3, 0xb3, 0x4a],
            Kind::Other => [0x9a, 0xa3, 0xb2],
        }
    }
}

/// The group a commodity name falls in (by words in its name; inferred).
pub fn kind(commodity: Option<&str>) -> Kind {
    let c = commodity.unwrap_or("").to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| c.contains(w));
    if any(&["waste", "scrap", "recycl", "garbage", "salvage"]) {
        Kind::Waste
    } else if any(&[
        "medic", "stims", "pharma", "drug", "vaccin", "bandage", "medpen",
    ]) {
        Kind::Medical
    } else if any(&[
        "hydrogen", "nitrogen", "oxygen", "fluorine", "chlorine", "helium", "methane", "argon",
        "gas", "iodine",
    ]) {
        Kind::Gases
    } else if any(&[
        "food", "water", "produce", "grain", "meat", "fruit", "vegetab", "coffee", "sweet",
        "ration", "beverage", "drink", "protein",
    ]) {
        Kind::Food
    } else if any(&[
        "ore",
        "quartz",
        "diamond",
        "beryl",
        "laranite",
        "hadanite",
        "corundum",
        "quantanium",
        "stone",
        "taranite",
        "bexalite",
        "borase",
        "lindinium",
        "aphorite",
        "dolivine",
    ]) {
        Kind::Minerals
    } else if any(&[
        "aluminum",
        "aluminium",
        "titanium",
        "iron",
        "copper",
        "gold",
        "tungsten",
        "steel",
        "tin",
        "silver",
        "platinum",
        "cobalt",
        "agricium",
        "metal",
        "alloy",
        "beryllium",
    ]) {
        Kind::Metals
    } else if any(&[
        "fertil", "chemic", "acid", "agri", "compost", "seed", "polymer",
    ]) {
        Kind::Chemicals
    } else {
        Kind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouts::{self, Place};

    fn item(m: &str, scu: u32, rank: usize) -> Item {
        Item {
            mission_id: m.into(),
            drop_key: format!("{m}-d"),
            contract: format!("Haul {m}"),
            commodity: Some("Iron".into()),
            scu,
            rank,
            stop: format!("Stop {rank}"),
        }
    }

    fn one_grid(w: u32, l: u32, h: u32, max_box: u32) -> Layout {
        Layout {
            ramp: Ramp::Stern,
            grids: vec![Place {
                w,
                l,
                h,
                x: 0,
                y: 0,
                z: 0,
                max_box,
                note: String::new(),
                load_from: None,
            }],
            note: String::new(),
            by_you: false,
        }
    }

    fn cells_of(p: &Plan, m: &str) -> u32 {
        p.boxes
            .iter()
            .filter(|b| b.mission_id == m)
            .map(|b| b.dx * b.dy * b.dz)
            .sum()
    }

    #[test]
    fn boxes_split_within_the_largest_and_have_their_shapes() {
        assert_eq!(split(75, 32), [32, 32, 8, 2, 1]);
        assert_eq!(split(75, 16), [16, 16, 16, 16, 8, 2, 1]);
        assert_eq!(split(5, 1), [1; 5]);
        for s in SIZES {
            let (a, b, c) = shape(s);
            assert_eq!(a * b * c, s);
        }
    }

    #[test]
    fn the_last_drop_goes_deepest_and_the_first_by_the_ramp() {
        let l = one_grid(4, 12, 2, 16);
        let items = [item("first", 16, 0), item("last", 16, 1)];
        let p = plan(&l, &items, &[], &HashSet::new(), false);
        assert!(p.fits(), "{p:?}");
        let z = |m: &str| p.boxes.iter().find(|b| b.mission_id == m).unwrap().z;
        assert!(z("last") > z("first"), "{p:?}");
        assert_eq!(cells_of(&p, "last"), 16);
        // A one-cell gap between the two loads along the grid.
        let first = p.boxes.iter().find(|b| b.mission_id == "first").unwrap();
        assert!(first.z + first.dz < z("last"));
    }

    #[test]
    fn tight_load_closes_the_gap() {
        let l = one_grid(2, 8, 1, 2);
        let items = [item("a", 8, 0), item("b", 8, 1)];
        // 16 cells, 16 SCU: only fits with no gap.
        let loose = plan(&l, &items, &[], &HashSet::new(), false);
        assert!(!loose.fits());
        assert_eq!(loose.leave, ["Haul a"]);
        let tight = plan(&l, &items, &[], &HashSet::new(), true);
        assert!(tight.fits(), "{tight:?}");
        let one: HashSet<String> = ["a".to_string()].into();
        assert!(plan(&l, &items, &[], &one, false).fits());
    }

    #[test]
    fn stacks_only_on_a_full_footprint() {
        // 3 wide: a 2x2 base leaves a strip one cell wide; an 8 SCU box
        // cannot hang over it on the second layer.
        let l = one_grid(3, 2, 4, 8);
        let items = [item("a", 16, 0)];
        let p = plan(&l, &items, &[], &HashSet::new(), true);
        assert!(p.fits(), "{p:?}");
        for b in p.boxes.iter().filter(|b| b.y > 0) {
            assert!(p
                .boxes
                .iter()
                .any(|u| u.y + u.dy == b.y && u.x <= b.x && u.x + u.dx >= b.x + b.dx));
        }
    }

    #[test]
    fn kept_boxes_stay_and_delivered_ones_clear() {
        let l = one_grid(4, 12, 2, 16);
        let items = [item("first", 16, 0), item("last", 16, 1)];
        let p = plan(&l, &items, &[], &HashSet::new(), false);
        let last = p
            .boxes
            .iter()
            .find(|b| b.mission_id == "last")
            .unwrap()
            .clone();
        // "first" delivered: "last" keeps its place.
        let again = plan(&l, &items[1..], &p.boxes, &HashSet::new(), false);
        assert_eq!(again.boxes, vec![last]);
    }

    #[test]
    fn a_moved_box_must_fit_and_stand_on_something() {
        let l = one_grid(4, 12, 2, 16);
        let items = [item("a", 8, 0)];
        let p = plan(&l, &items, &[], &HashSet::new(), false);
        let b = &p.boxes[0];
        let moved = move_box(&l, &p.boxes, ("a", "a-d", 0), (0, 0, 0), false).unwrap();
        assert_eq!((moved[0].x, moved[0].y, moved[0].z), (0, 0, 0));
        assert!(moved[0].moved);
        assert!(move_box(&l, &p.boxes, ("a", "a-d", 0), (0, 3, 0), false).is_err());
        assert!(move_box(&l, &p.boxes, ("x", "", 0), (0, 0, 0), false).is_err());
        assert_eq!(b.scu, 8);
    }

    #[test]
    fn too_much_cargo_says_what_to_leave() {
        let l = one_grid(2, 4, 2, 16);
        let items = [item("near", 16, 0), item("far", 8, 1)];
        let p = plan(&l, &items, &[], &HashSet::new(), false);
        assert!(!p.fits());
        assert_eq!(p.leave, ["Haul near"]);
    }

    #[test]
    fn our_layouts_take_a_full_load() {
        for model in [
            "ANVL_Asgard",
            "RSI_Hermes",
            "MISC_Hull_B",
            "GAMA_Railen",
            "ARGO_MOTH",
        ] {
            let l = layouts::ours(model).unwrap();
            let scu: u32 = l.grids.iter().map(Place::scu).sum();
            let items = [item("a", scu / 2, 0), item("b", scu - scu / 2, 1)];
            let p = plan(&l, &items, &[], &HashSet::new(), true);
            let placed: u32 = p.boxes.iter().map(|b| b.scu).sum();
            // Box shapes can leave odd cells: most of it must go in.
            assert!(placed * 10 >= scu * 9, "{model}: {placed} of {scu}");
        }
    }

    #[test]
    fn words_for_where_cargo_sits() {
        let l = one_grid(6, 9, 2, 16);
        let b = Placed {
            mission_id: "a".into(),
            drop_key: "d".into(),
            n: 0,
            scu: 8,
            grid: 0,
            x: 0,
            y: 0,
            z: 0,
            dx: 2,
            dy: 2,
            dz: 2,
            moved: false,
        };
        assert_eq!(
            where_words(&l, &[&b]).unwrap(),
            "Grid 1, by the ramp (rear), port side"
        );
        let deep = Placed { x: 4, z: 7, ..b };
        assert_eq!(
            where_words(&l, &[&deep]).unwrap(),
            "Grid 1, front, starboard side"
        );
    }

    #[test]
    fn each_loading_side_puts_the_first_drop_nearest_it() {
        for (side, nearer) in [
            (Side::Front, "z_high"),
            (Side::Port, "x_low"),
            (Side::Starboard, "x_high"),
        ] {
            // A long, narrow grid along the loading direction.
            let mut l = if side == Side::Front {
                one_grid(2, 12, 2, 16)
            } else {
                one_grid(12, 2, 2, 16)
            };
            l.grids[0].load_from = Some(side);
            let items = [item("first", 8, 0), item("last", 8, 1)];
            let p = plan(&l, &items, &[], &HashSet::new(), false);
            assert!(p.fits(), "{side:?} {p:?}");
            let b = |m: &str| p.boxes.iter().find(|b| b.mission_id == m).unwrap().clone();
            let (f, la) = (b("first"), b("last"));
            match nearer {
                "z_high" => assert!(f.z > la.z, "{side:?} {p:?}"),
                "x_low" => assert!(f.x < la.x, "{side:?} {p:?}"),
                _ => assert!(f.x > la.x, "{side:?} {p:?}"),
            }
        }
    }

    #[test]
    fn top_loading_puts_the_last_drop_at_the_bottom_and_below_at_the_top() {
        let mut l = one_grid(2, 2, 4, 8);
        let items = [item("first", 8, 0), item("last", 8, 1)];
        let y = |p: &Plan, m: &str| p.boxes.iter().find(|b| b.mission_id == m).unwrap().y;
        l.grids[0].load_from = Some(Side::Top);
        let p = plan(&l, &items, &[], &HashSet::new(), true);
        assert!(p.fits(), "{p:?}");
        assert!(y(&p, "last") < y(&p, "first"));
        l.grids[0].load_from = Some(Side::Below);
        let p = plan(&l, &items, &[], &HashSet::new(), true);
        assert!(p.fits(), "{p:?}");
        assert!(y(&p, "last") > y(&p, "first"), "{p:?}");
        // From below, the grid fills from its top face: a lone box hangs there.
        let one = plan(&l, &items[..1], &[], &HashSet::new(), true);
        assert_eq!(one.boxes[0].y, 2);
        let b = one.boxes[0].clone();
        assert_eq!(
            where_words(&l, &[&b]).unwrap(),
            "Grid 1, middle, centre, upper"
        );
        let low = Placed { y: 0, ..b };
        assert!(where_words(&l, &[&low])
            .unwrap()
            .ends_with("lower, by the loading side (below)"));
    }

    #[test]
    fn commodity_kinds() {
        assert_eq!(kind(Some("Recycled Material Composite")), Kind::Waste);
        assert_eq!(kind(Some("Hydrogen")), Kind::Gases);
        assert_eq!(kind(Some("Iron")), Kind::Metals);
        assert_eq!(kind(Some("Processed Food")), Kind::Food);
        assert_eq!(kind(Some("Medical Supplies")), Kind::Medical);
        assert_eq!(kind(Some("Quartz")), Kind::Minerals);
        assert_eq!(kind(None), Kind::Other);
    }
}
