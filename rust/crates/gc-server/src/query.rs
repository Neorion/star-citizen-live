//! Tiny query-string helpers (percent decoding, JS-style `parseInt`).

/// Parse `a=b&c=d` into decoded pairs.
pub fn parse(q: Option<&str>) -> Vec<(String, String)> {
    let Some(q) = q else { return Vec::new() };
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (decode(k), decode(v)),
            None => (decode(p), String::new()),
        })
        .collect()
}

pub fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// Percent-decode (`+` is a space). Invalid escapes are kept literally.
pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && hex(b[i + 1]).is_some() && hex(b[i + 2]).is_some() => {
                out.push(hex(b[i + 1]).unwrap() * 16 + hex(b[i + 2]).unwrap());
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

/// JavaScript `parseInt(s, 10)`: optional sign then leading digits.
pub fn parse_int(s: &str) -> Option<i64> {
    let t = s.trim_start();
    let (neg, rest) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let n = digits.parse::<i64>().unwrap_or(i64::MAX);
    Some(if neg { -n } else { n })
}

/// `Math.min(max, Math.max(min, parseInt(raw) || default))`.
pub fn clamp(raw: Option<&str>, default: u64, min: u64, max: u64) -> u64 {
    let n = raw.and_then(parse_int).filter(|n| *n != 0);
    match n {
        None => default,
        Some(n) if n < 0 => min,
        Some(n) => (n as u64).clamp(min, max),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_clamps() {
        let q = parse(Some("path=%2Fa%20b+c&limit=12abc&x"));
        assert_eq!(get(&q, "path"), Some("/a b c"));
        assert_eq!(get(&q, "x"), Some(""));
        assert_eq!(clamp(get(&q, "limit"), 250, 1, 1000), 12);
        assert_eq!(clamp(Some("0"), 250, 1, 1000), 250);
        assert_eq!(clamp(Some("zzz"), 250, 1, 1000), 250);
        assert_eq!(clamp(Some("-5"), 250, 1, 1000), 1);
        assert_eq!(clamp(Some("99999"), 250, 1, 1000), 1000);
    }
}
