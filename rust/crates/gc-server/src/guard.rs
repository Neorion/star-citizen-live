//! Host and Origin checks (server.md section 0, "Loopback / Origin-check gap").
//!
//! The JavaScript relay never looked at `Host` or `Origin`, so a web page on
//! any site could drive it (CSRF) and DNS rebinding worked. Here every
//! request must carry a loopback `Host` with the bound port, and state
//! changing requests must come from no browser origin or an allowed one.

use axum::http::{header, HeaderMap, Method};
use std::net::{IpAddr, SocketAddr};

pub struct Guard {
    port: u16,
    /// Bound IP when it is not loopback (opt-in); IP-literal hosts are then allowed.
    non_loopback: bool,
    own_origins: Vec<String>,
    allowed: Vec<String>,
}

impl Guard {
    pub fn new(bound: SocketAddr, allowed_origins: &[String]) -> Self {
        let port = bound.port();
        let mut own = vec![
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
            format!("http://[::1]:{port}"),
        ];
        let non_loopback = !bound.ip().is_loopback();
        if non_loopback && !bound.ip().is_unspecified() {
            own.push(match bound.ip() {
                IpAddr::V4(ip) => format!("http://{ip}:{port}"),
                IpAddr::V6(ip) => format!("http://[{ip}]:{port}"),
            });
        }
        Guard {
            port,
            non_loopback,
            own_origins: own,
            allowed: allowed_origins
                .iter()
                .map(|o| o.trim_end_matches('/').to_ascii_lowercase())
                .collect(),
        }
    }

    pub fn host_ok(&self, headers: &HeaderMap) -> bool {
        let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
            return false;
        };
        let host = host.trim().to_ascii_lowercase();
        let (name, port) = if let Some(rest) = host.strip_prefix('[') {
            match rest.split_once(']') {
                Some((ip, tail)) => (format!("[{ip}]"), tail.strip_prefix(':')),
                None => return false,
            }
        } else {
            match host.rsplit_once(':') {
                Some((n, p)) => (n.to_string(), Some(p)),
                None => (host.clone(), None),
            }
        };
        let port_ok = match port {
            Some(p) => p.parse::<u16>().ok() == Some(self.port),
            None => self.port == 80,
        };
        if !port_ok {
            return false;
        }
        if matches!(name.as_str(), "127.0.0.1" | "localhost" | "[::1]") {
            return true;
        }
        // Non-loopback bind is opt-in; allow IP literals only, never names
        // (a rebinding attacker needs a name).
        self.non_loopback
            && (name.parse::<std::net::Ipv4Addr>().is_ok()
                || name
                    .trim_matches(['[', ']'])
                    .parse::<std::net::Ipv6Addr>()
                    .is_ok())
    }

    fn origin_allowed(&self, origin: &str) -> bool {
        let o = origin.trim_end_matches('/').to_ascii_lowercase();
        self.own_origins.contains(&o) || self.allowed.contains(&o)
    }

    /// CSRF check for methods that change state.
    pub fn origin_ok(&self, method: &Method, headers: &HeaderMap) -> bool {
        if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
            return true;
        }
        let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
        if let Some(o) = origin {
            if !self.origin_allowed(o) {
                return false;
            }
        }
        if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
            if site.eq_ignore_ascii_case("cross-site") && origin.is_none() {
                return false;
            }
        }
        true
    }
}

/// `Content-Type: application/json` (parameters allowed).
pub fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
        .unwrap_or(false)
}
