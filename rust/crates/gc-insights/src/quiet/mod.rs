//! Quiet servers: when each game region is likely asleep or busy, shown in
//! the player's own clock. A port of Neo's own quiet-server page: the
//! same typical daily busy curve in each region's local time, but for any
//! city or time zone and on real dates, so daylight saving is right for
//! the player and for every region.
//!
//! Everything here is an estimate for orientation, not live data: no game
//! or server population is read. Region data-centre places, the busy
//! curves and the populations come from that page (inferred, not
//! checked against CIG). The ping guess is a rough number from distance.

pub mod cities;

use cities::City;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::Timestamp;

/// How many players a region usually has (Neo's page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Population {
    Low,
    Medium,
    High,
    VeryHigh,
    Highest,
}

impl Population {
    pub fn label(self) -> &'static str {
        match self {
            Population::Low => "Low",
            Population::Medium => "Medium",
            Population::High => "High",
            Population::VeryHigh => "Very high",
            Population::Highest => "Highest",
        }
    }
}

/// A game server region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub id: &'static str,
    pub name: &'static str,
    pub datacenter: &'static str,
    /// IANA zone whose clock sets the region's busy curve.
    pub tz: &'static str,
    pub population: Population,
    pub lat: f64,
    pub lon: f64,
}

/// The five regions, west to east as on Neo's page.
pub const REGIONS: [Region; 5] = [
    Region {
        id: "us-west",
        name: "US West",
        datacenter: "Oregon / California",
        tz: "America/Los_Angeles",
        population: Population::High,
        lat: 45.6,
        lon: -121.2,
    },
    Region {
        id: "us-east",
        name: "US East",
        datacenter: "Virginia",
        tz: "America/New_York",
        population: Population::Highest,
        lat: 39.0,
        lon: -77.5,
    },
    Region {
        id: "eu",
        name: "EU",
        datacenter: "Frankfurt / Ireland",
        tz: "Europe/Berlin",
        population: Population::VeryHigh,
        lat: 50.1,
        lon: 8.7,
    },
    Region {
        id: "apac",
        name: "APAC",
        datacenter: "Singapore / Tokyo",
        tz: "Asia/Singapore",
        population: Population::Medium,
        lat: 1.35,
        lon: 103.8,
    },
    Region {
        id: "aus",
        name: "AUS",
        datacenter: "Sydney",
        tz: "Australia/Sydney",
        population: Population::Low,
        lat: -33.9,
        lon: 151.2,
    },
];

/// Busy level by the region's local hour on a weekday, 0 (asleep) to 4
/// (peak). Neo's page.
pub const WEEKDAY: [u8; 24] = [
    3, 2, 1, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 4, 4, 4, 4, 4, 3,
];
/// The same on Saturday and Sunday (the region's local day).
pub const WEEKEND: [u8; 24] = [
    4, 3, 2, 1, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4,
];

/// Names for levels 0 to 4.
pub const LEVELS: [&str; 5] = ["Dead (asleep)", "Quiet", "Moderate", "Busy", "Peak"];

/// Levels at or below this count as quiet.
pub const QUIET_MAX: u8 = 1;
/// The peak level.
pub const PEAK: u8 = 4;

/// One region at one of the player's hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// 0 (asleep) to 4 (peak).
    pub level: u8,
    /// The region's local hour.
    pub hour: i8,
    /// True when it is Saturday or Sunday in the region.
    pub weekend: bool,
}

/// One of the player's local hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// The player's local hour, 0 to 23.
    pub hour: i8,
    pub cells: [Cell; 5],
}

/// An IANA zone; UTC when the name is unknown.
pub fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or(TimeZone::UTC)
}

/// True when the bundled database knows this zone.
pub fn zone_exists(name: &str) -> bool {
    TimeZone::get(name).is_ok()
}

/// This computer's IANA zone, or `UTC` when the system does not say.
pub fn system_zone_name() -> String {
    TimeZone::system()
        .iana_name()
        .filter(|n| zone_exists(n))
        .unwrap_or("UTC")
        .to_string()
}

/// Every zone in the bundled database, sorted.
pub fn all_zone_names() -> Vec<String> {
    let mut v: Vec<String> = jiff::tz::db()
        .available()
        .map(|n| n.as_str().to_string())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Today's date in `tz`.
pub fn today(tz: &TimeZone) -> Date {
    Timestamp::now().to_zoned_datetime(tz.clone()).date()
}

/// The current hour in `tz`.
pub fn current_hour(tz: &TimeZone) -> i8 {
    Timestamp::now().to_zoned_datetime(tz.clone()).hour()
}

/// `from` and the next `n - 1` days.
pub fn days_from(from: Date, n: usize) -> Vec<Date> {
    let mut v = Vec::with_capacity(n);
    let mut d = from;
    for _ in 0..n {
        v.push(d);
        match d.tomorrow() {
            Ok(t) => d = t,
            Err(_) => break,
        }
    }
    v
}

fn is_weekend(w: Weekday) -> bool {
    matches!(w, Weekday::Saturday | Weekday::Sunday)
}

/// The busy map for the player's 24 hours of `date` in `user`. Each
/// region's level follows its own local hour and local day (weekday or
/// weekend), with daylight saving as it is on that date. An hour skipped
/// by a spring-forward change is shown at the hour after the gap.
pub fn grid(user: &TimeZone, date: Date) -> Vec<Row> {
    let zones: Vec<TimeZone> = REGIONS.iter().map(|r| zone(r.tz)).collect();
    let mut rows = Vec::with_capacity(24);
    for h in 0..24i8 {
        let Ok(at) = date.at(h, 0, 0, 0).to_zoned_datetime(user.clone()) else {
            continue;
        };
        let mut cells = [Cell {
            level: 0,
            hour: 0,
            weekend: false,
        }; 5];
        for (cell, tz) in cells.iter_mut().zip(&zones) {
            let there = at.with_time_zone(tz.clone());
            let weekend = is_weekend(there.weekday());
            let curve = if weekend { &WEEKEND } else { &WEEKDAY };
            let hour = there.hour();
            *cell = Cell {
                level: curve[hour.rem_euclid(24) as usize],
                hour,
                weekend,
            };
        }
        rows.push(Row { hour: h, cells });
    }
    rows
}

/// How far `region` is ahead of `user` at noon on `date` ("+10h",
/// "-3h", "+9h 30m", "same time").
pub fn offset_text(user: &TimeZone, region: &Region, date: Date) -> String {
    let Ok(noon) = date.at(12, 0, 0, 0).to_zoned_datetime(user.clone()) else {
        return "?".into();
    };
    let there = noon.with_time_zone(zone(region.tz));
    let minutes = (there.offset().seconds() - noon.offset().seconds()) / 60;
    if minutes == 0 {
        return "same time".into();
    }
    let sign = if minutes > 0 { '+' } else { '-' };
    let (h, m) = (minutes.abs() / 60, minutes.abs() % 60);
    if m == 0 {
        format!("{sign}{h}h")
    } else {
        format!("{sign}{h}h {m}m")
    }
}

/// Great-circle distance in km.
pub fn distance_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = (lat2 - lat1).to_radians();
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    6371.0 * 2.0 * a.sqrt().min(1.0).asin()
}

/// A rough round-trip ping guess in ms, low and high, from distance alone:
/// light in fibre covers about 100 km of distance per ms of round trip,
/// real routes run about half again as long, plus some fixed overhead.
/// Rounded to 10 ms. Real ping depends on the provider and route.
pub fn ping_guess(city: &City, region: &Region) -> (u32, u32) {
    let km = distance_km(city.lat, city.lon, region.lat, region.lon);
    let low = km / 100.0 * 1.5 + 15.0;
    let round = |v: f64| ((v / 10.0).round() * 10.0).max(10.0) as u32;
    (round(low), round(low * 1.3))
}

/// A run of the player's hours for one region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Index into [`REGIONS`].
    pub region: usize,
    /// The player's first hour.
    pub start: i8,
    /// Hours long (1 to 24).
    pub len: u8,
    /// The region's local hour at `start`.
    pub region_start: i8,
}

/// Runs of the player's hours where `keep(level)` holds for `region`,
/// treating the day as a circle (late evening joins early morning).
pub fn windows(rows: &[Row], region: usize, keep: impl Fn(u8) -> bool) -> Vec<Window> {
    let n = rows.len();
    let flags: Vec<bool> = rows.iter().map(|r| keep(r.cells[region].level)).collect();
    if n == 0 || !flags.iter().any(|f| *f) {
        return Vec::new();
    }
    let at = |start: usize, len: usize| Window {
        region,
        start: rows[start].hour,
        len: len as u8,
        region_start: rows[start].cells[region].hour,
    };
    let Some(gap) = flags.iter().position(|f| !*f) else {
        return vec![at(0, n)];
    };
    let mut out = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    // Start just after a quiet-breaking hour and walk the full circle back
    // to it, so a run over midnight is one run and the last run closes.
    for step in 1..=n {
        let i = (gap + step) % n;
        if flags[i] {
            match &mut run {
                Some((_, len)) => *len += 1,
                None => run = Some((i, 1)),
            }
        } else if let Some((s, len)) = run.take() {
            out.push(at(s, len));
        }
    }
    out
}

/// The best quiet window per region (the longest of at least two hours),
/// lowest ping first when pings are known, then longest first.
pub fn quiet_picks(rows: &[Row], pings: &[Option<u32>; 5]) -> Vec<Window> {
    let mut picks: Vec<Window> = (0..REGIONS.len())
        .filter_map(|r| {
            windows(rows, r, |l| l <= QUIET_MAX)
                .into_iter()
                .filter(|w| w.len >= 2)
                .max_by_key(|w| w.len)
        })
        .collect();
    picks.sort_by_key(|w| (pings[w.region].unwrap_or(0), std::cmp::Reverse(w.len)));
    picks
}

/// The longest peak window per region, in region order.
pub fn peak_windows(rows: &[Row]) -> Vec<Window> {
    (0..REGIONS.len())
        .filter_map(|r| {
            windows(rows, r, |l| l >= PEAK)
                .into_iter()
                .max_by_key(|w| w.len)
        })
        .collect()
}

/// `3 AM`, `12 PM`.
pub fn hour_label(h: i8) -> String {
    let h = h.rem_euclid(24);
    let ap = if h < 12 { "AM" } else { "PM" };
    let d = match h % 12 {
        0 => 12,
        d => d,
    };
    format!("{d} {ap}")
}

/// `5 PM – 10 PM` for a run starting at `start`, `len` hours long.
pub fn range_label(start: i8, len: u8) -> String {
    if len >= 24 {
        return "all day".into();
    }
    format!(
        "{} \u{2013} {}",
        hour_label(start),
        hour_label(start + len as i8)
    )
}

#[cfg(test)]
mod tests;
