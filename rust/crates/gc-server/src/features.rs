//! Owner-feature routes (death reports, shard capture, ledger, mining
//! reference), ported from the fork's `functions/deathReportHttp.js`,
//! `functions/shardHttp.js`, `functions/ledgerHttp.js` and the mining
//! calculator's `GET …/mining/reference`. See server.md section 2.7.
//!
//! gc-server owns the HTTP side (paths with and without the
//! `/services/star-citizen` prefix, methods, input checks, response
//! framing). The data comes from the traits below, which the app fills at
//! start from the line observers it builds (`gc_app::assemble`), so this
//! crate does not depend on the feature crates.
//!
//! Differences from the JS, on purpose:
//! - Every route here is local only: a request from a non-loopback peer
//!   gets the JS `401` "Authentication required" answer, because this
//!   server cannot check a sidecar session (the JS accepted a valid bearer).
//! - Cross-origin refusal is the server-wide Origin guard (`403 Forbidden
//!   origin`), stricter than the JS per-route check.
//! - A rescan or ingest re-reads every known log through `Core::replay`.
//!   A `{path}` body is still checked against the known log files (400 when
//!   unknown, as the JS), but the replay then covers all of them; rows are
//!   idempotent by id, so the extra files add nothing twice.

use crate::{json_response, query, AppState};
use axum::body::{Body, Bytes};
use axum::http::{header, HeaderValue, Method, Response, StatusCode};
use serde_json::{json, Map, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The JS answer for a request that would need a session.
pub const AUTH_REQUIRED: &str =
    "Authentication required (POST …/auth with a signed login envelope)";

/// The end of a rescan or ingest.
#[derive(Debug, Clone, PartialEq)]
pub enum RescanOutcome {
    /// Finished; the counts are merged after `type` in the answer.
    Done(Map<String, Value>),
    /// One is already running (409).
    Busy,
    /// Started, still running when the wait ended (202, `running: true`).
    Running,
    /// Cannot run now, e.g. the core is stopping (503).
    Unavailable(String),
}

/// `GET /deathreports` filters, already checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeathListQuery {
    /// 1..=500, default 50.
    pub limit: usize,
    pub offset: usize,
    pub cause: Option<String>,
    pub status: Option<String>,
    pub player: Option<String>,
}

/// Death reports (gc-insights `deaths`).
pub trait DeathReports: Send + Sync {
    /// Newest first: total matching, and the page as JSON list rows.
    fn list(&self, q: &DeathListQuery) -> (usize, Vec<Value>);
    /// The full report.
    fn get(&self, id: &str) -> Option<Value>;
    /// The Markdown export.
    fn markdown(&self, id: &str) -> Option<String>;
    /// True when a report was removed.
    fn remove(&self, id: &str) -> bool;
    /// Re-read every known log (`{files, lines, created, updated, skippedDuplicates}`).
    fn rescan(&self) -> RescanOutcome;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShardKind {
    Joins,
    Handoffs,
    Authority,
}

impl ShardKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ShardKind::Joins => "joins",
            ShardKind::Handoffs => "handoffs",
            ShardKind::Authority => "authority",
        }
    }
    fn parse(s: &str) -> Option<ShardKind> {
        match s {
            "joins" => Some(ShardKind::Joins),
            "handoffs" => Some(ShardKind::Handoffs),
            "authority" => Some(ShardKind::Authority),
            _ => None,
        }
    }
}

/// Shard capture (gc-insights `shards`).
pub trait ShardCapture: Send + Sync {
    fn enabled(&self) -> bool;
    /// `{current, counts, shards, regions, handoffsByPlace, authorityByPlace}`.
    fn overview(&self) -> Map<String, Value>;
    /// Newest first, at most `limit`: total of that kind, and the rows.
    fn events(&self, kind: ShardKind, limit: usize) -> (usize, Vec<Value>);
    fn csv(&self) -> String;
    /// `{files, lines, added, skippedDuplicates}`.
    fn rescan(&self) -> RescanOutcome;
}

/// `GET /ledger` filters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerQuery {
    pub from: Option<String>,
    pub to: Option<String>,
    pub system: Option<String>,
    pub location_id: Option<String>,
    pub direction: Option<String>,
    pub kind: Option<String>,
    pub include_non_success: bool,
}

/// An operator correction from `POST /ledger/action`, already checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerCorrection {
    Location { id: String, display: String },
    Item { id: String, display: String },
}

/// The ledger (gc-ledger).
pub trait LedgerRoutes: Send + Sync {
    /// Matching rows, oldest first; `limit` and `offset` count from the
    /// newest end. Returns the total matching and the page.
    fn rows(&self, q: &LedgerQuery, limit: usize, offset: usize) -> (usize, Vec<Value>);
    /// `{count, spend, income, net, bySystem}` over `Success` rows in range.
    fn summary(&self, from: Option<&str>, to: Option<&str>) -> Map<String, Value>;
    /// `{transactions, commodityNamesLearned, pendingUnpaired}`.
    fn stats(&self) -> Map<String, Value>;
    fn csv(&self, include_non_success: bool) -> String;
    /// Re-read every known log; counts plus [`LedgerRoutes::stats`].
    fn ingest(&self) -> RescanOutcome;
    fn correct(&self, c: LedgerCorrection);
}

/// What the app hands the server. Every part is optional; a missing one
/// leaves its paths to the old fallthrough (sidecar or 404).
#[derive(Clone, Default)]
pub struct Features {
    pub deaths: Option<Arc<dyn DeathReports>>,
    pub shards: Option<Arc<dyn ShardCapture>>,
    pub ledger: Option<Arc<dyn LedgerRoutes>>,
    /// The mining calculator's reference data, as JSON text.
    pub mining_reference: Option<Arc<str>>,
}

impl std::fmt::Debug for Features {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Features")
            .field("deaths", &self.deaths.is_some())
            .field("shards", &self.shards.is_some())
            .field("ledger", &self.ledger.is_some())
            .field("mining_reference", &self.mining_reference.is_some())
            .finish()
    }
}

// ---- limits (the JS values) ----

const DEATH_LIMIT: (u64, u64, u64) = (50, 1, 500);
const SHARD_LIMIT: (u64, u64, u64) = (200, 1, 5000);
const LEDGER_DEFAULT_LIMIT: i64 = 5000;
const LEDGER_MAX_LIMIT: i64 = 20_000;
const MAX_ID_LEN: usize = 200;
const MAX_DISPLAY_LEN: usize = 120;
/// Longest filter value passed on (the JS had none; a filter longer than
/// any real value only costs a scan).
const MAX_FILTER_LEN: usize = 256;

fn err(status: StatusCode, msg: &str) -> Response<Body> {
    json_response(status, &json!({ "error": msg }))
}

fn not_found(path: &str) -> Response<Body> {
    json_response(
        StatusCode::NOT_FOUND,
        &json!({"error": "Not found", "path": path}),
    )
}

fn typed(kind: &str, rest: Map<String, Value>) -> Value {
    let mut m = Map::new();
    m.insert("type".into(), Value::from(kind));
    m.extend(rest);
    Value::Object(m)
}

fn download(content_type: &'static str, filename: &str, body: String) -> Response<Body> {
    let mut r = Response::new(Body::from(body));
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    r
}

/// Run a blocking feature call off the async workers.
async fn blocking<T, F>(f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(f).await.ok()
}

fn handler_failed() -> Response<Body> {
    err(StatusCode::INTERNAL_SERVER_ERROR, "handler failed")
}

/// A filter value from the query: empty is none; too long is cut.
fn filter(q: &[(String, String)], key: &str) -> Option<String> {
    query::get(q, key)
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(MAX_FILTER_LEN).collect())
}

/// The route's own path segments: the prefix is optional.
fn local_segments(path: &str) -> Option<Vec<&str>> {
    let p = path
        .strip_prefix("/services/star-citizen")
        .filter(|r| r.starts_with('/'))
        .unwrap_or(path);
    let segs: Vec<&str> = p.trim_start_matches('/').split('/').collect();
    match segs.first() {
        Some(&("deathreports" | "shard" | "ledger" | "mining")) => Some(segs),
        _ => None,
    }
}

/// `Some(response)` when the path belongs to a wired feature.
pub(crate) async fn dispatch(
    st: &Arc<AppState>,
    peer: Option<SocketAddr>,
    method: &Method,
    uri: &axum::http::Uri,
    body: &Bytes,
) -> Option<Response<Body>> {
    let path = uri.path();
    let segs = local_segments(path)?;
    let f = &st.features;
    let wired = match segs[0] {
        "deathreports" => f.deaths.is_some(),
        "shard" => f.shards.is_some(),
        "ledger" => f.ledger.is_some(),
        _ => f.mining_reference.is_some() && segs == ["mining", "reference"],
    };
    if !wired {
        return None;
    }
    // Local only: this server cannot check a session (see module docs).
    if !local_peer(peer) {
        return Some(err(StatusCode::UNAUTHORIZED, AUTH_REQUIRED));
    }
    let q = query::parse(uri.query());
    Some(match segs[0] {
        "deathreports" => {
            let d = f.deaths.clone()?;
            deaths(st, d, method, path, &segs[1..], &q, body).await
        }
        "shard" => {
            let s = f.shards.clone()?;
            shards(st, s, method, path, &segs[1..], &q, body).await
        }
        "ledger" => {
            let l = f.ledger.clone()?;
            ledger(st, l, method, path, &segs[1..], &q, body).await
        }
        _ => {
            if !matches!(*method, Method::GET | Method::HEAD) {
                return Some(not_found(path));
            }
            let text = f.mining_reference.clone()?;
            match serde_json::from_str::<Value>(&text) {
                Ok(v) => json_response(StatusCode::OK, &v),
                Err(_) => err(StatusCode::NOT_FOUND, "mining reference data missing"),
            }
        }
    })
}

/// True for a loopback peer (or none known, as in-process callers).
fn local_peer(peer: Option<SocketAddr>) -> bool {
    peer.is_none_or(|p| p.ip().is_loopback() || p.ip().to_canonical().is_loopback())
}

fn is_hex_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Parse a JSON body; empty means `{}`. Only an object is accepted.
fn body_object(body: &Bytes) -> Result<Map<String, Value>, Response<Body>> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(err(StatusCode::BAD_REQUEST, "JSON object body required")),
        Err(e) => Err(err(
            StatusCode::BAD_REQUEST,
            &format!("invalid JSON body: {e}"),
        )),
    }
}

/// A rescan body: `{all: true}` or `{path}` naming a known log file.
async fn check_rescan_body(st: &Arc<AppState>, body: &Bytes) -> Result<(), Response<Body>> {
    let d = body_object(body)?;
    if d.get("all") == Some(&Value::Bool(true)) {
        return Ok(());
    }
    let Some(p) = d
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())
    else {
        return Err(err(StatusCode::BAD_REQUEST, "path or all:true required"));
    };
    let api = st.api.clone();
    let wanted = p.to_string();
    let known = blocking(move || known_log_files(api.as_ref()))
        .await
        .unwrap_or_default();
    let key = path_key(Path::new(&wanted));
    if known.iter().any(|k| path_key(k) == key) {
        Ok(())
    } else {
        Err(err(
            StatusCode::BAD_REQUEST,
            "path is not a known log file (import it in the log browser first)",
        ))
    }
}

/// The live log and every file the corpus lists.
fn known_log_files(api: &dyn gc_model::api::LocalApi) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(v) = api.log_info() {
        if let Some(p) = v.get("path").and_then(Value::as_str) {
            out.push(PathBuf::from(p));
        }
    }
    if let Ok(v) = api.corpus() {
        for f in v
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(p) = f.get("path").and_then(Value::as_str) {
                out.push(PathBuf::from(p));
            }
        }
    }
    out
}

/// Compare paths the way the file system does (resolved; case-blind on Windows).
fn path_key(p: &Path) -> String {
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy().into_owned();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn rescan_response(kind: &str, busy: &str, out: Option<RescanOutcome>) -> Response<Body> {
    match out {
        Some(RescanOutcome::Done(m)) => json_response(StatusCode::OK, &typed(kind, m)),
        Some(RescanOutcome::Busy) => err(StatusCode::CONFLICT, busy),
        Some(RescanOutcome::Running) => {
            let mut m = Map::new();
            m.insert("running".into(), Value::Bool(true));
            json_response(StatusCode::ACCEPTED, &typed(kind, m))
        }
        Some(RescanOutcome::Unavailable(why)) => err(StatusCode::SERVICE_UNAVAILABLE, &why),
        None => handler_failed(),
    }
}

// ---- deaths ----

async fn deaths(
    st: &Arc<AppState>,
    d: Arc<dyn DeathReports>,
    method: &Method,
    path: &str,
    rest: &[&str],
    q: &[(String, String)],
    body: &Bytes,
) -> Response<Body> {
    let get = matches!(*method, Method::GET | Method::HEAD);
    match rest {
        [] if get => {
            let (def, min, max) = DEATH_LIMIT;
            let lq = DeathListQuery {
                limit: query::clamp(query::get(q, "limit"), def, min, max) as usize,
                offset: query::get(q, "offset")
                    .and_then(query::parse_int)
                    .unwrap_or(0)
                    .max(0) as usize,
                cause: filter(q, "cause"),
                status: filter(q, "status"),
                player: filter(q, "player"),
            };
            match blocking(move || d.list(&lq)).await {
                Some((total, rows)) => json_response(
                    StatusCode::OK,
                    &json!({"type": "Collection", "total": total, "data": rows}),
                ),
                None => handler_failed(),
            }
        }
        ["rescan"] if *method == Method::POST => {
            if let Err(r) = check_rescan_body(st, body).await {
                return r;
            }
            let out = blocking(move || d.rescan()).await;
            rescan_response(
                "DeathReportRescan",
                "death report rescan already running",
                out,
            )
        }
        [id] if is_hex_id(id) && get => {
            let id = id.to_string();
            match blocking(move || d.get(&id)).await {
                Some(Some(r)) => {
                    json_response(StatusCode::OK, &json!({"type": "DeathReport", "data": r}))
                }
                Some(None) => err(StatusCode::NOT_FOUND, "Death report not found"),
                None => handler_failed(),
            }
        }
        [id, "export"] if is_hex_id(id) && get => {
            let format = query::get(q, "format")
                .filter(|f| !f.is_empty())
                .unwrap_or("md");
            if format != "md" && format != "json" {
                return err(StatusCode::BAD_REQUEST, "format must be md or json");
            }
            let id = id.to_string();
            let md = format == "md";
            let text = blocking(move || {
                if md {
                    d.markdown(&id)
                } else {
                    d.get(&id)
                        .map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
                }
            })
            .await;
            match text {
                Some(Some(t)) => {
                    let name = format!(
                        "death-report-{}.{format}",
                        &rest[0][..8] // a checked 32-hex id
                    );
                    let ct = if md {
                        "text/markdown; charset=utf-8"
                    } else {
                        "application/json"
                    };
                    download(ct, &name, t)
                }
                Some(None) => err(StatusCode::NOT_FOUND, "Death report not found"),
                None => handler_failed(),
            }
        }
        [id] if is_hex_id(id) && *method == Method::DELETE => {
            let owned = id.to_string();
            match blocking(move || d.remove(&owned)).await {
                Some(true) => json_response(
                    StatusCode::OK,
                    &json!({"type": "DeathReportRemoved", "id": id}),
                ),
                Some(false) => err(StatusCode::NOT_FOUND, "Death report not found"),
                None => handler_failed(),
            }
        }
        _ => not_found(path),
    }
}

// ---- shards ----

async fn shards(
    st: &Arc<AppState>,
    s: Arc<dyn ShardCapture>,
    method: &Method,
    path: &str,
    rest: &[&str],
    q: &[(String, String)],
    body: &Bytes,
) -> Response<Body> {
    if !matches!(rest, [] | ["events"] | ["export.csv"] | ["rescan"]) {
        return not_found(path);
    }
    let s2 = s.clone();
    if !blocking(move || s2.enabled()).await.unwrap_or(false) {
        return json_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"enabled": false,
                    "error": "Shard capture is off (set SC_SHARD_CAPTURE=1 or settings.shard.enable)"}),
        );
    }
    let get = matches!(*method, Method::GET | Method::HEAD);
    match rest {
        [] if get => match blocking(move || s.overview()).await {
            Some(m) => {
                let mut out = Map::new();
                out.insert("enabled".into(), Value::Bool(true));
                out.extend(m);
                json_response(StatusCode::OK, &typed("ShardCapture", out))
            }
            None => handler_failed(),
        },
        ["events"] if get => {
            let kind = query::get(q, "kind")
                .filter(|k| !k.is_empty())
                .unwrap_or("handoffs");
            let Some(kind) = ShardKind::parse(kind) else {
                return err(
                    StatusCode::BAD_REQUEST,
                    "kind must be joins, handoffs or authority",
                );
            };
            let (def, min, max) = SHARD_LIMIT;
            let limit = query::clamp(query::get(q, "limit"), def, min, max) as usize;
            match blocking(move || s.events(kind, limit)).await {
                Some((total, rows)) => json_response(
                    StatusCode::OK,
                    &json!({"type": "Collection", "kind": kind.as_str(), "total": total, "data": rows}),
                ),
                None => handler_failed(),
            }
        }
        ["export.csv"] if get => match blocking(move || s.csv()).await {
            Some(t) => download("text/csv; charset=utf-8", "shard-capture.csv", t),
            None => handler_failed(),
        },
        ["rescan"] if *method == Method::POST => {
            if let Err(r) = check_rescan_body(st, body).await {
                return r;
            }
            let out = blocking(move || s.rescan()).await;
            rescan_response("ShardRescan", "shard rescan already running", out)
        }
        _ => err(StatusCode::METHOD_NOT_ALLOWED, "method not allowed"),
    }
}

// ---- ledger ----

/// JS `intParam`: `parseInt`, clamped; the default when it does not parse.
fn int_param(raw: Option<&str>, def: i64, min: i64, max: i64) -> i64 {
    raw.and_then(query::parse_int)
        .map(|n| n.clamp(min, max))
        .unwrap_or(def)
}

/// `POST /ledger/action` checks (the JS order and messages).
pub fn parse_correction(d: &Map<String, Value>) -> Result<LedgerCorrection, &'static str> {
    let id = d
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let display: String = d
        .get("display")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| !matches!(*c as u32, 0..=0x1f | 0x7f..=0x9f))
        .collect();
    let display = display.trim();
    if id.is_empty() || display.is_empty() {
        return Err("id and display required");
    }
    // JS `.length` counts UTF-16 units.
    if id.encode_utf16().count() > MAX_ID_LEN || display.encode_utf16().count() > MAX_DISPLAY_LEN {
        return Err("id or display too long");
    }
    let (id, display) = (id.to_string(), display.to_string());
    match d.get("action").and_then(Value::as_str) {
        Some("learnLocation") => Ok(LedgerCorrection::Location { id, display }),
        Some("learnItem") => Ok(LedgerCorrection::Item { id, display }),
        _ => Err("unknown action"),
    }
}

async fn ledger(
    st: &Arc<AppState>,
    l: Arc<dyn LedgerRoutes>,
    method: &Method,
    path: &str,
    rest: &[&str],
    q: &[(String, String)],
    body: &Bytes,
) -> Response<Body> {
    let get = matches!(*method, Method::GET | Method::HEAD);
    let non_success = query::get(q, "includeNonSuccess") == Some("1");
    match rest {
        [] if get => {
            let lq = LedgerQuery {
                from: filter(q, "from"),
                to: filter(q, "to"),
                system: filter(q, "system"),
                location_id: filter(q, "locationId"),
                direction: filter(q, "direction"),
                kind: filter(q, "kind"),
                include_non_success: non_success,
            };
            let limit = int_param(
                query::get(q, "limit"),
                LEDGER_DEFAULT_LIMIT,
                1,
                LEDGER_MAX_LIMIT,
            ) as usize;
            let offset = int_param(query::get(q, "offset"), 0, 0, i64::MAX) as usize;
            match blocking(move || l.rows(&lq, limit, offset)).await {
                Some((total, rows)) => json_response(
                    StatusCode::OK,
                    &json!({"type": "Collection", "total": total, "data": rows}),
                ),
                None => handler_failed(),
            }
        }
        ["summary"] if get => {
            let (from, to) = (filter(q, "from"), filter(q, "to"));
            match blocking(move || l.summary(from.as_deref(), to.as_deref())).await {
                Some(m) => json_response(StatusCode::OK, &typed("LedgerSummary", m)),
                None => handler_failed(),
            }
        }
        ["stats"] if get => match blocking(move || l.stats()).await {
            Some(m) => json_response(StatusCode::OK, &typed("LedgerStats", m)),
            None => handler_failed(),
        },
        ["export.csv"] if get => match blocking(move || l.csv(non_success)).await {
            Some(t) => download("text/csv; charset=utf-8", "ledger.csv", t),
            None => handler_failed(),
        },
        ["ingest"] if *method == Method::POST => {
            if let Err(r) = check_rescan_body(st, body).await {
                return r;
            }
            let out = blocking(move || l.ingest()).await;
            rescan_response("LedgerIngest", "ledger ingest already running", out)
        }
        ["action"] if *method == Method::POST => {
            let d = match body_object(body) {
                Ok(d) => d,
                Err(r) => return r,
            };
            let c = match parse_correction(&d) {
                Ok(c) => c,
                Err(e) => return err(StatusCode::BAD_REQUEST, e),
            };
            let (action, id) = match &c {
                LedgerCorrection::Location { id, .. } => ("learnLocation", id.clone()),
                LedgerCorrection::Item { id, .. } => ("learnItem", id.clone()),
            };
            match blocking(move || l.correct(c)).await {
                Some(()) => json_response(
                    StatusCode::OK,
                    &json!({"type": "LedgerAction", "ok": true, "action": action, "id": id}),
                ),
                None => handler_failed(),
            }
        }
        _ => not_found(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_with_and_without_prefix() {
        assert_eq!(
            local_segments("/services/star-citizen/deathreports/abc"),
            Some(vec!["deathreports", "abc"])
        );
        assert_eq!(
            local_segments("/ledger/summary"),
            Some(vec!["ledger", "summary"])
        );
        assert_eq!(local_segments("/shard"), Some(vec!["shard"]));
        assert_eq!(local_segments("/services/star-citizen/monitor"), None);
        assert_eq!(local_segments("/services/star-citizenledger"), None);
        assert_eq!(local_segments("/sharding"), None);
    }

    #[test]
    fn only_loopback_peers() {
        let p = |s: &str| Some(s.parse::<SocketAddr>().unwrap());
        assert!(local_peer(None));
        assert!(local_peer(p("127.0.0.1:5000")));
        assert!(local_peer(p("[::1]:5000")));
        assert!(local_peer(p("[::ffff:127.0.0.1]:5000")));
        assert!(!local_peer(p("192.168.1.20:5000")));
        assert!(!local_peer(p("[2001:db8::1]:5000")));
    }

    #[test]
    fn ids_and_int_params() {
        assert!(is_hex_id("0123456789abcdef0123456789abcdef"));
        assert!(!is_hex_id("0123456789ABCDEF0123456789abcdef"));
        assert!(!is_hex_id("0123456789abcdef"));
        assert!(!is_hex_id("../../../../etc/passwd0123456789ab"));
        assert_eq!(int_param(Some("12px"), 5000, 1, 20_000), 12);
        assert_eq!(int_param(Some("0"), 5000, 1, 20_000), 1);
        assert_eq!(int_param(Some("abc"), 5000, 1, 20_000), 5000);
        assert_eq!(int_param(Some("999999"), 5000, 1, 20_000), 20_000);
        assert_eq!(int_param(Some("-3"), 0, 0, i64::MAX), 0);
    }

    #[test]
    fn corrections_are_checked_like_the_js() {
        let p = |v: Value| parse_correction(v.as_object().unwrap());
        assert_eq!(
            p(json!({"action": "nope", "id": "x", "display": "y"})),
            Err("unknown action")
        );
        assert_eq!(
            p(json!({"action": "learnItem", "id": " ", "display": "y"})),
            Err("id and display required")
        );
        assert_eq!(
            p(json!({"action": "learnItem", "id": "x".repeat(201), "display": "y"})),
            Err("id or display too long")
        );
        assert_eq!(
            p(json!({"action": "learnItem", "id": "x", "display": "y".repeat(121)})),
            Err("id or display too long")
        );
        assert_eq!(
            p(json!({"action": "learnLocation", "id": " L1 ", "display": "Dep\u{1}ot\u{85} "})),
            Ok(LedgerCorrection::Location {
                id: "L1".into(),
                display: "Depot".into()
            })
        );
        assert_eq!(
            p(json!({"action": "learnItem", "id": 7, "display": "y"})),
            Err("id and display required")
        );
    }
}
