//! The Home "Analyze" data: the `analytics` payload parsed into typed rows
//! (done on a worker thread), the filters, and the view model computed from
//! both (port of `buildAnalyzeModel`, Dashboard.js ~2195).

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Mission outcomes in display order (`OCK`).
pub const OUTCOMES: [&str; 4] = ["Complete", "Abandon", "Fail", "Deactivate"];

/// Human label of an outcome (`OC[o].t`).
pub fn outcome_label(o: &str) -> &str {
    match o {
        "Complete" => "Completed",
        "Abandon" => "Abandoned",
        "Fail" => "Failed",
        "Deactivate" => "Deactivated",
        _ => o,
    }
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `ymOf`: the `YYYY-MM` prefix of a timestamp, or empty.
pub fn ym_of(ts: &str) -> &str {
    if ts.len() >= 7 && ts.is_char_boundary(7) {
        &ts[..7]
    } else {
        ""
    }
}

/// `monthMinus(ym, k)`.
pub fn month_minus(ym: &str, k: i32) -> String {
    let mut p = ym.split('-');
    let mut y: i32 = p.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut m: i32 = p.next().and_then(|s| s.parse().ok()).unwrap_or(0) - k;
    while m <= 0 {
        m += 12;
        y -= 1;
    }
    format!("{y}-{m:02}")
}

/// Common fields of every history row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub ts: String,
    pub player: Option<String>,
    /// From this machine's Game.log (`source` missing, empty or `local`).
    pub local: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mission {
    pub row: Row,
    pub kind: String,
    pub faction: String,
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Death {
    pub row: Row,
    pub body_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quantum {
    pub row: Row,
    pub phase: String,
    pub destination: Option<String>,
}

/// One heat cell: Monday-first weekday 0-6, hour 0-23.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HeatCell {
    pub d: i64,
    pub h: i64,
    pub n: f64,
}

/// The parsed analytics payload.
#[derive(Debug, Clone, Default)]
pub struct Dataset {
    /// Newest first, as served.
    pub months: Vec<String>,
    pub players: Vec<String>,
    pub missions: Vec<Mission>,
    pub deaths: Vec<Death>,
    pub quantum: Vec<Quantum>,
    pub incap: Vec<Row>,
    pub crimestat: Vec<Row>,
    pub sessions: Vec<Row>,
    /// `(ym, cell)`.
    pub heat: Vec<(String, HeatCell)>,
    pub file_count: u64,
    pub imported_dirs: u64,
    pub imported_files: u64,
    pub pending_files: u64,
    pub generated_at: Option<String>,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

fn row(v: &Value) -> Row {
    let local = match v.get("source") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty() || s == "local",
        _ => false,
    };
    Row {
        ts: s(v, "ts").unwrap_or_default(),
        player: s(v, "player"),
        local,
    }
}

fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

impl Dataset {
    /// `None` unless the payload is cumulative analytics (`missions` array).
    pub fn parse(v: &Value) -> Option<Dataset> {
        v.get("missions")?.as_array()?;
        let num = |k: &str| v["sources"].get(k).and_then(Value::as_u64).unwrap_or(0);
        Some(Dataset {
            months: arr(v, "availableMonths")
                .iter()
                .filter_map(|m| m.as_str().map(str::to_string))
                .collect(),
            players: arr(v, "players")
                .iter()
                .filter_map(|m| m.as_str().map(str::to_string))
                .collect(),
            missions: arr(v, "missions")
                .iter()
                .map(|m| Mission {
                    row: row(m),
                    kind: s(m, "type").unwrap_or_else(|| "Other".into()),
                    faction: s(m, "faction").unwrap_or_else(|| "Unknown".into()),
                    outcome: s(m, "outcome"),
                })
                .collect(),
            deaths: arr(v, "deaths")
                .iter()
                .map(|d| Death {
                    row: row(d),
                    body_id: s(d, "bodyId"),
                })
                .collect(),
            quantum: arr(v, "quantum")
                .iter()
                .map(|q| Quantum {
                    row: row(q),
                    phase: s(q, "phase").unwrap_or_default(),
                    destination: s(q, "destination"),
                })
                .collect(),
            incap: arr(v, "incap").iter().map(row).collect(),
            crimestat: arr(v, "crimestat").iter().map(row).collect(),
            sessions: arr(v, "sessions").iter().map(row).collect(),
            heat: arr(v, "heatcells")
                .iter()
                .map(|c| {
                    (
                        s(c, "ym").unwrap_or_default(),
                        HeatCell {
                            d: c["d"].as_i64().unwrap_or(-1),
                            h: c["h"].as_i64().unwrap_or(-1),
                            n: c["n"].as_f64().unwrap_or(0.0),
                        },
                    )
                })
                .collect(),
            file_count: num("fileCount"),
            imported_dirs: num("importedDirs"),
            imported_files: num("importedFiles"),
            pending_files: num("pendingFiles"),
            generated_at: s(v, "generatedAt"),
        })
    }

    /// Month list oldest first.
    pub fn months_asc(&self) -> Vec<String> {
        let mut m = self.months.clone();
        m.sort();
        m
    }

    /// Distinct mission types, in first-seen order (`ts`).
    pub fn types(&self) -> Vec<String> {
        let mut seen = Vec::new();
        for m in &self.missions {
            if !seen.contains(&m.kind) {
                seen.push(m.kind.clone());
            }
        }
        seen
    }

    /// Distinct factions, sorted (`fs`).
    pub fn factions(&self) -> Vec<String> {
        let set: BTreeSet<String> = self.missions.iter().map(|m| m.faction.clone()).collect();
        set.into_iter().collect()
    }
}

/// A chip set: `None` = all.
pub type Pick = Option<BTreeSet<String>>;

fn has(set: &Pick, v: &str) -> bool {
    match set {
        None => true,
        Some(s) if s.is_empty() => true,
        Some(s) => s.contains(v),
    }
}

/// Toggle `v` in a chip set (`tog`): an emptied set means all again.
pub fn toggle(set: &mut Pick, v: &str) {
    let mut next = set.take().unwrap_or_default();
    if !next.remove(v) {
        next.insert(v.to_string());
    }
    *set = if next.is_empty() { None } else { Some(next) };
}

/// The Analyze filters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filters {
    /// Log scope "My logs": only this machine's rows.
    pub mine: bool,
    /// Selected months; `None` = every available month. An empty set
    /// selects nothing (the "None" chip).
    pub months: Option<BTreeSet<String>>,
    pub players: Pick,
    pub types: Pick,
    pub factions: Pick,
    pub outcomes: Pick,
}

impl Filters {
    fn log_sel(&self, r: &Row) -> bool {
        !self.mine || r.local
    }
    /// `mSel`. With every month selected, rows without a timestamp drop out,
    /// as in the JS (its month set never holds `''`).
    pub fn m_sel(&self, ym: &str) -> bool {
        match &self.months {
            None => !ym.is_empty(),
            Some(s) => s.contains(ym),
        }
    }
    fn p_sel(&self, p: &Option<String>) -> bool {
        match p {
            Some(p) => has(&self.players, p),
            None => has(&self.players, ""),
        }
    }
    pub fn t_sel(&self, t: &str) -> bool {
        has(&self.types, t)
    }
    pub fn f_sel(&self, f: &str) -> bool {
        has(&self.factions, f)
    }
    pub fn o_sel(&self, o: Option<&str>) -> bool {
        has(&self.outcomes, o.unwrap_or(""))
    }
    /// The shared row filter (`baseM`, `baseD`, ...).
    pub fn base(&self, r: &Row) -> bool {
        self.log_sel(r) && self.m_sel(ym_of(&r.ts)) && self.p_sel(&r.player)
    }
    pub fn month_selected(&self, ym: &str) -> bool {
        match &self.months {
            None => true,
            Some(s) => s.contains(ym),
        }
    }
    /// Number of active filters (the "N filters" button).
    pub fn active_count(&self, d: &Dataset) -> usize {
        active_filters(self, d).len()
    }
}

/// Which filter an active-filter chip clears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKey {
    Scope,
    Players,
    Types,
    Factions,
    Outcomes,
    Months,
}

/// The active-filter chips (`af`).
pub fn active_filters(f: &Filters, d: &Dataset) -> Vec<(FilterKey, String)> {
    let join = |s: &BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>().join(", ");
    let mut af = Vec::new();
    if f.mine {
        af.push((FilterKey::Scope, "my logs".to_string()));
    }
    if let Some(p) = f.players.as_ref().filter(|s| !s.is_empty()) {
        af.push((FilterKey::Players, format!("pilots: {}", join(p))));
    }
    if let Some(p) = f.types.as_ref().filter(|s| !s.is_empty()) {
        af.push((FilterKey::Types, format!("type: {}", join(p))));
    }
    if let Some(p) = f.factions.as_ref().filter(|s| !s.is_empty()) {
        af.push((FilterKey::Factions, format!("faction: {}", join(p))));
    }
    if let Some(p) = f.outcomes.as_ref().filter(|s| !s.is_empty()) {
        let labels: Vec<&str> = p.iter().map(|o| outcome_label(o)).collect();
        af.push((
            FilterKey::Outcomes,
            format!("outcome: {}", labels.join(", ")),
        ));
    }
    if let Some(m) = &f.months {
        let all = m.len() == d.months.len() && d.months.iter().all(|x| m.contains(x));
        if !all {
            af.push((
                FilterKey::Months,
                format!(
                    "{} month{} selected",
                    m.len(),
                    if m.len() == 1 { "" } else { "s" }
                ),
            ));
        }
    }
    af
}

/// Per-pilot leaderboard row.
#[derive(Debug, Clone, PartialEq)]
pub struct PilotRow {
    pub name: String,
    pub total: u32,
    pub done: u32,
    pub deaths: u32,
}

/// Pilot comparison card.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareRow {
    pub name: String,
    pub rate: u32,
    pub total: u32,
    pub deaths: u32,
    pub sessions: u32,
    pub deaths_per_session: f64,
}

/// One KPI tile: label, value, optional delta line.
#[derive(Debug, Clone, PartialEq)]
pub struct Kpi {
    pub label: &'static str,
    pub value: String,
    pub delta: Option<String>,
}

/// Everything the Home views draw, for one dataset and filter state.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub kpis: Vec<Kpi>,
    /// Missions behind the donut (type and faction filters applied).
    pub ms_main: Vec<Mission>,
    /// Missions behind the by-type bars (outcome and faction filters).
    pub ms_bars: Vec<Mission>,
    /// Missions behind the by-faction rows (outcome and type filters).
    pub ms_fac: Vec<Mission>,
    pub pilots: Vec<PilotRow>,
    pub compare: Vec<CompareRow>,
    /// Top quantum destinations `(name, count)`.
    pub destinations: Vec<(String, u32)>,
    pub qt_select: usize,
    pub qt_arrive: usize,
    pub deaths: Vec<Death>,
    pub heat: Vec<HeatCell>,
    /// Scoped counts for the header (missions, deaths, pilots).
    pub missions: usize,
    pub deaths_n: usize,
    pub pilots_n: usize,
}

struct Agg {
    done: usize,
    deaths: usize,
    sessions: usize,
}

fn agg_months(d: &Dataset, f: &Filters, set: &HashSet<String>) -> Agg {
    let in_set = |r: &Row| f.log_sel(r) && f.p_sel(&r.player) && set.contains(ym_of(&r.ts));
    Agg {
        done: d
            .missions
            .iter()
            .filter(|m| {
                in_set(&m.row)
                    && f.t_sel(&m.kind)
                    && f.f_sel(&m.faction)
                    && m.outcome.as_deref() == Some("Complete")
            })
            .count(),
        deaths: d.deaths.iter().filter(|x| in_set(&x.row)).count(),
        sessions: d.sessions.iter().filter(|x| in_set(x)).count(),
    }
}

fn delta(c: usize, prev: Option<usize>, n: usize) -> Option<String> {
    let pv = prev?;
    Some(if pv > 0 {
        let pct = ((c as f64 - pv as f64) / pv as f64 * 100.0).round() as i64;
        format!(
            "{}{}% vs prior {}mo",
            if c >= pv { "+" } else { "" },
            pct,
            n
        )
    } else if c > 0 {
        "new".into()
    } else {
        "\u{2014}".into()
    })
}

/// Build the view model (`buildAnalyzeModel`).
pub fn build(d: &Dataset, f: &Filters) -> Model {
    let base_m: Vec<&Mission> = d.missions.iter().filter(|m| f.base(&m.row)).collect();
    let base_d: Vec<&Death> = d.deaths.iter().filter(|x| f.base(&x.row)).collect();
    let base_q: Vec<&Quantum> = d.quantum.iter().filter(|x| f.base(&x.row)).collect();
    let n_incap = d.incap.iter().filter(|x| f.base(x)).count();
    let n_crime = d.crimestat.iter().filter(|x| f.base(x)).count();

    let ms_type: Vec<&Mission> = base_m
        .iter()
        .copied()
        .filter(|m| f.t_sel(&m.kind) && f.f_sel(&m.faction))
        .collect();
    let done = ms_type
        .iter()
        .filter(|m| m.outcome.as_deref() == Some("Complete"))
        .count();
    let rate = if ms_type.is_empty() {
        0
    } else {
        (100.0 * done as f64 / ms_type.len() as f64).round() as u32
    };
    let mut pil: BTreeSet<&str> = BTreeSet::new();
    for m in &ms_type {
        if let Some(p) = &m.row.player {
            pil.insert(p);
        }
    }
    for x in &base_d {
        if let Some(p) = &x.row.player {
            pil.insert(p);
        }
    }

    // Selected months, oldest first; `None` means all available.
    let sel: Vec<String> = match &f.months {
        Some(s) => s.iter().cloned().collect(),
        None => d.months_asc(),
    };
    let n = sel.len();
    let cur_sessions = d.sessions.iter().filter(|s| f.base(s)).count();
    let prev = if n > 0 {
        let set: HashSet<String> = (1..=n as i32).map(|i| month_minus(&sel[0], i)).collect();
        Some(agg_months(d, f, &set))
    } else {
        None
    };
    let qt_select = base_q.iter().filter(|q| q.phase == "select").count();
    let qt_arrive = base_q.iter().filter(|q| q.phase == "arrive").count();
    let kpis = vec![
        Kpi {
            label: "Active pilots",
            value: pil.len().to_string(),
            delta: None,
        },
        Kpi {
            label: "Sessions",
            value: cur_sessions.to_string(),
            delta: delta(cur_sessions, prev.as_ref().map(|p| p.sessions), n),
        },
        Kpi {
            label: "Missions done",
            value: done.to_string(),
            delta: delta(done, prev.as_ref().map(|p| p.done), n),
        },
        Kpi {
            label: "Completion",
            value: format!("{rate}%"),
            delta: None,
        },
        Kpi {
            label: "Deaths",
            value: base_d.len().to_string(),
            delta: delta(base_d.len(), prev.as_ref().map(|p| p.deaths), n),
        },
        Kpi {
            label: "QT hops",
            value: qt_select.to_string(),
            delta: Some(format!("{qt_arrive} arrivals")),
        },
        Kpi {
            label: "Incapacitated",
            value: n_incap.to_string(),
            delta: None,
        },
        Kpi {
            label: "CrimeStat",
            value: n_crime.to_string(),
            delta: None,
        },
    ];

    let ms_main: Vec<Mission> = ms_type.iter().map(|m| (*m).clone()).collect();
    let ms_bars: Vec<Mission> = base_m
        .iter()
        .filter(|m| f.o_sel(m.outcome.as_deref()) && f.f_sel(&m.faction))
        .map(|m| (*m).clone())
        .collect();
    let ms_fac: Vec<Mission> = base_m
        .iter()
        .filter(|m| f.o_sel(m.outcome.as_deref()) && f.t_sel(&m.kind))
        .map(|m| (*m).clone())
        .collect();

    // Pilot leaderboard.
    let mut by: BTreeMap<String, (u32, u32, u32)> = BTreeMap::new();
    let key = |p: &Option<String>| p.clone().unwrap_or_else(|| "?".into());
    for m in &ms_type {
        let b = by.entry(key(&m.row.player)).or_default();
        b.0 += 1;
        if m.outcome.as_deref() == Some("Complete") {
            b.1 += 1;
        }
    }
    for x in &base_d {
        by.entry(key(&x.row.player)).or_default().2 += 1;
    }
    let mut pilots: Vec<PilotRow> = by
        .into_iter()
        .map(|(name, (total, done, deaths))| PilotRow {
            name,
            total,
            done,
            deaths,
        })
        .collect();
    pilots.sort_by_key(|p| std::cmp::Reverse(p.done));

    // Comparison: sessions counted per pilot (pilot filter still applies to
    // base rows, as in the JS).
    let mut cby: BTreeMap<String, (u32, u32, u32, u32)> = BTreeMap::new();
    for m in &ms_type {
        let b = cby.entry(key(&m.row.player)).or_default();
        b.1 += 1;
        if m.outcome.as_deref() == Some("Complete") {
            b.0 += 1;
        }
    }
    for x in &base_d {
        cby.entry(key(&x.row.player)).or_default().2 += 1;
    }
    for s in d.sessions.iter().filter(|s| f.base(s)) {
        cby.entry(key(&s.player)).or_default().3 += 1;
    }
    let mut compare: Vec<CompareRow> = cby
        .into_iter()
        .map(|(name, (done, total, deaths, sessions))| CompareRow {
            name,
            rate: if total > 0 {
                (100.0 * done as f64 / total as f64).round() as u32
            } else {
                0
            },
            total,
            deaths,
            sessions,
            deaths_per_session: if sessions > 0 {
                deaths as f64 / sessions as f64
            } else {
                0.0
            },
        })
        .filter(|r| r.total > 0 || r.sessions > 0)
        .collect();
    compare.sort_by_key(|c| std::cmp::Reverse(c.rate));

    // Quantum destinations.
    let mut dest: BTreeMap<String, u32> = BTreeMap::new();
    for q in &base_q {
        if q.phase == "select" {
            if let Some(dn) = &q.destination {
                *dest.entry(dn.clone()).or_default() += 1;
            }
        }
    }
    let mut destinations: Vec<(String, u32)> = dest.into_iter().collect();
    destinations.sort_by_key(|d| std::cmp::Reverse(d.1));
    destinations.truncate(12);

    // Heat: the aggregate cells, cut to the selected months; rebuilt from the
    // event streams only when a pilot or "My logs" is selected (the
    // aggregate has no pilot or provenance), as `resolveHeatcells` does.
    let pilot_or_mine = f.mine || f.players.as_ref().is_some_and(|p| !p.is_empty());
    let heat = if pilot_or_mine {
        heat_from_rows(d, f)
    } else {
        d.heat
            .iter()
            .filter(|(ym, _)| f.month_selected(ym))
            .map(|(_, c)| *c)
            .collect()
    };

    let mut scoped_pilots: BTreeSet<&str> = BTreeSet::new();
    for m in &base_m {
        if let Some(p) = &m.row.player {
            scoped_pilots.insert(p);
        }
    }
    for x in &base_d {
        if let Some(p) = &x.row.player {
            scoped_pilots.insert(p);
        }
    }

    Model {
        kpis,
        ms_main,
        ms_bars,
        ms_fac,
        pilots,
        compare,
        destinations,
        qt_select,
        qt_arrive,
        deaths: base_d.iter().map(|x| (*x).clone()).collect(),
        heat,
        missions: base_m.len(),
        deaths_n: base_d.len(),
        pilots_n: scoped_pilots.len(),
    }
}

/// Heat cells from timestamped rows (`heatcellsFromEvents`), bucketed in
/// UTC: the timestamps are UTC and the screen has no time-zone source. The
/// aggregate `heatcells` from gc-core use the engine's offset.
fn heat_from_rows(d: &Dataset, f: &Filters) -> Vec<HeatCell> {
    let mut grid = [[0f64; 24]; 7];
    let mut add = |r: &Row| {
        if !f.base(r) {
            return;
        }
        if let Some((dow, h)) = weekday_hour(&r.ts) {
            grid[dow][h] += 1.0;
        }
    };
    d.missions.iter().for_each(|m| add(&m.row));
    d.sessions.iter().for_each(&mut add);
    d.deaths.iter().for_each(|x| add(&x.row));
    d.quantum.iter().for_each(|x| add(&x.row));
    d.incap.iter().for_each(&mut add);
    d.crimestat.iter().for_each(&mut add);
    let mut out = Vec::new();
    for (dd, row) in grid.iter().enumerate() {
        for (h, n) in row.iter().enumerate() {
            if *n > 0.0 {
                out.push(HeatCell {
                    d: dd as i64,
                    h: h as i64,
                    n: *n,
                });
            }
        }
    }
    out
}

/// Monday-first weekday and hour of an ISO `YYYY-MM-DDTHH:..` timestamp.
pub fn weekday_hour(ts: &str) -> Option<(usize, usize)> {
    let b = ts.as_bytes();
    if b.len() < 13 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let y = num(0..4)?;
    let m = num(5..7)?;
    let d = num(8..10)?;
    let h = num(11..13)?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(0..24).contains(&h) {
        return None;
    }
    // Days from civil (Howard Hinnant); 1970-01-01 was a Thursday.
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let dow_mon0 = (days + 3).rem_euclid(7); // 0 = Monday
    Some((dow_mon0 as usize, h as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Dataset {
        Dataset::parse(&json!({
            "availableMonths": ["2026-07", "2026-06"],
            "players": ["TestPilot", "TestPilotTwo"],
            "missions": [
                {"type": "Bounty", "faction": "Unknown", "outcome": "Complete", "player": "TestPilot", "ts": "2026-06-17T07:30:40.457Z", "source": "local"},
                {"type": "Bounty", "faction": "Unknown", "outcome": "Fail", "player": "TestPilot", "ts": "2026-06-17T08:30:40.457Z"},
                {"type": "Delivery", "faction": "Covalex", "outcome": "Abandon", "player": "TestPilotTwo", "ts": "2026-07-01T08:30:40.457Z", "source": "900000000001"}
            ],
            "deaths": [{"player": "TestPilot", "ts": "2026-06-17T08:41:01.103Z", "bodyId": "1"}],
            "quantum": [
                {"phase": "select", "destination": "rs_ext_cru-leo1", "player": "TestPilotTwo", "ts": "2026-07-23T23:55:53.091Z"},
                {"phase": "arrive", "player": "TestPilotTwo", "ts": "2026-07-26T05:08:02.800Z"}
            ],
            "incap": [], "crimestat": [],
            "sessions": [{"player": "TestPilot", "ts": "2026-06-17T06:59:00.000Z"}, {"player": "TestPilot", "ts": null}],
            "heatcells": [{"ym": "2026-06", "d": 2, "h": 7, "n": 3}, {"ym": "2026-07", "d": 0, "h": 1, "n": 1}],
            "sources": {"fileCount": 5}
        }))
        .unwrap()
    }

    #[test]
    fn parses_and_counts() {
        let d = sample();
        assert_eq!(d.file_count, 5);
        let m = build(&d, &Filters::default());
        assert_eq!(m.missions, 3);
        assert_eq!(m.kpis[2].value, "1"); // missions done
        assert_eq!(m.kpis[3].value, "33%");
        assert_eq!(m.kpis[1].value, "1"); // the session without ts drops out
        assert_eq!(m.qt_select, 1);
        assert_eq!(m.destinations, vec![("rs_ext_cru-leo1".to_string(), 1)]);
        assert_eq!(m.heat.len(), 2);
        assert!(Dataset::parse(&json!({"error": "x"})).is_none());
    }

    #[test]
    fn filters_cut_rows() {
        let d = sample();
        let mut f = Filters::default();
        toggle(&mut f.types, "Delivery");
        let m = build(&d, &f);
        assert_eq!(m.ms_main.len(), 1);
        assert_eq!(m.ms_bars.len(), 3); // bars ignore the type filter
        f.types = None;
        f.mine = true;
        assert_eq!(build(&d, &f).missions, 2);
        f.mine = false;
        f.months = Some(["2026-07".to_string()].into_iter().collect());
        let m = build(&d, &f);
        assert_eq!(m.missions, 1);
        assert_eq!(m.heat.len(), 1);
        assert_eq!(active_filters(&f, &d).len(), 1);
        f.months = Some(BTreeSet::new());
        assert_eq!(build(&d, &f).missions, 0);
        toggle(&mut f.players, "TestPilot");
        toggle(&mut f.players, "TestPilot");
        assert!(f.players.is_none());
    }

    #[test]
    fn weekday_and_months() {
        // 2026-06-17 is a Wednesday.
        assert_eq!(weekday_hour("2026-06-17T07:30:40Z"), Some((2, 7)));
        assert_eq!(weekday_hour("1970-01-01T00:00:00Z"), Some((3, 0)));
        assert_eq!(weekday_hour("bad"), None);
        assert_eq!(month_minus("2026-01", 1), "2025-12");
        assert_eq!(month_minus("2026-03", 14), "2025-01");
        assert_eq!(ym_of("2026-06-17T00"), "2026-06");
        assert_eq!(ym_of(""), "");
    }
}
