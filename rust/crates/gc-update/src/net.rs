//! HTTPS GETs under the update policy: https only, allowed hosts only,
//! redirects followed by hand (same host, or GitHub's asset CDN), every
//! body capped.

use crate::{failed, Refusal, UpdateError};
use std::io::Read;
use std::time::Duration;
use ureq::http::Uri;

/// GitHub's own hosts that serve release asset bytes after a redirect.
pub const GITHUB_ASSET_CDN_HOSTS: &[&str] = &[
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

/// Limits and allowances for every request the updater makes.
#[derive(Debug, Clone)]
pub struct Policy {
    /// Largest MSI accepted (declared or downloaded).
    pub max_msi_bytes: u64,
    /// Largest feed document accepted.
    pub max_feed_bytes: u64,
    /// Largest signature file accepted.
    pub max_sig_bytes: u64,
    /// Redirect hops allowed per request.
    pub max_redirects: u32,
    /// Hosts a redirect may move to besides the request's own host.
    pub cdn_hosts: Vec<String>,
    /// Connect timeout.
    pub connect_timeout: Duration,
    /// Time allowed for the reply head.
    pub response_timeout: Duration,
    /// Time allowed for a whole MSI body.
    pub download_timeout: Duration,
    /// Use the `HTTPS_PROXY` / `NO_PROXY` environment.
    pub env_proxy: bool,
    /// Tests only: allow plain `http://` to loopback addresses.
    #[cfg(test)]
    pub(crate) loopback_http: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            max_msi_bytes: 256 * 1024 * 1024,
            max_feed_bytes: 1024 * 1024,
            max_sig_bytes: 1024,
            max_redirects: 5,
            cdn_hosts: GITHUB_ASSET_CDN_HOSTS
                .iter()
                .map(|h| h.to_string())
                .collect(),
            connect_timeout: Duration::from_secs(30),
            response_timeout: Duration::from_secs(60),
            download_timeout: Duration::from_secs(30 * 60),
            env_proxy: true,
            #[cfg(test)]
            loopback_http: false,
        }
    }
}

impl Policy {
    fn loopback_http(&self) -> bool {
        #[cfg(test)]
        {
            self.loopback_http
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    /// Parse `url` and check its scheme; returns the lower-case host.
    pub(crate) fn check_url(&self, url: &str) -> Result<(Uri, String), Refusal> {
        let uri: Uri = url.parse().map_err(|_| Refusal::NotHttps(short(url)))?;
        let host = uri
            .host()
            .ok_or_else(|| Refusal::WrongHost(short(url)))?
            .to_ascii_lowercase();
        if uri.authority().is_some_and(|a| a.as_str().contains('@')) {
            return Err(Refusal::WrongHost(short(url)));
        }
        match uri.scheme_str() {
            Some("https") => {}
            Some("http") if self.loopback_http() && is_loopback(&host) => {}
            _ => return Err(Refusal::NotHttps(short(url))),
        }
        Ok((uri, host))
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn short(url: &str) -> String {
    url.chars().take(120).collect()
}

/// A blocking client that applies a [`Policy`].
pub(crate) struct Net {
    agent: ureq::Agent,
    pub(crate) policy: Policy,
}

impl Net {
    pub(crate) fn new(policy: Policy, user_agent: &str) -> Net {
        let mut b = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .https_only(!policy.loopback_http())
            .timeout_connect(Some(policy.connect_timeout))
            .timeout_recv_response(Some(policy.response_timeout))
            .timeout_recv_body(Some(policy.download_timeout))
            .user_agent(user_agent);
        if !policy.env_proxy {
            b = b.proxy(None);
        }
        Net {
            agent: b.build().into(),
            policy,
        }
    }

    /// GET `url` (already allowed by the caller) and stream the body into
    /// `sink`, refusing more than `limit` bytes. Redirects may only stay on
    /// the same host or go to a CDN host from the policy.
    pub(crate) fn get(
        &self,
        url: &str,
        accept: &str,
        what: &'static str,
        limit: u64,
        sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    ) -> Result<u64, UpdateError> {
        let (mut uri, mut host) = self.policy.check_url(url)?;
        let mut hops = 0;
        loop {
            let resp = self
                .agent
                .get(uri.clone())
                .header("Accept", accept)
                .call()
                .map_err(|e| failed(what, e))?;
            let status = resp.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                hops += 1;
                if hops > self.policy.max_redirects {
                    return Err(Refusal::TooManyRedirects.into());
                }
                let loc = resp
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| failed(what, "redirect without a location"))?
                    .to_string();
                let next = resolve(&uri, &loc);
                let (next_uri, next_host) = self.policy.check_url(&next)?;
                let cdn = self.policy.cdn_hosts.contains(&next_host);
                if next_host != host && !cdn {
                    return Err(Refusal::WrongHost(next_host).into());
                }
                uri = next_uri;
                host = next_host;
                continue;
            }
            if status != 200 {
                return Err(failed(what, format!("HTTP {status}")));
            }
            let too_large = || UpdateError::Refused(Refusal::TooLarge { what, limit });
            let declared = resp
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok());
            if declared.is_some_and(|n| n > limit) {
                return Err(too_large());
            }
            let mut reader = resp.into_body().into_reader();
            let mut buf = vec![0u8; 64 * 1024];
            let mut total: u64 = 0;
            loop {
                let n = reader.read(&mut buf).map_err(|e| failed(what, e))?;
                if n == 0 {
                    return Ok(total);
                }
                total += n as u64;
                if total > limit {
                    return Err(too_large());
                }
                sink(&buf[..n]).map_err(|e| failed(what, e))?;
            }
        }
    }

    /// GET a small body into memory.
    pub(crate) fn get_bytes(
        &self,
        url: &str,
        accept: &str,
        what: &'static str,
        limit: u64,
    ) -> Result<Vec<u8>, UpdateError> {
        let mut out = Vec::new();
        self.get(url, accept, what, limit, &mut |b| {
            out.extend_from_slice(b);
            Ok(())
        })?;
        Ok(out)
    }
}

/// An absolute `Location` as is; a path-absolute one on the current origin.
/// Anything else (relative paths, protocol-relative) is passed through and
/// fails the scheme check.
fn resolve(base: &Uri, location: &str) -> String {
    if location.starts_with('/') && !location.starts_with("//") {
        let scheme = base.scheme_str().unwrap_or("https");
        let auth = base.authority().map(|a| a.as_str()).unwrap_or("");
        format!("{scheme}://{auth}{location}")
    } else {
        location.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_rules() {
        let p = Policy::default();
        assert!(p.check_url("https://api.github.com/x").is_ok());
        assert!(matches!(
            p.check_url("http://api.github.com/x"),
            Err(Refusal::NotHttps(_))
        ));
        assert!(matches!(
            p.check_url("http://127.0.0.1:9/x"),
            Err(Refusal::NotHttps(_))
        ));
        assert!(p.check_url("ftp://github.com/x").is_err());
        assert!(p.check_url("https://user@github.com/x").is_err());
        let (_, h) = p.check_url("https://GitHub.com/x").unwrap();
        assert_eq!(h, "github.com");
    }

    #[test]
    fn resolves_locations() {
        let base: Uri = "https://github.com/a/b".parse().unwrap();
        assert_eq!(resolve(&base, "/c"), "https://github.com/c");
        assert_eq!(resolve(&base, "https://x.y/z"), "https://x.y/z");
        assert_eq!(resolve(&base, "//evil.test/z"), "//evil.test/z");
    }
}
