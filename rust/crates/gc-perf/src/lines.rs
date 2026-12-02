//! Synthetic Game.log lines built from the golden fixture line shapes.
//!
//! The fixtures (`rust/golden/fixtures`) already hold placeholder names and
//! ids only. Each generated line takes a fixture line's body (the text after
//! its timestamp), puts a fresh timestamp in front, and swaps every id-like
//! digit run (6 digits or more) and every UUID for seeded random ones of the
//! same shape, so no two sessions repeat ids. Handles stay the fixtures'
//! placeholders (`TestPilot`, ...). Everything is deterministic by seed.

/// Fixture files, embedded at build time.
const FIXTURES: &[&str] = &[
    include_str!("../../../golden/fixtures/death-fatal-collision-pilot.log"),
    include_str!("../../../golden/fixtures/sample-audit.log"),
    include_str!("../../../golden/fixtures/sample-combat.log"),
    include_str!("../../../golden/fixtures/sample-missions.log"),
    include_str!("../../../golden/fixtures/sample-quantum-crime.log"),
];

/// Line bodies that start a file; they are written by [`LineGen::header`]
/// only, never in the middle of a session.
const HEADER_MARKERS: &[&str] = &[
    "Log started on",
    "BackupNameAttachment",
    "Built on",
    "Running 64 bit",
    "Executable:",
    "Branch:",
];

/// Default share, per thousand body lines, drawn from the small `sample-*`
/// fixtures (mostly lines the parser turns into events: logins, kills,
/// deaths, missions); the rest come from the long death fixture, which is
/// mostly inventory and attachment noise, as real logs are. 10 per mille
/// gives about 1,000 player deaths per GiB, likely more than a real archive
/// (inferred, no real archive was measured), so the harness errs on the
/// heavy side.
pub const DEFAULT_EVENT_PERMILLE: u64 = 10;

/// splitmix64: small, fast, deterministic.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in `0..n` (n > 0).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }
}

/// One piece of a line body: fixed text, or a slot filled per line.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    /// A run of this many decimal digits (first digit non-zero).
    Digits(usize),
    /// A lowercase 8-4-4-4-12 UUID.
    Uuid,
}

#[derive(Debug, Clone)]
struct Template {
    parts: Vec<Part>,
}

fn is_uuid_at(b: &[u8], i: usize) -> bool {
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    let mut j = i;
    for (g, len) in GROUPS.iter().enumerate() {
        for _ in 0..*len {
            if j >= b.len() || !b[j].is_ascii_hexdigit() {
                return false;
            }
            j += 1;
        }
        if g < 4 {
            if j >= b.len() || b[j] != b'-' {
                return false;
            }
            j += 1;
        }
    }
    // Not part of a longer hex word.
    !(j < b.len() && b[j].is_ascii_alphanumeric()) && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
}

impl Template {
    fn parse(body: &str) -> Template {
        let b = body.as_bytes();
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut i = 0;
        while i < b.len() {
            if is_uuid_at(b, i) {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(Part::Uuid);
                i += 36;
                continue;
            }
            if b[i].is_ascii_digit() {
                let start = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                let run = &body[start..i];
                if run.len() >= 6 {
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    parts.push(Part::Digits(run.len()));
                } else {
                    text.push_str(run);
                }
                continue;
            }
            // Copy one UTF-8 character.
            let ch = body[i..].chars().next().unwrap_or('?');
            text.push(ch);
            i += ch.len_utf8();
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Template { parts }
    }

    fn render(&self, rng: &mut Rng, out: &mut String) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for p in &self.parts {
            match p {
                Part::Text(t) => out.push_str(t),
                Part::Digits(n) => {
                    out.push(char::from(b'1' + rng.below(9) as u8));
                    for _ in 1..*n {
                        out.push(char::from(b'0' + rng.below(10) as u8));
                    }
                }
                Part::Uuid => {
                    for (g, len) in [8, 4, 4, 4, 12].iter().enumerate() {
                        if g > 0 {
                            out.push('-');
                        }
                        let mut v = rng.next_u64();
                        for _ in 0..*len {
                            out.push(char::from(HEX[(v & 15) as usize]));
                            v >>= 4;
                        }
                    }
                }
            }
        }
    }
}

/// The body of a fixture line: the text after `<timestamp> `, or `None` for
/// blank lines and header lines.
fn body_of(line: &str) -> Option<&str> {
    let line = line.trim_end_matches('\r');
    let rest = line.strip_prefix('<')?;
    let end = rest.find('>')?;
    let body = rest[end + 1..].trim_start();
    if body.is_empty() || HEADER_MARKERS.iter().any(|m| body.starts_with(m)) {
        return None;
    }
    Some(body)
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

/// Broken-down UTC time of `ms` since the epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utc {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
    pub ms: u32,
    /// 0 = Thursday (1970-01-01).
    weekday: usize,
}

impl Utc {
    pub fn from_ms(ms: i64) -> Utc {
        let days = ms.div_euclid(86_400_000);
        let rem = ms.rem_euclid(86_400_000);
        let (year, month, day) = civil_from_days(days);
        Utc {
            year,
            month,
            day,
            hour: (rem / 3_600_000) as u32,
            min: (rem / 60_000 % 60) as u32,
            sec: (rem / 1000 % 60) as u32,
            ms: (rem % 1000) as u32,
            weekday: days.rem_euclid(7) as usize,
        }
    }
    /// `2026-06-17T07:00:00.000Z`
    pub fn iso(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            self.year, self.month, self.day, self.hour, self.min, self.sec, self.ms
        )
    }
    fn month_name(&self) -> &'static str {
        MONTHS[(self.month as usize).saturating_sub(1) % 12]
    }
    /// `Tue Jun 17 06:59:00 2026` (the game's `Log started on` format).
    pub fn ctime(&self) -> String {
        format!(
            "{} {} {:02} {:02}:{:02}:{:02} {}",
            WEEKDAYS[self.weekday],
            self.month_name(),
            self.day,
            self.hour,
            self.min,
            self.sec,
            self.year
        )
    }
    /// `27 Sep 26 (16 21 45)` (the backup file name's date part).
    pub fn backup_stamp(&self) -> String {
        format!(
            "{:02} {} {:02} ({:02} {:02} {:02})",
            self.day,
            self.month_name(),
            self.year.rem_euclid(100),
            self.hour,
            self.min,
            self.sec
        )
    }
}

/// Produces game-like lines with increasing timestamps.
#[derive(Debug, Clone)]
pub struct LineGen {
    rng: Rng,
    events: Vec<Template>,
    noise: Vec<Template>,
    /// Timestamp of the next line, ms since the epoch.
    pub now_ms: i64,
    /// Build number written in headers.
    build: u64,
    event_permille: u64,
}

impl LineGen {
    /// A generator with [`DEFAULT_EVENT_PERMILLE`].
    pub fn new(seed: u64, start_ms: i64) -> LineGen {
        Self::with_events(seed, start_ms, DEFAULT_EVENT_PERMILLE)
    }

    /// `event_permille` body lines in a thousand come from the event
    /// fixtures (clamped to 0..=1000).
    pub fn with_events(seed: u64, start_ms: i64, event_permille: u64) -> LineGen {
        let mut events = Vec::new();
        let mut noise = Vec::new();
        for (i, text) in FIXTURES.iter().enumerate() {
            for line in text.lines() {
                if let Some(b) = body_of(line) {
                    let t = Template::parse(b);
                    if i == 0 {
                        noise.push(t);
                    } else {
                        events.push(t);
                    }
                }
            }
        }
        let mut rng = Rng::new(seed);
        let build = 10_000_000 + rng.below(2_000_000);
        LineGen {
            rng,
            events,
            noise,
            now_ms: start_ms,
            build,
            event_permille: event_permille.min(1000),
        }
    }

    pub fn rng(&mut self) -> &mut Rng {
        &mut self.rng
    }

    /// Number of distinct line shapes available.
    pub fn shapes(&self) -> usize {
        self.events.len() + self.noise.len()
    }

    /// The lines a new log file starts with (the game's header block). The
    /// `Log started on` line is unique per call (its time), which is what
    /// gc-core uses to recognise a rotated log.
    pub fn header(&mut self, out: &mut String) {
        let t = Utc::from_ms(self.now_ms);
        let ts = t.iso();
        let build_day = Utc::from_ms(self.now_ms - 12 * 86_400_000);
        out.push_str(&format!(
            "<{ts}> BackupNameAttachment=\" Build({}) {}\"  -- used by backup system\n",
            self.build,
            build_day.backup_stamp()
        ));
        out.push_str(&format!("<{ts}> Log started on {}\n", t.ctime()));
        out.push_str(&format!(
            "<{ts}> Built on {} {:02} {} {:02}:{:02}:{:02}\n",
            build_day.month_name(),
            build_day.day,
            build_day.year,
            build_day.hour,
            build_day.min,
            build_day.sec
        ));
        out.push_str(&format!("<{ts}> Running 64 bit version\n"));
        out.push_str(&format!("<{ts}> Branch: sc-alpha-4.0.0-synthetic\n"));
        self.now_ms += 1000;
    }

    /// Append one body line (with its newline) to `out`; time moves on by
    /// up to 1.5 s.
    pub fn line(&mut self, out: &mut String) {
        let ts = Utc::from_ms(self.now_ms).iso();
        out.push('<');
        out.push_str(&ts);
        out.push_str("> ");
        let pick_event = self.rng.below(1000) < self.event_permille;
        let pool = if pick_event || self.noise.is_empty() {
            &self.events
        } else {
            &self.noise
        };
        let idx = self.rng.below(pool.len() as u64) as usize;
        pool[idx].render(&mut self.rng, out);
        out.push('\n');
        self.now_ms += self.rng.below(1500) as i64;
    }

    /// The build number in this generator's headers.
    pub fn build(&self) -> u64 {
        self.build
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_match_known_values() {
        // 2026-06-17T07:00:00Z was a Wednesday.
        let t = Utc::from_ms(1_781_679_600_000);
        assert_eq!(t.iso(), "2026-06-17T07:00:00.000Z");
        assert_eq!(t.ctime(), "Wed Jun 17 07:00:00 2026");
        assert_eq!(t.backup_stamp(), "17 Jun 26 (07 00 00)");
        assert_eq!(Utc::from_ms(0).iso(), "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn templates_swap_ids_and_uuids_only() {
        let t = Template::parse(
            "MissionId: aaaa1111-d438-4996-9755-1c3fc9532e85 Player[TestPilot] PlayerId[900000000002] Request[26]",
        );
        let mut s = String::new();
        t.render(&mut Rng::new(7), &mut s);
        assert!(s.starts_with("MissionId: "));
        assert!(s.contains("Player[TestPilot] PlayerId["));
        assert!(s.ends_with("] Request[26]"));
        assert!(!s.contains("aaaa1111"));
        assert!(!s.contains("900000000002"));
        let id: String = s
            .split("PlayerId[")
            .nth(1)
            .unwrap()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        assert_eq!(id.len(), 12);
    }

    #[test]
    fn same_seed_same_lines() {
        let mut a = LineGen::new(42, 1_781_679_600_000);
        let mut b = LineGen::new(42, 1_781_679_600_000);
        let (mut sa, mut sb) = (String::new(), String::new());
        a.header(&mut sa);
        b.header(&mut sb);
        for _ in 0..500 {
            a.line(&mut sa);
            b.line(&mut sb);
        }
        assert_eq!(sa, sb);
        let mut c = LineGen::new(43, 1_781_679_600_000);
        let mut sc = String::new();
        c.header(&mut sc);
        for _ in 0..500 {
            c.line(&mut sc);
        }
        assert_ne!(sa, sc);
        assert!(a.shapes() > 100);
    }
}
