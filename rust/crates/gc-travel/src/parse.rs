//! The three quantum-travel line shapes, read from the raw log line (gc-parse
//! is left as it is, so it keeps matching upstream). Verified in Neo's logs
//! from game versions 4.5 to 5.0 (read-only scan, 2026-12-18):
//!
//! ```text
//! <T> [Notice] <Player Selected Quantum Target - Local> [..] | NOT AUTH | <MODEL>_<id>[<id>]|CSCItemNavigation::OnPlayerSelectedQuantumTarget|Player has selected point <dest> as their destination, routing locally [..]
//! <T> [Notice] <Calculate Route> [..] | NOT AUTH | <MODEL>_<id>[<id>]|CSCItemNavigation::CalculateRoute|Projected Start Location is <origin> for route to destination <dest> [..]
//! <T> [Notice] <Quantum Drive Arrived - Arrived at Final Destination> [..] | NOT AUTH | <MODEL>_<id>[<id>]|CSCItemNavigation::OnQuantumDriveArrived|Quantum Drive has arrived at final destination [..]
//! ```
//!
//! No distance, spool or travel-time line exists in those logs.

/// One recognised line.
#[derive(Debug, Clone, PartialEq)]
pub enum QtLine {
    /// The player picked a quantum destination.
    Selected { ship: Ship, dest: String },
    /// The game worked out a route; names where the trip starts.
    Route {
        ship: Ship,
        origin: String,
        dest: String,
    },
    /// The quantum drive arrived at the final destination.
    Arrived { ship: Ship },
}

/// The ship a line names. `id` is the game's entity id: kept in memory to
/// pair lines, never saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ship {
    pub id: String,
    /// The model as the game names it, e.g. `DRAK_Ironclad`.
    pub model: String,
}

impl QtLine {
    pub fn ship(&self) -> &Ship {
        match self {
            QtLine::Selected { ship, .. }
            | QtLine::Route { ship, .. }
            | QtLine::Arrived { ship } => ship,
        }
    }
}

const SELECTED: &str = "CSCItemNavigation::OnPlayerSelectedQuantumTarget";
const ROUTE: &str = "CSCItemNavigation::CalculateRoute";
const ARRIVED: &str = "CSCItemNavigation::OnQuantumDriveArrived";

/// Read one raw line. `None` for anything else, so the cheap test comes
/// first: almost every line fails on `CSCItemNavigation::`.
pub fn read(raw: &str) -> Option<QtLine> {
    let at = raw.find("|CSCItemNavigation::")?;
    let ship = ship(&raw[..at])?;
    let rest = &raw[at + 1..];
    if let Some(msg) = rest.strip_prefix(SELECTED) {
        let msg = msg.strip_prefix('|')?;
        let d = msg.strip_prefix("Player has selected point ")?;
        let dest = d.split(" as their destination").next()?.trim();
        if dest.is_empty() || dest.len() == d.len() {
            return None;
        }
        return Some(QtLine::Selected {
            ship,
            dest: dest.to_string(),
        });
    }
    if let Some(msg) = rest.strip_prefix(ROUTE) {
        let msg = msg.strip_prefix('|')?;
        let s = msg.strip_prefix("Projected Start Location is ")?;
        let (origin, d) = s.split_once(" for route to destination ")?;
        let dest = d.split(" [").next()?.trim();
        let origin = origin.trim();
        if origin.is_empty() || dest.is_empty() {
            return None;
        }
        return Some(QtLine::Route {
            ship,
            origin: origin.to_string(),
            dest: dest.to_string(),
        });
    }
    if rest.starts_with(ARRIVED)
        && raw.contains("<Quantum Drive Arrived - Arrived at Final Destination>")
    {
        return Some(QtLine::Arrived { ship });
    }
    None
}

/// `... | NOT AUTH | ANVL_Lightning_F8C_123[123]` -> model and id.
fn ship(head: &str) -> Option<Ship> {
    let seg = head.rsplit('|').next()?.trim();
    let open = seg.rfind('[')?;
    let id = seg[open + 1..].strip_suffix(']')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let name = &seg[..open];
    let model = match name.rsplit_once('_') {
        Some((m, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => m,
        _ => name,
    };
    if model.is_empty() || model.contains(' ') {
        return None;
    }
    Some(Ship {
        id: id.to_string(),
        model: model.to_string(),
    })
}

/// The log time at the start of a raw line (`<YYYY-MM-DDTHH:MM:SS.sssZ>`),
/// in milliseconds since 1970, UTC, and the text as written.
pub fn time(raw: &str) -> Option<(i64, &str)> {
    let s = raw.strip_prefix('<')?;
    let end = s.find('>')?;
    let ts = &s[..end];
    Some((iso_ms(ts)?, ts))
}

fn num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DDTHH:MM:SS[.sss]Z` to milliseconds since 1970 (UTC).
pub fn iso_ms(s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    if date.len() != 10 {
        return None;
    }
    let mut d = date.split('-');
    let (y, mo, da) = (num(d.next()?)?, num(d.next()?)?, num(d.next()?)?);
    let (hms, frac) = match time.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (time, None),
    };
    if hms.len() != 8 {
        return None;
    }
    let mut t = hms.split(':');
    let (h, mi, se) = (num(t.next()?)?, num(t.next()?)?, num(t.next()?)?);
    let ms = match frac {
        Some(f) if (1..=3).contains(&f.len()) => num(f)? * 10i64.pow(3 - f.len() as u32),
        Some(_) => return None,
        None => 0,
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&da) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + se * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up lines in the verified shapes: placeholder ship ids.
    const SEL: &str = "<2030-01-02T03:04:05.000Z> [Notice] <Player Selected Quantum Target - Local> [ItemNavigation][CL][1] | NOT AUTH | DRAK_Ironclad_1111[1111]|CSCItemNavigation::OnPlayerSelectedQuantumTarget|Player has selected point rs_ext_pyro3_leo as their destination, routing locally [Team_X][QuantumTravel]";
    const ROUTE_L: &str = "<2030-01-02T03:04:05.000Z> [Notice] <Calculate Route> [ItemNavigation][CL][1] | NOT AUTH | DRAK_Ironclad_1111[1111]|CSCItemNavigation::CalculateRoute|Projected Start Location is Checkmate for route to destination rs_ext_pyro3_leo [Team_X][QuantumTravel]";
    const ARR: &str = "<2030-01-02T03:06:05.500Z> [Notice] <Quantum Drive Arrived - Arrived at Final Destination> [ItemNavigation][CL][1] | NOT AUTH | DRAK_Ironclad_1111[1111]|CSCItemNavigation::OnQuantumDriveArrived|Quantum Drive has arrived at final destination [Team_X][QuantumTravel]";

    fn ironclad() -> Ship {
        Ship {
            id: "1111".into(),
            model: "DRAK_Ironclad".into(),
        }
    }

    #[test]
    fn reads_the_three_shapes() {
        assert_eq!(
            read(SEL),
            Some(QtLine::Selected {
                ship: ironclad(),
                dest: "rs_ext_pyro3_leo".into()
            })
        );
        assert_eq!(
            read(ROUTE_L),
            Some(QtLine::Route {
                ship: ironclad(),
                origin: "Checkmate".into(),
                dest: "rs_ext_pyro3_leo".into()
            })
        );
        assert_eq!(read(ARR), Some(QtLine::Arrived { ship: ironclad() }));
    }

    #[test]
    fn origin_with_spaces_and_model_with_underscores() {
        let l = "<2030-01-02T03:04:05.000Z> [Notice] <Calculate Route> [ItemNavigation][CL][1] | NOT AUTH | ANVL_Lightning_F8C_Exec_2222[2222]|CSCItemNavigation::CalculateRoute|Projected Start Location is Seraphim Station for route to destination LOC_RR_S2_L4 [Team_X][QuantumTravel]";
        let Some(QtLine::Route { ship, origin, dest }) = read(l) else {
            panic!("not read");
        };
        assert_eq!(ship.model, "ANVL_Lightning_F8C_Exec");
        assert_eq!(origin, "Seraphim Station");
        assert_eq!(dest, "LOC_RR_S2_L4");
    }

    #[test]
    fn ignores_other_lines() {
        let fuel = "<2030-01-02T03:04:05.000Z> [Notice] <Calculate Route> [ItemNavigation][CL][1] | NOT AUTH | DRAK_Ironclad_1111[1111]|CSCItemNavigation::CalculateRoute|Successfully calculated route to rs_ext_pyro3_leo fuel estimate 1.0 [Team_X][QuantumTravel]";
        assert_eq!(read(fuel), None);
        assert_eq!(
            read("<2030-01-02T03:04:05.000Z> [Notice] <Something> hello"),
            None
        );
        assert_eq!(read(""), None);
    }

    #[test]
    fn times() {
        assert_eq!(iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_ms("2000-03-01T00:00:01.5Z"), Some(951_868_801_500));
        let (a, _) = time(SEL).unwrap();
        let (b, _) = time(ARR).unwrap();
        assert_eq!(b - a, 120_500);
        assert_eq!(iso_ms("2030-13-01T00:00:00Z"), None);
    }
}
