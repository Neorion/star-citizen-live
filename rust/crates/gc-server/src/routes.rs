//! Local (game-log and snapshot) routes, server.md sections 2.1-2.2 and 2.4.

use crate::{json_response, query, snapshots, sse, AppState};
use axum::body::{Body, Bytes};
use axum::http::{header, HeaderValue, Method, Response, StatusCode};
use gc_model::api::{ApiResult, LocalApi, COLLECTIONS};
use serde_json::{json, Value};
use std::sync::Arc;

const PREFIX: [&str; 2] = ["services", "star-citizen"];

pub fn error(status: StatusCode, msg: &str) -> Response<Body> {
    json_response(status, &json!({ "error": msg }))
}

fn api_response(r: ApiResult) -> Response<Body> {
    match r {
        Ok(v) => json_response(StatusCode::OK, &v),
        Err(e) => json_response(
            StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            &e.body,
        ),
    }
}

async fn call<F>(api: &Arc<dyn LocalApi>, f: F) -> Response<Body>
where
    F: FnOnce(&dyn LocalApi) -> ApiResult + Send + 'static,
{
    let api = api.clone();
    match tokio::task::spawn_blocking(move || f(api.as_ref())).await {
        Ok(r) => api_response(r),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "handler failed"),
    }
}

fn method_not_allowed(allow: &'static str) -> Response<Body> {
    let mut r = error(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed");
    r.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static(allow));
    r
}

fn not_found(path: &str) -> Response<Body> {
    json_response(
        StatusCode::NOT_FOUND,
        &json!({"error": "Not found", "path": path}),
    )
}

/// Parse a JSON request body; empty means `{}`.
fn body_json(body: &Bytes) -> Result<Value, Response<Body>> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(body)
        .map_err(|e| error(StatusCode::BAD_REQUEST, &format!("invalid JSON body: {e}")))
}

/// `Some(response)` when the route is local, `None` to proxy to the sidecar.
pub async fn dispatch(
    st: &Arc<AppState>,
    method: &Method,
    uri: &axum::http::Uri,
    body: &Bytes,
) -> Option<Response<Body>> {
    let path = uri.path();
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    if segs.len() < 2 || segs[..2] != PREFIX {
        return None;
    }
    let rest = &segs[2..];
    let q = query::parse(uri.query());
    let get = matches!(*method, Method::GET | Method::HEAD);
    let api = &st.api;
    let r = match rest {
        [] | [""] => {
            if !get {
                return Some(method_not_allowed("GET, HEAD"));
            }
            call(api, |a| a.status()).await
        }
        ["monitor"] => {
            if !get {
                return Some(method_not_allowed("GET, HEAD"));
            }
            let n = query::clamp(query::get(&q, "limit"), 250, 1, 1000) as usize;
            call(api, move |a| a.monitor(Some(n))).await
        }
        ["feed"] => {
            if !get {
                return Some(method_not_allowed("GET, HEAD"));
            }
            let n = query::clamp(query::get(&q, "limit"), 400, 1, 2000) as usize;
            call(api, move |a| a.feed(Some(n))).await
        }
        ["rules"] => simple_get(get, api, |a| a.rules()).await,
        ["missiongroups"] => simple_get(get, api, |a| a.mission_groups()).await,
        ["combat"] => simple_get(get, api, |a| a.combat()).await,
        ["analytics"] => simple_get(get, api, |a| a.analytics()).await,
        ["corpus"] => simple_get(get, api, |a| a.corpus()).await,
        ["activity-tree"] => simple_get(get, api, |a| a.activity_tree()).await,
        ["loginfo"] => simple_get(get, api, |a| a.log_info()).await,
        ["corpus", "sync"] => {
            if *method != Method::POST {
                return Some(method_not_allowed("POST"));
            }
            call(api, |a| a.corpus_sync()).await
        }
        ["corpus", op @ ("import" | "remove")] => {
            if *method != Method::POST {
                return Some(method_not_allowed("POST"));
            }
            let v = match body_json(body) {
                Ok(v) => v,
                Err(r) => return Some(r),
            };
            if *op == "import" {
                call(api, move |a| a.corpus_import(&v)).await
            } else {
                call(api, move |a| a.corpus_remove(&v)).await
            }
        }
        ["fs"] => {
            if !get {
                return Some(method_not_allowed("GET, HEAD"));
            }
            let p = query::get(&q, "path").unwrap_or("").to_string();
            call(api, move |a| a.fs_list(&p)).await
        }
        ["logslice"] => {
            if !get {
                return Some(method_not_allowed("GET, HEAD"));
            }
            let start = query::get(&q, "start")
                .and_then(query::parse_int)
                .filter(|n| *n >= 0)
                .map(|n| n as u64);
            let bytes = query::clamp(query::get(&q, "bytes"), 65_536, 1024, 524_288);
            call(api, move |a| a.log_slice(start, Some(bytes))).await
        }
        ["reparse"] => match *method {
            Method::POST => call(api, |a| a.reparse_start()).await,
            Method::GET | Method::HEAD => call(api, |a| a.reparse_status()).await,
            _ => method_not_allowed("GET, HEAD, POST"),
        },
        ["events", "stream"] => {
            if !get {
                return Some(method_not_allowed("GET, HEAD"));
            }
            sse::stream(st)
        }
        ["snapshots"] => snapshot_collection(st, method, &q).await,
        ["snapshots", id, "image"] => {
            if !get {
                return Some(method_not_allowed("GET, HEAD"));
            }
            snapshot_image(st, id).await
        }
        [name] if COLLECTIONS.contains(name) => {
            // POST writes are not ported (server.md row 25).
            if !get {
                return Some(not_found(path));
            }
            let n = name.to_string();
            let api = api.clone();
            match tokio::task::spawn_blocking(move || api.collection(&n)).await {
                Ok(Some(r)) => api_response(r),
                Ok(None) => not_found(path),
                Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "handler failed"),
            }
        }
        _ => return None,
    };
    Some(r)
}

async fn simple_get<F>(get: bool, api: &Arc<dyn LocalApi>, f: F) -> Response<Body>
where
    F: FnOnce(&dyn LocalApi) -> ApiResult + Send + 'static,
{
    if !get {
        return method_not_allowed("GET, HEAD");
    }
    call(api, f).await
}

async fn snapshot_collection(
    st: &Arc<AppState>,
    method: &Method,
    q: &[(String, String)],
) -> Response<Body> {
    let dir = st.snapshots_dir.clone();
    match *method {
        Method::GET | Method::HEAD => {
            let limit = query::clamp(query::get(q, "limit"), 200, 1, 1000) as usize;
            let before = query::get(q, "before").map(str::to_string);
            let v = tokio::task::spawn_blocking(move || {
                snapshots::list_json(dir.as_deref(), limit, before.as_deref())
            })
            .await
            .unwrap_or_else(|_| json!({"type": "Collection", "data": []}));
            json_response(StatusCode::OK, &v)
        }
        Method::DELETE => {
            let v = tokio::task::spawn_blocking(move || snapshots::purge(dir.as_deref()))
                .await
                .unwrap_or_else(|_| json!({"success": false, "removed": 0}));
            json_response(StatusCode::OK, &v)
        }
        _ => method_not_allowed("GET, HEAD, DELETE"),
    }
}

async fn snapshot_image(st: &Arc<AppState>, id: &str) -> Response<Body> {
    let dir = st.snapshots_dir.clone();
    let id = id.to_string();
    let path = tokio::task::spawn_blocking(move || snapshots::image_path(dir.as_deref(), &id))
        .await
        .ok()
        .flatten();
    let Some(path) = path else {
        return error(StatusCode::NOT_FOUND, "Snapshot not found");
    };
    let Ok(file) = tokio::fs::File::open(&path).await else {
        return error(StatusCode::NOT_FOUND, "Snapshot not found");
    };
    let len = file.metadata().await.map(|m| m.len()).ok();
    let body = Body::from_stream(futures_util::stream::unfold(file, |mut f| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 64 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(Bytes::from(buf)), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    }));
    let mut r = Response::new(body);
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("max-age=31536000, immutable"),
    );
    if let Some(l) = len {
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(l));
    }
    r
}
