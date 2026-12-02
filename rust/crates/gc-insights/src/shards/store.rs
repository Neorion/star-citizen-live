//! Shard capture store (port of `functions/shardStore.js`): local only,
//! idempotent by record id, at most 5,000 records per kind. Holds server
//! addresses, so it lives in its own file and is never shared.
//!
//! Persistence (inferred design, not a port): `shard-capture.jsonl` under
//! `data_dir/insights`, one appended line per new record, compacted after a
//! rescan. The JS rewrote `shard-capture.json` after a short delay.

use super::signals::valid_shard_id;
use super::tracker::{Authority, Handoff, Join, ShardEvent};
use crate::journal::Journal;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Per-kind cap.
pub const CAP: usize = 5000;
const MAX_PLACE: usize = 200;
pub const FILE_NAME: &str = "shard-capture.jsonl";

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Entry {
    Join(Join),
    Handoff(Handoff),
    Authority(Authority),
}

#[derive(Debug, Default)]
pub struct ShardStore {
    pub joins: Vec<Join>,
    pub handoffs: Vec<Handoff>,
    pub authority: Vec<Authority>,
    ids: HashSet<String>,
    journal: Option<Journal>,
}

/// `String(rec.at)` as the JS compares it (`null` reads as "null").
fn at_key(at: &Option<String>) -> &str {
    at.as_deref().unwrap_or("null")
}

fn too_long(place: &Option<String>) -> bool {
    place
        .as_deref()
        .is_some_and(|p| p.encode_utf16().count() > MAX_PLACE)
}

/// Insert into one kind's list, oldest first, capped. False when refused.
fn insert<T>(list: &mut Vec<T>, rec: T, at: fn(&T) -> &Option<String>) -> bool {
    // At the cap, anything older than the oldest kept record is dropped.
    if list.len() >= CAP
        && list
            .first()
            .is_some_and(|f| at_key(at(&rec)) <= at_key(at(f)))
    {
        return false;
    }
    list.push(rec);
    list.sort_by(|a, b| at_key(at(a)).cmp(at_key(at(b))));
    if list.len() > CAP {
        let extra = list.len() - CAP;
        list.drain(..extra);
    }
    true
}

impl ShardStore {
    pub fn memory() -> Self {
        ShardStore::default()
    }

    /// Load `dir/shard-capture.jsonl` (missing or broken: empty).
    pub fn open(dir: &Path) -> Self {
        let journal = Journal::new(dir.join(FILE_NAME));
        let (entries, lines) = journal.read::<Entry>();
        let mut s = ShardStore::default();
        for e in entries {
            s.add_entry(e);
        }
        s.journal = Some(journal);
        if lines > s.len() {
            s.compact();
        }
        s
    }

    pub fn len(&self) -> usize {
        self.joins.len() + self.handoffs.len() + self.authority.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn on_disk(&self) -> bool {
        self.journal.as_ref().is_some_and(Journal::exists)
    }

    fn add_entry(&mut self, e: Entry) -> bool {
        let (id, shard_id) = match &e {
            Entry::Join(r) => (&r.id, &r.stamp.shard_id),
            Entry::Handoff(r) => (&r.id, &r.stamp.shard_id),
            Entry::Authority(r) => (&r.id, &r.stamp.shard_id),
        };
        if id.is_empty() || self.ids.contains(id) {
            return false;
        }
        if shard_id.as_deref().is_some_and(|s| !valid_shard_id(s)) {
            return false;
        }
        let id = id.clone();
        let ok = match e {
            Entry::Join(mut r) => {
                if too_long(&r.stamp.place) {
                    r.stamp.place = None;
                }
                insert(&mut self.joins, r, |r| &r.at)
            }
            Entry::Handoff(mut r) => {
                if too_long(&r.stamp.place) {
                    r.stamp.place = None;
                }
                insert(&mut self.handoffs, r, |r| &r.at)
            }
            Entry::Authority(mut r) => {
                if too_long(&r.stamp.place) {
                    r.stamp.place = None;
                }
                insert(&mut self.authority, r, |r| &r.at)
            }
        };
        if ok {
            self.ids.insert(id);
            if self.ids.len() > 4 * CAP {
                self.rebuild_ids();
            }
        }
        ok
    }

    fn rebuild_ids(&mut self) {
        self.ids = self
            .joins
            .iter()
            .map(|r| r.id.clone())
            .chain(self.handoffs.iter().map(|r| r.id.clone()))
            .chain(self.authority.iter().map(|r| r.id.clone()))
            .collect();
    }

    fn entry_of(ev: &ShardEvent) -> Option<Entry> {
        Some(match ev {
            ShardEvent::Join(r) => Entry::Join(r.clone()),
            ShardEvent::Handoff(r) => Entry::Handoff(r.clone()),
            ShardEvent::Authority(r) => Entry::Authority(r.clone()),
            ShardEvent::ChangeServer(_) => return None,
        })
    }

    /// Add one tracker event's record. True when something new was stored.
    /// Change-server events are never stored.
    pub fn add_event(&mut self, ev: &ShardEvent) -> bool {
        match Self::entry_of(ev) {
            Some(e) => self.add_entry(e),
            None => false,
        }
    }

    /// Add and append to disk when new.
    pub fn add_saved(&mut self, ev: &ShardEvent) -> bool {
        let Some(e) = Self::entry_of(ev) else {
            return false;
        };
        let line = serde_json::to_value(&e).ok();
        if !self.add_entry(e) {
            return false;
        }
        if let (Some(j), Some(v)) = (&self.journal, line) {
            // The stored copy may differ (an over-long place nulled), so
            // write what was stored.
            let stored = self.stored_entry(&v);
            let _ = j.append(&stored.unwrap_or(v));
        }
        true
    }

    fn stored_entry(&self, v: &serde_json::Value) -> Option<serde_json::Value> {
        let id = v.get("id")?.as_str()?;
        let e = if let Some(r) = self.joins.iter().find(|r| r.id == id) {
            Entry::Join(r.clone())
        } else if let Some(r) = self.handoffs.iter().find(|r| r.id == id) {
            Entry::Handoff(r.clone())
        } else {
            Entry::Authority(self.authority.iter().find(|r| r.id == id)?.clone())
        };
        serde_json::to_value(&e).ok()
    }

    /// Rewrite the file with exactly the kept records.
    pub fn compact(&self) {
        let Some(j) = &self.journal else { return };
        let entries: Vec<Entry> = self
            .joins
            .iter()
            .cloned()
            .map(Entry::Join)
            .chain(self.handoffs.iter().cloned().map(Entry::Handoff))
            .chain(self.authority.iter().cloned().map(Entry::Authority))
            .collect();
        let _ = j.rewrite(&entries);
    }

    /// Operator summary: counts only.
    pub fn summary(&self) -> Summary {
        let mut order: Vec<ShardRow> = Vec::new();
        let mut idx: HashMap<String, usize> = HashMap::new();
        let mut eps: Vec<HashSet<String>> = Vec::new();
        let mut touch = |id: &Option<String>,
                         region: &Option<String>,
                         build: &Option<String>,
                         at: &Option<String>|
         -> Option<usize> {
            let id = id.as_deref().filter(|s| !s.is_empty())?;
            let i = *idx.entry(id.to_string()).or_insert_with(|| {
                order.push(ShardRow {
                    shard_id: id.to_string(),
                    region: region.clone().filter(|s| !s.is_empty()),
                    build: build.clone().filter(|s| !s.is_empty()),
                    joins: 0,
                    handoffs: 0,
                    authority: 0,
                    first_seen: at.clone(),
                    last_seen: at.clone(),
                    endpoints: 0,
                });
                eps.push(HashSet::new());
                order.len() - 1
            });
            let s = &mut order[i];
            if let Some(a) = at.as_deref() {
                if s.first_seen.as_deref().is_some_and(|f| a < f) {
                    s.first_seen = Some(a.to_string());
                }
                if s.last_seen.as_deref().is_some_and(|l| a > l) {
                    s.last_seen = Some(a.to_string());
                }
            }
            Some(i)
        };
        let mut add_ep = Vec::new();
        for r in &self.joins {
            if let Some(i) = touch(&r.stamp.shard_id, &r.stamp.region, &r.stamp.build, &r.at) {
                add_ep.push((i, 0u8, format!("{}:{}", r.address, r.port)));
            }
        }
        for r in &self.handoffs {
            if let Some(i) = touch(&r.stamp.shard_id, &r.stamp.region, &r.stamp.build, &r.at) {
                add_ep.push((i, 1, format!("{}:{}", r.from.address, r.from.port)));
                add_ep.push((i, 255, format!("{}:{}", r.to.address, r.to.port)));
            }
        }
        for r in &self.authority {
            if let Some(i) = touch(&r.stamp.shard_id, &r.stamp.region, &r.stamp.build, &r.at) {
                let ep = r
                    .replicant
                    .as_ref()
                    .map(|e| format!("{}:{}", e.address, e.port));
                add_ep.push((i, 2, ep.unwrap_or_default()));
            }
        }
        for (i, kind, ep) in add_ep {
            match kind {
                0 => order[i].joins += 1,
                1 => order[i].handoffs += 1,
                2 => order[i].authority += 1,
                _ => {}
            }
            if !ep.is_empty() {
                eps[i].insert(ep);
            }
        }
        for (i, s) in order.iter_mut().enumerate() {
            s.endpoints = eps[i].len();
        }
        let mut regions: Vec<(String, usize)> = Vec::new();
        for s in &order {
            let k = s.region.clone().unwrap_or_else(|| "?".into());
            match regions.iter_mut().find(|(r, _)| *r == k) {
                Some((_, n)) => *n += 1,
                None => regions.push((k, 1)),
            }
        }
        let regions = js_key_order(regions);
        order.sort_by(|a, b| {
            let la = b.last_seen.as_deref().unwrap_or("null");
            la.cmp(a.last_seen.as_deref().unwrap_or("null"))
        });
        Summary {
            joins: self.joins.len(),
            handoffs: self.handoffs.len(),
            authority: self.authority.len(),
            shards: order,
            regions,
            handoffs_by_place: by_place(self.handoffs.iter().map(|r| &r.stamp.place)),
            authority_by_place: by_place(self.authority.iter().map(|r| &r.stamp.place)),
        }
    }

    /// CSV of every record, fixed columns. Text cells that start with
    /// `= + - @`, tab or CR get a leading `'` (formula guard).
    pub fn to_csv(&self) -> String {
        let mut rows = vec![CSV_COLS.join(",")];
        let stamp_cells = |at: &Option<String>, s: &super::tracker::Stamp| -> Vec<Cell> {
            vec![
                Cell::opt(at),
                Cell::opt(&s.shard_id),
                Cell::opt(&s.region),
                Cell::opt(&s.build),
                Cell::opt(&s.place),
                Cell::opt(&s.place_kind),
                Cell::opt(&s.place_at),
            ]
        };
        let ep = |e: Option<&super::tracker::Endpoint>| -> [Cell; 2] {
            match e {
                Some(e) => [Cell::Text(e.address.clone()), Cell::Num(e.port)],
                None => [Cell::Null, Cell::Null],
            }
        };
        let mut push = |kind: &str,
                        mut cells: Vec<Cell>,
                        from: [Cell; 2],
                        to: [Cell; 2],
                        lf: &Option<String>| {
            let mut row = vec![Cell::Text(kind.into())];
            row.append(&mut cells);
            row.extend(from);
            row.extend(to);
            row.push(Cell::opt(lf));
            rows.push(row.iter().map(Cell::csv).collect::<Vec<_>>().join(","));
        };
        for r in &self.joins {
            let to = super::tracker::Endpoint {
                address: r.address.clone(),
                port: r.port,
                since: None,
            };
            push(
                "join",
                stamp_cells(&r.at, &r.stamp),
                ep(None),
                ep(Some(&to)),
                &r.log_file,
            );
        }
        for r in &self.handoffs {
            push(
                "handoff",
                stamp_cells(&r.at, &r.stamp),
                ep(Some(&r.from)),
                ep(Some(&r.to)),
                &r.log_file,
            );
        }
        for r in &self.authority {
            push(
                "authority",
                stamp_cells(&r.at, &r.stamp),
                ep(r.replicant.as_ref()),
                ep(None),
                &r.log_file,
            );
        }
        rows.join("\n")
    }
}

pub const CSV_COLS: [&str; 13] = [
    "kind",
    "at",
    "shardId",
    "region",
    "build",
    "place",
    "placeKind",
    "placeAt",
    "fromAddress",
    "fromPort",
    "toAddress",
    "toPort",
    "logFile",
];

enum Cell {
    Null,
    Text(String),
    Num(i64),
}

impl Cell {
    fn opt(v: &Option<String>) -> Cell {
        match v {
            Some(s) => Cell::Text(s.clone()),
            None => Cell::Null,
        }
    }
    fn csv(&self) -> String {
        let mut s = match self {
            Cell::Null => return String::new(),
            Cell::Num(n) => n.to_string(),
            Cell::Text(t) => {
                if t.starts_with(['=', '+', '-', '@', '\t', '\r']) {
                    format!("'{t}")
                } else {
                    t.clone()
                }
            }
        };
        if s.contains(['"', ',', '\r', '\n']) {
            s = format!("\"{}\"", s.replace('"', "\"\""));
        }
        s
    }
}

/// One shard in the summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardRow {
    pub shard_id: String,
    pub region: Option<String>,
    pub build: Option<String>,
    pub joins: usize,
    pub handoffs: usize,
    pub authority: usize,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    /// Distinct `address:port` endpoints seen for it.
    pub endpoints: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Summary {
    pub joins: usize,
    pub handoffs: usize,
    pub authority: usize,
    /// Most recently seen first.
    pub shards: Vec<ShardRow>,
    /// Shards per region (`?` when the id has no region).
    pub regions: Vec<(String, usize)>,
    /// Top 25 places, most first.
    pub handoffs_by_place: Vec<(String, usize)>,
    pub authority_by_place: Vec<(String, usize)>,
}

/// JS object key order: array-index keys ascending first, then insertion order.
fn js_key_order(v: Vec<(String, usize)>) -> Vec<(String, usize)> {
    let is_index = |k: &str| {
        !k.is_empty()
            && k.bytes().all(|b| b.is_ascii_digit())
            && (k == "0" || !k.starts_with('0'))
            && k.parse::<u64>().is_ok_and(|n| n < u32::MAX as u64)
    };
    let (mut idx, rest): (Vec<_>, Vec<_>) = v.into_iter().partition(|(k, _)| is_index(k));
    idx.sort_by_key(|(k, _)| k.parse::<u64>().unwrap_or(0));
    idx.extend(rest);
    idx
}

fn by_place<'a>(places: impl Iterator<Item = &'a Option<String>>) -> Vec<(String, usize)> {
    let mut m: Vec<(String, usize)> = Vec::new();
    for p in places {
        let k = p
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("(unknown)")
            .to_string();
        match m.iter_mut().find(|(x, _)| *x == k) {
            Some((_, n)) => *n += 1,
            None => m.push((k, 1)),
        }
    }
    let mut m = js_key_order(m);
    m.sort_by_key(|e| std::cmp::Reverse(e.1));
    m.truncate(25);
    m
}
