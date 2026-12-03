//! Rollups for the screen: per game build (`sessionHealthRollup` of
//! `feat/stability-ship-usage`, with the fork master's crash cause and
//! categories) and per ship (`shipUsageRollup`, per ship only: the local
//! log is one pilot's own).

use crate::db::Loaded;
use crate::{time, Basis, UNKNOWN_BUILD};
use gc_parse::stability::Category;
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What a number means and where it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Label {
    pub metric: &'static str,
    pub basis: Basis,
    pub note: &'static str,
}

/// The basis of every number in a [`Snapshot`].
pub const LABELS: &[Label] = &[
    Label {
        metric: "sessions",
        basis: Basis::Verified,
        note: "Game launches: one per log, counted from its \"Log started\" line.",
    },
    Label {
        metric: "crashesVerified",
        basis: Basis::Verified,
        note: "Disconnect lines with cause 30013 (GeneralSignal, a real client crash).",
    },
    Label {
        metric: "disconnects",
        basis: Basis::Verified,
        note: "Disconnect lines on the real channel, routine teardown and shutdown left out.",
    },
    Label {
        metric: "byCategory",
        basis: Basis::Verified,
        note: "Disconnect lines by cause code (crash, voluntary, idle, timeout, server, shutdown, teardown, other).",
    },
    Label {
        metric: "crashesInferred",
        basis: Basis::Inferred,
        note: "Finished sessions with no disconnect line before the log ended. A crash, or a log cut short.",
    },
    Label {
        metric: "avgSessionMinutes",
        basis: Basis::Inferred,
        note: "First to last line time of finished sessions; the last line is near, not at, the end.",
    },
    Label {
        metric: "shipHours",
        basis: Basis::Inferred,
        note: "Distinct clock hours with a seat release of that ship: presence, not flight time.",
    },
];

fn by_category_ser<S: Serializer>(m: &BTreeMap<Category, u32>, s: S) -> Result<S::Ok, S::Error> {
    s.collect_map(m.iter().map(|(k, v)| (k.as_str(), v)))
}

/// One game build.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRow {
    pub build: String,
    pub sessions: u32,
    /// Cause 30013 lines (verified).
    pub crashes_verified: u32,
    /// Finished sessions with no disconnect line (inferred).
    pub crashes_inferred: u32,
    /// Non-routine disconnect lines (verified).
    pub disconnects: u32,
    #[serde(serialize_with = "by_category_ser")]
    pub by_category: BTreeMap<Category, u32>,
    /// Average over finished sessions (inferred).
    pub avg_session_minutes: Option<f64>,
    /// The newest session start, for ordering.
    pub last_seen: Option<String>,
}

/// One ship.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShipRow {
    pub ship: String,
    /// Distinct clock hours with a release of this ship (inferred).
    pub hours: u32,
    /// Sessions in which it was flown.
    pub sessions: u32,
    pub last_flown: Option<String>,
}

/// One crash line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashRow {
    pub at: Option<String>,
    pub build: String,
    /// From the reason text ("after N minutes and M seconds").
    pub crash_uptime_secs: Option<i64>,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub sessions: u32,
    pub crashes_verified: u32,
    pub crashes_inferred: u32,
    pub disconnects: u32,
    pub ship_hours: u32,
}

/// Everything the Stability screen shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Newest build first.
    pub builds: Vec<BuildRow>,
    /// Most hours first, then by name.
    pub ships: Vec<ShipRow>,
    /// Newest first, at most [`MAX_CRASHES`].
    pub crashes: Vec<CrashRow>,
    pub totals: Totals,
    /// The live log's current session (not judged yet), 0 or 1.
    pub in_progress: u32,
    pub labels: Vec<Label>,
    pub replaying: bool,
    pub needs_replay: bool,
    pub error: Option<String>,
}

/// Crashes listed on the screen.
pub const MAX_CRASHES: usize = 50;

fn build_name(s: &crate::db::SessionRec) -> String {
    let nz = |v: &Option<String>| v.clone().filter(|x| !x.trim().is_empty());
    if let Some(v) = nz(&s.file_version) {
        return v;
    }
    match (nz(&s.branch), nz(&s.changelist)) {
        (Some(b), Some(c)) => format!("{b} ({c})"),
        (Some(b), None) => b,
        (None, Some(c)) => format!("changelist {c}"),
        (None, None) => UNKNOWN_BUILD.to_string(),
    }
}

pub(crate) fn build(d: &Loaded) -> Snapshot {
    let live = d.live_session.as_deref();
    let build_of: HashMap<&str, String> = d
        .sessions
        .iter()
        .map(|s| (s.id.as_str(), build_name(s)))
        .collect();
    let crashed: HashSet<&str> = d
        .disconnects
        .iter()
        .filter(|x| x.category == Category::Crash.as_str())
        .map(|x| x.session.as_str())
        .collect();

    #[derive(Default)]
    struct Acc {
        row: Option<BuildRow>,
        minutes: Vec<f64>,
    }
    let mut acc: BTreeMap<String, Acc> = BTreeMap::new();

    let mut in_progress = 0;
    for s in &d.sessions {
        let b = build_name(s);
        let a = acc.entry(b.clone()).or_default();
        let row = a.row.get_or_insert_with(|| empty_row(&b));
        row.sessions += 1;
        if row.last_seen.as_deref() < s.first_at.as_deref() {
            row.last_seen = s.first_at.clone();
        }
        let current = live == Some(s.id.as_str());
        if current {
            in_progress += 1;
            continue;
        }
        if !s.clean && !crashed.contains(s.id.as_str()) {
            row.crashes_inferred += 1;
        }
        if let (Some(a0), Some(a1)) = (
            s.first_at.as_deref().and_then(time::ms),
            s.last_at.as_deref().and_then(time::ms),
        ) {
            if a1 > a0 {
                a.minutes.push((a1 - a0) as f64 / 60_000.0);
            }
        }
    }
    let mut crashes = Vec::new();
    for x in &d.disconnects {
        let b = build_of
            .get(x.session.as_str())
            .cloned()
            .unwrap_or_else(|| UNKNOWN_BUILD.to_string());
        let a = acc.entry(b.clone()).or_default();
        let row = a.row.get_or_insert_with(|| empty_row(&b));
        let cat = Category::parse(&x.category).unwrap_or(Category::Other);
        *row.by_category.entry(cat).or_default() += 1;
        if !cat.routine() {
            row.disconnects += 1;
        }
        if cat == Category::Crash {
            row.crashes_verified += 1;
            crashes.push(CrashRow {
                at: x.at.clone(),
                build: b,
                crash_uptime_secs: x.crash_uptime_secs,
                signal: x.signal.clone(),
            });
        }
    }
    let mut builds: Vec<BuildRow> = acc
        .into_values()
        .filter_map(|a| {
            let mut row = a.row?;
            if !a.minutes.is_empty() {
                row.avg_session_minutes =
                    Some(a.minutes.iter().sum::<f64>() / a.minutes.len() as f64);
            }
            Some(row)
        })
        .collect();
    builds.sort_by(|a, b| {
        b.last_seen
            .cmp(&a.last_seen)
            .then_with(|| a.build.cmp(&b.build))
    });
    crashes.sort_by(|a, b| b.at.cmp(&a.at));
    crashes.truncate(MAX_CRASHES);

    let mut ships: HashMap<&str, ShipRow> = HashMap::new();
    for (ship, _hour, last) in &d.ship_hours {
        let r = ships.entry(ship.as_str()).or_insert_with(|| ShipRow {
            ship: ship.clone(),
            hours: 0,
            sessions: 0,
            last_flown: None,
        });
        r.hours += 1;
        if r.last_flown < *last {
            r.last_flown = last.clone();
        }
    }
    for (ship, _session) in &d.ship_sessions {
        if let Some(r) = ships.get_mut(ship.as_str()) {
            r.sessions += 1;
        }
    }
    let mut ships: Vec<ShipRow> = ships.into_values().collect();
    ships.sort_by(|a, b| b.hours.cmp(&a.hours).then_with(|| a.ship.cmp(&b.ship)));

    let totals = Totals {
        sessions: builds.iter().map(|b| b.sessions).sum(),
        crashes_verified: builds.iter().map(|b| b.crashes_verified).sum(),
        crashes_inferred: builds.iter().map(|b| b.crashes_inferred).sum(),
        disconnects: builds.iter().map(|b| b.disconnects).sum(),
        ship_hours: ships.iter().map(|s| s.hours).sum(),
    };
    Snapshot {
        builds,
        ships,
        crashes,
        totals,
        in_progress,
        labels: LABELS.to_vec(),
        ..Default::default()
    }
}

fn empty_row(build: &str) -> BuildRow {
    BuildRow {
        build: build.to_string(),
        sessions: 0,
        crashes_verified: 0,
        crashes_inferred: 0,
        disconnects: 0,
        by_category: BTreeMap::new(),
        avg_session_minutes: None,
        last_seen: None,
    }
}
