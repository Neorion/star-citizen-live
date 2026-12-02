//! Small ports of JavaScript semantics the JS store relies on: truthiness,
//! `String(v)`, `Number(v)`, and `Date.parse` + local-time getters for heat.

use serde_json::Value;

/// JS truthiness of a JSON value (`undefined` is `None`).
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

/// JS `String(v)`.
pub(crate) fn js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_number_string(n),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(join_part_value).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

fn join_part_value(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        other => js_string(other),
    }
}

fn js_number_string(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    let f = n.as_f64().unwrap_or(f64::NAN);
    if f.fract() == 0.0 && f.abs() < 1e21 {
        format!("{f:.0}")
    } else {
        format!("{f}")
    }
}

/// `v || ''` followed by string conversion, as used in the id inputs.
pub(crate) fn or_empty(v: Option<&Value>) -> String {
    truthy_string(v).unwrap_or_default()
}

/// `v` as a string when truthy, else `None` (`v || null`).
pub(crate) fn truthy_string(v: Option<&Value>) -> Option<String> {
    if truthy(v) {
        v.map(js_string)
    } else {
        None
    }
}

/// One element of `[a, b].join('|')`: `null`/`undefined` become `''`.
pub(crate) fn join_part(v: Option<&Value>) -> String {
    v.map(join_part_value).unwrap_or_default()
}

/// JS `Number(v)` for a non-null value, `None` where JSON would write `null`
/// (NaN and infinities).
pub(crate) fn js_number(v: &Value) -> Option<f64> {
    let f = match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else if t
                .bytes()
                .any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E')
            {
                // JS rejects "inf"/"nan" spellings Rust would accept; hex and
                // "Infinity" end up as null in JSON either way.
                return None;
            } else {
                t.parse::<f64>().ok()?
            }
        }
        Value::Array(_) | Value::Object(_) => return None,
    };
    f.is_finite().then_some(f)
}

const MS_PER_DAY: i64 = 86_400_000;

/// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant).
/// Linear in `d`, so `Feb 31` rolls over like V8 does.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `(year, month 1-12, day 1-31)` for days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

struct Cursor<'a> {
    b: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn digits(&mut self, n: usize) -> Option<i64> {
        let s = self.b.get(self.i..self.i + n)?;
        if !s.iter().all(u8::is_ascii_digit) {
            return None;
        }
        self.i += n;
        Some(s.iter().fold(0, |a, d| a * 10 + i64::from(d - b'0')))
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn done(&self) -> bool {
        self.i == self.b.len()
    }
}

/// `Date.parse(ts)` for the ISO 8601 forms Star Citizen logs use, as epoch
/// milliseconds. Date-only forms are UTC and date-times without an offset are
/// local (ECMAScript rule), so local time needs `utc_offset_minutes`.
/// Other (legacy, implementation-defined) formats return `None`, like `NaN`.
pub(crate) fn parse_date(ts: &str, utc_offset_minutes: i32) -> Option<i64> {
    let mut c = Cursor {
        b: ts.as_bytes(),
        i: 0,
    };
    let y = c.digits(4)?;
    let (mut mo, mut d) = (1, 1);
    let mut date_only = true;
    if c.eat(b'-') {
        mo = c.digits(2)?;
        if c.eat(b'-') {
            d = c.digits(2)?;
        }
    }
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let (mut h, mut mi, mut s, mut ms) = (0, 0, 0, 0);
    let mut offset: Option<i64> = None;
    if c.eat(b'T') || c.eat(b' ') {
        date_only = false;
        h = c.digits(2)?;
        if !c.eat(b':') {
            return None;
        }
        mi = c.digits(2)?;
        if c.eat(b':') {
            s = c.digits(2)?;
            if c.eat(b'.') {
                let start = c.i;
                while c.b.get(c.i).is_some_and(u8::is_ascii_digit) {
                    c.i += 1;
                }
                let frac = &c.b[start..c.i];
                if frac.is_empty() {
                    return None;
                }
                ms = frac
                    .iter()
                    .chain(b"000".iter())
                    .take(3)
                    .fold(0, |a, d| a * 10 + i64::from(d - b'0'));
            }
        }
        if c.eat(b'Z') {
            offset = Some(0);
        } else if c.b.get(c.i) == Some(&b'+') || c.b.get(c.i) == Some(&b'-') {
            let sign = if c.b[c.i] == b'-' { -1 } else { 1 };
            c.i += 1;
            let oh = c.digits(2)?;
            c.eat(b':');
            let om = c.digits(2)?;
            if oh > 23 || om > 59 {
                return None;
            }
            offset = Some(sign * (oh * 60 + om));
        }
        let valid_24 = h == 24 && mi == 0 && s == 0 && ms == 0;
        if (h > 23 && !valid_24) || mi > 59 || s > 59 {
            return None;
        }
    } else if c.eat(b'Z') {
        offset = Some(0);
    }
    if !c.done() {
        return None;
    }
    let naive =
        days_from_civil(y, mo, d) * MS_PER_DAY + h * 3_600_000 + mi * 60_000 + s * 1000 + ms;
    let off = match offset {
        Some(o) => o,
        None if date_only => 0,
        None => i64::from(utc_offset_minutes),
    };
    Some(naive - off * 60_000)
}

/// The heat bucket `YYYY-MM|dow|hour` (Monday = 0) of a log timestamp, as the
/// JS computes it with local-time getters, local meaning `utc_offset_minutes`.
pub(crate) fn heat_bucket(ts: &str, utc_offset_minutes: i32) -> Option<(String, i64, i64)> {
    let utc = parse_date(ts, utc_offset_minutes)?;
    let local = utc + i64::from(utc_offset_minutes) * 60_000;
    let days = local.div_euclid(MS_PER_DAY);
    let hour = local.rem_euclid(MS_PER_DAY) / 3_600_000;
    let (y, m, _) = civil_from_days(days);
    let js_day = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday; Sunday = 0
    Some((format!("{y}-{m:02}"), (js_day + 6) % 7, hour))
}

/// `new Date().toISOString()`.
pub(crate) fn iso_now() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn heat_bucket_matches_js_getters() {
        // 2026-06-17 is a Wednesday -> dow 2.
        assert_eq!(
            heat_bucket("2026-06-17T07:30:40.457Z", 0),
            Some(("2026-06".into(), 2, 7))
        );
        // Alaska summer time (UTC-8) moves it to the previous evening.
        assert_eq!(
            heat_bucket("2026-06-17T07:30:40.457Z", -480),
            Some(("2026-06".into(), 1, 23))
        );
        // No offset: already local.
        assert_eq!(
            heat_bucket("2026-06-01T00:10:00", -480),
            Some(("2026-06".into(), 0, 0))
        );
        assert_eq!(heat_bucket("2026-01-04T23:00:00Z", 0).unwrap().1, 6);
        assert_eq!(heat_bucket("not a date", 0), None);
        assert_eq!(heat_bucket("2026-13-01T00:00:00Z", 0), None);
    }

    #[test]
    fn date_parse_epoch_values() {
        assert_eq!(parse_date("1970-01-01T00:00:00.000Z", 0), Some(0));
        assert_eq!(
            parse_date("2026-06-09T06:23:07.643Z", 0),
            Some(1_780_986_187_643)
        );
        assert_eq!(
            parse_date("2026-06-09T06:23:07.643+01:00", 0),
            Some(1_780_982_587_643)
        );
        assert_eq!(
            parse_date("2026-06-09", 300),
            parse_date("2026-06-09T00:00Z", 0)
        );
    }

    #[test]
    fn js_conversions() {
        assert_eq!(or_empty(Some(&json!(1))), "1");
        assert_eq!(or_empty(Some(&json!(-1))), "-1");
        assert_eq!(or_empty(Some(&json!(0))), "");
        assert_eq!(or_empty(Some(&json!("0"))), "0");
        assert_eq!(or_empty(None), "");
        assert_eq!(join_part(Some(&json!(0))), "0");
        assert_eq!(js_number(&json!("23")), Some(23.0));
        assert_eq!(js_number(&json!("abc")), None);
        assert_eq!(js_number(&json!("")), Some(0.0));
        assert!(iso_now().ends_with('Z'));
    }
}
