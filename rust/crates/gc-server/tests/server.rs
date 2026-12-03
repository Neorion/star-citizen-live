//! Integration tests: a fake `LocalApi`, a fake sidecar on 127.0.0.1:0 and raw
//! HTTP/1.1 over `TcpStream` (so tests control `Host` and `Origin` exactly).

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Router;
use gc_model::api::{ApiError, ApiResult, LocalApi};
use gc_model::BusMessage;
use gc_server::{Server, ServerConfig, ServerHandle, SidecarConfig, SIDECAR_TOKEN_HEADER};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---------- fake LocalApi ----------

#[derive(Default)]
struct Fake {
    subs: Mutex<Vec<Sender<BusMessage>>>,
}

impl Fake {
    fn publish(&self, m: BusMessage) -> usize {
        let mut subs = self.subs.lock().unwrap();
        subs.retain(|s| s.send(m.clone()).is_ok());
        subs.len()
    }
}

fn ok(s: String) -> ApiResult {
    Ok(json!({ "call": s }))
}

impl LocalApi for Fake {
    fn status(&self) -> ApiResult {
        ok("status".into())
    }
    fn monitor(&self, limit: Option<usize>) -> ApiResult {
        ok(format!("monitor({limit:?})"))
    }
    fn feed(&self, limit: Option<usize>) -> ApiResult {
        ok(format!("feed({limit:?})"))
    }
    fn rules(&self) -> ApiResult {
        ok("rules".into())
    }
    fn mission_groups(&self) -> ApiResult {
        ok("mission_groups".into())
    }
    fn combat(&self) -> ApiResult {
        ok("combat".into())
    }
    fn analytics(&self) -> ApiResult {
        ok("analytics".into())
    }
    fn corpus(&self) -> ApiResult {
        ok("corpus".into())
    }
    fn corpus_sync(&self) -> ApiResult {
        ok("corpus_sync".into())
    }
    fn corpus_import(&self, body: &Value) -> ApiResult {
        ok(format!("corpus_import({body})"))
    }
    fn corpus_remove(&self, body: &Value) -> ApiResult {
        ok(format!("corpus_remove({body})"))
    }
    fn fs_list(&self, path: &str) -> ApiResult {
        if path == "/deny" {
            return Err(ApiError::new(403, "outside allowed folders"));
        }
        ok(format!("fs_list({path:?})"))
    }
    fn activity_tree(&self) -> ApiResult {
        ok("activity_tree".into())
    }
    fn log_info(&self) -> ApiResult {
        ok("log_info".into())
    }
    fn log_slice(&self, start: Option<u64>, bytes: Option<u64>) -> ApiResult {
        if start == Some(7) {
            return Err(ApiError::new(
                404,
                "Game.log not found — set the path in Settings or SC_LOGFILE",
            ));
        }
        ok(format!("log_slice({start:?},{bytes:?})"))
    }
    fn reparse_start(&self) -> ApiResult {
        ok("reparse_start".into())
    }
    fn reparse_status(&self) -> ApiResult {
        ok("reparse_status".into())
    }
    fn collection(&self, name: &str) -> Option<ApiResult> {
        if name == "kills" {
            Some(ok("collection(kills)".into()))
        } else if name == "deaths" {
            Some(Err(ApiError::new(500, "boom")))
        } else {
            None
        }
    }
    fn subscribe(&self) -> std::sync::mpsc::Receiver<BusMessage> {
        let (tx, rx) = channel();
        self.subs.lock().unwrap().push(tx);
        rx
    }
}

// ---------- fake sidecar ----------

fn start_sidecar() -> SocketAddr {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            let app = Router::new().fallback(|req: Request| async move {
                let (parts, body) = req.into_parts();
                let bytes = to_bytes(body, 1 << 20).await.unwrap();
                let h = |n: &str| {
                    parts
                        .headers
                        .get(n)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string)
                };
                let v = json!({
                    "method": parts.method.as_str(),
                    "pq": parts.uri.path_and_query().map(|p| p.as_str()),
                    "body": String::from_utf8_lossy(&bytes),
                    "token": h(SIDECAR_TOKEN_HEADER),
                    "auth": h("authorization"),
                    "origin": h("origin"),
                    "host": h("host"),
                });
                let status = if parts.uri.query() == Some("teapot") {
                    StatusCode::IM_A_TEAPOT
                } else {
                    StatusCode::OK
                };
                (
                    status,
                    [("content-type", "application/json"), ("x-sidecar", "yes")],
                    v.to_string(),
                )
                    .into_response()
            });
            axum::serve(l, app).await.unwrap();
        });
    });
    rx.recv().unwrap()
}

fn closed_port() -> SocketAddr {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap()
}

// ---------- raw http ----------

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
    fn has_header(&self, line: &str) -> bool {
        self.head
            .to_ascii_lowercase()
            .contains(&line.to_ascii_lowercase())
    }
}

fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Resp {
    request_raw_host(
        addr,
        method,
        path,
        &format!("127.0.0.1:{}", addr.port()),
        headers,
        body,
    )
}

fn request_raw_host(
    addr: SocketAddr,
    method: &str,
    path: &str,
    host: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Resp {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let split = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("no head")
        + 4;
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let mut body = buf[split..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body);
    }
    Resp { status, head, body }
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let n =
            usize::from_str_radix(std::str::from_utf8(&b[..i]).unwrap().trim(), 16).unwrap_or(0);
        if n == 0 {
            break;
        }
        out.extend_from_slice(&b[i + 2..i + 2 + n]);
        b = &b[i + 2 + n + 2..];
    }
    out
}

const P: &str = "/services/star-citizen";
const JSON_CT: (&str, &str) = ("Content-Type", "application/json");

fn start(cfg: ServerConfig) -> (ServerHandle, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    let mut cfg = cfg;
    cfg.bind = "127.0.0.1:0".parse().unwrap();
    let h = Server::start(cfg, fake.clone()).unwrap();
    (h, fake)
}

fn with_sidecar(addr: SocketAddr) -> ServerConfig {
    ServerConfig {
        sidecar: Some(SidecarConfig {
            base_url: format!("http://{addr}"),
            token: Some("launch-token".into()),
            live_port: None,
        }),
        ..Default::default()
    }
}

fn call_of(r: &Resp) -> String {
    r.json()["call"].as_str().unwrap().to_string()
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gc-server-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ---------- tests ----------

#[test]
fn game_log_routes_reach_trait_with_parsed_args() {
    let (h, _) = start(ServerConfig::default());
    let a = h.addr();
    let get = |p: &str| call_of(&request(a, "GET", &format!("{P}{p}"), &[], ""));
    assert_eq!(get(""), "status");
    assert_eq!(get("/"), "status");
    assert_eq!(get("/monitor"), "monitor(Some(250))");
    assert_eq!(get("/monitor?limit=300"), "monitor(Some(300))");
    assert_eq!(get("/monitor?limit=5000"), "monitor(Some(1000))");
    assert_eq!(get("/monitor?limit=abc"), "monitor(Some(250))");
    assert_eq!(get("/feed"), "feed(Some(400))");
    assert_eq!(get("/feed?limit=99999"), "feed(Some(2000))");
    assert_eq!(get("/feed?limit=10"), "feed(Some(10))");
    assert_eq!(get("/rules"), "rules");
    assert_eq!(get("/missiongroups"), "mission_groups");
    assert_eq!(get("/combat"), "combat");
    assert_eq!(get("/analytics"), "analytics");
    assert_eq!(get("/corpus"), "corpus");
    assert_eq!(get("/activity-tree"), "activity_tree");
    assert_eq!(get("/loginfo"), "log_info");
    assert_eq!(get("/fs?path=%2Fhome%2Fx%20y"), "fs_list(\"/home/x y\")");
    assert_eq!(get("/fs"), "fs_list(\"\")");
    assert_eq!(get("/logslice"), "log_slice(None,Some(65536))");
    assert_eq!(get("/logslice?start=end"), "log_slice(None,Some(65536))");
    assert_eq!(
        get("/logslice?start=100&bytes=10"),
        "log_slice(Some(100),Some(1024))"
    );
    assert_eq!(
        get("/logslice?start=0&bytes=99999999"),
        "log_slice(Some(0),Some(524288))"
    );
    assert_eq!(get("/reparse"), "reparse_status");
    assert_eq!(get("/kills"), "collection(kills)");
    let post =
        |p: &str, body: &str| call_of(&request(a, "POST", &format!("{P}{p}"), &[JSON_CT], body));
    assert_eq!(post("/reparse", ""), "reparse_start");
    assert_eq!(post("/corpus/sync", ""), "corpus_sync");
    assert_eq!(
        post("/corpus/import", r#"{"dirs":["a"]}"#),
        r#"corpus_import({"dirs":["a"]})"#
    );
    assert_eq!(
        post("/corpus/remove", r#"{"files":["b"]}"#),
        r#"corpus_remove({"files":["b"]})"#
    );
    assert_eq!(post("/corpus/import", ""), "corpus_import({})");
    h.shutdown();
}

#[test]
fn errors_map_to_status_and_body() {
    let (h, _) = start(ServerConfig::default());
    let a = h.addr();
    let r = request(a, "GET", &format!("{P}/fs?path=/deny"), &[], "");
    assert_eq!(r.status, 403);
    assert_eq!(r.json(), json!({"error": "outside allowed folders"}));
    assert!(r.has_header("content-type: application/json"));
    let r = request(a, "GET", &format!("{P}/logslice?start=7"), &[], "");
    assert_eq!(r.status, 404);
    assert!(r.json()["error"]
        .as_str()
        .unwrap()
        .starts_with("Game.log not found"));
    assert_eq!(
        request(a, "GET", &format!("{P}/deaths"), &[], "").status,
        500
    );
    assert_eq!(
        request(a, "GET", &format!("{P}/players"), &[], "").status,
        404
    );
    // writes to collections are not ported
    assert_eq!(
        request(a, "POST", &format!("{P}/kills"), &[JSON_CT], "{}").status,
        404
    );
    // bad JSON body
    let r = request(
        a,
        "POST",
        &format!("{P}/corpus/import"),
        &[JSON_CT],
        "{nope",
    );
    assert_eq!(r.status, 400);
    // wrong method on a local route
    let r = request(a, "POST", &format!("{P}/monitor"), &[JSON_CT], "{}");
    assert_eq!(r.status, 405);
    assert!(r.has_header("allow: GET, HEAD"));
    h.shutdown();
}

#[test]
fn proxy_round_trips_method_body_status_and_token() {
    let sc = start_sidecar();
    let (h, _) = start(with_sidecar(sc));
    let a = h.addr();
    let r = request(
        a,
        "PUT",
        "/settings/nickname?x=1&y=a%20b",
        &[
            JSON_CT,
            ("Authorization", "Bearer abc"),
            (SIDECAR_TOKEN_HEADER, "spoofed"),
        ],
        r#"{"value":"hi"}"#,
    );
    assert_eq!(r.status, 200);
    assert!(r.has_header("x-sidecar: yes"));
    let j = r.json();
    assert_eq!(j["method"], "PUT");
    assert_eq!(j["pq"], "/settings/nickname?x=1&y=a%20b");
    assert_eq!(j["body"], r#"{"value":"hi"}"#);
    assert_eq!(j["token"], "launch-token");
    assert_eq!(j["auth"], "Bearer abc");
    assert_eq!(j["host"], sc.to_string());
    let r = request(a, "GET", "/ships?teapot", &[], "");
    assert_eq!(r.status, 418);
    let r = request(a, "DELETE", &format!("{P}/fleets/abc"), &[], "");
    assert_eq!(r.json()["method"], "DELETE");
    // game-log routes are not proxied
    let r = request(a, "GET", &format!("{P}/combat"), &[], "");
    assert_eq!(call_of(&r), "combat");
    // non-JSON body is refused before reaching the sidecar
    let r = request(a, "POST", "/peers", &[("Content-Type", "text/plain")], "x");
    assert_eq!(r.status, 415);
    h.shutdown();
}

#[test]
fn body_cap_returns_413() {
    let sc = start_sidecar();
    let cfg = ServerConfig {
        max_body_bytes: 16,
        ..with_sidecar(sc)
    };
    let (h, _) = start(cfg);
    let r = request(h.addr(), "POST", "/peers", &[JSON_CT], &"x".repeat(64));
    assert_eq!(r.status, 413);
    h.shutdown();
}

#[test]
fn sidecar_down_degrades() {
    for cfg in [with_sidecar(closed_port()), ServerConfig::default()] {
        let (h, _) = start(cfg);
        let a = h.addr();
        let r = request(a, "GET", "/settings", &[], "");
        assert_eq!(r.status, 200);
        let j = r.json();
        assert_eq!(j["runtime"]["mode"], "relay");
        assert_eq!(j["runtime"]["fabricConnected"], 0);
        assert_eq!(j["runtime"]["fabricReady"], false);
        assert_eq!(j["runtime"]["bitcoin"], json!({"enable": false}));
        let r = request(a, "GET", &format!("{P}/overlay/primary-group"), &[], "");
        assert_eq!(r.json()["members"], json!([]));
        assert_eq!(
            request(a, "GET", "/services/peering", &[], "").json()["kind"],
            "PeeringCapability"
        );
        let r = request(a, "GET", &format!("{P}/peers"), &[], "");
        assert_eq!(r.status, 503);
        assert_eq!(
            r.json(),
            json!({"error": "fabric sidecar unavailable", "code": "FABRIC_DOWN"})
        );
        // game-log routes still work
        assert_eq!(
            call_of(&request(a, "GET", &format!("{P}/rules"), &[], "")),
            "rules"
        );
        h.shutdown();
    }
}

#[test]
fn host_and_origin_checks() {
    let sc = start_sidecar();
    let cfg = ServerConfig {
        allowed_origins: vec!["capacitor://localhost".into()],
        ..with_sidecar(sc)
    };
    let (h, _) = start(cfg);
    let a = h.addr();
    let port = a.port();
    let url = format!("{P}/combat");
    // DNS rebinding: foreign Host names and wrong ports
    for host in [
        "evil.example",
        &format!("evil.example:{port}"),
        "127.0.0.1:1",
        "127.0.0.1",
    ] {
        let r = request_raw_host(a, "GET", &url, host, &[], "");
        assert_eq!(r.status, 403, "host {host}");
    }
    for host in [
        format!("localhost:{port}"),
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
    ] {
        assert_eq!(
            request_raw_host(a, "GET", &url, &host, &[], "").status,
            200,
            "host {host}"
        );
    }
    // also for proxied routes
    assert_eq!(
        request_raw_host(a, "GET", "/peers", "evil.example", &[], "").status,
        403
    );
    // CSRF on state-changing methods
    let own = format!("http://127.0.0.1:{port}");
    let post =
        |hdrs: &[(&str, &str)]| request(a, "POST", &format!("{P}/corpus/sync"), hdrs, "").status;
    assert_eq!(post(&[("Origin", "https://evil.example")]), 403);
    assert_eq!(post(&[("Origin", "null")]), 403);
    assert_eq!(post(&[("Sec-Fetch-Site", "cross-site")]), 403);
    assert_eq!(
        post(&[("Origin", &own), ("Sec-Fetch-Site", "same-origin")]),
        200
    );
    assert_eq!(
        post(&[("Origin", &format!("http://localhost:{port}"))]),
        200
    );
    assert_eq!(post(&[]), 200, "native clients send no Origin");
    assert_eq!(post(&[("Origin", "capacitor://localhost")]), 200);
    // proxied writes are guarded too, and the Origin is not forwarded
    let r = request(
        a,
        "PUT",
        "/settings/x",
        &[JSON_CT, ("Origin", "https://evil.example")],
        "{}",
    );
    assert_eq!(r.status, 403);
    let r = request(a, "PUT", "/settings/x", &[JSON_CT, ("Origin", &own)], "{}");
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["origin"], Value::Null);
    // reads from a foreign page are refused too (review finding 13, below)
    assert_eq!(
        request(a, "GET", &url, &[("Origin", "https://evil.example")], "").status,
        403
    );
    h.shutdown();
}

#[test]
fn cross_site_requests_are_refused_except_top_level_page_loads() {
    // Review finding 13: a website could make the browser send GETs that
    // were forwarded to the sidecar (blind request forgery). Every method is
    // now checked; only a top-level page load of a dashboard page may come
    // from another site.
    let sc = start_sidecar();
    let dir = assets_fixture("xsite");
    let cfg = ServerConfig {
        allowed_origins: vec!["capacitor://localhost".into()],
        assets_dir: Some(dir.clone()),
        ..with_sidecar(sc)
    };
    let (h, _) = start(cfg);
    let a = h.addr();
    let port = a.port();
    let own = format!("http://127.0.0.1:{port}");
    let own_page = format!("{own}/groups");
    let forwarded = format!("{P}/groups");
    let local = format!("{P}/combat");
    let get = |p: &str, hdrs: &[(&str, &str)]| request(a, "GET", p, hdrs, "");
    let cross_fetch = [
        ("Sec-Fetch-Site", "cross-site"),
        ("Sec-Fetch-Mode", "no-cors"),
    ];
    let same_site = [("Sec-Fetch-Site", "same-site"), ("Sec-Fetch-Mode", "cors")];
    let foreign_origin = [("Origin", "https://evil.example")];
    let foreign_referer = [("Referer", "https://evil.example/page?x=1")];
    let nav_doc = [
        ("Sec-Fetch-Site", "cross-site"),
        ("Sec-Fetch-Mode", "navigate"),
        ("Sec-Fetch-Dest", "document"),
    ];
    for p in [forwarded.as_str(), local.as_str(), "/peers"] {
        for hdrs in [
            &cross_fetch[..],
            &same_site[..],
            &foreign_origin[..],
            &foreign_referer[..],
            // a cross-site top-level navigation to an API path
            &nav_doc[..],
        ] {
            let r = get(p, hdrs);
            assert_eq!(r.status, 403, "GET {p} {hdrs:?}");
            assert!(!r.has_header("x-sidecar: yes"), "GET {p} {hdrs:?}");
        }
    }
    // HEAD and OPTIONS (a preflight) from another site
    assert_eq!(request(a, "HEAD", &forwarded, &cross_fetch, "").status, 403);
    assert_eq!(
        request(a, "OPTIONS", &forwarded, &foreign_origin, "").status,
        403
    );
    // a page embedding the dashboard in a frame is not a top-level load
    let frame = [
        ("Sec-Fetch-Site", "cross-site"),
        ("Sec-Fetch-Mode", "navigate"),
        ("Sec-Fetch-Dest", "iframe"),
    ];
    assert_eq!(get("/", &frame).status, 403);
    // allowed: a link from another site to a dashboard page
    for p in ["/", "/groups/g1", "/overlay"] {
        let mut nav = nav_doc.to_vec();
        nav.push(("Referer", "https://evil.example/"));
        assert_eq!(get(p, &nav).status, 200, "navigate {p}");
    }
    // allowed: older browsers send no Sec-Fetch-*; a link still carries a
    // foreign Referer
    assert_eq!(get("/", &foreign_referer).status, 200);
    // allowed: the dashboard's own requests, typed URLs, native clients,
    // the configured Capacitor origin
    for hdrs in [
        &[("Sec-Fetch-Site", "same-origin"), ("Referer", own.as_str())][..],
        &[("Sec-Fetch-Site", "none"), ("Sec-Fetch-Mode", "navigate")][..],
        &[("Referer", own_page.as_str())][..],
        &[][..],
        &[
            ("Origin", "capacitor://localhost"),
            ("Sec-Fetch-Site", "cross-site"),
        ][..],
    ] {
        let r = get(&forwarded, hdrs);
        assert_eq!(r.status, 200, "{hdrs:?}");
        assert!(r.has_header("x-sidecar: yes"), "{hdrs:?}");
    }
    h.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn lan_dashboard_is_same_origin_by_its_host() {
    // With the opt-in non-loopback bind, a browser on another device opens
    // the dashboard at the computer's IP. Its own requests carry that
    // address as Origin or Referer and must not count as cross-site.
    let fake = Arc::new(Fake::default());
    let h = Server::start(
        ServerConfig {
            bind: "0.0.0.0:0".parse().unwrap(),
            allow_non_loopback: true,
            ..Default::default()
        },
        fake,
    )
    .unwrap();
    let port = h.port();
    let a: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let lan = format!("192.0.2.10:{port}");
    let lan_origin = format!("http://{lan}");
    let url = format!("{P}/combat");
    let r = request_raw_host(a, "GET", &url, &lan, &[("Referer", &lan_origin)], "");
    assert_eq!(r.status, 200);
    let sync = format!("{P}/corpus/sync");
    let r = request_raw_host(a, "POST", &sync, &lan, &[("Origin", &lan_origin)], "");
    assert_eq!(r.status, 200);
    let other = [("Origin", "http://192.0.2.99:3041")];
    assert_eq!(
        request_raw_host(a, "GET", &url, &lan, &other, "").status,
        403
    );
    h.shutdown();
}

#[test]
fn refuses_non_loopback_bind_unless_configured() {
    let fake = Arc::new(Fake::default());
    let cfg = ServerConfig {
        bind: "0.0.0.0:0".parse().unwrap(),
        ..Default::default()
    };
    assert!(Server::start(cfg.clone(), fake.clone()).is_err());
    let h = Server::start(
        ServerConfig {
            allow_non_loopback: true,
            ..cfg
        },
        fake,
    )
    .unwrap();
    // Hostnames stay refused even then; IP literals and localhost work.
    let a: SocketAddr = format!("127.0.0.1:{}", h.port()).parse().unwrap();
    assert_eq!(
        request_raw_host(a, "GET", &format!("{P}/combat"), "evil.example:1", &[], "").status,
        403
    );
    assert_eq!(
        request(a, "GET", &format!("{P}/combat"), &[], "").status,
        200
    );
    h.shutdown();
}

#[test]
fn port_fallback_when_taken() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p = taken.local_addr().unwrap().port();
    let cfg = ServerConfig {
        bind: format!("127.0.0.1:{p}").parse().unwrap(),
        ..Default::default()
    };
    let h = Server::start(cfg, Arc::new(Fake::default())).unwrap();
    assert_ne!(h.port(), p);
    h.shutdown();
}

fn read_until(s: &mut TcpStream, needle: &str) -> String {
    let mut acc = Vec::new();
    let mut buf = [0u8; 4096];
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                acc.extend_from_slice(&buf[..n]);
                if String::from_utf8_lossy(&acc).contains(needle) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&acc).into_owned()
}

#[test]
fn sse_delivers_bus_messages_and_survives_disconnect() {
    let cfg = ServerConfig {
        keep_alive: Duration::from_millis(100),
        ..Default::default()
    };
    let (h, fake) = start(cfg);
    let a = h.addr();
    let connect = || {
        let mut s = TcpStream::connect(a).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        s.write_all(
            format!(
                "GET {P}/events/stream HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: text/event-stream\r\n\r\n",
                a.port()
            )
            .as_bytes(),
        )
        .unwrap();
        s
    };
    let mut s = connect();
    let head = read_until(&mut s, ": connected");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(head
        .to_ascii_lowercase()
        .contains("content-type: text/event-stream"));
    // wait for the subscription then publish
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.subs.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    fake.publish(BusMessage::ArchiveProgress { done: 3, total: 9 });
    let got = read_until(&mut s, "\"total\":9");
    assert!(got.contains("data: {"), "{got}");
    assert!(got.contains("\"type\":\"archive-progress\""), "{got}");
    // keep-alive comments flow
    let ka = read_until(&mut s, ": keep-alive");
    assert!(ka.contains(": keep-alive"), "{ka}");
    // client goes away: the subscriber is released and the server keeps serving
    drop(s);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let n = fake.publish(BusMessage::LogStatus {
            path: None,
            open: false,
        });
        if n == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "subscriber never released");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        call_of(&request(a, "GET", &format!("{P}/combat"), &[], "")),
        "combat"
    );
    // a second client still works, and shutdown ends open streams
    let mut s2 = connect();
    read_until(&mut s2, ": connected");
    let t = Instant::now();
    h.shutdown();
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn snapshots_list_delete_image() {
    let dir = temp_dir("snaps");
    std::fs::write(dir.join("snap-a.jpg"), b"\xff\xd8aaa").unwrap();
    std::fs::write(dir.join("snap-b.jpg"), b"\xff\xd8bbbb").unwrap();
    std::fs::write(dir.join("snap-c.jpg"), b"\xff\xd8c").unwrap();
    std::fs::write(
        dir.join("index.json"),
        json!([
            {"id": "snap-a", "ts": "2026-01-01T00:00:00.000Z", "file": "snap-a.jpg", "bytes": 1, "width": 640, "height": 360},
            {"id": "snap-b", "ts": "2026-01-02T00:00:00.000Z", "file": "snap-b.jpg", "width": 640, "height": 360},
            {"id": "snap-c", "ts": "2026-01-03T00:00:00.000Z", "file": "snap-c.jpg"},
            {"id": "gone", "ts": "2026-01-04T00:00:00.000Z", "file": "gone.jpg"},
            {"id": "evil", "ts": "2026-01-05T00:00:00.000Z", "file": "../x.jpg"}
        ])
        .to_string(),
    )
    .unwrap();
    let cfg = ServerConfig {
        snapshots_dir: Some(dir.clone()),
        ..Default::default()
    };
    let (h, _) = start(cfg);
    let a = h.addr();
    let j = request(a, "GET", &format!("{P}/snapshots"), &[], "").json();
    assert_eq!(j["type"], "Collection");
    let ids: Vec<&str> = j["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["snap-c", "snap-b", "snap-a"],
        "newest first, missing files dropped"
    );
    assert_eq!(j["data"][1]["bytes"], 6, "bytes come from the file");
    assert_eq!(j["data"][1]["width"], 640);
    assert_eq!(j["stats"]["count"], 3);
    let j = request(a, "GET", &format!("{P}/snapshots?limit=1"), &[], "").json();
    assert_eq!(j["data"].as_array().unwrap().len(), 1);
    let j = request(a, "GET", &format!("{P}/snapshots?before=snap-b"), &[], "").json();
    assert_eq!(j["data"][0]["id"], "snap-a");
    assert_eq!(j["data"].as_array().unwrap().len(), 1);
    // image
    let r = request(a, "GET", &format!("{P}/snapshots/snap-b/image"), &[], "");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, b"\xff\xd8bbbb");
    assert!(r.has_header("content-type: image/jpeg"));
    assert!(r.has_header("cache-control: max-age=31536000, immutable"));
    for bad in ["nope", "..%2F..%2Fetc", "evil", "gone"] {
        let r = request(a, "GET", &format!("{P}/snapshots/{bad}/image"), &[], "");
        assert_eq!(r.status, 404, "{bad}");
    }
    // delete all
    let r = request(a, "DELETE", &format!("{P}/snapshots"), &[], "");
    assert_eq!(r.json(), json!({"success": true, "removed": 3}));
    let j = request(a, "GET", &format!("{P}/snapshots"), &[], "").json();
    assert_eq!(j["data"], json!([]));
    assert!(!dir.join("snap-a.jpg").exists());
    h.shutdown();

    // scan mode (no index) and no folder configured
    std::fs::write(dir.join("snap-z.jpg"), b"zz").unwrap();
    let (h, _) = start(ServerConfig {
        snapshots_dir: Some(dir.clone()),
        ..Default::default()
    });
    let j = request(h.addr(), "GET", &format!("{P}/snapshots"), &[], "").json();
    assert_eq!(j["data"][0]["id"], "snap-z");
    assert!(j["data"][0]["ts"].as_str().unwrap().ends_with('Z'));
    h.shutdown();
    let (h, _) = start(ServerConfig::default());
    let j = request(h.addr(), "GET", &format!("{P}/snapshots"), &[], "").json();
    assert_eq!(j["data"], json!([]));
    assert_eq!(
        request(h.addr(), "GET", &format!("{P}/snapshots/x/image"), &[], "").status,
        404
    );
    h.shutdown();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sidecar_can_be_set_after_start() {
    let (h, _) = start(ServerConfig::default());
    let a = h.addr();
    assert_eq!(request(a, "GET", "/ships?teapot", &[], "").status, 503);
    let sc = start_sidecar();
    h.set_sidecar(Some(SidecarConfig {
        base_url: format!("http://{sc}"),
        token: Some("late-token".into()),
        live_port: None,
    }))
    .unwrap();
    let r = request(a, "GET", "/ships?teapot", &[], "");
    assert_eq!(r.status, 418);
    let r = request(a, "GET", "/peers", &[], "");
    assert_eq!(r.json()["token"], "late-token");
    assert!(h
        .set_sidecar(Some(SidecarConfig {
            base_url: "https://nope".into(),
            token: None,
            live_port: None,
        }))
        .is_err());
    h.set_sidecar(None).unwrap();
    assert_eq!(request(a, "GET", "/ships?teapot", &[], "").status, 503);
    h.shutdown();
}

#[test]
fn the_proxy_follows_the_sidecars_live_port_and_never_a_stale_one() {
    // Review finding 3: after a restart the sidecar is on a new port, and
    // another program may hold the old one. The proxy must send the token
    // only to the port the bridge says is live, and to none while there is
    // none, whatever the configured base_url says.
    use std::sync::atomic::{AtomicU16, Ordering};
    let (h, _) = start(ServerConfig::default());
    let a = h.addr();
    let stale = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    stale.set_nonblocking(true).unwrap();
    let live = Arc::new(AtomicU16::new(0));
    let cell = live.clone();
    h.set_sidecar(Some(SidecarConfig {
        base_url: format!("http://{}", stale.local_addr().unwrap()),
        token: Some("live-token".into()),
        live_port: Some(gc_server::LivePort::new(move || {
            match cell.load(Ordering::SeqCst) {
                0 => None,
                p => Some(p),
            }
        })),
    }))
    .unwrap();
    // No live port: refused or degraded, and nothing reaches the stale port.
    let r = request(a, "GET", &format!("{P}/peers"), &[], "");
    assert_ne!(r.status, 200);
    assert!(stale.accept().is_err(), "the stale port was contacted");
    // A live port: forwarded there, with the token.
    let sc = start_sidecar();
    live.store(sc.port(), Ordering::SeqCst);
    let r = request(a, "GET", &format!("{P}/peers"), &[], "");
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["token"], "live-token");
    assert_eq!(r.json()["host"], format!("127.0.0.1:{}", sc.port()));
    assert!(stale.accept().is_err(), "the stale port was contacted");
    h.shutdown();
}

// ---------- static pages (server.md rows 1-3) ----------

fn assets_fixture(tag: &str) -> PathBuf {
    let d = temp_dir(tag);
    std::fs::write(d.join("index.html"), "<html>spa v1</html>").unwrap();
    std::fs::write(d.join("overlay.html"), "<html>overlay</html>").unwrap();
    std::fs::create_dir_all(d.join("map/tiles/bodies")).unwrap();
    std::fs::create_dir_all(d.join("scripts")).unwrap();
    std::fs::write(d.join("map/manifest.json"), "{\"tiles\":[]}").unwrap();
    std::fs::write(d.join("map/ATTRIBUTION.md"), "credits").unwrap();
    std::fs::write(d.join("map/tiles/surface-ice.png"), b"\x89PNGice").unwrap();
    std::fs::write(d.join("map/tiles/bodies/body-1.png"), b"\x89PNGbody").unwrap();
    std::fs::write(d.join("map/tiles/other.png"), b"\x89PNGother").unwrap();
    std::fs::write(d.join("scripts/universe-explorer.js"), "export {}").unwrap();
    std::fs::write(d.join("secret.txt"), "no").unwrap();
    d
}

#[test]
fn spa_shell_served_on_dashboard_paths_and_reloaded_on_change() {
    let dir = assets_fixture("spa");
    let (h, _) = start(ServerConfig {
        assets_dir: Some(dir.clone()),
        ..Default::default()
    });
    let a = h.addr();
    for p in [
        "/",
        "/services/star-citizen/ui",
        "/groups",
        "/groups/g1",
        "/profiles/p1",
        "/missions",
        "/collections/kind/id",
        "/files/f1",
        "/locations",
        "/locations/somewhere",
        "/wallet/construct/",
    ] {
        let r = request(a, "GET", p, &[], "");
        assert_eq!(r.status, 200, "{p}");
        assert!(
            r.has_header("content-type: text/html; charset=utf-8"),
            "{p}"
        );
        assert_eq!(r.body, b"<html>spa v1</html>", "{p}");
    }
    // GET /sessions: page for a browser, sidecar (here: none) for JSON.
    let r = request(a, "GET", "/sessions", &[("Accept", "text/html")], "");
    assert_eq!(r.body, b"<html>spa v1</html>");
    let r = request(a, "GET", "/sessions", &[("Accept", "application/json")], "");
    assert_ne!(r.body, b"<html>spa v1</html>");
    // Not SPA paths: map/reports are JSON routes, POST is not a page.
    let r = request(a, "GET", "/locations/map", &[], "");
    assert_ne!(r.body, b"<html>spa v1</html>");
    let r = request(a, "POST", "/groups", &[JSON_CT], "{}");
    assert_ne!(r.body, b"<html>spa v1</html>");

    // Rebuilt shell (new mtime) is picked up without a restart.
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(dir.join("index.html"), "<html>spa v2 longer</html>").unwrap();
    let f = std::fs::File::options()
        .write(true)
        .open(dir.join("index.html"))
        .unwrap();
    f.set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    drop(f);
    let r = request(a, "GET", "/", &[], "");
    assert_eq!(r.body, b"<html>spa v2 longer</html>");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn spa_and_overlay_fallbacks_when_assets_missing() {
    let (h, _) = start(ServerConfig::default());
    let a = h.addr();
    let r = request(a, "GET", "/", &[], "");
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).starts_with("<h1>GoonCitizen</h1>"));
    let r = request(a, "GET", "/overlay", &[], "");
    assert_eq!(r.status, 404);
    assert_eq!(r.body, b"overlay missing");
    let r = request(a, "GET", "/assets/map/manifest.json", &[], "");
    assert_eq!(r.status, 404);
    assert_eq!(r.body, b"Not found");
}

#[test]
fn overlay_html_served() {
    let dir = assets_fixture("overlay");
    let (h, _) = start(ServerConfig {
        assets_dir: Some(dir.clone()),
        ..Default::default()
    });
    for p in ["/overlay", "/overlay.html"] {
        let r = request(h.addr(), "GET", p, &[], "");
        assert_eq!(r.status, 200);
        assert!(r.has_header("content-type: text/html; charset=utf-8"));
        assert_eq!(r.body, b"<html>overlay</html>");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn map_assets_are_allow_listed() {
    let dir = assets_fixture("map");
    let (h, _) = start(ServerConfig {
        assets_dir: Some(dir.clone()),
        ..Default::default()
    });
    let a = h.addr();
    let ok = [
        (
            "/assets/map/manifest.json",
            "application/json; charset=utf-8",
            &b"{\"tiles\":[]}"[..],
        ),
        (
            "/assets/map/tiles/surface-ice.png",
            "image/png",
            b"\x89PNGice",
        ),
        (
            "/assets/map/tiles/bodies/body-1.png",
            "image/png",
            b"\x89PNGbody",
        ),
        (
            "/assets/scripts/universe-explorer.js",
            "application/javascript; charset=utf-8",
            b"export {}",
        ),
    ];
    for (p, ct, body) in ok {
        let r = request(a, "GET", p, &[], "");
        assert_eq!(r.status, 200, "{p}");
        assert!(r.has_header(&format!("content-type: {ct}")), "{p}");
        assert!(r.has_header("cache-control: public, max-age=86400"), "{p}");
        assert_eq!(r.body, body, "{p}");
    }
    for p in [
        "/assets/map/ATTRIBUTION.md",
        "/assets/map/tiles/other.png",
        "/assets/map/tiles/bodies/missing.png",
        "/assets/map/",
    ] {
        let r = request(a, "GET", p, &[], "");
        assert_eq!(r.status, 404, "{p}");
        assert_eq!(r.body, b"Not found", "{p}");
    }
    for p in [
        "/assets/map/tiles/bodies/../../secret.txt",
        "/assets/map/tiles/%2e%2e/%2e%2e/secret.txt",
    ] {
        assert_eq!(request(a, "GET", p, &[], "").status, 400, "{p}");
    }
    // Other /assets paths are not served from disk.
    let r = request(a, "GET", "/assets/secret.txt", &[], "");
    assert_ne!(r.body, b"no");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_routes_the_dashboard_uses_are_forwarded() {
    // Review finding 4, step 2: an allowlist. A route the web dashboard does
    // not use (a new upstream route included) is not forwarded until it is
    // added to gc-server's list.
    let sc = start_sidecar();
    let (h, _) = start(with_sidecar(sc));
    let a = h.addr();
    for (m, p) in [
        ("GET", format!("{P}/groups")),
        ("POST", format!("{P}/missions")),
        ("POST", format!("{P}/missions/m1/apply")),
        ("DELETE", format!("{P}/fleets/f1/ships/s1")),
        ("GET", format!("{P}/bitcoin/status")),
        ("GET", format!("{P}/delegation")),
        ("POST", format!("{P}/inbox/i1/dismiss")),
        ("GET", "/peers".to_string()),
        ("GET", "/peers/02ab".to_string()),
        ("PUT", "/settings/nickname".to_string()),
        ("GET", "/sessions/current".to_string()),
    ] {
        let r = request(a, m, &p, &[JSON_CT], "{}");
        assert!(r.has_header("x-sidecar: yes"), "{m} {p} was not forwarded");
    }
    for (m, p) in [
        ("GET", "/teapot".to_string()),
        ("GET", format!("{P}/a-route-upstream-adds-later")),
        ("POST", format!("{P}/events")),
        ("GET", format!("{P}/sidecar/health")),
        ("GET", format!("{P}/audit")),
        ("POST", format!("{P}/voice/ptt")),
        ("POST", format!("{P}/inbox/i1/delete")),
        ("GET", format!("{P}/groups/g1/extra/deep")),
        ("POST", "/sessions".to_string()),
        ("POST", "/sessions/challenges".to_string()),
        ("GET", "/world-view".to_string()),
        ("GET", format!("{P}/delegation/x")),
    ] {
        let r = request(a, m, &p, &[JSON_CT], "{}");
        assert_eq!(r.status, 404, "{m} {p}");
        assert!(
            !r.has_header("x-sidecar: yes"),
            "{m} {p} reached the sidecar"
        );
    }
    h.shutdown();
}

#[test]
fn identity_acting_routes_are_not_forwarded() {
    // Review finding 4: routes that sign, link signers, move money or act
    // on the identity's keys in Passport v2 stay off the web port, so other
    // programs on this computer cannot use the token the proxy adds.
    let sc = start_sidecar();
    let (h, _) = start(with_sidecar(sc));
    let a = h.addr();
    let hash = "ab".repeat(32);
    for (m, p) in [
        (
            "POST",
            format!("{P}/groups/g1/withdrawals/{hash}/signatures"),
        ),
        ("POST", format!("/groups/g1/withdrawals/{hash}/signatures")),
        ("POST", format!("{P}/bitcoin/send")),
        ("GET", format!("{P}/identity/cluster")),
        ("POST", format!("{P}/identity/cluster/sync")),
        ("POST", "/identity/cluster/sync".to_string()),
        ("GET", "/identity/cluster".to_string()),
        ("POST", "/services/delegation/link".to_string()),
        ("GET", "/services/delegation".to_string()),
        ("POST", "/delegations".to_string()),
        ("POST", "/delegations/mailbox/02ab".to_string()),
        ("POST", "/sessions/peer".to_string()),
    ] {
        let r = request(a, m, &p, &[JSON_CT], "{}");
        assert_eq!(r.status, 404, "{m} {p}");
        assert!(
            !r.has_header("x-sidecar: yes"),
            "{m} {p} reached the sidecar"
        );
    }
    // A withdrawal request signs nothing and still passes, as does the list.
    let r = request(
        a,
        "POST",
        &format!("{P}/groups/g1/withdrawals"),
        &[JSON_CT],
        "{}",
    );
    assert!(r.has_header("x-sidecar: yes"));
    let r = request(a, "GET", &format!("{P}/groups/g1/withdrawals"), &[], "");
    assert!(r.has_header("x-sidecar: yes"));
    h.shutdown();
}

#[test]
fn sidecar_only_routes_are_not_forwarded() {
    let sc = start_sidecar();
    let (h, _) = start(with_sidecar(sc));
    let a = h.addr();
    for p in [
        "/services/star-citizen/identity/sign",
        "/services/star-citizen/identity/derive",
        "/services/star-citizen/identity/session",
        "/identity/session",
        "/services/star-citizen/ingest/lines",
        "/services/star-citizen/sidecar/shutdown",
        "/services/star-citizen/delegation/invitations",
        "/services/star-citizen/delegation/invitations/accept",
        "/services/star-citizen/delegation/pairing/confirm",
        "/services/star-citizen/delegation/pairing/cancel",
        "/services/star-citizen/delegation/requests/abc/sign",
        "/services/star-citizen/delegation/requests/abc/decline",
        "/services/star-citizen/delegation/grants/abc/revoke",
        "/services/star-citizen/delegation/signers/02ab/unlink",
    ] {
        let r = request(a, "POST", p, &[JSON_CT], "{}");
        assert_eq!(r.status, 404, "{p}");
        assert!(!r.has_header("x-sidecar: yes"), "{p} reached the sidecar");
    }
    // Paths the sidecar's URL parser would rewrite into those are refused.
    for p in [
        "/services/star-citizen/x/../identity/sign",
        "/services/star-citizen/x/%2E%2e/identity/sign",
        "/services/star-citizen/./identity/sign",
        "//evil/services/star-citizen/identity/sign",
        "/services/star-citizen\\identity\\sign",
    ] {
        let r = request(a, "POST", p, &[JSON_CT], "{}");
        assert_eq!(r.status, 400, "{p}");
        assert!(!r.has_header("x-sidecar: yes"), "{p} reached the sidecar");
    }
    // Health is not on the web allowlist (finding 4); ordinary routes still
    // pass through, as does the read-only linked-signers list.
    let r = request(a, "GET", "/services/star-citizen/sidecar/health", &[], "");
    assert_eq!(r.status, 404);
    assert!(!r.has_header("x-sidecar: yes"));
    let r = request(a, "GET", "/services/star-citizen/delegation", &[], "");
    assert!(r.has_header("x-sidecar: yes"));
    let r = request(
        a,
        "POST",
        "/services/star-citizen/missions",
        &[JSON_CT],
        "{}",
    );
    assert!(r.has_header("x-sidecar: yes"));
}
