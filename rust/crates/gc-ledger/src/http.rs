//! Pure pieces of the fork's ledger routes (`functions/ledgerHttp.js`).
//! The routes are mounted by gc-server (`features.rs`); the app connects
//! them to this crate's [`crate::LedgerHandle`] at start.
//!
//! JS routes (each also mounted without the `/services/star-citizen`
//! prefix): `GET /ledger`, `GET /ledger/summary`, `GET /ledger/stats`,
//! `GET /ledger/export.csv`, `POST /ledger/ingest`, `POST /ledger/action`.

use crate::ledger::Row;

pub const DEFAULT_LIMIT: i64 = 5000;
pub const MAX_LIMIT: i64 = 20000;
pub const MAX_ID_LEN: usize = 200;
pub const MAX_DISPLAY_LEN: usize = 120;

/// `intParam`: a query integer clamped into `[min, max]`, or `def` when it
/// does not parse (JS `parseInt` takes a leading integer).
pub fn int_param(raw: Option<&str>, def: i64, min: i64, max: i64) -> i64 {
    let Some(s) = raw else { return def };
    let t = s.trim_start();
    let neg = t.starts_with('-');
    let body = t.strip_prefix(['-', '+']).unwrap_or(t);
    let digits: String = body.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<i64>() {
        Ok(n) => (if neg { -n } else { n }).clamp(min, max),
        Err(_) if !digits.is_empty() => max, // overflow: JS keeps a huge number
        Err(_) => def,
    }
}

/// `GET /ledger` paging: rows are oldest first; `limit` and `offset` count
/// from the newest end.
pub fn page_newest<T>(rows: &[T], limit: i64, offset: i64) -> &[T] {
    let len = rows.len() as i64;
    let end = (len - offset.max(0)).max(0);
    let start = (end - limit.max(0)).max(0);
    &rows[start as usize..end as usize]
}

/// A correction from `POST /ledger/action`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Correction {
    Location { id: String, display: String },
    Item { id: String, display: String },
}

/// Check a `POST /ledger/action` body: trims `id`, strips control
/// characters from `display`, enforces the length caps. `Err` carries the
/// JS error text (all answered with 400).
pub fn parse_action(body: &serde_json::Value) -> Result<Correction, &'static str> {
    let id = body
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let display: String = body
        .get("display")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .filter(|c| !matches!(*c as u32, 0..=0x1f | 0x7f..=0x9f))
        .collect();
    let display = display.trim();
    if id.is_empty() || display.is_empty() {
        return Err("id and display required");
    }
    // JS `.length` counts UTF-16 units.
    if id.encode_utf16().count() > MAX_ID_LEN || display.encode_utf16().count() > MAX_DISPLAY_LEN {
        return Err("id or display too long");
    }
    let (id, display) = (id.to_string(), display.to_string());
    match body.get("action").and_then(|v| v.as_str()) {
        Some("learnLocation") => Ok(Correction::Location { id, display }),
        Some("learnItem") => Ok(Correction::Item { id, display }),
        _ => Err("unknown action"),
    }
}

/// `isCrossOrigin`: a browser request from another site. No `Origin` is
/// fine; loopback origins and an origin equal to `Host` are fine.
pub fn is_cross_origin(origin: Option<&str>, host: Option<&str>) -> bool {
    let Some(origin) = origin.filter(|o| !o.is_empty()) else {
        return false;
    };
    let Some((_, rest)) = origin.split_once("://") else {
        return true;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if authority.is_empty() {
        return true;
    }
    let hostname = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    if matches!(hostname.as_str(), "localhost" | "127.0.0.1" | "[::1]") {
        return false;
    }
    authority != host.unwrap_or("").to_ascii_lowercase()
}

/// Rows for `GET /ledger/export.csv`.
pub fn export_csv<'a>(rows: impl IntoIterator<Item = &'a Row>) -> String {
    crate::ledger::to_csv(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pages_the_newest_rows() {
        let ids: Vec<i32> = (1..=10).collect();
        assert_eq!(page_newest(&ids, DEFAULT_LIMIT, 0).len(), 10);
        assert_eq!(page_newest(&ids, 3, 0), [8, 9, 10]);
        assert_eq!(page_newest(&ids, 3, 3), [5, 6, 7]);
        assert_eq!(page_newest(&ids, 5, 8), [1, 2]);
        assert!(page_newest(&ids, 5, 50).is_empty());
        let bad = int_param(Some("abc"), DEFAULT_LIMIT, 1, MAX_LIMIT);
        assert_eq!(page_newest(&ids, bad, 0).len(), 10, "bad limit falls back");
        assert_eq!(int_param(Some("0"), DEFAULT_LIMIT, 1, MAX_LIMIT), 1);
        assert_eq!(
            int_param(Some("99999"), DEFAULT_LIMIT, 1, MAX_LIMIT),
            MAX_LIMIT
        );
        assert_eq!(int_param(Some("12px"), 0, 0, 100), 12);
    }

    #[test]
    fn action_checks_lengths_and_strips_control_characters() {
        let a = |action: &str, id: String, display: String| {
            parse_action(&json!({"action": action, "id": id, "display": display}))
        };
        assert_eq!(a("nope", "x".into(), "y".into()), Err("unknown action"));
        assert_eq!(
            a("learnItem", "".into(), "y".into()),
            Err("id and display required")
        );
        assert_eq!(
            a("learnItem", "x".repeat(201), "ok".into()),
            Err("id or display too long")
        );
        assert_eq!(
            a("learnItem", "x".into(), "y".repeat(121)),
            Err("id or display too long")
        );
        assert!(a("learnItem", "x".repeat(200), "y".repeat(120)).is_ok());
        assert_eq!(
            a(
                "learnItem",
                "item1".into(),
                "Nice\u{1}\u{7f} Name\u{85}".into()
            ),
            Ok(Correction::Item {
                id: "item1".into(),
                display: "Nice Name".into()
            })
        );
        assert_eq!(
            a("learnItem", "item2".into(), "\u{1}\u{2}".into()),
            Err("id and display required")
        );
        assert!(matches!(
            a("learnLocation", " L1 ".into(), "Depot".into()),
            Ok(Correction::Location { id, .. }) if id == "L1"
        ));
    }

    #[test]
    fn cross_origin_allows_loopback_same_host_and_no_origin() {
        let host = Some("relay.test:3041");
        assert!(is_cross_origin(Some("https://evil.example"), host));
        assert!(is_cross_origin(Some("not a url"), host));
        assert!(!is_cross_origin(Some("http://127.0.0.1:3041"), host));
        assert!(!is_cross_origin(Some("http://localhost:9999"), host));
        assert!(!is_cross_origin(Some("http://[::1]:9999"), host));
        assert!(!is_cross_origin(Some("http://relay.test:3041"), host));
        assert!(!is_cross_origin(None, host));
    }
}
