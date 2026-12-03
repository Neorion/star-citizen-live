//! Host and Origin checks (server.md section 0, "Loopback / Origin-check gap").
//!
//! The JavaScript relay never looked at `Host` or `Origin`, so a web page on
//! any site could drive it (CSRF) and DNS rebinding worked. Here every
//! request must carry a loopback `Host` with the bound port, and every
//! request (reads too, review finding 13) must come from no browser origin
//! or an allowed one, except a top-level load of a dashboard page.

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

    /// An origin is allowed when it is one of the server's own, a
    /// configured one, or the origin the request's own `Host` names (the
    /// dashboard opened at the computer's LAN address; `host_ok` has already
    /// limited `Host` to loopback names and, with the opt-in bind, IP
    /// literals).
    fn origin_allowed(&self, origin: &str, host: Option<&str>) -> bool {
        let o = origin.trim_end_matches('/').to_ascii_lowercase();
        if self.own_origins.contains(&o) || self.allowed.contains(&o) {
            return true;
        }
        host.is_some_and(|h| o == format!("http://{}", h.trim().to_ascii_lowercase()))
    }

    /// Cross-site check for every method (review finding 13). A request is
    /// refused when the browser says it comes from another site
    /// (`Sec-Fetch-Site: cross-site` or `same-site`), when it carries a
    /// foreign `Origin`, or, from an older browser that sends no
    /// `Sec-Fetch-Site`, a foreign `Referer`. The one exception is a
    /// top-level page load (`GET`/`HEAD` of a dashboard page, `page`), so a
    /// link from elsewhere still opens the dashboard. A configured origin
    /// (Capacitor) is allowed; native clients send none of these headers.
    pub fn origin_ok(&self, method: &Method, headers: &HeaderMap, page: bool) -> bool {
        let get = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
        let host = get(header::HOST.as_str());
        let read = matches!(*method, Method::GET | Method::HEAD);
        if let Some(o) = get(header::ORIGIN.as_str()) {
            return self.origin_allowed(o, host);
        }
        match get("sec-fetch-site")
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("same-origin") | Some("none") => true,
            Some(_) => {
                let mode = get("sec-fetch-mode").unwrap_or("");
                let dest = get("sec-fetch-dest").unwrap_or("document");
                read && page
                    && mode.eq_ignore_ascii_case("navigate")
                    && dest.eq_ignore_ascii_case("document")
            }
            None => match get(header::REFERER.as_str()) {
                Some(r) => {
                    (read && page)
                        || referer_origin(r).is_some_and(|o| self.origin_allowed(o, host))
                }
                None => true,
            },
        }
    }
}

/// `scheme://authority` of a `Referer` URL; `None` when it has no scheme.
fn referer_origin(referer: &str) -> Option<&str> {
    let (scheme, rest) = referer.trim().split_once("://")?;
    if scheme.is_empty() {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&referer.trim()[..scheme.len() + 3 + end])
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
