//! Owner-feature routes (server.md section 2.7) against fake feature
//! stores: paths with and without the prefix, input checks, framing.

use gc_model::api::{ApiError, ApiResult, LocalApi};
use gc_model::BusMessage;
use gc_server::features::{
    DeathListQuery, DeathReports, Features, LedgerCorrection, LedgerQuery, LedgerRoutes,
    RescanOutcome, ShardCapture, ShardKind,
};
use gc_server::{Server, ServerConfig, ServerHandle};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---------- fake LocalApi: only the known-log-file lookups answer ----------

struct Api {
    live: PathBuf,
    backup: PathBuf,
}

fn no() -> ApiResult {
    Err(ApiError::new(404, "not in this test"))
}

impl LocalApi for Api {
    fn status(&self) -> ApiResult {
        no()
    }
    fn monitor(&self, _: Option<usize>) -> ApiResult {
        no()
    }
    fn feed(&self, _: Option<usize>) -> ApiResult {
        no()
    }
    fn rules(&self) -> ApiResult {
        no()
    }
    fn mission_groups(&self) -> ApiResult {
        no()
    }
    fn combat(&self) -> ApiResult {
        no()
    }
    fn analytics(&self) -> ApiResult {
        no()
    }
    fn corpus(&self) -> ApiResult {
        Ok(json!({"type": "LogCorpus", "files": [
            {"path": self.backup.to_string_lossy(), "role": "backup"}
        ]}))
    }
    fn corpus_sync(&self) -> ApiResult {
        no()
    }
    fn corpus_import(&self, _: &Value) -> ApiResult {
        no()
    }
    fn corpus_remove(&self, _: &Value) -> ApiResult {
        no()
    }
    fn fs_list(&self, _: &str) -> ApiResult {
        no()
    }
    fn activity_tree(&self) -> ApiResult {
        no()
    }
    fn log_info(&self) -> ApiResult {
        Ok(json!({"path": self.live.to_string_lossy(), "exists": true}))
    }
    fn log_slice(&self, _: Option<u64>, _: Option<u64>) -> ApiResult {
        no()
    }
    fn reparse_start(&self) -> ApiResult {
        no()
    }
    fn reparse_status(&self) -> ApiResult {
        no()
    }
    fn collection(&self, _: &str) -> Option<ApiResult> {
        None
    }
    fn subscribe(&self) -> std::sync::mpsc::Receiver<BusMessage> {
        std::sync::mpsc::channel().1
    }
}

// ---------- fake features ----------

const ID: &str = "0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl Log {
    fn push(&self, s: String) {
        self.0.lock().unwrap().push(s);
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

struct Deaths {
    log: Arc<Log>,
    next: Mutex<RescanOutcome>,
}

impl DeathReports for Deaths {
    fn list(&self, q: &DeathListQuery) -> (usize, Vec<Value>) {
        self.log.push(format!("list {q:?}"));
        (7, vec![json!({"id": ID, "status": "confirmed"})])
    }
    fn get(&self, id: &str) -> Option<Value> {
        (id == ID).then(|| json!({"id": ID, "cause": "collision"}))
    }
    fn markdown(&self, id: &str) -> Option<String> {
        (id == ID).then(|| "# Death report\n".to_string())
    }
    fn remove(&self, id: &str) -> bool {
        self.log.push(format!("remove {id}"));
        id == ID
    }
    fn rescan(&self) -> RescanOutcome {
        self.log.push("rescan".into());
        self.next.lock().unwrap().clone()
    }
}

struct Shards {
    on: Mutex<bool>,
    log: Arc<Log>,
}

impl ShardCapture for Shards {
    fn enabled(&self) -> bool {
        *self.on.lock().unwrap()
    }
    fn overview(&self) -> Map<String, Value> {
        map(json!({"current": null, "counts": {"joins": 1, "handoffs": 2, "authority": 0}}))
    }
    fn events(&self, kind: ShardKind, limit: usize) -> (usize, Vec<Value>) {
        self.log.push(format!("events {} {limit}", kind.as_str()));
        (2, vec![json!({"id": "h2"}), json!({"id": "h1"})])
    }
    fn csv(&self) -> String {
        "at,kind\n".into()
    }
    fn rescan(&self) -> RescanOutcome {
        RescanOutcome::Done(map(
            json!({"files": 2, "lines": 10, "added": 1, "skippedDuplicates": 3}),
        ))
    }
}

struct Ledger {
    log: Arc<Log>,
}

impl LedgerRoutes for Ledger {
    fn rows(&self, q: &LedgerQuery, limit: usize, offset: usize) -> (usize, Vec<Value>) {
        self.log.push(format!("rows {q:?} {limit} {offset}"));
        (1, vec![json!({"id": "t1", "direction": "spend"})])
    }
    fn summary(&self, from: Option<&str>, to: Option<&str>) -> Map<String, Value> {
        self.log.push(format!("summary {from:?} {to:?}"));
        map(json!({"count": 1, "spend": 10.0, "income": 0.0, "net": -10.0, "bySystem": {}}))
    }
    fn stats(&self) -> Map<String, Value> {
        map(json!({"transactions": 1, "commodityNamesLearned": 0, "pendingUnpaired": 0}))
    }
    fn csv(&self, include_non_success: bool) -> String {
        format!("id\n# all={include_non_success}\n")
    }
    fn ingest(&self) -> RescanOutcome {
        RescanOutcome::Busy
    }
    fn correct(&self, c: LedgerCorrection) {
        self.log.push(format!("correct {c:?}"));
    }
}

struct Env {
    h: ServerHandle,
    log: Arc<Log>,
    deaths: Arc<Deaths>,
    shards: Arc<Shards>,
    dir: PathBuf,
}

fn env(tag: &str) -> Env {
    let dir = std::env::temp_dir().join(format!("gc-server-feat-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("logbackups")).unwrap();
    let live = dir.join("Game.log");
    let backup = dir.join("logbackups").join("Game Build(0) 00.log");
    std::fs::write(&live, "").unwrap();
    std::fs::write(&backup, "").unwrap();
    let log = Arc::new(Log::default());
    let deaths = Arc::new(Deaths {
        log: log.clone(),
        next: Mutex::new(RescanOutcome::Done(map(json!({
            "files": 2, "lines": 40, "created": 1, "updated": 0, "skippedDuplicates": 2
        })))),
    });
    let shards = Arc::new(Shards {
        on: Mutex::new(false),
        log: log.clone(),
    });
    let features = Features {
        deaths: Some(deaths.clone()),
        shards: Some(shards.clone()),
        ledger: Some(Arc::new(Ledger { log: log.clone() })),
        mining_reference: Some(Arc::from(r#"{"version":"4.10.1","lasers":[]}"#)),
    };
    let cfg = ServerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        features,
        ..Default::default()
    };
    let h = Server::start(cfg, Arc::new(Api { live, backup })).unwrap();
    Env {
        h,
        log,
        deaths,
        shards,
        dir,
    }
}

struct Resp {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("bad json {e}: {}", String::from_utf8_lossy(&self.body)))
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

fn req(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut r = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
        addr.port()
    );
    for (k, v) in headers {
        r.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() {
        r.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    r.push_str("\r\n");
    r.push_str(body);
    s.write_all(r.as_bytes()).unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    Resp {
        status,
        head,
        body: buf[split..].to_vec(),
    }
}

const P: &str = "/services/star-citizen";
const CT: (&str, &str) = ("Content-Type", "application/json");

fn get(e: &Env, path: &str) -> Resp {
    req(e.h.addr(), "GET", path, &[], "")
}

fn post(e: &Env, path: &str, body: &str) -> Resp {
    req(e.h.addr(), "POST", path, &[CT], body)
}

// ---------- tests ----------

#[test]
fn death_report_routes() {
    let e = env("deaths");
    for base in [P, ""] {
        let r = get(
            &e,
            &format!("{base}/deathreports?limit=9999&offset=-4&cause=collision&status="),
        );
        assert_eq!(r.status, 200, "{base}");
        let v = r.json();
        assert_eq!(v["type"], "Collection");
        assert_eq!(v["total"], 7);
        assert_eq!(v["data"][0]["id"], ID);
        let calls = e.log.take();
        assert!(
            calls[0].contains("limit: 500") && calls[0].contains("offset: 0"),
            "limit clamped, negative offset is 0: {calls:?}"
        );
        assert!(
            calls[0].contains("cause: Some(\"collision\")") && calls[0].contains("status: None")
        );

        let r = get(&e, &format!("{base}/deathreports/{ID}"));
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["type"], "DeathReport");
        assert_eq!(r.json()["data"]["cause"], "collision");
    }
    // Default limit and bad numbers.
    get(&e, "/deathreports?limit=abc");
    assert!(e.log.take()[0].contains("limit: 50"));

    let other = "ffffffffffffffffffffffffffffffff";
    let r = get(&e, &format!("/deathreports/{other}"));
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (404, json!("Death report not found"))
    );
    // Ids are 32 lower-case hex digits; anything else is an unknown path.
    for bad in ["0123", "0123456789ABCDEF0123456789abcdef", "..%2F..%2Fetc"] {
        let r = get(&e, &format!("{P}/deathreports/{bad}"));
        assert_eq!(r.status, 404, "{bad}");
        assert_eq!(r.json()["error"], "Not found");
    }

    // Export.
    let r = get(&e, &format!("{P}/deathreports/{ID}/export"));
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").unwrap(),
        "text/markdown; charset=utf-8"
    );
    assert_eq!(
        r.header("content-disposition").unwrap(),
        "attachment; filename=\"death-report-01234567.md\""
    );
    assert_eq!(r.text(), "# Death report\n");
    let r = get(&e, &format!("/deathreports/{ID}/export?format=json"));
    assert_eq!(r.header("content-type").unwrap(), "application/json");
    assert_eq!(r.json()["id"], ID);
    let r = get(&e, &format!("/deathreports/{ID}/export?format=pdf"));
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (400, json!("format must be md or json"))
    );
    assert_eq!(
        get(&e, &format!("/deathreports/{other}/export")).status,
        404
    );

    // Delete.
    let r = req(
        e.h.addr(),
        "DELETE",
        &format!("{P}/deathreports/{ID}"),
        &[],
        "",
    );
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), json!({"type": "DeathReportRemoved", "id": ID}));
    let r = req(
        e.h.addr(),
        "DELETE",
        &format!("/deathreports/{other}"),
        &[],
        "",
    );
    assert_eq!(r.status, 404);
    assert_eq!(
        e.log.take(),
        vec![format!("remove {ID}"), format!("remove {other}")]
    );
    // Cross-site delete is refused by the server-wide guard.
    let r = req(
        e.h.addr(),
        "DELETE",
        &format!("/deathreports/{ID}"),
        &[("Origin", "https://evil.example")],
        "",
    );
    assert_eq!(r.status, 403);
    assert!(e.log.take().is_empty(), "nothing removed");
    // Other methods on the list are unknown paths, as in the JS.
    assert_eq!(req(e.h.addr(), "PUT", "/deathreports", &[], "").status, 404);
}

#[test]
fn death_report_rescan_checks_the_body() {
    let e = env("rescan");
    let r = post(&e, &format!("{P}/deathreports/rescan"), r#"{"all":true}"#);
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        json!({"type": "DeathReportRescan", "files": 2, "lines": 40, "created": 1,
               "updated": 0, "skippedDuplicates": 2})
    );
    assert_eq!(e.log.take(), vec!["rescan"]);

    // A known file (live log or corpus) is accepted; anything else is not.
    let backup = e.dir.join("logbackups").join("Game Build(0) 00.log");
    let body = json!({"path": backup.to_string_lossy()}).to_string();
    assert_eq!(post(&e, "/deathreports/rescan", &body).status, 200);
    let live = e.dir.join(".").join("Game.log");
    let body = json!({"path": format!(" {} ", live.to_string_lossy())}).to_string();
    assert_eq!(
        post(&e, "/deathreports/rescan", &body).status,
        200,
        "resolved and trimmed"
    );
    assert_eq!(e.log.take().len(), 2);
    let body = json!({"path": "/etc/passwd"}).to_string();
    let r = post(&e, "/deathreports/rescan", &body);
    assert_eq!(r.status, 400);
    assert_eq!(
        r.json()["error"],
        "path is not a known log file (import it in the log browser first)"
    );
    for bad in [
        "",
        "{}",
        r#"{"all":"yes"}"#,
        r#"{"path":"  "}"#,
        r#"{"path":7}"#,
    ] {
        let r = post(&e, "/deathreports/rescan", bad);
        assert_eq!(r.status, 400, "{bad}");
        assert_eq!(r.json()["error"], "path or all:true required");
    }
    for bad in ["[1]", "not json"] {
        assert_eq!(post(&e, "/deathreports/rescan", bad).status, 400, "{bad}");
    }
    assert!(e.log.take().is_empty(), "no rescan on a bad body");
    // A text/plain body (a cross-site "simple request") is refused.
    let r = req(
        e.h.addr(),
        "POST",
        "/deathreports/rescan",
        &[("Content-Type", "text/plain")],
        r#"{"all":true}"#,
    );
    assert_eq!(r.status, 415);

    *e.deaths.next.lock().unwrap() = RescanOutcome::Busy;
    let r = post(&e, "/deathreports/rescan", r#"{"all":true}"#);
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (409, json!("death report rescan already running"))
    );
    *e.deaths.next.lock().unwrap() = RescanOutcome::Running;
    let r = post(&e, "/deathreports/rescan", r#"{"all":true}"#);
    assert_eq!(r.status, 202);
    assert_eq!(
        r.json(),
        json!({"type": "DeathReportRescan", "running": true})
    );
    *e.deaths.next.lock().unwrap() = RescanOutcome::Unavailable("core stopping".into());
    assert_eq!(
        post(&e, "/deathreports/rescan", r#"{"all":true}"#).status,
        503
    );
    assert_eq!(
        get(&e, "/deathreports/rescan").status,
        404,
        "rescan is POST only"
    );
}

#[test]
fn shard_routes_are_gated_then_served() {
    let e = env("shards");
    for path in ["/shard", "/shard/events", "/shard/export.csv"] {
        for base in [P, ""] {
            let r = get(&e, &format!("{base}{path}"));
            assert_eq!(r.status, 503, "{base}{path}");
            assert_eq!(r.json()["enabled"], false);
        }
    }
    assert_eq!(post(&e, "/shard/rescan", r#"{"all":true}"#).status, 503);
    assert_eq!(get(&e, "/shard/other").status, 404);

    *e.shards.on.lock().unwrap() = true;
    let v = get(&e, &format!("{P}/shard")).json();
    assert_eq!(v["type"], "ShardCapture");
    assert_eq!(v["enabled"], true);
    assert_eq!(v["counts"]["handoffs"], 2);
    assert!(v["current"].is_null());

    let v = get(&e, "/shard/events").json();
    assert_eq!(
        v,
        json!({"type": "Collection", "kind": "handoffs", "total": 2,
                         "data": [{"id": "h2"}, {"id": "h1"}]})
    );
    get(&e, &format!("{P}/shard/events?kind=joins&limit=999999"));
    get(&e, "/shard/events?kind=authority&limit=0");
    assert_eq!(
        e.log.take(),
        vec![
            "events handoffs 200",
            "events joins 5000",
            "events authority 200"
        ]
    );
    let r = get(&e, "/shard/events?kind=__proto__");
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (400, json!("kind must be joins, handoffs or authority"))
    );

    let r = get(&e, "/shard/export.csv");
    assert_eq!(r.header("content-type").unwrap(), "text/csv; charset=utf-8");
    assert_eq!(
        r.header("content-disposition").unwrap(),
        "attachment; filename=\"shard-capture.csv\""
    );
    let r = post(&e, &format!("{P}/shard/rescan"), r#"{"all":true}"#);
    assert_eq!(
        r.json(),
        json!({"type": "ShardRescan", "files": 2, "lines": 10, "added": 1,
                                "skippedDuplicates": 3})
    );
    assert_eq!(post(&e, "/shard/rescan", "{}").status, 400);
    let r = req(e.h.addr(), "DELETE", "/shard", &[], "");
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (405, json!("method not allowed"))
    );
}

#[test]
fn ledger_routes() {
    let e = env("ledger");
    for base in [P, ""] {
        let r = get(&e, &format!(
            "{base}/ledger?system=Stanton&locationId=L1&direction=spend&kind=&limit=0&offset=3&includeNonSuccess=1"
        ));
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["type"], "Collection");
        assert_eq!(r.json()["total"], 1);
        let c = e.log.take();
        assert!(c[0].contains("system: Some(\"Stanton\")"), "{c:?}");
        assert!(c[0].contains("location_id: Some(\"L1\")") && c[0].contains("kind: None"));
        assert!(
            c[0].contains("include_non_success: true") && c[0].ends_with(" 1 3"),
            "{c:?}"
        );
    }
    get(&e, "/ledger?limit=abc&includeNonSuccess=true");
    let c = e.log.take();
    assert!(
        c[0].ends_with(" 5000 0") && c[0].contains("include_non_success: false"),
        "{c:?}"
    );
    get(&e, "/ledger?limit=99999");
    assert!(e.log.take()[0].ends_with(" 20000 0"));

    let v = get(&e, "/ledger/summary?from=2026-01-01T00:00:00Z").json();
    assert_eq!(v["type"], "LedgerSummary");
    assert_eq!(v["net"], -10.0);
    assert_eq!(
        e.log.take(),
        vec!["summary Some(\"2026-01-01T00:00:00Z\") None"]
    );
    assert_eq!(
        get(&e, &format!("{P}/ledger/stats")).json()["type"],
        "LedgerStats"
    );
    let r = get(&e, "/ledger/export.csv?includeNonSuccess=1");
    assert_eq!(
        r.header("content-disposition").unwrap(),
        "attachment; filename=\"ledger.csv\""
    );
    assert!(r.text().contains("all=true"));

    let r = post(&e, "/ledger/ingest", r#"{"all":true}"#);
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (409, json!("ledger ingest already running"))
    );
    assert_eq!(
        post(&e, "/ledger/ingest", r#"{"path":"/nope.log"}"#).status,
        400
    );

    let r = post(
        &e,
        &format!("{P}/ledger/action"),
        r#"{"action":"learnLocation","id":" L1 ","display":"Depot\u0001"}"#,
    );
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        json!({"type": "LedgerAction", "ok": true, "action": "learnLocation", "id": "L1"})
    );
    assert_eq!(
        e.log.take(),
        vec![r#"correct Location { id: "L1", display: "Depot" }"#]
    );
    let r = post(
        &e,
        "/ledger/action",
        r#"{"action":"drop","id":"x","display":"y"}"#,
    );
    assert_eq!(
        (r.status, r.json()["error"].clone()),
        (400, json!("unknown action"))
    );
    let long = json!({"action": "learnItem", "id": "x", "display": "y".repeat(121)}).to_string();
    assert_eq!(
        post(&e, "/ledger/action", &long).json()["error"],
        "id or display too long"
    );
    assert!(e.log.take().is_empty());
    assert_eq!(get(&e, "/ledger/action").status, 404);
}

#[test]
fn mining_reference_and_unwired_fallthrough() {
    let e = env("mining");
    for base in [P, ""] {
        let r = get(&e, &format!("{base}/mining/reference"));
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["version"], "4.10.1");
    }
    assert_eq!(post(&e, "/mining/reference", "{}").status, 404);

    // A server without features leaves these paths to the fallthrough; the
    // sidecar serves no such route, so the web-port allowlist answers 404
    // (review finding 4) instead of trying the sidecar.
    let dir = e.dir.clone();
    let h = Server::start(
        ServerConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            ..Default::default()
        },
        Arc::new(Api {
            live: dir.join("Game.log"),
            backup: dir.join("x.log"),
        }),
    )
    .unwrap();
    let r = req(h.addr(), "GET", "/ledger", &[], "");
    assert_eq!(r.status, 404);
}
