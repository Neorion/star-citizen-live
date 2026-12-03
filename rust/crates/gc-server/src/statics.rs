//! Static pages and files, server.md section 2.1 rows 1-3.
//!
//! - Row 1: the SPA shell `assets/index.html` on the dashboard's page paths,
//!   re-read when its modification time changes, with the JS fallback page
//!   when it is missing.
//! - Row 2: the overlay HUD `assets/overlay.html`; `404 overlay missing`.
//! - Row 3: allow-listed map tiles, the map manifest and the lazy
//!   `universe-explorer.js` bundle (port of `functions/mapStaticAssets.js`).
//!
//! All of these are read from [`crate::ServerConfig::assets_dir`] (the app's
//! `assets` folder). With no assets folder configured they behave as if the
//! files were missing.

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const PREFIX: &str = "/services/star-citizen";

/// Shown when `assets/index.html` cannot be read (same text as the JS app).
pub const SPA_MISSING: &str = "<h1>GoonCitizen</h1><p>UI missing — run <code>npm run build:browser</code> to generate assets/index.html from components/Dashboard.js.</p>";

/// Exact map files served under `/assets/map/` (mapStaticAssets.js `MAP_FILES`).
pub const MAP_FILES: [&str; 13] = [
    "manifest.json",
    "tiles/starfield-01.png",
    "tiles/starfield-02.png",
    "tiles/nebula-blue-01.png",
    "tiles/nebula-purple-01.png",
    "tiles/nebula-green-01.png",
    "tiles/surface-rocky.png",
    "tiles/surface-ice.png",
    "tiles/surface-gas.png",
    "tiles/surface-arid.png",
    "tiles/surface-volcanic.png",
    "tiles/surface-industrial.png",
    "tiles/surface-star.png",
];

const EXPLORER: &str = "/assets/scripts/universe-explorer.js";

/// In-memory copy of the SPA shell, keyed by the file's modification time.
#[derive(Default)]
pub struct SpaCache {
    slot: Mutex<Option<(SystemTime, Arc<str>)>>,
}

/// Paths that serve the SPA shell (LiveRelay.js `serveSpa`).
pub fn is_spa_path(path: &str) -> bool {
    let segs: Vec<&str> = path.split('/').skip(1).collect();
    if path == "/" || path == format!("{PREFIX}/ui") {
        return true;
    }
    let one = |name: &str| segs.as_slice() == [name];
    let two = |name: &str| segs.len() == 2 && segs[0] == name && !segs[1].is_empty();
    if one("groups") || two("groups") || one("profiles") || two("profiles") {
        return true;
    }
    if one("missions") || two("missions") || one("collections") || one("files") || two("files") {
        return true;
    }
    if segs.len() == 3 && segs[0] == "collections" && !segs[1].is_empty() && !segs[2].is_empty() {
        return true;
    }
    if one("locations") || (two("locations") && segs[1] != "map" && segs[1] != "reports") {
        return true;
    }
    path == "/wallet/construct" || path == "/wallet/construct/"
}

/// `GET /sessions` serves the SPA unless the client asks for JSON only
/// (fabricSiteLogin.js); the JSON form goes to the sidecar.
fn is_sessions_page(path: &str, headers: &HeaderMap) -> bool {
    if path != "/sessions" {
        return false;
    }
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    !(accept.contains("application/json") && !accept.contains("text/html"))
}

/// Allow-list check for a path below `/assets/map/` (mapStaticAssets.js
/// `isAllowedMapRel`, plus its traversal checks).
pub fn is_allowed_map_rel(rest: &str) -> bool {
    if rest.is_empty() || rest.contains("..") || rest.contains('\\') || rest.starts_with('/') {
        return false;
    }
    if MAP_FILES.contains(&rest) {
        return true;
    }
    // ^tiles/bodies/[a-z0-9][a-z0-9-]*\.png$
    let Some(name) = rest
        .strip_prefix("tiles/bodies/")
        .and_then(|n| n.strip_suffix(".png"))
    else {
        return false;
    };
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("json") => "application/json; charset=utf-8",
        Some("png") => "image/png",
        Some("js") => "application/javascript; charset=utf-8",
        Some("md") => "text/markdown; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn text(status: StatusCode, ct: &'static str, body: impl Into<Body>) -> Response<Body> {
    let mut r = Response::new(body.into());
    *r.status_mut() = status;
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(ct));
    r
}

/// `Some(response)` when the request is for a static page or file.
/// A dashboard page (the SPA shell or the overlay), the only paths another
/// site may open as a top-level page load (review finding 13).
pub fn is_page(path: &str, headers: &HeaderMap) -> bool {
    is_spa_path(path)
        || is_sessions_page(path, headers)
        || path == "/overlay"
        || path == "/overlay.html"
}

pub async fn dispatch(
    assets: Option<&Path>,
    spa: &SpaCache,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
) -> Option<Response<Body>> {
    if !matches!(*method, Method::GET | Method::HEAD) {
        return None;
    }
    if path.starts_with("/assets/map/") || path == EXPLORER {
        return Some(map_file(assets, path).await);
    }
    if is_spa_path(path) || is_sessions_page(path, headers) {
        return Some(spa_shell(assets, spa).await);
    }
    if path == "/overlay" || path == "/overlay.html" {
        return Some(overlay(assets).await);
    }
    None
}

async fn spa_shell(assets: Option<&Path>, cache: &SpaCache) -> Response<Body> {
    let html = match assets {
        Some(dir) => load_spa(&dir.join("index.html"), cache).await,
        None => None,
    };
    let body: Body = match html {
        Some(h) => Body::from(h.to_string()),
        None => Body::from(SPA_MISSING),
    };
    text(StatusCode::OK, "text/html; charset=utf-8", body)
}

async fn load_spa(path: &Path, cache: &SpaCache) -> Option<Arc<str>> {
    let mtime = tokio::fs::metadata(path).await.ok()?.modified().ok()?;
    if let Some((t, h)) = cache
        .slot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        if *t == mtime {
            return Some(Arc::clone(h));
        }
    }
    let html: Arc<str> = tokio::fs::read_to_string(path).await.ok()?.into();
    *cache.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((mtime, Arc::clone(&html)));
    Some(html)
}

async fn overlay(assets: Option<&Path>) -> Response<Body> {
    let html = match assets {
        Some(dir) => tokio::fs::read_to_string(dir.join("overlay.html"))
            .await
            .ok(),
        None => None,
    };
    match html {
        Some(h) => text(StatusCode::OK, "text/html; charset=utf-8", h),
        None => text(StatusCode::NOT_FOUND, "text/plain", "overlay missing"),
    }
}

fn map_not_found() -> Response<Body> {
    text(
        StatusCode::NOT_FOUND,
        "text/plain; charset=utf-8",
        "Not found",
    )
}

fn resolve_map(assets: &Path, path: &str) -> Option<PathBuf> {
    if path == EXPLORER {
        return Some(assets.join("scripts").join("universe-explorer.js"));
    }
    let rest = path.strip_prefix("/assets/map/")?;
    if rest != "manifest.json" && !rest.starts_with("tiles/") {
        return None;
    }
    if !is_allowed_map_rel(rest) {
        return None;
    }
    let mut p = assets.join("map");
    for part in rest.split('/') {
        p.push(part);
    }
    Some(p)
}

async fn map_file(assets: Option<&Path>, path: &str) -> Response<Body> {
    let Some(file) = assets.and_then(|a| resolve_map(a, path)) else {
        return map_not_found();
    };
    match tokio::fs::metadata(&file).await {
        Ok(m) if m.is_file() => {}
        _ => return map_not_found(),
    }
    let Ok(bytes) = tokio::fs::read(&file).await else {
        return map_not_found();
    };
    let len = bytes.len();
    let mut r = text(StatusCode::OK, mime(&file), bytes);
    let h = r.headers_mut();
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spa_paths_match_the_js_list() {
        for p in [
            "/",
            "/services/star-citizen/ui",
            "/groups",
            "/groups/abc",
            "/profiles",
            "/profiles/abc",
            "/missions",
            "/missions/m1",
            "/collections",
            "/collections/kind/id",
            "/files",
            "/files/f1",
            "/locations",
            "/locations/port-olisar",
            "/wallet/construct",
            "/wallet/construct/",
        ] {
            assert!(is_spa_path(p), "{p}");
        }
        for p in [
            "/groups/a/b",
            "/groups/",
            "/collections/kind",
            "/locations/map",
            "/locations/reports",
            "/settings",
            "/services/star-citizen",
            "/services/star-citizen/groups",
            "/wallet",
            "/missionsx",
        ] {
            assert!(!is_spa_path(p), "{p}");
        }
    }

    #[test]
    fn map_allow_list() {
        assert!(is_allowed_map_rel("manifest.json"));
        assert!(is_allowed_map_rel("tiles/surface-ice.png"));
        assert!(is_allowed_map_rel("tiles/bodies/hurston.png"));
        assert!(is_allowed_map_rel("tiles/bodies/a1-b2.png"));
        assert!(!is_allowed_map_rel("tiles/bodies/-a.png"));
        assert!(!is_allowed_map_rel("tiles/bodies/Hurston.png"));
        assert!(!is_allowed_map_rel("tiles/bodies/a.jpg"));
        assert!(!is_allowed_map_rel("tiles/bodies/../x.png"));
        assert!(!is_allowed_map_rel("tiles/bodies/a/b.png"));
        assert!(!is_allowed_map_rel("tiles/other.png"));
        assert!(!is_allowed_map_rel("ATTRIBUTION.md"));
        assert!(!is_allowed_map_rel(""));
    }
}
