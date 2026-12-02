//! ISO-8601 helpers matching JS `Date.parse` / `toISOString` for the
//! `YYYY-MM-DDTHH:MM:SS(.sss)Z` shape Game.log uses.

use std::time::{SystemTime, UNIX_EPOCH};

const MS_PER_DAY: i64 = 86_400_000;

fn num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `Date.parse(s)` for `YYYY-MM-DDTHH:MM:SS[.sss]Z`; `None` where JS
/// would give `NaN` (other shapes are not accepted).
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-');
    let (y, mo, da) = (num(d.next()?)?, num(d.next()?)?, num(d.next()?)?);
    if d.next().is_some() || date.len() != 10 {
        return None;
    }
    let (hms, frac) = match time.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (time, None),
    };
    let mut t = hms.split(':');
    let (h, mi, se) = (num(t.next()?)?, num(t.next()?)?, num(t.next()?)?);
    if t.next().is_some() || hms.len() != 8 {
        return None;
    }
    let ms = match frac {
        Some(f) if (1..=3).contains(&f.len()) => num(f)? * 10i64.pow(3 - f.len() as u32),
        Some(_) => return None,
        None => 0,
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&da) || h > 24 || mi > 59 || se > 59 {
        return None;
    }
    let days = days_from_civil(y, mo as u32, da as u32);
    Some(days * MS_PER_DAY + h * 3_600_000 + mi * 60_000 + se * 1000 + ms)
}

/// `new Date(ms).toISOString()`.
pub fn iso_from_ms(ms: i64) -> String {
    let days = ms.div_euclid(MS_PER_DAY);
    let rem = ms.rem_euclid(MS_PER_DAY);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

/// `new Date().toISOString()`.
pub fn now_iso() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    iso_from_ms(ms)
}

/// `2026-09-28 10:52:47` in local time from a stored UTC stamp, shifted
/// by `offset_minutes` (east positive, as gc-core's
/// `local_utc_offset_minutes`). `-` when missing; a stamp that does not
/// parse is shown as stored.
pub fn local_text(ts: Option<&str>, offset_minutes: i32) -> String {
    match ts {
        Some(t) => match parse_iso_ms(t) {
            Some(ms) => {
                let iso = iso_from_ms(ms + i64::from(offset_minutes) * 60_000);
                iso[..19].replace('T', " ")
            }
            None if t.is_empty() => "-".into(),
            None => t.to_string(),
        },
        None => "-".into(),
    }
}

/// `10:52:47.679` in local time (the timeline's clock column).
pub fn local_clock(ts: &str, offset_minutes: i32) -> String {
    match parse_iso_ms(ts) {
        Some(ms) => iso_from_ms(ms + i64::from(offset_minutes) * 60_000)[11..23].to_string(),
        None => ts.get(11..23).unwrap_or(ts).to_string(),
    }
}

/// `20261202-153000` for file names.
pub fn file_stamp() -> String {
    let iso = now_iso();
    let digits: String = iso.chars().filter(|c| c.is_ascii_digit()).collect();
    format!("{}-{}", &digits[..8], &digits[8..14])
}

/// Howard Hinnant's days-from-civil.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's days-to-civil.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// JS `Math.round` (halves round toward +infinity).
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_log_timestamps() {
        let s = "2026-09-28T00:52:17.679Z";
        let ms = parse_iso_ms(s).unwrap();
        assert_eq!(ms, 1_790_556_737_679);
        assert_eq!(iso_from_ms(ms), s);
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("2026-09-28 00:52:17.679Z"), None);
        assert_eq!(parse_iso_ms("garbage"), None);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(2.5), 3.0);
    }

    #[test]
    fn local_text_shifts_by_the_offset() {
        let s = Some("2026-09-28T23:52:17.679Z");
        assert_eq!(local_text(s, 0), "2026-09-28 23:52:17");
        assert_eq!(local_text(s, 120), "2026-09-29 01:52:17", "east, next day");
        assert_eq!(local_text(s, -540), "2026-09-28 14:52:17", "Alaska");
        assert_eq!(local_text(s, 330), "2026-09-29 05:22:17", "half hour");
        assert_eq!(local_text(None, 60), "-");
        assert_eq!(local_text(Some(""), 60), "-");
        assert_eq!(local_text(Some("not a time"), 60), "not a time");
        assert_eq!(
            local_clock("2026-09-28T23:52:17.679Z", -540),
            "14:52:17.679"
        );
        assert_eq!(local_clock("odd", -540), "odd");
    }
}
