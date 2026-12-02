//! JSON shapes for gc-server's owner-feature routes (read only), matching
//! the fork's `functions/deathReportHttp.js` and `functions/shardHttp.js`
//! answers. The routes themselves live in gc-server; the app connects the
//! two at start.

use crate::deaths::{self, DeathsShared};
use crate::shards::store::Summary;
use crate::shards::tracker::Current;
use crate::shards::{self, ShardStore, ShardsShared};
use serde_json::{json, Map, Value};

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// `GET /deathreports`: total matching and the page of list rows.
pub fn death_list(sh: &DeathsShared, q: &deaths::store::Query) -> (usize, Vec<Value>) {
    let (total, rows) = sh.store.list(q);
    let rows = rows
        .iter()
        .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
        .collect();
    (total, rows)
}

/// `GET /deathreports/:id`: the full report.
pub fn death_report(sh: &DeathsShared, id: &str) -> Option<Value> {
    sh.store.get(id).and_then(|r| serde_json::to_value(r).ok())
}

/// `DELETE /deathreports/:id`: true when a report was removed (the
/// removal is saved and the Deaths screen redraws).
pub fn death_remove(sh: &mut DeathsShared, id: &str) -> bool {
    let out = sh.store.remove_saved(id);
    if out {
        sh.changed();
    }
    out
}

/// The counts of a death report rescan (`DeathReportRescan`).
pub fn death_rescan(s: &deaths::ScanStats) -> Map<String, Value> {
    object(json!({
        "files": s.files,
        "lines": s.lines,
        "created": s.created,
        "updated": s.updated,
        "skippedDuplicates": s.skipped,
    }))
}

/// The tracker's `current()`: `{shard, replicant, place, build}`.
pub fn shard_current(c: &Current) -> Value {
    json!({
        "shard": c.shard.as_ref().map(|s| json!({
            "id": s.id,
            "region": s.region,
            "build": s.build,
            "address": s.address,
            "port": s.port,
            "joinedAt": s.joined_at,
        })),
        "replicant": c.replicant,
        "place": c.place.as_ref().map(|p| json!({"token": p.token, "kind": p.kind, "at": p.at})),
        "build": c.build,
    })
}

/// `shardStore.summary()` as JSON.
pub fn shard_summary(s: &Summary) -> Map<String, Value> {
    let regions: Map<String, Value> = s
        .regions
        .iter()
        .map(|(k, n)| (k.clone(), Value::from(*n)))
        .collect();
    let places = |v: &[(String, usize)]| -> Vec<Value> {
        v.iter()
            .map(|(p, n)| json!({"place": p, "count": n}))
            .collect()
    };
    object(json!({
        "counts": {"joins": s.joins, "handoffs": s.handoffs, "authority": s.authority},
        "shards": s.shards.iter().map(|r| json!({
            "shardId": r.shard_id,
            "region": r.region,
            "build": r.build,
            "joins": r.joins,
            "handoffs": r.handoffs,
            "authority": r.authority,
            "firstSeen": r.first_seen,
            "lastSeen": r.last_seen,
            "endpoints": r.endpoints,
        })).collect::<Vec<_>>(),
        "regions": regions,
        "handoffsByPlace": places(&s.handoffs_by_place),
        "authorityByPlace": places(&s.authority_by_place),
    }))
}

/// `GET /shard` without `type` and `enabled`: `current` plus the summary.
pub fn shard_overview(sh: &ShardsShared) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(
        "current".into(),
        sh.current
            .as_ref()
            .map(shard_current)
            .unwrap_or(Value::Null),
    );
    m.extend(shard_summary(&sh.store.summary()));
    m
}

/// `GET /shard/events`: the newest `limit` records of one kind (`joins`,
/// `handoffs` or `authority`), newest first, and that kind's total.
pub fn shard_events(store: &ShardStore, kind: &str, limit: usize) -> (usize, Vec<Value>) {
    fn newest<T: serde::Serialize>(v: &[T], limit: usize) -> (usize, Vec<Value>) {
        let rows = v
            .iter()
            .rev()
            .take(limit)
            .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
            .collect();
        (v.len(), rows)
    }
    match kind {
        "joins" => newest(&store.joins, limit),
        "handoffs" => newest(&store.handoffs, limit),
        "authority" => newest(&store.authority, limit),
        _ => (0, Vec::new()),
    }
}

/// The counts of a shard rescan (`ShardRescan`).
pub fn shard_rescan(s: &shards::observer::ScanStats) -> Map<String, Value> {
    object(json!({
        "files": s.files,
        "lines": s.lines,
        "added": s.added,
        "skippedDuplicates": s.skipped,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shards::store::ShardRow;
    use crate::shards::tracker::{CurrentShard, Endpoint, Place};

    #[test]
    fn shard_shapes_match_the_js() {
        let c = Current {
            shard: Some(CurrentShard {
                id: "pub_euw1b_1234567_100".into(),
                region: Some("euw1b".into()),
                build: Some("1234567".into()),
                address: "203.0.113.5".into(),
                port: 64300,
                joined_at: Some("2026-09-28T00:52:17.679Z".into()),
            }),
            replicant: Some(Endpoint {
                address: "203.0.113.6".into(),
                port: 64301,
                since: None,
            }),
            place: Some(Place {
                token: "Lorville".into(),
                kind: "kiosk",
                at: None,
            }),
            build: None,
        };
        let v = shard_current(&c);
        assert_eq!(v["shard"]["joinedAt"], "2026-09-28T00:52:17.679Z");
        assert_eq!(
            v["replicant"],
            json!({"address": "203.0.113.6", "port": 64301})
        );
        assert_eq!(v["place"]["kind"], "kiosk");
        assert!(v["build"].is_null());

        let s = Summary {
            joins: 1,
            handoffs: 2,
            authority: 0,
            shards: vec![ShardRow {
                shard_id: "pub_euw1b_1234567_100".into(),
                region: Some("euw1b".into()),
                build: None,
                joins: 1,
                handoffs: 2,
                authority: 0,
                first_seen: None,
                last_seen: None,
                endpoints: 3,
            }],
            regions: vec![("euw1b".into(), 1)],
            handoffs_by_place: vec![("(unknown)".into(), 2)],
            authority_by_place: vec![],
        };
        let m = Value::Object(shard_summary(&s));
        assert_eq!(
            m["counts"],
            json!({"joins": 1, "handoffs": 2, "authority": 0})
        );
        assert_eq!(m["shards"][0]["shardId"], "pub_euw1b_1234567_100");
        assert_eq!(m["shards"][0]["endpoints"], 3);
        assert_eq!(m["regions"], json!({"euw1b": 1}));
        assert_eq!(
            m["handoffsByPlace"],
            json!([{"place": "(unknown)", "count": 2}])
        );
        assert_eq!(m["authorityByPlace"], json!([]));

        let store = ShardStore::memory();
        assert_eq!(shard_events(&store, "joins", 5), (0, vec![]));
        assert_eq!(shard_events(&store, "nope", 5), (0, vec![]));
        let r = Value::Object(shard_rescan(&shards::observer::ScanStats {
            files: 1,
            lines: 2,
            added: 3,
            skipped: 4,
        }));
        assert_eq!(
            r,
            json!({"files": 1, "lines": 2, "added": 3, "skippedDuplicates": 4})
        );
        let r = Value::Object(death_rescan(&deaths::ScanStats {
            files: 1,
            lines: 2,
            created: 3,
            updated: 4,
            skipped: 5,
        }));
        assert_eq!(r["skippedDuplicates"], 5);
        assert_eq!(r["created"], 3);
    }
}
