//! Typed client for the sidecar's loopback routes (rust/docs/sidecar.md).

use crate::error::{BridgeError, Result};
use crate::http;
use crate::secret::{IdentityKey, SidecarToken};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;
use zeroize::Zeroizing;

/// API prefix every sidecar route lives under.
pub const API_BASE: &str = "/services/star-citizen";

/// Most lines the sidecar takes in one `ingest/lines` request.
pub const INGEST_MAX_LINES: usize = 500;

/// `GET …/sidecar/health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    /// The relay finished starting (store open, routes live).
    pub ok: bool,
    /// The relay's own status word (`STARTING`, `STARTED`, ...).
    #[serde(default)]
    pub status: Option<String>,
    /// No identity is unlocked in the sidecar.
    pub identity_locked: bool,
    /// The Fabric peer is up.
    pub fabric_ready: bool,
    /// Number of live Fabric connections.
    #[serde(default)]
    pub fabric_connected: u64,
}

/// Result of one `POST …/ingest/lines` (summed when split into batches).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestReport {
    /// Lines handed to the relay's line handling.
    pub accepted: u64,
    /// Lines rejected (not text, too long, or the parser threw).
    pub errors: u64,
}

#[derive(Deserialize)]
struct IngestReply {
    data: IngestReport,
}

#[derive(Deserialize)]
struct UnlockReply {
    pubkey: String,
}

#[derive(Serialize)]
struct UnlockBody<'a> {
    xprv: &'a str,
}

#[derive(Serialize)]
struct IngestBody<'a> {
    lines: &'a [String],
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    restart: bool,
}

/// Talks to one sidecar process over loopback. Cheap to clone.
#[derive(Clone, Debug)]
pub struct SidecarClient {
    port: u16,
    token: SidecarToken,
    timeout: Duration,
}

impl SidecarClient {
    /// A client for the sidecar on `127.0.0.1:port` with this token.
    pub fn new(port: u16, token: SidecarToken) -> Self {
        SidecarClient {
            port,
            token,
            timeout: Duration::from_secs(10),
        }
    }

    /// Change the per-request timeout (default 10 s).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// `http://127.0.0.1:<port>`: what gc-server proxies to.
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The loopback port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The token gc-server must send as `X-Sidecar-Token` on proxied requests.
    pub fn token(&self) -> &str {
        self.token.as_str()
    }

    fn addr(&self) -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, self.port))
    }

    /// Send a request to `path` (absolute, e.g. `/services/star-citizen/groups`)
    /// and return the status and raw body. Non-2xx is not an error here.
    pub fn raw(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<(u16, Vec<u8>)> {
        let r = http::request(
            self.addr(),
            method,
            path,
            self.token.as_str(),
            body,
            self.timeout,
        )?;
        Ok((r.status, r.body))
    }

    fn call(&self, method: &str, route: &str, body: Option<&[u8]>) -> Result<Vec<u8>> {
        let path = format!("{API_BASE}{route}");
        let (status, body) = self.raw(method, &path, body)?;
        if (200..300).contains(&status) {
            return Ok(body);
        }
        let message = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
            .unwrap_or_else(|| String::from_utf8_lossy(&body).chars().take(200).collect());
        Err(BridgeError::Status { status, message })
    }

    /// `GET …/sidecar/health`.
    pub fn health(&self) -> Result<Health> {
        Ok(serde_json::from_slice(&self.call(
            "GET",
            "/sidecar/health",
            None,
        )?)?)
    }

    /// Unlock the sidecar's identity (`POST …/identity/session {xprv}`).
    /// Returns the identity's public key. The request body holding the key
    /// is zeroized after it is written; the key is never logged.
    pub fn unlock(&self, key: &IdentityKey) -> Result<String> {
        let mut body = Zeroizing::new(Vec::with_capacity(key.expose().len() + 32));
        // Serialize from the borrowed key so no unzeroized copy is made.
        serde_json::to_writer(&mut *body, &UnlockBody { xprv: key.expose() })?;
        let reply = self.call("POST", "/identity/session", Some(&body))?;
        drop(body);
        let r: UnlockReply = serde_json::from_slice(&reply)?;
        Ok(r.pubkey)
    }

    /// Lock the sidecar's identity (`POST …/identity/session {lock:true}`);
    /// the sidecar stops its Fabric peer.
    pub fn lock(&self) -> Result<()> {
        self.call("POST", "/identity/session", Some(br#"{"lock":true}"#))?;
        Ok(())
    }

    /// Send one batch (at most [`INGEST_MAX_LINES`] lines). `restart` marks a
    /// new game session (log rotation) before the lines.
    pub fn ingest_batch(&self, lines: &[String], restart: bool) -> Result<IngestReport> {
        let body = serde_json::to_vec(&IngestBody { lines, restart })?;
        let reply: IngestReply =
            serde_json::from_slice(&self.call("POST", "/ingest/lines", Some(&body))?)?;
        Ok(reply.data)
    }

    /// Send raw `Game.log` lines, split into batches of at most
    /// [`INGEST_MAX_LINES`]. Stops at the first failed batch.
    pub fn ingest_lines(&self, lines: &[String]) -> Result<IngestReport> {
        let mut total = IngestReport::default();
        for chunk in lines.chunks(INGEST_MAX_LINES) {
            let r = self.ingest_batch(chunk, false)?;
            total.accepted += r.accepted;
            total.errors += r.errors;
        }
        Ok(total)
    }

    /// Ask the sidecar to stop itself (`POST …/sidecar/shutdown`).
    pub fn shutdown(&self) -> Result<()> {
        self.call("POST", "/sidecar/shutdown", None)?;
        Ok(())
    }
}
