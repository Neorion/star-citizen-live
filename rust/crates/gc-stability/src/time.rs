//! The log's own timestamps (`2026-10-01T18:00:00.000Z`, UTC).

/// Milliseconds since 1970 for `YYYY-MM-DDTHH:MM:SS[.fff]Z`.
pub(crate) fn ms(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let frac = match ts.get(19..) {
        Some(rest) if rest.starts_with('.') => {
            let digits: String = rest[1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .take(3)
                .collect();
            let n = digits.parse::<i64>().unwrap_or(0);
            n * 10_i64.pow(3 - digits.len() as u32)
        }
        _ => 0,
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + s * 1000 + frac)
}

/// The UTC hour a timestamp falls in, `YYYY-MM-DDTHH` (the JS
/// `toISOString().slice(0, 13)` of the ship-usage branch).
pub(crate) fn hour_bucket(ts: &str) -> Option<&str> {
    ms(ts)?;
    ts.get(..13)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_log_timestamps() {
        assert_eq!(ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(ms("1970-01-02T00:00:01.5Z"), Some(86_401_500));
        assert_eq!(
            ms("2026-10-01T20:30:00.010Z").unwrap() - ms("2026-10-01T18:00:00.000Z").unwrap(),
            150 * 60_000 + 10
        );
        assert_eq!(ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        assert_eq!(ms("not a time"), None);
        assert_eq!(
            hour_bucket("2026-10-01T18:59:59.999Z"),
            Some("2026-10-01T18")
        );
        assert_eq!(hour_bucket("2026-13-01T18:00:00Z"), None);
    }
}
