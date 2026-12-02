//! The ledger engine: pairs each request with its outcome by arrival order,
//! attaches the kiosk opened just before it, resolves names, and answers
//! queries, totals and CSV. No I/O here (see [`crate::store`]).
//!
//! Port of the `TransactionLedger` class (feat/ledger cc242ee). Differences
//! from the JS are listed in the crate docs.

use crate::parse::{js_num, parse_ledger_line, Event, Kind};
use crate::resolve::{resolve_commodity, resolve_item, resolve_location, LocationName, Seeds};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Beyond this many open requests the oldest is committed as `Unknown`.
pub const MAX_PENDING: usize = 200;

/// One transaction. Field names match the JS row (camelCase in JSON).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Row {
    pub id: String,
    pub utc_ts: Option<String>,
    /// `live` for the live tail, else the log file's name (never a path).
    pub session_file: String,
    pub build_id: Option<String>,
    pub kind: String,
    /// `spend` or `income`.
    pub direction: String,
    pub amount_auec: Option<f64>,
    pub quantity: Option<f64>,
    pub quantity_unit: Option<String>,
    pub unit_price: Option<f64>,
    pub item_class: Option<String>,
    pub resource_guid: Option<String>,
    pub shop_archetype: Option<String>,
    pub shop_id: Option<String>,
    pub kiosk_id: Option<String>,
    pub location_id: Option<String>,
    /// `Success`, another shop result, or `Unknown`.
    pub result: String,
    /// False when the request's line shape is not confirmed on a real log.
    pub verified: bool,
    // Resolved (recomputed on load and after every correction).
    pub location_display: Option<String>,
    pub location_confidence: Option<String>,
    pub location_source: Option<String>,
    pub system: Option<String>,
    pub item_display: Option<String>,
    pub resource_display: Option<String>,
}

impl Row {
    pub fn is_income(&self) -> bool {
        self.direction == "income"
    }
    pub fn is_success(&self) -> bool {
        self.result == "Success"
    }
}

/// A pairing context: one per source (the live tail, each archive file,
/// each replayed file), so one never disturbs another.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    pub pending: VecDeque<Event>,
    pub last_location: Option<String>,
    pub session_file: String,
}

impl Ctx {
    pub fn new(session_file: impl Into<String>) -> Self {
        Ctx {
            session_file: session_file.into(),
            ..Ctx::default()
        }
    }
}

/// Operator corrections, keyed by raw id or class.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overrides {
    pub locations: BTreeMap<String, String>,
    pub items: BTreeMap<String, String>,
}

/// Filters for [`Ledger::query`] (`GET /ledger` query parameters).
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub from: Option<String>,
    pub to: Option<String>,
    pub system: Option<String>,
    pub location_id: Option<String>,
    pub direction: Option<String>,
    pub kind: Option<String>,
    pub include_non_success: bool,
}

/// Spend, income and net over a query.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub count: usize,
    pub spend: f64,
    pub income: f64,
    pub net: f64,
    /// Net per system (`Unknown` when no system is known).
    pub by_system: BTreeMap<String, f64>,
}

/// Counts for the status line (`GET /ledger/stats`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub transactions: usize,
    pub commodity_names_learned: usize,
    pub pending_unpaired: usize,
}

/// A second opinion for location ids the seed does not know (the JS
/// `resolveLocationFallback`, fed by the wiki location catalog there).
pub type LocationFallback = Box<dyn Fn(&str) -> Option<LocationName> + Send>;

/// The in-memory ledger.
pub struct Ledger {
    pub seeds: Seeds,
    pub transactions: BTreeMap<String, Row>,
    pub commodity_names: BTreeMap<String, String>,
    pub overrides: Overrides,
    fallback: Option<LocationFallback>,
    /// Bumped on every change a reader can see.
    rev: u64,
}

impl Default for Ledger {
    fn default() -> Self {
        Ledger::new(Seeds::builtin())
    }
}

impl Ledger {
    pub fn new(seeds: Seeds) -> Self {
        Ledger {
            seeds,
            transactions: BTreeMap::new(),
            commodity_names: BTreeMap::new(),
            overrides: Overrides::default(),
            fallback: None,
            rev: 0,
        }
    }

    /// Changes whenever rows, names or corrections change.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    pub fn set_location_fallback(&mut self, f: LocationFallback) {
        self.fallback = Some(f);
        self.reresolve_all();
    }

    /// Feed one raw line in `ctx`. Returns the row a response completed.
    pub fn observe(&mut self, raw: &str, ctx: &mut Ctx) -> Option<Row> {
        let ev = parse_ledger_line(raw)?;
        match ev.kind {
            Kind::LocationRequest => {
                ctx.last_location = ev.location_id;
                None
            }
            Kind::CommodityNameHint => {
                if let (Some(g), Some(n)) = (ev.resource_guid, ev.commodity_name) {
                    if self.commodity_names.get(&g) != Some(&n) {
                        self.commodity_names.insert(g, n);
                        self.touch();
                    }
                }
                None
            }
            Kind::ShopFlowResponse => {
                // Pair by arrival order, never by field match.
                let req = ctx.pending.pop_front()?;
                Some(self.commit(&req, ev.result.as_deref(), ctx))
            }
            _ => {
                ctx.pending.push_back(ev);
                if ctx.pending.len() > MAX_PENDING {
                    if let Some(old) = ctx.pending.pop_front() {
                        self.commit(&old, None, ctx);
                    }
                }
                None
            }
        }
    }

    /// Every request still open in `ctx` becomes an explicit `Unknown` row.
    pub fn flush_pending(&mut self, ctx: &mut Ctx) {
        while let Some(ev) = ctx.pending.pop_front() {
            self.commit(&ev, None, ctx);
        }
    }

    fn commit(&mut self, req: &Event, result: Option<&str>, ctx: &Ctx) -> Row {
        let amount = req.amount.map(js_num);
        let qty = req.quantity.map(js_num);
        let id = gc_model::id_for(&[
            req.timestamp.as_deref(),
            req.shop_id.as_deref(),
            req.kiosk_id.as_deref(),
            amount.as_deref(),
            qty.as_deref(),
        ]);
        let answer = result.filter(|r| !r.is_empty() && *r != "Unknown");
        if let Some(r) = self.transactions.get_mut(&id) {
            // Idempotent; but a request first closed as `Unknown` (its file
            // ended or was cut) takes the answer a later read finds.
            if r.result == "Unknown" {
                if let Some(a) = answer {
                    r.result = a.to_string();
                    let out = r.clone();
                    self.touch();
                    return out;
                }
            }
            return r.clone();
        }
        let mut row = Row {
            id: id.clone(),
            utc_ts: req.timestamp.clone(),
            session_file: ctx.session_file.clone(),
            build_id: None,
            kind: req.kind.as_str().into(),
            direction: req.kind.direction().into(),
            amount_auec: req.amount,
            quantity: req.quantity,
            quantity_unit: req.quantity_unit.clone(),
            unit_price: req.unit_price,
            item_class: req.item_class.clone(),
            resource_guid: req.resource_guid.clone(),
            shop_archetype: req.shop_archetype.clone(),
            shop_id: req.shop_id.clone(),
            kiosk_id: req.kiosk_id.clone(),
            location_id: ctx.last_location.clone(),
            result: result
                .filter(|r| !r.is_empty())
                .unwrap_or("Unknown")
                .to_string(),
            verified: req.verified,
            ..Row::default()
        };
        self.resolve_row(&mut row);
        self.transactions.insert(id, row.clone());
        self.touch();
        row
    }

    /// Fill the resolved fields of `row` (seed, fallback, corrections).
    pub fn resolve_row(&self, row: &mut Row) {
        let mut loc = match &row.location_id {
            Some(id) => resolve_location(id, &self.seeds),
            None => LocationName {
                display: None,
                confidence: crate::resolve::Confidence::Unresolved,
                candidates: Vec::new(),
                reason: Some("no location captured before this transaction".into()),
                system: None,
                source: None,
            },
        };
        if let (Some(id), Some(fb)) = (&row.location_id, &self.fallback) {
            if loc.confidence == crate::resolve::Confidence::Unresolved {
                if let Some(alt) = fb(id).filter(|a| a.display.is_some()) {
                    let system = alt.system.clone().or(loc.system.take());
                    loc = LocationName {
                        system,
                        source: Some("catalog"),
                        ..alt
                    };
                }
            }
        }
        let over = row
            .location_id
            .as_ref()
            .and_then(|id| self.overrides.locations.get(id));
        row.location_display = over.cloned().or(loc.display);
        row.location_confidence = Some(
            if over.is_some() {
                "exact"
            } else {
                loc.confidence.as_str()
            }
            .into(),
        );
        row.location_source = if over.is_some() {
            Some("operator".into())
        } else {
            loc.source.map(str::to_string).or_else(|| {
                (loc.confidence != crate::resolve::Confidence::Unresolved).then(|| "seed".into())
            })
        };
        row.system = loc.system;
        if let Some(c) = &row.item_class {
            row.item_display = self
                .overrides
                .items
                .get(c)
                .cloned()
                .or_else(|| resolve_item(c, &self.seeds).0);
        }
        if let Some(g) = &row.resource_guid {
            row.resource_display = self
                .overrides
                .items
                .get(g)
                .cloned()
                .or_else(|| resolve_commodity(g, &self.commodity_names).0);
        }
    }

    /// Re-apply names to every stored row (after a correction or a seed
    /// change).
    pub fn reresolve_all(&mut self) {
        let mut rows = std::mem::take(&mut self.transactions);
        for r in rows.values_mut() {
            self.resolve_row(r);
        }
        self.transactions = rows;
        self.touch();
    }

    /// Name a location id; applies to every matching row and counts as
    /// exact.
    pub fn learn_location(&mut self, id: &str, display: &str) {
        self.overrides
            .locations
            .insert(id.to_string(), display.to_string());
        self.reresolve_all();
    }

    /// Name an item class or commodity GUID.
    pub fn learn_item(&mut self, id: &str, display: &str) {
        self.overrides
            .items
            .insert(id.to_string(), display.to_string());
        self.reresolve_all();
    }

    pub fn all(&self) -> impl Iterator<Item = &Row> {
        self.transactions.values()
    }

    /// Rows matching `q`, oldest first (only `Success` unless asked).
    pub fn query(&self, q: &Query) -> Vec<&Row> {
        let from = q.from.as_deref().map(parse_iso_ms);
        let to = q.to.as_deref().map(parse_iso_ms);
        let mut rows: Vec<&Row> = self
            .all()
            .filter(|r| {
                if let Some(t) = r.utc_ts.as_deref().and_then(parse_iso_ms) {
                    // An unparsable bound (JS NaN) never excludes a row.
                    if from.flatten().is_some_and(|f| t < f) || to.flatten().is_some_and(|e| t > e)
                    {
                        return false;
                    }
                }
                if q.system
                    .as_ref()
                    .is_some_and(|s| r.system.as_ref() != Some(s))
                {
                    return false;
                }
                if q.location_id
                    .as_ref()
                    .is_some_and(|l| r.location_id.as_ref() != Some(l))
                {
                    return false;
                }
                if q.direction.as_ref().is_some_and(|d| r.direction != *d) {
                    return false;
                }
                if q.kind.as_ref().is_some_and(|k| r.kind != *k) {
                    return false;
                }
                q.include_non_success || r.is_success()
            })
            .collect();
        rows.sort_by(|a, b| {
            a.utc_ts
                .as_deref()
                .unwrap_or("")
                .cmp(b.utc_ts.as_deref().unwrap_or(""))
        });
        rows
    }

    /// Totals over [`Ledger::query`] (only `Success` rows by default).
    pub fn summary(&self, q: &Query) -> Summary {
        summarize(self.query(q))
    }

    pub fn stats(&self, pending_unpaired: usize) -> Stats {
        Stats {
            transactions: self.transactions.len(),
            commodity_names_learned: self.commodity_names.len(),
            pending_unpaired,
        }
    }
}

/// Totals over any rows.
pub fn summarize<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Summary {
    let mut s = Summary::default();
    for r in rows {
        s.count += 1;
        let amt = r.amount_auec.unwrap_or(0.0);
        let signed = if r.is_income() {
            s.income += amt;
            amt
        } else {
            s.spend += amt;
            -amt
        };
        *s.by_system
            .entry(r.system.clone().unwrap_or_else(|| "Unknown".into()))
            .or_insert(0.0) += signed;
    }
    s.net = s.income - s.spend;
    s
}

/// CSV columns, in order: every field of the data model.
pub const CSV_COLUMNS: &[&str] = &[
    "id",
    "utcTs",
    "sessionFile",
    "buildId",
    "kind",
    "direction",
    "amountAuec",
    "quantity",
    "quantityUnit",
    "unitPrice",
    "itemClass",
    "itemDisplay",
    "resourceGuid",
    "resourceDisplay",
    "shopArchetype",
    "shopId",
    "kioskId",
    "locationId",
    "locationDisplay",
    "locationConfidence",
    "system",
    "result",
    "verified",
];

enum Cell<'a> {
    Null,
    Str(&'a str),
    Num(f64),
    Bool(bool),
}

fn cell<'a>(r: &'a Row, col: &str) -> Cell<'a> {
    let s = |v: &'a Option<String>| v.as_deref().map_or(Cell::Null, Cell::Str);
    let n = |v: Option<f64>| v.map_or(Cell::Null, Cell::Num);
    match col {
        "id" => Cell::Str(&r.id),
        "utcTs" => s(&r.utc_ts),
        "sessionFile" => Cell::Str(&r.session_file),
        "buildId" => s(&r.build_id),
        "kind" => Cell::Str(&r.kind),
        "direction" => Cell::Str(&r.direction),
        "amountAuec" => n(r.amount_auec),
        "quantity" => n(r.quantity),
        "quantityUnit" => s(&r.quantity_unit),
        "unitPrice" => n(r.unit_price),
        "itemClass" => s(&r.item_class),
        "itemDisplay" => s(&r.item_display),
        "resourceGuid" => s(&r.resource_guid),
        "resourceDisplay" => s(&r.resource_display),
        "shopArchetype" => s(&r.shop_archetype),
        "shopId" => s(&r.shop_id),
        "kioskId" => s(&r.kiosk_id),
        "locationId" => s(&r.location_id),
        "locationDisplay" => s(&r.location_display),
        "locationConfidence" => s(&r.location_confidence),
        "system" => s(&r.system),
        "result" => Cell::Str(&r.result),
        "verified" => Cell::Bool(r.verified),
        _ => Cell::Null,
    }
}

fn csv_escape(c: Cell<'_>) -> String {
    let s = match c {
        Cell::Null => return String::new(),
        Cell::Num(v) => js_num(v),
        Cell::Bool(b) => b.to_string(),
        // Formula injection: a spreadsheet would run these.
        Cell::Str(v) if v.starts_with(['=', '+', '-', '@', '\t', '\r']) => format!("'{v}"),
        Cell::Str(v) => v.to_string(),
    };
    if s.contains(['"', ',', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// CSV of `rows` with a header line; lines joined by `\n`.
pub fn to_csv<'a>(rows: impl IntoIterator<Item = &'a Row>) -> String {
    let mut out = CSV_COLUMNS.join(",");
    for r in rows {
        out.push('\n');
        let line: Vec<String> = CSV_COLUMNS.iter().map(|c| csv_escape(cell(r, c))).collect();
        out.push_str(&line.join(","));
    }
    out
}

/// Milliseconds since 1970 for `YYYY-MM-DD` or
/// `YYYY-MM-DDTHH:MM[:SS[.fff]][Z|±HH:MM]` (the forms `Date.parse` takes
/// from the log and the query string). Date-only and `Z` are UTC; a bare
/// date-time is read as UTC too (JS reads it as local time).
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    let num = |a: usize, b: usize| -> Option<i64> {
        let t = s.get(a..b)?;
        (t.bytes().all(|c| c.is_ascii_digit()) && !t.is_empty())
            .then(|| t.parse().ok())
            .flatten()
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    if s.get(4..5) != Some("-")
        || s.get(7..8) != Some("-")
        || !(1..=12).contains(&mo)
        || !(1..=31).contains(&d)
    {
        return None;
    }
    let days = days_from_civil(y, mo, d);
    if s.len() == 10 {
        return Some(days * 86_400_000);
    }
    if !matches!(s.get(10..11), Some("T") | Some(" ")) || s.get(13..14) != Some(":") {
        return None;
    }
    let (h, mi) = (num(11, 13)?, num(14, 16)?);
    let mut i = 16;
    let mut sec = 0;
    let mut ms = 0;
    if s.get(i..i + 1) == Some(":") {
        sec = num(i + 1, i + 3)?;
        i += 3;
        if s.get(i..i + 1) == Some(".") {
            let f0 = i + 1;
            let mut j = f0;
            while s.as_bytes().get(j).is_some_and(u8::is_ascii_digit) {
                j += 1;
            }
            let frac = s.get(f0..j)?;
            if frac.is_empty() {
                return None;
            }
            let f3: String = frac.chars().chain("000".chars()).take(3).collect();
            ms = f3.parse::<i64>().ok()?;
            i = j;
        }
    }
    if h > 24 || mi > 59 || sec > 59 {
        return None;
    }
    let mut off = 0;
    match s.get(i..) {
        Some("") | Some("Z") | Some("z") => {}
        Some(tz) if tz.len() == 6 && (tz.starts_with('+') || tz.starts_with('-')) => {
            let oh: i64 = tz.get(1..3)?.parse().ok()?;
            let om: i64 = tz.get(4..6)?.parse().ok()?;
            off = (oh * 60 + om) * if tz.starts_with('-') { -1 } else { 1 };
        }
        _ => return None,
    }
    Some(((days * 24 + h) * 60 + mi - off) * 60_000 + sec * 1000 + ms)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_parse_matches_date_parse() {
        assert_eq!(parse_iso_ms("1970-01-01"), Some(0));
        assert_eq!(
            parse_iso_ms("2026-09-06T08:03:31.495Z"),
            Some(1_788_681_811_495)
        );
        assert_eq!(parse_iso_ms("2026-09-06T08:03Z"), Some(1_788_681_780_000));
        assert_eq!(
            parse_iso_ms("2026-09-06T10:03:31.495+02:00"),
            Some(1_788_681_811_495)
        );
        assert_eq!(parse_iso_ms("yesterday"), None);
    }
}
