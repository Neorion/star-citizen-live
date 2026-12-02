//! A minimal blocking HTTP/1.1 client for the sidecar on 127.0.0.1.
//!
//! One request per connection (`Connection: close`), JSON bodies, no TLS,
//! no redirects. That is all a loopback sidecar needs, and it keeps the
//! crate free of an HTTP stack that gc-server may choose differently.

use crate::error::{BridgeError, Result};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// Largest reply body accepted (the sidecar's JSON replies are small).
const MAX_REPLY_BYTES: u64 = 16 * 1024 * 1024;

/// A parsed reply.
#[derive(Debug)]
pub(crate) struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Send one request and read the whole reply.
///
/// `body` is written as-is; the caller owns (and zeroizes, if secret) it.
pub(crate) fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<Reply> {
    let io = |what: &str, e: std::io::Error| BridgeError::Http(format!("{what}: {e}"));
    let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(|e| io("connect", e))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| io("timeout", e))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| io("timeout", e))?;
    stream.set_nodelay(true).ok();

    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\nConnection: close\r\n{}: {token}\r\n",
        crate::TOKEN_HEADER
    );
    match body {
        Some(b) => {
            head.push_str("Content-Type: application/json\r\n");
            head.push_str(&format!("Content-Length: {}\r\n\r\n", b.len()));
        }
        None => head.push_str("Content-Length: 0\r\n\r\n"),
    }
    let written = stream.write_all(head.as_bytes()).and_then(|_| match body {
        Some(b) => stream.write_all(b),
        None => Ok(()),
    });
    // The head carries the token: scrub our copy whatever happened.
    zeroize::Zeroize::zeroize(&mut head);
    written.map_err(|e| io("write", e))?;
    stream.flush().map_err(|e| io("write", e))?;

    let mut raw = Vec::new();
    stream
        .take(MAX_REPLY_BYTES + 64 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| io("read", e))?;
    parse_reply(&raw)
}

fn parse_reply(raw: &[u8]) -> Result<Reply> {
    let bad = |m: &str| BridgeError::Http(format!("malformed reply: {m}"));
    let split = find(raw, b"\r\n\r\n").ok_or_else(|| bad("no header end"))?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| bad("header not UTF-8"))?;
    let rest = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or_else(|| bad("empty"))?;
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/1.") {
        return Err(bad("not HTTP/1.x"));
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| bad("status code"))?;

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = Some(value.parse().map_err(|_| bad("content-length"))?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.to_ascii_lowercase().contains("chunked");
        }
    }

    let body = if chunked {
        dechunk(rest).ok_or_else(|| bad("chunked body"))?
    } else if let Some(n) = content_length {
        if rest.len() < n {
            return Err(bad("short body"));
        }
        rest[..n].to_vec()
    } else {
        rest.to_vec()
    };
    if body.len() as u64 > MAX_REPLY_BYTES {
        return Err(bad("reply too large"));
    }
    Ok(Reply { status, body })
}

fn dechunk(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = find(data, b"\r\n")?;
        let size_text = std::str::from_utf8(&data[..line_end]).ok()?;
        let size_text = size_text.split(';').next()?.trim();
        let size = usize::from_str_radix(size_text, 16).ok()?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        if data.len() < size + 2 {
            return None;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_length_reply() {
        let r = parse_reply(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}extra").unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"{}");
    }

    #[test]
    fn parses_chunked_reply() {
        let raw = b"HTTP/1.1 401 Unauthorized\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n{\"a\r\n4;x=1\r\n\":1}\r\n0\r\n\r\n";
        let r = parse_reply(raw).unwrap();
        assert_eq!(r.status, 401);
        assert_eq!(r.body, b"{\"a\":1}");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_reply(b"nope").is_err());
        assert!(parse_reply(b"SMTP 220 hi\r\n\r\n").is_err());
        assert!(parse_reply(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n{}").is_err());
    }
}
