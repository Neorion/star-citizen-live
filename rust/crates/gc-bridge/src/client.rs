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

/// Default timeout of one request (connect, each write, each read).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Request bodies at least this large count as uploads (the Files screen
/// sends files of up to 32 MiB as base64 JSON, about 43 MiB).
pub const UPLOAD_THRESHOLD_BYTES: usize = 256 * 1024;
/// Extra time an upload gets per started MiB of body, on top of the base
/// timeout: the sidecar parses, hashes and stores the file before it answers.
pub const UPLOAD_TIME_PER_MIB: Duration = Duration::from_secs(4);
/// Longest timeout any one request gets.
pub const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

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
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<&'a str>,
}

/// The `identity/session` unlock body: `{xprv}` plus `account` and
/// `network` when the key names them (Passport v2).
fn unlock_body(key: &IdentityKey) -> Result<Zeroizing<Vec<u8>>> {
    let mut body = Zeroizing::new(Vec::with_capacity(key.expose().len() + 64));
    // Serialize from the borrowed key so no unzeroized copy is made.
    serde_json::to_writer(
        &mut *body,
        &UnlockBody {
            xprv: key.expose(),
            account: key.account(),
            network: key.network(),
        },
    )?;
    Ok(body)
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
    upload_per_mib: Duration,
}

impl SidecarClient {
    /// A client for the sidecar on `127.0.0.1:port` with this token.
    pub fn new(port: u16, token: SidecarToken) -> Self {
        SidecarClient {
            port,
            token,
            timeout: REQUEST_TIMEOUT,
            upload_per_mib: UPLOAD_TIME_PER_MIB,
        }
    }

    /// Change the base per-request timeout (default [`REQUEST_TIMEOUT`]).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Change the extra time uploads get per MiB (default [`UPLOAD_TIME_PER_MIB`]).
    pub fn with_upload_time_per_mib(mut self, per_mib: Duration) -> Self {
        self.upload_per_mib = per_mib;
        self
    }

    /// The timeout a request with a body of `body_len` bytes gets: the base
    /// timeout, plus [`UPLOAD_TIME_PER_MIB`] per started MiB for bodies of
    /// at least [`UPLOAD_THRESHOLD_BYTES`], at most [`MAX_REQUEST_TIMEOUT`]
    /// (or the base timeout, if that is longer).
    pub fn timeout_for(&self, body_len: usize) -> Duration {
        if body_len < UPLOAD_THRESHOLD_BYTES {
            return self.timeout;
        }
        let mib = u32::try_from(body_len.div_ceil(1024 * 1024)).unwrap_or(u32::MAX);
        let extra = self.upload_per_mib.saturating_mul(mib);
        self.timeout
            .saturating_add(extra)
            .min(MAX_REQUEST_TIMEOUT.max(self.timeout))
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
    /// The timeout follows the body size ([`SidecarClient::timeout_for`]).
    pub fn raw(&self, method: &str, path: &str, body: Option<&[u8]>) -> Result<(u16, Vec<u8>)> {
        let timeout = self.timeout_for(body.map_or(0, <[u8]>::len));
        self.raw_with_timeout(method, path, body, timeout)
    }

    /// [`SidecarClient::raw`] with an explicit timeout for this one request.
    pub fn raw_with_timeout(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<(u16, Vec<u8>)> {
        let r = http::request(
            self.addr(),
            method,
            path,
            self.token.as_str(),
            body,
            timeout,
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

    /// Unlock the sidecar's identity (`POST …/identity/session {xprv,
    /// account?, network?}`). Returns the identity's public key. The request
    /// body holding the key is zeroized after it is written; the key is
    /// never logged.
    pub fn unlock(&self, key: &IdentityKey) -> Result<String> {
        let body = unlock_body(key)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_grows_with_upload_size() {
        let c = SidecarClient::new(1, SidecarToken::from_string("0".repeat(64)));
        assert_eq!(c.timeout_for(0), REQUEST_TIMEOUT);
        assert_eq!(c.timeout_for(UPLOAD_THRESHOLD_BYTES - 1), REQUEST_TIMEOUT);
        assert_eq!(
            c.timeout_for(UPLOAD_THRESHOLD_BYTES),
            REQUEST_TIMEOUT + UPLOAD_TIME_PER_MIB
        );
        // A 32 MiB file as base64 JSON (about 43 MiB): about three minutes.
        let upload = 32 * 1024 * 1024 * 4 / 3 + 1024;
        let t = c.timeout_for(upload);
        assert!(
            t >= Duration::from_secs(150) && t <= MAX_REQUEST_TIMEOUT,
            "{t:?}"
        );
        assert_eq!(c.timeout_for(usize::MAX), MAX_REQUEST_TIMEOUT);
        let slow = c.with_timeout(Duration::from_secs(600));
        assert_eq!(slow.timeout_for(usize::MAX), Duration::from_secs(600));
    }

    #[test]
    fn unlock_body_adds_account_and_network_only_when_known() {
        let v = |k: &IdentityKey| -> serde_json::Value {
            serde_json::from_slice(&unlock_body(k).unwrap()).unwrap()
        };
        let plain = IdentityKey::new("xprv-test-only".into());
        assert_eq!(v(&plain), serde_json::json!({ "xprv": "xprv-test-only" }));
        let full = plain
            .with_account(Some(0))
            .with_network(Some("regtest".into()));
        assert_eq!(
            v(&full),
            serde_json::json!({ "xprv": "xprv-test-only", "account": 0, "network": "regtest" })
        );
    }
}
