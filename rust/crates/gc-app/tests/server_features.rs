//! End to end: the app's owner-feature routes on the real gc-core,
//! gc-insights, gc-ledger and gc-server, over a placeholder death log in
//! a temp folder (no sidecar).

use gc_app::runtime::{Runtime, RuntimeConfig, SidecarMode, Waker};
use gc_app::settings::AppSettings;
use gc_core::{CoreConfig, Tuning};
use gc_server::ServerConfig;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../golden/fixtures/death-fatal-collision-pilot.log")
}

fn call(url: &str, method: &str, path: &str, body: Option<&Value>) -> (u16, String, Vec<u8>) {
    let authority = url.strip_prefix("http://").unwrap();
    let mut s = TcpStream::connect(authority).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let body = body.map(Value::to_string).unwrap_or_default();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n");
    if !body.is_empty() {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(&body);
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, head, buf[split..].to_vec())
}

fn get_json(url: &str, path: &str) -> (u16, Value) {
    let (s, _, b) = call(url, "GET", path, None);
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

fn post_json(url: &str, path: &str, body: Value) -> (u16, Value) {
    let (s, _, b) = call(url, "POST", path, Some(&body));
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

#[test]
fn owner_routes_serve_the_observers_and_rescan_through_the_core() {
    let tmp = tempfile::tempdir().unwrap();
    let live_dir = tmp.path().join("StarCitizen").join("LIVE");
    let backups = live_dir.join("logbackups");
    std::fs::create_dir_all(&backups).unwrap();
    let backup = backups.join("Game Build(0) 00.log");
    std::fs::copy(fixture(), &backup).unwrap();
    std::fs::write(live_dir.join("Game.log"), "").unwrap();
    let data = tmp.path().join("data");

    let (_registry, observers, mut feeds) = gc_app::assemble(&data);
    feeds.rescan_wait = Duration::from_secs(20);
    let cfg = RuntimeConfig {
        data_dir: data.clone(),
        core: CoreConfig {
            data_dir: data.join("engine"),
            log_path: Some(live_dir.join("Game.log")),
            utc_offset_minutes: Some(0),
            backfill: true,
            observers,
            ..Default::default()
        },
        tuning: Some(Tuning {
            poll_interval: Duration::from_millis(50),
            flush_interval: Duration::from_millis(50),
            scan_install_roots: false,
            ..Tuning::default()
        }),
        server: Some(ServerConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            port_fallback: false,
            ..Default::default()
        }),
        feeds: Some(feeds),
        sidecar: SidecarMode::Disabled("test".into()),
        settings: AppSettings::default(),
    };
    let (rt, started) = Runtime::start(cfg, Waker::none()).unwrap();
    let url = rt.server_url().expect("server started");
    let _ = started.local.corpus_sync();

    // The archived death reaches the list, with and without the prefix.
    let start = Instant::now();
    let id = loop {
        let (s, v) = get_json(&url, "/services/star-citizen/deathreports");
        assert_eq!(s, 200, "{v}");
        if v["total"] == 1 {
            break v["data"][0]["id"].as_str().unwrap().to_string();
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no death: {v}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let (s, v) = get_json(&url, &format!("/deathreports/{id}"));
    assert_eq!((s, v["type"].clone()), (200, json!("DeathReport")));
    assert_eq!(v["data"]["id"], id.as_str());
    let (s, head, body) = call(&url, "GET", &format!("/deathreports/{id}/export"), None);
    assert_eq!(s, 200);
    assert!(head.contains(&format!("death-report-{}.md", &id[..8])));
    assert!(String::from_utf8_lossy(&body).starts_with('#'));

    // Rescan runs gc-core's replay and answers with its counts.
    let (s, v) = post_json(
        &url,
        "/services/star-citizen/deathreports/rescan",
        json!({"all": true}),
    );
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["type"], "DeathReportRescan");
    assert!(
        v["files"].as_u64().unwrap() >= 1 && v["lines"].as_u64().unwrap() > 0,
        "{v}"
    );
    assert_eq!(
        v["created"].as_u64().unwrap()
            + v["updated"].as_u64().unwrap()
            + v["skippedDuplicates"].as_u64().unwrap(),
        1,
        "{v}"
    );
    let (s, v) = post_json(
        &url,
        "/deathreports/rescan",
        json!({"path": backup.to_string_lossy()}),
    );
    assert_eq!(s, 200, "a known archive file: {v}");
    let (s, _) = post_json(
        &url,
        "/deathreports/rescan",
        json!({"path": tmp.path().join("other.log").to_string_lossy()}),
    );
    assert_eq!(s, 400);

    // Ledger: rows, totals, ingest through the core.
    let (s, v) = get_json(&url, "/ledger");
    assert_eq!((s, v["type"].clone()), (200, json!("Collection")));
    let (_, v) = get_json(&url, "/services/star-citizen/ledger/summary");
    assert_eq!(v["type"], "LedgerSummary");
    assert!(v.get("bySystem").is_some(), "{v}");
    let (_, v) = get_json(&url, "/ledger/stats");
    assert_eq!(v["type"], "LedgerStats");
    let (s, v) = post_json(&url, "/ledger/ingest", json!({"all": true}));
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["type"], "LedgerIngest");
    assert!(v["filesScanned"].as_u64().unwrap() >= 1, "{v}");
    assert!(v.get("transactions").is_some() && v.get("transactionsAdded").is_some());
    let (s, v) = post_json(
        &url,
        "/ledger/action",
        json!({"action": "learnLocation", "id": "LOC-1", "display": "Test Depot"}),
    );
    assert_eq!((s, v["ok"].clone()), (200, json!(true)));

    // Shards follow the capture switch (off unless the env flag is set).
    let (s, v) = get_json(&url, "/shard");
    if s == 503 {
        assert_eq!(v["enabled"], false);
    } else {
        assert_eq!((s, v["type"].clone()), (200, json!("ShardCapture")));
    }

    let (s, v) = get_json(&url, "/services/star-citizen/mining/reference");
    assert_eq!(s, 200);
    assert!(v.is_object() && !v.as_object().unwrap().is_empty());

    // Delete, then the list is empty.
    let (s, _, _) = call(&url, "DELETE", &format!("/deathreports/{id}"), None);
    assert_eq!(s, 200);
    let (_, v) = get_json(&url, "/deathreports");
    assert_eq!(v["total"], 0);

    rt.shutdown();
}
