//! Wall-clock helpers: JS `Date#toISOString` and this machine's UTC offset.

use std::time::{SystemTime, UNIX_EPOCH};

const MS_PER_DAY: i64 = 86_400_000;

/// Milliseconds since the epoch for a `SystemTime` (0 before the epoch).
pub fn ms_of(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// `new Date().toISOString()`.
pub fn iso_now() -> String {
    iso_from_ms(ms_of(SystemTime::now()))
}

/// `new Date(ms).toISOString()` (milliseconds truncated like JS).
pub fn iso_from_ms(ms: f64) -> String {
    let ms = ms.floor() as i64;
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

/// This machine's current offset from UTC in minutes (east positive), the
/// offset JS local-time getters use. 0 when the OS cannot say.
#[cfg(unix)]
pub fn local_utc_offset_minutes() -> i32 {
    // SAFETY: `time` and `localtime_r` with valid pointers; `tm` is plain
    // data fully written by the call.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return 0;
        }
        (tm.tm_gmtoff / 60) as i32
    }
}

/// This machine's current offset from UTC in minutes (east positive), the
/// offset JS local-time getters use. 0 when the OS cannot say.
#[cfg(windows)]
pub fn local_utc_offset_minutes() -> i32 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    const TIME_ZONE_ID_INVALID: u32 = 0xFFFF_FFFF;
    // SAFETY: zeroed POD struct filled by the call.
    unsafe {
        let mut tz: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let r = GetTimeZoneInformation(&mut tz);
        if r == TIME_ZONE_ID_INVALID {
            return 0;
        }
        let mut bias = tz.Bias;
        if r == TIME_ZONE_ID_DAYLIGHT {
            bias += tz.DaylightBias;
        } else {
            bias += tz.StandardBias;
        }
        -bias
    }
}

#[cfg(not(any(unix, windows)))]
pub fn local_utc_offset_minutes() -> i32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_matches_js() {
        assert_eq!(iso_from_ms(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_from_ms(1_781_682_599_187.4), "2026-06-17T07:49:59.187Z");
    }

    #[test]
    fn offset_is_sane() {
        let o = local_utc_offset_minutes();
        assert!((-14 * 60..=14 * 60).contains(&o));
    }
}
