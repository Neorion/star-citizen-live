//! Reverse proxy to the Node sidecar, and the degradation contract of
//! server.md section 1 for when it is absent or down.

use crate::{json_response, SIDECAR_TOKEN_HEADER};
use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, Response, StatusCode, Uri};
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use serde_json::{json, Value};
use std::time::Duration;

pub type SidecarClient = Client<HttpConnector, Body>;

pub fn new_client() -> SidecarClient {
    let mut c = HttpConnector::new();
    c.set_connect_timeout(Some(Duration::from_secs(2)));
    c.set_nodelay(true);
    Client::builder(TokioExecutor::new()).build(c)
}

/// Sidecar routes only the Rust app itself may call (with the token, over
/// its own `Remote`): keys, signing, unlock, ingest, shutdown. The web port
/// never forwards them, so a local page or process cannot use the token the
/// proxy adds. Exact paths, as the JS matches them. (`identity/session` is
/// also the only Android-only route; Passport v2 removed `fabric-login/*`,
/// `identity/cross-sign` and the device-link routes.)
const SIDECAR_ONLY: [&str; 6] = [
    "/services/star-citizen/sidecar/shutdown",
    "/services/star-citizen/ingest/lines",
    "/services/star-citizen/identity/session",
    "/identity/session",
    "/services/star-citizen/identity/derive",
    "/services/star-citizen/identity/sign",
];

/// Linked signers (LiveRelay's delegation routes). Every route under it is a
/// write that acts as the unlocked identity: pairing grants another key the
/// right to act as this player, and `requests/:id/sign` signs a message a
/// linked signer chose. The Rust app's Account page calls them over its own
/// `Remote`; the web port forwards only the read-only list (the exact base
/// path), never a sub-route.
const DELEGATION: &str = "/services/star-citizen/delegation/";

/// Path prefixes (each also as the exact path without the trailing `/`)
/// that act with the identity's keys, link other signers or speak as the
/// identity in Passport v2. None of them is forwarded from the web port
/// (review finding 4); the Rust app reaches what it needs over its own
/// `Remote`.
/// - `identity/`: key material, signing, and the identity cluster (its sync
///   ingests account data as the unlocked identity), with and without the
///   `/services/star-citizen` prefix.
/// - `/services/delegation`, `/delegations`: the loopback delegate that
///   Passport on this computer pairs with (links a signer to this identity)
///   and the rendezvous mailbox.
/// - `/sessions/peer`: a Passport peer session, answered as the identity.
const IDENTITY_ACTING_PREFIXES: [&str; 5] = [
    "/services/star-citizen/identity/",
    "/identity/",
    "/services/delegation/",
    "/delegations/",
    "/sessions/peer/",
];

/// Exact routes that sign or move money as the identity:
/// `bitcoin/send` pays from the Hub wallet with the admin token.
const IDENTITY_ACTING_EXACT: [&str; 1] = ["/services/star-citizen/bitcoin/send"];

/// `…/groups/:id/withdrawals/:hash/signatures`: signs a group withdrawal
/// with this identity's cosigner key (`GroupWallets.approve`). The request
/// and the list (`…/withdrawals`) sign nothing and stay forwarded.
fn is_withdrawal_signature(path: &str) -> bool {
    let rest = path.strip_prefix("/services/star-citizen").unwrap_or(path);
    let segs: Vec<&str> = rest.split('/').collect();
    matches!(
        segs.as_slice(),
        ["", "groups", g, "withdrawals", h, "signatures"] if !g.is_empty() && !h.is_empty()
    )
}

/// True for a sidecar route the web port never forwards (`404`): the
/// sidecar-only routes, delegation writes, and the identity-acting routes
/// above.
pub fn sidecar_only(path: &str) -> bool {
    SIDECAR_ONLY.contains(&path)
        || path.starts_with(DELEGATION)
        || IDENTITY_ACTING_EXACT.contains(&path)
        || IDENTITY_ACTING_PREFIXES
            .iter()
            .any(|p| path.starts_with(p) || path == p.trim_end_matches('/'))
        || is_withdrawal_signature(path)
}

/// True for a path that the sidecar's WHATWG URL parser would rewrite
/// before routing (backslashes, a leading `//` read as a host, `.`/`..`
/// segments, also as `%2e`). Such paths are refused rather than forwarded,
/// so [`sidecar_only`] cannot be dodged. No dashboard request uses them.
pub fn rewritten_by_sidecar(path: &str) -> bool {
    if path.contains('\\') || path.starts_with("//") {
        return true;
    }
    path.split('/').any(|seg| {
        let s = seg.to_ascii_lowercase().replace("%2e", ".");
        s == "." || s == ".."
    })
}

#[derive(Clone)]
pub struct Sidecar {
    /// `host:port`.
    pub authority: String,
    pub token: Option<String>,
    /// Overrides the port of `authority` per request; `None` from it means
    /// the sidecar is not listening, so nothing is sent.
    pub live_port: Option<crate::LivePort>,
}

impl Sidecar {
    /// Where to send a request now, or `None` when no sidecar is listening.
    fn target(&self) -> Option<String> {
        match &self.live_port {
            None => Some(self.authority.clone()),
            Some(live) => live.get().map(|p| format!("127.0.0.1:{p}")),
        }
    }
}

fn hop_by_hop(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

/// Forward one request. `Err(())` means the sidecar is unavailable.
pub async fn forward(
    client: &SidecarClient,
    sc: &Sidecar,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Response<Body>, ()> {
    let pq = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let authority = sc.target().ok_or(())?;
    let target: Uri = format!("http://{authority}{pq}").parse().map_err(|_| ())?;
    let mut req = axum::http::Request::builder()
        .method(method.clone())
        .uri(target);
    {
        let h = req.headers_mut().ok_or(())?;
        for (k, v) in headers {
            let n = k.as_str();
            if hop_by_hop(k)
                || n == "host"
                || n == "origin"
                || n == "content-length"
                || n == SIDECAR_TOKEN_HEADER
            {
                continue;
            }
            h.append(k.clone(), v.clone());
        }
        h.insert(
            header::HOST,
            HeaderValue::from_str(&authority).map_err(|_| ())?,
        );
        if let Some(t) = &sc.token {
            h.insert(
                HeaderName::from_static(SIDECAR_TOKEN_HEADER),
                HeaderValue::from_str(t).map_err(|_| ())?,
            );
        }
    }
    let req = req.body(Body::from(body)).map_err(|_| ())?;
    let resp = client.request(req).await.map_err(|_| ())?;
    let (mut parts, body) = resp.into_parts();
    let drop: Vec<HeaderName> = parts
        .headers
        .keys()
        .filter(|k| hop_by_hop(k))
        .cloned()
        .collect();
    for k in drop {
        parts.headers.remove(&k);
    }
    Ok(Response::from_parts(parts, Body::new(body)))
}

pub fn fabric_down() -> Response<Body> {
    json_response(
        StatusCode::SERVICE_UNAVAILABLE,
        &json!({"error": "fabric sidecar unavailable", "code": "FABRIC_DOWN"}),
    )
}

/// Fallback answers for routes the dashboard needs even with the sidecar off.
pub fn degraded(method: &Method, path: &str) -> Option<Response<Body>> {
    let read = matches!(*method, Method::GET | Method::HEAD);
    let path = path.trim_end_matches('/');
    match path {
        "/settings" if read => Some(json_response(StatusCode::OK, &settings_defaults())),
        "/overlay/primary-group" | "/services/star-citizen/overlay/primary-group" if read => {
            Some(json_response(
                StatusCode::OK,
                &json!({"groupId": null, "name": null, "members": [], "overlayEnabled": false,
                        "voice": {"joined": false}}),
            ))
        }
        "/services/peering" if read || *method == Method::OPTIONS => Some(json_response(
            StatusCode::OK,
            &json!({"kind": "PeeringCapability",
                    "endpoints": {"starCitizen": "/services/star-citizen"},
                    "degraded": true}),
        )),
        _ => None,
    }
}

fn settings_defaults() -> Value {
    json!({
        "success": true,
        "settings": {},
        "editable": false,
        "allowedKeys": [],
        "degraded": true,
        "runtime": {
            "mode": "relay",
            "fabricConnected": 0,
            "fabricReady": false,
            "identity": null,
            "localProfile": {},
            "offlineMode": false,
            "groupOverlay": false,
            "primaryGroupId": null,
            "primaryGroupColor": null,
            "bitcoin": {"enable": false},
            "documents": {"enable": false},
            "discord": {"enable": false}
        }
    })
}
