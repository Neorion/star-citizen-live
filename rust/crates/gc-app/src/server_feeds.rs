//! Wiring: gc-server's owner-feature routes over the observers that
//! [`crate::assemble`] builds (gc-insights deaths and shards, the gc-ledger
//! ledger, the mining reference). Rescans go through gc-core's
//! [`Replayer`], so the core must be running before
//! [`ServerFeeds::features`] is called.

use gc_core::{ReplayStart, Replayer};
use gc_insights::deaths::SharedDeaths;
use gc_insights::shards::SharedShards;
use gc_ledger::LedgerHandle;
use gc_server::features::{
    DeathListQuery, DeathReports, Features, LedgerCorrection, LedgerQuery, LedgerRoutes,
    RescanOutcome, ShardCapture, ShardKind,
};
use serde_json::{Map, Value};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Longest a rescan request waits for its replay before answering 202.
pub const RESCAN_WAIT: Duration = Duration::from_secs(300);

/// The feature state the server reads, from [`crate::assemble`].
#[derive(Clone)]
pub struct ServerFeeds {
    pub deaths: SharedDeaths,
    pub shards: SharedShards,
    pub ledger: LedgerHandle,
    /// How long a rescan request waits (tests shorten it).
    pub rescan_wait: Duration,
}

impl std::fmt::Debug for ServerFeeds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServerFeeds")
    }
}

impl ServerFeeds {
    /// The routes, with rescans through `replayer`.
    pub fn features(&self, replayer: Replayer) -> Features {
        let r = Rescanner {
            replayer,
            wait: self.rescan_wait,
        };
        Features {
            deaths: Some(Arc::new(Deaths {
                shared: Arc::clone(&self.deaths),
                r: r.clone(),
            })),
            shards: Some(Arc::new(Shards {
                shared: Arc::clone(&self.shards),
                r: r.clone(),
            })),
            ledger: Some(Arc::new(Ledger {
                handle: self.ledger.clone(),
                r,
            })),
            mining_reference: Some(Arc::from(gc_ledger::mining::REFERENCE_JSON)),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
struct Rescanner {
    replayer: Replayer,
    wait: Duration,
}

impl Rescanner {
    /// Start a replay of `name` and wait for it; `done` reads the counts.
    fn run(&self, name: &str, done: impl FnOnce() -> Map<String, Value>) -> RescanOutcome {
        match self.replayer.start(name) {
            ReplayStart::Started => {}
            ReplayStart::Running => return RescanOutcome::Busy,
            ReplayStart::Unknown => {
                return RescanOutcome::Unavailable(format!("no {name} reader is installed"))
            }
            ReplayStart::Stopped => {
                return RescanOutcome::Unavailable("the log reader is stopping".into())
            }
        }
        if self.replayer.wait(name, self.wait) {
            RescanOutcome::Done(done())
        } else {
            RescanOutcome::Running
        }
    }
}

struct Deaths {
    shared: SharedDeaths,
    r: Rescanner,
}

impl DeathReports for Deaths {
    fn list(&self, q: &DeathListQuery) -> (usize, Vec<Value>) {
        let q = gc_insights::deaths::store::Query {
            limit: Some(q.limit),
            offset: Some(q.offset),
            cause: q.cause.clone(),
            status: q.status.clone(),
            player: q.player.clone(),
        };
        gc_insights::http::death_list(&lock(&self.shared), &q)
    }
    fn get(&self, id: &str) -> Option<Value> {
        gc_insights::http::death_report(&lock(&self.shared), id)
    }
    fn markdown(&self, id: &str) -> Option<String> {
        lock(&self.shared)
            .store
            .get(id)
            .map(gc_insights::deaths::report::to_markdown)
    }
    fn remove(&self, id: &str) -> bool {
        gc_insights::http::death_remove(&mut lock(&self.shared), id)
    }
    fn rescan(&self) -> RescanOutcome {
        let shared = Arc::clone(&self.shared);
        self.r.run(gc_insights::deaths::observer::NAME, move || {
            let sh = lock(&shared);
            gc_insights::http::death_rescan(&sh.last_scan.clone().unwrap_or_default())
        })
    }
}

struct Shards {
    shared: SharedShards,
    r: Rescanner,
}

impl ShardCapture for Shards {
    fn enabled(&self) -> bool {
        lock(&self.shared).enabled
    }
    fn overview(&self) -> Map<String, Value> {
        gc_insights::http::shard_overview(&lock(&self.shared))
    }
    fn events(&self, kind: ShardKind, limit: usize) -> (usize, Vec<Value>) {
        gc_insights::http::shard_events(&lock(&self.shared).store, kind.as_str(), limit)
    }
    fn csv(&self) -> String {
        lock(&self.shared).store.to_csv()
    }
    fn rescan(&self) -> RescanOutcome {
        let shared = Arc::clone(&self.shared);
        self.r.run(gc_insights::shards::observer::NAME, move || {
            let sh = lock(&shared);
            gc_insights::http::shard_rescan(&sh.last_scan.clone().unwrap_or_default())
        })
    }
}

struct Ledger {
    handle: LedgerHandle,
    r: Rescanner,
}

fn to_map<T: serde::Serialize>(v: &T) -> Map<String, Value> {
    match serde_json::to_value(v) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

impl LedgerRoutes for Ledger {
    fn rows(&self, q: &LedgerQuery, limit: usize, offset: usize) -> (usize, Vec<Value>) {
        let q = gc_ledger::ledger::Query {
            from: q.from.clone(),
            to: q.to.clone(),
            system: q.system.clone(),
            location_id: q.location_id.clone(),
            direction: q.direction.clone(),
            kind: q.kind.clone(),
            include_non_success: q.include_non_success,
        };
        let st = self.handle.lock();
        let rows = st.ledger.query(&q);
        let clamp = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let page = gc_ledger::http::page_newest(&rows, clamp(limit), clamp(offset));
        let out = page
            .iter()
            .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
            .collect();
        (rows.len(), out)
    }
    fn summary(&self, from: Option<&str>, to: Option<&str>) -> Map<String, Value> {
        let q = gc_ledger::ledger::Query {
            from: from.map(str::to_string),
            to: to.map(str::to_string),
            ..Default::default()
        };
        to_map(&self.handle.lock().ledger.summary(&q))
    }
    fn stats(&self) -> Map<String, Value> {
        to_map(&self.handle.lock().stats())
    }
    fn csv(&self, include_non_success: bool) -> String {
        let q = gc_ledger::ledger::Query {
            include_non_success,
            ..Default::default()
        };
        let st = self.handle.lock();
        gc_ledger::http::export_csv(st.ledger.query(&q))
    }
    fn ingest(&self) -> RescanOutcome {
        let before = self.handle.lock().ledger.all().count();
        let handle = self.handle.clone();
        self.r.run(gc_ledger::OBSERVER, move || {
            let st = handle.lock();
            let files = st.replay_files;
            let added = st.ledger.all().count().saturating_sub(before);
            let mut m = Map::new();
            m.insert("filesFound".into(), files.into());
            m.insert("filesScanned".into(), files.into());
            // The replay re-reads every file; nothing is skipped as unchanged.
            m.insert("filesSkippedUnchanged".into(), 0.into());
            m.insert("transactionsAdded".into(), added.into());
            m.extend(to_map(&st.stats()));
            m
        })
    }
    fn correct(&self, c: LedgerCorrection) {
        match c {
            LedgerCorrection::Location { id, display } => self.handle.learn_location(&id, &display),
            LedgerCorrection::Item { id, display } => self.handle.learn_item(&id, &display),
        }
    }
}
