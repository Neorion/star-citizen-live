//! Just enough STUN (RFC 5389) to learn our server-reflexive address: one
//! Binding request out, the XOR-MAPPED-ADDRESS (or MAPPED-ADDRESS) back.
//! str0m does ICE connectivity checks itself; it does not gather candidates.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

const MAGIC: u32 = 0x2112_A442;
const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const ATTR_MAPPED: u16 = 0x0001;
const ATTR_XOR_MAPPED: u16 = 0x0020;

/// A 20-byte Binding request with the given transaction id.
pub fn binding_request(txid: [u8; 12]) -> Vec<u8> {
    let mut b = Vec::with_capacity(20);
    b.extend_from_slice(&BINDING_REQUEST.to_be_bytes());
    b.extend_from_slice(&0u16.to_be_bytes());
    b.extend_from_slice(&MAGIC.to_be_bytes());
    b.extend_from_slice(&txid);
    b
}

/// The mapped address in a Binding success response for `txid`, or `None`
/// when `buf` is anything else.
pub fn parse_binding_success(buf: &[u8], txid: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 20 || buf[0] & 0xc0 != 0 {
        return None;
    }
    let kind = u16::from_be_bytes([buf[0], buf[1]]);
    let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    if kind != BINDING_SUCCESS
        || buf[4..8] != MAGIC.to_be_bytes()
        || &buf[8..20] != txid
        || buf.len() < 20 + len
    {
        return None;
    }
    let mut at = 20;
    let end = 20 + len;
    let mut plain = None;
    while at + 4 <= end {
        let t = u16::from_be_bytes([buf[at], buf[at + 1]]);
        let l = u16::from_be_bytes([buf[at + 2], buf[at + 3]]) as usize;
        let v = buf.get(at + 4..at + 4 + l)?;
        match t {
            ATTR_XOR_MAPPED => return decode_addr(v, Some(&buf[4..20])),
            ATTR_MAPPED => plain = decode_addr(v, None),
            _ => {}
        }
        at += 4 + l.div_ceil(4) * 4;
    }
    plain
}

fn decode_addr(v: &[u8], xor: Option<&[u8]>) -> Option<SocketAddr> {
    if v.len() < 4 {
        return None;
    }
    let mask = |i: usize| xor.map_or(0, |k| k[i]);
    let port = u16::from_be_bytes([v[2] ^ mask(0), v[3] ^ mask(1)]);
    let ip = match v[1] {
        1 if v.len() >= 8 => {
            let o: [u8; 4] = std::array::from_fn(|i| v[4 + i] ^ mask(i));
            IpAddr::V4(Ipv4Addr::from(o))
        }
        2 if v.len() >= 20 => {
            let o: [u8; 16] = std::array::from_fn(|i| v[4 + i] ^ mask(i));
            IpAddr::V6(Ipv6Addr::from(o))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

/// `stun:host:port` (port defaults to 3478) to IPv4 addresses. Resolving
/// may block on DNS, so only the mesh thread calls this. `turn:` and
/// `stuns:` URLs are skipped (not supported).
pub fn resolve(url: &str) -> Vec<SocketAddr> {
    let Some(rest) = url.trim().strip_prefix("stun:") else {
        return Vec::new();
    };
    let rest = rest.split('?').next().unwrap_or_default();
    let target = if rest
        .rsplit_once(':')
        .is_some_and(|(_, p)| p.parse::<u16>().is_ok())
    {
        rest.to_string()
    } else {
        format!("{rest}:3478")
    };
    target
        .to_socket_addrs()
        .map(|it| it.filter(SocketAddr::is_ipv4).collect())
        .unwrap_or_default()
}

/// A Binding success response (used by tests' fake STUN server).
pub fn binding_success(txid: &[u8; 12], mapped: SocketAddr) -> Vec<u8> {
    let SocketAddr::V4(m) = mapped else {
        panic!("IPv4 only");
    };
    let magic = MAGIC.to_be_bytes();
    let mut v = vec![0, 1];
    v.extend_from_slice(&(m.port() ^ (MAGIC >> 16) as u16).to_be_bytes());
    let o = m.ip().octets();
    v.extend((0..4).map(|i| o[i] ^ magic[i]));
    let mut b = Vec::new();
    b.extend_from_slice(&BINDING_SUCCESS.to_be_bytes());
    b.extend_from_slice(&((4 + v.len()) as u16).to_be_bytes());
    b.extend_from_slice(&magic);
    b.extend_from_slice(txid);
    b.extend_from_slice(&ATTR_XOR_MAPPED.to_be_bytes());
    b.extend_from_slice(&(v.len() as u16).to_be_bytes());
    b.extend_from_slice(&v);
    b
}

/// Transaction id of a Binding request, for a fake server.
pub fn request_txid(buf: &[u8]) -> Option<[u8; 12]> {
    if buf.len() >= 20
        && u16::from_be_bytes([buf[0], buf[1]]) == BINDING_REQUEST
        && buf[4..8] == MAGIC.to_be_bytes()
    {
        buf[8..20].try_into().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trips_through_a_success_response() {
        let txid = *b"0123456789ab";
        let req = binding_request(txid);
        assert_eq!(req.len(), 20);
        assert_eq!(request_txid(&req), Some(txid));
        let mapped: SocketAddr = "203.0.113.7:40000".parse().unwrap();
        let resp = binding_success(&txid, mapped);
        assert_eq!(parse_binding_success(&resp, &txid), Some(mapped));
        assert_eq!(parse_binding_success(&resp, b"xxxxxxxxxxxx"), None);
        assert_eq!(parse_binding_success(&req, &txid), None);
    }

    #[test]
    fn known_vector_from_rfc5769() {
        // RFC 5769 2.2: IPv4 response, XOR-MAPPED-ADDRESS 192.0.2.1:32853
        // (other attributes skipped by the parser).
        let txid = [
            0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae,
        ];
        let mut b = vec![0x01, 0x01, 0x00, 0x0c, 0x21, 0x12, 0xa4, 0x42];
        b.extend_from_slice(&txid);
        b.extend_from_slice(&[
            0x00, 0x20, 0x00, 0x08, 0x00, 0x01, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43,
        ]);
        assert_eq!(
            parse_binding_success(&b, &txid),
            Some("192.0.2.1:32853".parse().unwrap())
        );
    }

    #[test]
    fn resolve_parses_urls_without_dns() {
        assert_eq!(
            resolve("stun:192.0.2.5:19302"),
            vec!["192.0.2.5:19302".parse().unwrap()]
        );
        assert_eq!(
            resolve("stun:192.0.2.5"),
            vec!["192.0.2.5:3478".parse().unwrap()]
        );
        assert!(resolve("turn:192.0.2.5:3478").is_empty());
    }
}
