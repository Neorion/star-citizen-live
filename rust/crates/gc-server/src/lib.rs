//! Local compatibility HTTP server on the same routes as the current app, plus live updates.
//!
//! Built against `docs/port-specs/server.md` (relative to `rust/`).
//!
//! - Game-log routes (section 2.1-2.2) go through [`gc_model::LocalApi`].
//! - Snapshot routes (rows 43-45) read the snapshots folder, see
//!   [`snapshots`] for its layout.
//! - `GET /services/star-citizen/events/stream` is new: server-sent events,
//!   one unnamed event per bus message (JSON with its `type` tag) plus
//!   `: keep-alive` comments.
//! - Static pages (rows 1-3): the SPA shell, the overlay HTML and the
//!   allow-listed map files, read from [`ServerConfig::assets_dir`]
//!   (`statics.rs`).
//! - Owner features (rows 97-100): death reports, shard capture, ledger
//!   and the mining reference, with and without the prefix, from the
//!   [`features::Features`] the app fills at start (`features.rs`).
//! - Everything else is reverse-proxied to the Node sidecar; the per-launch
//!   token goes in the [`SIDECAR_TOKEN_HEADER`] request header (any copy sent
//!   by the client is stripped). With no sidecar, or when it is down, the
//!   degradation contract of server.md section 1 applies, else `503
//!   {"error":"fabric sidecar unavailable","code":"FABRIC_DOWN"}`.
//! - Security: every request needs a loopback `Host` with the bound port
//!   (DNS rebinding); every request must come from no other site (no
//!   foreign `Origin`, `Sec-Fetch-Site` or `Referer`) except a top-level
//!   load of a dashboard page, and a request body must be
//!   `application/json`.
//!
//! The server runs on its own thread with its own tokio runtime, so a host
//! without async (the egui app) can embed it.

pub mod features;
mod guard;
mod proxy;
mod query;
mod routes;
pub mod snapshots;
mod sse;
mod statics;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, Response, StatusCode};
use axum::Router;
use gc_model::api::LocalApi;
use serde_json::Value;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/server.md";
/// The app's existing port (server.md section 0).
pub const DEFAULT_PORT: u16 = 3041;
/// Request header that carries the per-launch token to the sidecar.
pub const SIDECAR_TOKEN_HEADER: &str = "x-sidecar-token";

#[derive(Debug, Clone)]
pub struct SidecarConfig {
    /// `http://host:port` (plain HTTP, loopback in practice).
    pub base_url: String,
    /// Sent to the sidecar in [`SIDECAR_TOKEN_HEADER`].
    pub token: Option<String>,
    /// When set, the port to forward to, asked at each request (the host
    /// stays `127.0.0.1`): `None` means no sidecar is listening now, and the
    /// request is not forwarded. gc-app passes gc-bridge's
    /// `Sidecar::live_port`, so the token never goes to a port a dead or
    /// replaced sidecar process once held (review finding 3).
    pub live_port: Option<LivePort>,
}

/// The sidecar's current loopback port, asked per request (see
/// [`SidecarConfig::live_port`]).
#[derive(Clone)]
pub struct LivePort(Arc<dyn Fn() -> Option<u16> + Send + Sync>);

impl LivePort {
    pub fn new(port: impl Fn() -> Option<u16> + Send + Sync + 'static) -> Self {
        LivePort(Arc::new(port))
    }

    /// The port now, if a sidecar is listening.
    pub fn get(&self) -> Option<u16> {
        (self.0)().filter(|p| *p != 0)
    }
}

impl std::fmt::Debug for LivePort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("LivePort").field(&self.get()).finish()
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Default `127.0.0.1:3041`.
    pub bind: SocketAddr,
    /// If the port is taken try +1, +2, then an ephemeral port (as the JS app).
    pub port_fallback: bool,
    /// Required to bind a non-loopback address (e.g. 0.0.0.0). Default false.
    pub allow_non_loopback: bool,
    pub sidecar: Option<SidecarConfig>,
    pub snapshots_dir: Option<PathBuf>,
    /// The app's `assets` folder (holds `index.html`, `overlay.html`, `map/`
    /// and `scripts/`). `None`: static pages answer as if missing.
    pub assets_dir: Option<PathBuf>,
    /// Extra browser origins allowed to make state-changing requests,
    /// e.g. `capacitor://localhost`. The server's own origins are always allowed.
    pub allowed_origins: Vec<String>,
    /// Request body cap (server.md section 0 suggests 4 MiB).
    pub max_body_bytes: usize,
    /// SSE keep-alive comment interval.
    pub keep_alive: Duration,
    /// Owner-feature routes (deaths, shards, ledger, mining reference).
    pub features: features::Features,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT),
            port_fallback: true,
            allow_non_loopback: false,
            sidecar: None,
            snapshots_dir: None,
            assets_dir: None,
            allowed_origins: Vec::new(),
            max_body_bytes: 4 * 1024 * 1024,
            keep_alive: Duration::from_secs(15),
            features: features::Features::default(),
        }
    }
}

pub(crate) struct AppState {
    pub api: Arc<dyn LocalApi>,
    pub guard: guard::Guard,
    /// Swappable: the sidecar may start after the server, or move ports
    /// after a restart ([`ServerHandle::set_sidecar`]).
    pub sidecar: Arc<RwLock<Option<proxy::Sidecar>>>,
    pub client: proxy::SidecarClient,
    pub snapshots_dir: Option<PathBuf>,
    pub assets_dir: Option<PathBuf>,
    pub spa: statics::SpaCache,
    pub max_body: usize,
    pub keep_alive: Duration,
    pub features: features::Features,
    pub shutdown: tokio::sync::watch::Receiver<bool>,
}

pub(crate) fn json_response(status: StatusCode, v: &Value) -> Response<Body> {
    let text = serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".into());
    let mut r = Response::new(Body::from(text));
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    r
}

/// Entry point: `Server::start(config, api)`.
pub struct Server;

impl Server {
    pub fn start(config: ServerConfig, api: Arc<dyn LocalApi>) -> io::Result<ServerHandle> {
        if !config.bind.ip().is_loopback() && !config.allow_non_loopback {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to bind a non-loopback address without allow_non_loopback",
            ));
        }
        let sidecar = Arc::new(RwLock::new(parse_sidecar(config.sidecar.as_ref())?));
        let sidecar_slot = Arc::clone(&sidecar);
        let (listener, addr) = bind(&config)?;
        listener.set_nonblocking(true)?;
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<io::Result<()>>();
        let guard = guard::Guard::new(addr, &config.allowed_origins);
        let join = std::thread::Builder::new()
            .name("gc-server".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                rt.block_on(async {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(l) => l,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                            return;
                        }
                    };
                    let state = Arc::new(AppState {
                        api,
                        guard,
                        sidecar,
                        client: proxy::new_client(),
                        snapshots_dir: config.snapshots_dir.clone(),
                        assets_dir: config.assets_dir.clone(),
                        spa: statics::SpaCache::default(),
                        max_body: config.max_body_bytes,
                        keep_alive: config.keep_alive,
                        features: config.features.clone(),
                        shutdown: stop_rx.clone(),
                    });
                    let app = Router::new().fallback(handle).with_state(state);
                    let _ = ready_tx.send(Ok(()));
                    let mut stop = stop_rx;
                    let app = app.into_make_service_with_connect_info::<SocketAddr>();
                    let _ = axum::serve(listener, app)
                        .with_graceful_shutdown(async move {
                            let _ = stop.wait_for(|v| *v).await;
                        })
                        .await;
                });
                rt.shutdown_timeout(Duration::from_secs(2));
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(ServerHandle {
                addr,
                sidecar: sidecar_slot,
                stop: stop_tx,
                join: Some(join),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(io::Error::other("server thread exited during start")),
        }
    }
}

fn parse_sidecar(s: Option<&SidecarConfig>) -> io::Result<Option<proxy::Sidecar>> {
    let Some(s) = s else { return Ok(None) };
    let rest = s.base_url.strip_prefix("http://").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "sidecar base_url must be http://",
        )
    })?;
    let authority = rest.trim_end_matches('/');
    if authority.is_empty() || authority.contains('/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "sidecar base_url must be http://host:port",
        ));
    }
    Ok(Some(proxy::Sidecar {
        authority: authority.to_string(),
        token: s.token.clone(),
        live_port: s.live_port.clone(),
    }))
}

fn bind(config: &ServerConfig) -> io::Result<(TcpListener, SocketAddr)> {
    let mut ports = vec![config.bind.port()];
    if config.port_fallback && config.bind.port() != 0 {
        let p = config.bind.port();
        ports.extend([p.wrapping_add(1), p.wrapping_add(2), 0]);
    }
    let mut last = None;
    for p in ports {
        match TcpListener::bind(SocketAddr::new(config.bind.ip(), p)) {
            Ok(l) => {
                let addr = l.local_addr()?;
                return Ok((l, addr));
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("bind failed")))
}

/// A running server. Dropping it shuts it down.
pub struct ServerHandle {
    addr: SocketAddr,
    sidecar: Arc<RwLock<Option<proxy::Sidecar>>>,
    stop: tokio::sync::watch::Sender<bool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    /// The address actually bound (port may differ from the requested one).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// `http://127.0.0.1:<port>`-style base URL.
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Point the proxy at a sidecar (or at none) from now on. The sidecar
    /// usually starts after the server, and a restart may move its port.
    pub fn set_sidecar(&self, sidecar: Option<SidecarConfig>) -> io::Result<()> {
        let parsed = parse_sidecar(sidecar.as_ref())?;
        *self.sidecar.write().unwrap_or_else(|e| e.into_inner()) = parsed;
        Ok(())
    }

    /// Stop accepting, end SSE streams, wait for the thread.
    pub fn shutdown(mut self) {
        self.stop_now();
    }

    fn stop_now(&mut self) {
        let _ = self.stop.send(true);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop_now();
    }
}

async fn handle(State(st): State<Arc<AppState>>, req: Request) -> Response<Body> {
    let (parts, body) = req.into_parts();
    if !st.guard.host_ok(&parts.headers) {
        return routes::error(StatusCode::FORBIDDEN, "Forbidden host");
    }
    let page = statics::is_page(parts.uri.path(), &parts.headers);
    if !st.guard.origin_ok(&parts.method, &parts.headers, page) {
        return routes::error(StatusCode::FORBIDDEN, "Forbidden origin");
    }
    let path = parts.uri.path();
    if proxy::rewritten_by_sidecar(path) {
        return routes::error(StatusCode::BAD_REQUEST, "Bad path");
    }
    if proxy::sidecar_only(path) {
        return json_response(
            StatusCode::NOT_FOUND,
            &serde_json::json!({"error": "Not found", "path": path}),
        );
    }
    if let Some(r) = statics::dispatch(
        st.assets_dir.as_deref(),
        &st.spa,
        &parts.method,
        parts.uri.path(),
        &parts.headers,
    )
    .await
    {
        return r;
    }
    let has_body_method = !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
    let bytes = if has_body_method {
        match to_bytes(body, st.max_body).await {
            Ok(b) => b,
            Err(_) => {
                return routes::error(StatusCode::PAYLOAD_TOO_LARGE, "Request body too large")
            }
        }
    } else {
        Default::default()
    };
    if has_body_method && !bytes.is_empty() && !guard::is_json(&parts.headers) {
        return routes::error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        );
    }
    let peer = parts
        .extensions
        .get::<axum::extract::ConnectInfo<SocketAddr>>()
        .map(|c| c.0);
    if let Some(r) = features::dispatch(&st, peer, &parts.method, &parts.uri, &bytes).await {
        return r;
    }
    if let Some(r) = routes::dispatch(&st, &parts.method, &parts.uri, &bytes).await {
        return r;
    }
    // Review finding 4: only the sidecar routes the web dashboard uses are
    // forwarded (with the token); anything else stays on this side.
    if !proxy::web_allowed(path) {
        return json_response(
            StatusCode::NOT_FOUND,
            &serde_json::json!({"error": "Not found", "path": path}),
        );
    }
    let sidecar = st.sidecar.read().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(sc) = &sidecar else {
        return proxy::degraded(&parts.method, path).unwrap_or_else(proxy::fabric_down);
    };
    match proxy::forward(
        &st.client,
        sc,
        &parts.method,
        &parts.uri,
        &parts.headers,
        bytes,
    )
    .await
    {
        Ok(r) => r,
        Err(()) => proxy::degraded(&parts.method, path).unwrap_or_else(proxy::fabric_down),
    }
}
