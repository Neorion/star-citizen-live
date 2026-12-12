use super::cities::{by_id, CITIES};
use super::*;
use jiff::civil::date;

fn ak() -> TimeZone {
    zone("America/Anchorage")
}

fn region(id: &str) -> usize {
    REGIONS.iter().position(|r| r.id == id).unwrap()
}

#[test]
fn offsets_match_the_alaska_page_in_summer_and_winter() {
    let summer = date(2026, 7, 1);
    let winter = date(2026, 1, 14);
    let want = [
        ("us-west", "+1h", "+1h"),
        ("us-east", "+4h", "+4h"),
        ("eu", "+10h", "+10h"),
        ("apac", "+16h", "+17h"),
        ("aus", "+18h", "+20h"),
    ];
    for (id, s, w) in want {
        let r = &REGIONS[region(id)];
        assert_eq!(offset_text(&ak(), r, summer), s, "{id} summer");
        assert_eq!(offset_text(&ak(), r, winter), w, "{id} winter");
    }
    assert_eq!(
        offset_text(&zone("Europe/Berlin"), &REGIONS[region("eu")], summer),
        "same time"
    );
    assert_eq!(
        offset_text(&zone("Asia/Kolkata"), &REGIONS[region("eu")], summer),
        "-3h 30m"
    );
}

#[test]
fn grid_follows_each_regions_local_hour_and_day() {
    // Wednesday 1 July 2026, 5 PM in Anchorage is 3 AM Thursday in Frankfurt.
    let rows = grid(&ak(), date(2026, 7, 1));
    assert_eq!(rows.len(), 24);
    let eu = rows[17].cells[region("eu")];
    assert_eq!((eu.hour, eu.level, eu.weekend), (3, 0, false));
    // Friday 3 July, 5 PM Anchorage is 11 AM Saturday in Sydney: weekend curve.
    let rows = grid(&ak(), date(2026, 7, 3));
    let aus = rows[17].cells[region("aus")];
    assert_eq!((aus.hour, aus.weekend), (11, true));
    assert_eq!(aus.level, WEEKEND[11]);
}

#[test]
fn a_daylight_saving_change_day_still_has_24_rows() {
    for (tz, d) in [
        ("America/New_York", date(2026, 3, 8)),
        ("America/New_York", date(2026, 11, 1)),
        ("Europe/London", date(2026, 3, 29)),
        ("Australia/Sydney", date(2026, 10, 4)),
    ] {
        let rows = grid(&zone(tz), d);
        assert_eq!(rows.len(), 24, "{tz} {d}");
        assert!(rows.iter().enumerate().all(|(i, r)| r.hour == i as i8));
    }
}

#[test]
fn eu_is_quiet_on_an_alaska_summer_evening() {
    // Neo's page: "Alaska 5:00-10:00 PM -> play EU ... quiet until about 1 AM".
    let rows = grid(&ak(), date(2026, 7, 1));
    let w = windows(&rows, region("eu"), |l| l <= QUIET_MAX);
    assert_eq!(w.len(), 1);
    assert_eq!((w[0].start, w[0].len, w[0].region_start), (16, 10, 2));
    assert_eq!(range_label(w[0].start, w[0].len), "4 PM \u{2013} 2 AM");
}

fn rows_with(levels: [u8; 24]) -> Vec<Row> {
    (0..24)
        .map(|h| Row {
            hour: h as i8,
            cells: [Cell {
                level: levels[h],
                hour: h as i8,
                weekend: false,
            }; 5],
        })
        .collect()
}

#[test]
fn windows_join_across_midnight() {
    let mut l = [3u8; 24];
    for h in [22, 23, 0, 1] {
        l[h] = 0;
    }
    l[10] = 1;
    let w = windows(&rows_with(l), 0, |x| x <= QUIET_MAX);
    let mut got: Vec<(i8, u8)> = w.iter().map(|w| (w.start, w.len)).collect();
    got.sort();
    assert_eq!(got, vec![(10, 1), (22, 4)]);
    assert_eq!(windows(&rows_with([0; 24]), 0, |x| x == 0)[0].len, 24);
    assert!(windows(&rows_with([4; 24]), 0, |x| x == 0).is_empty());
    assert_eq!(range_label(0, 24), "all day");
}

#[test]
fn quiet_picks_put_the_lowest_ping_first() {
    let rows = grid(&ak(), date(2026, 7, 1));
    let pings = [Some(50), Some(110), Some(190), Some(200), Some(210)];
    let picks = quiet_picks(&rows, &pings);
    assert_eq!(picks.len(), 5);
    assert_eq!(picks[0].region, region("us-west"));
    assert!(picks.iter().all(|w| w.len >= 2));
    let peaks = peak_windows(&rows);
    assert_eq!(peaks.len(), 5);
    // EU peak (6 PM to 11 PM Frankfurt) is 8 AM to 1 PM in Anchorage.
    let eu = peaks.iter().find(|w| w.region == region("eu")).unwrap();
    assert_eq!((eu.start, eu.len), (8, 5));
}

#[test]
fn ping_guess_grows_with_distance() {
    let seattle = by_id("seattle").unwrap();
    let (west, west_hi) = ping_guess(seattle, &REGIONS[region("us-west")]);
    let (eu, _) = ping_guess(seattle, &REGIONS[region("eu")]);
    assert!(west < 60 && west_hi >= west, "{west} {west_hi}");
    assert!(eu > 120 && eu < 220, "{eu}");
}

#[test]
fn cities_are_valid_unique_and_sorted() {
    let mut ids: Vec<&str> = CITIES.iter().map(|c| c.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), CITIES.len());
    for c in CITIES {
        assert!(zone_exists(c.tz), "{} {}", c.id, c.tz);
        assert!((-90.0..=90.0).contains(&c.lat) && (-180.0..=180.0).contains(&c.lon));
    }
    // Ids are plain ASCII, so they sort the way the accented names read.
    let in_order: Vec<&str> = CITIES.iter().map(|c| c.id).collect();
    assert_eq!(in_order, ids);
    for r in REGIONS {
        assert!(zone_exists(r.tz), "{}", r.tz);
    }
}

#[test]
fn zone_list_and_labels() {
    let all = all_zone_names();
    assert!(all.len() > 300);
    assert!(all.iter().any(|z| z == "Europe/Berlin"));
    assert!(zone_exists(&system_zone_name()));
    assert_eq!(hour_label(0), "12 AM");
    assert_eq!(hour_label(12), "12 PM");
    assert_eq!(hour_label(23), "11 PM");
    assert_eq!(hour_label(24), "12 AM");
    assert_eq!(days_from(date(2026, 12, 31), 3)[2], date(2027, 1, 2));
}
