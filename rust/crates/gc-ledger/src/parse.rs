//! Ledger line parsing: the five request shapes, their outcome, the kiosk
//! location and the commodity-name hint (port of `parseLedgerLine` and its
//! helpers in the fork's `services/TransactionLedger.js`, feat/ledger
//! cc242ee).
//!
//! The ledger reads the raw line itself (the base parser's kinds are not
//! used), matching tags by substring like the JS.

use std::collections::HashMap;

/// What a ledger line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Kind {
    #[default]
    BuyItemKiosk,
    BuyItemStandard,
    BuyCommodity,
    SellCommodity,
    RefineryOrder,
    ShopFlowResponse,
    LocationRequest,
    CommodityNameHint,
}

impl Kind {
    /// The JS kind string (`buy_item_kiosk`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::BuyItemKiosk => "buy_item_kiosk",
            Kind::BuyItemStandard => "buy_item_standard",
            Kind::BuyCommodity => "buy_commodity",
            Kind::SellCommodity => "sell_commodity",
            Kind::RefineryOrder => "refinery_order",
            Kind::ShopFlowResponse => "shop_flow_response",
            Kind::LocationRequest => "location_request",
            Kind::CommodityNameHint => "commodity_name_hint",
        }
    }

    /// True for the five request kinds that become rows.
    pub fn is_request(self) -> bool {
        matches!(
            self,
            Kind::BuyItemKiosk
                | Kind::BuyItemStandard
                | Kind::BuyCommodity
                | Kind::SellCommodity
                | Kind::RefineryOrder
        )
    }

    /// `spend` or `income` (`DIRECTION` in the JS; unknown kinds spend).
    pub fn direction(self) -> &'static str {
        match self {
            Kind::SellCommodity => "income",
            _ => "spend",
        }
    }
}

/// `EVENT_TAGS`: first tag found anywhere in the line wins. `verified` is
/// true only for shapes confirmed against real log lines (2026-10-08 in the
/// JS); the refinery order, the standard-path outcome and the name hint are
/// not.
pub const EVENT_TAGS: &[(&str, Kind, bool)] = &[
    (
        "CEntityComponentShopUIProvider::SendShopBuyRequest",
        Kind::BuyItemKiosk,
        true,
    ),
    (
        "CEntityComponentShoppingProvider::SendStandardItemBuyRequest",
        Kind::BuyItemStandard,
        true,
    ),
    (
        "CEntityComponentCommodityUIProvider::SendCommodityBuyRequest",
        Kind::BuyCommodity,
        true,
    ),
    (
        "CEntityComponentCommodityUIProvider::SendCommoditySellRequest",
        Kind::SellCommodity,
        true,
    ),
    (
        "CEntityComponentMiningShopUIProvider::OnRefineryRequest",
        Kind::RefineryOrder,
        false,
    ),
    (
        "CEntityComponentShopUIProvider::RmShopFlowResponse",
        Kind::ShopFlowResponse,
        true,
    ),
    (
        "CEntityComponentShoppingProvider::RmShopFlowResponse",
        Kind::ShopFlowResponse,
        false,
    ),
    ("RequestLocationInventory", Kind::LocationRequest, true),
    ("LoadShopInventoryData", Kind::CommodityNameHint, false),
];

/// One typed ledger event. Only the fields a row or the pairing needs are
/// kept; the raw line and the player handle are not.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Event {
    pub kind: Kind,
    pub verified: bool,
    pub timestamp: Option<String>,
    pub shop_id: Option<String>,
    pub shop_archetype: Option<String>,
    pub kiosk_id: Option<String>,
    pub amount: Option<f64>,
    pub unit_price: Option<f64>,
    pub item_class: Option<String>,
    pub resource_guid: Option<String>,
    pub quantity: Option<f64>,
    pub quantity_unit: Option<String>,
    pub result: Option<String>,
    pub location_id: Option<String>,
    pub commodity_name: Option<String>,
}

/// Every `key[value]` token in `text` (the log's field grammar). Later
/// duplicates overwrite earlier ones. Same matches as the JS regex
/// `/([A-Za-z_][A-Za-z0-9_]*)\[([^\]]*)\]/g`.
pub fn extract_tokens(text: &str) -> HashMap<String, String> {
    let b = text.as_bytes();
    let mut out = HashMap::new();
    let mut floor = 0; // end of the last match
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'[' {
            i += 1;
            continue;
        }
        // The word run before this '['.
        let mut s = i;
        while s > floor && is_word(b[s - 1]) {
            s -= 1;
        }
        // Leftmost start: the first letter or '_' in the run.
        let start = (s..i).find(|&k| b[k].is_ascii_alphabetic() || b[k] == b'_');
        let Some(start) = start else {
            i += 1;
            continue;
        };
        let Some(close) = b[i + 1..].iter().position(|&c| c == b']') else {
            break; // no ']' anywhere after: no more matches
        };
        let close = i + 1 + close;
        out.insert(text[start..i].to_string(), text[i + 1..close].to_string());
        floor = close + 1;
        i = close + 1;
    }
    out
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// JS `parseFloat`: the longest numeric prefix after leading whitespace.
pub fn js_parse_float(s: &str) -> Option<f64> {
    let t = s.trim_start();
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    if t[i..].starts_with("Infinity") {
        return Some(if b.first() == Some(&b'-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - int_start;
    if i < b.len() && b[i] == b'.' {
        let f0 = i + 1;
        let mut j = f0;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        digits += j - f0;
        if digits > 0 {
            i = j;
        }
    }
    if digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let e0 = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > e0 {
            i = j;
        }
    }
    t[..i].parse::<f64>().ok()
}

/// `toNumber`: a finite `parseFloat`, else `None`.
pub fn to_number(raw: Option<&str>) -> Option<f64> {
    raw.and_then(js_parse_float).filter(|n| n.is_finite())
}

/// `parseQuantity`: `"25600.000000 cSCU"` gives `(Some(25600), Some("cSCU"))`,
/// `"12"` gives `(Some(12), None)`.
pub fn parse_quantity(raw: Option<&str>) -> (Option<f64>, Option<String>) {
    let Some(raw) = raw else {
        return (None, None);
    };
    let s = raw.trim();
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    let n0 = i;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i == n0 {
        return (None, None);
    }
    let num = &s[..i];
    let rest = s[i..].trim_start();
    if !rest.bytes().all(|c| c.is_ascii_alphabetic()) {
        return (None, None);
    }
    let unit = (!rest.is_empty()).then(|| rest.to_string());
    // `parseFloat` of "1.2.3" is 1.2; of "." it is NaN (kept as None).
    (js_parse_float(num).filter(|v| !v.is_nan()), unit)
}

/// JS `String(number)` for the values the log carries (no exponent form
/// below 1e21; `-0` prints as `0`).
pub fn js_num(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    format!("{v}")
}

/// The leading `<timestamp>` (`/^<([^>]+)>/`).
fn leading_timestamp(line: &str) -> Option<String> {
    let rest = line.strip_prefix('<')?;
    let end = rest.find('>')?;
    (end > 0).then(|| rest[..end].to_string())
}

/// First `name[value]` with a non-empty value (`/name\[([^\]]+)\]/`).
fn bracket_value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}[");
    let mut from = 0;
    while let Some(p) = line[from..].find(&pat) {
        let v0 = from + p + pat.len();
        let close = line[v0..].find(']')?;
        if close > 0 {
            return Some(&line[v0..v0 + close]);
        }
        from = v0;
    }
    None
}

/// `/commodityName\[(?:ResourceType\.)?([^\]]+)\]/`.
fn commodity_name(line: &str) -> Option<String> {
    let pat = "commodityName[";
    let mut from = 0;
    while let Some(p) = line[from..].find(pat) {
        let v0 = from + p + pat.len();
        let close = line[v0..].find(']')?;
        let inner = &line[v0..v0 + close];
        if let Some(rest) = inner.strip_prefix("ResourceType.") {
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
        if !inner.is_empty() {
            return Some(inner.to_string());
        }
        from = v0;
    }
    None
}

/// Classify one raw log line, or `None` when it is not a ledger line.
pub fn parse_ledger_line(line: &str) -> Option<Event> {
    let &(_, kind, verified) = EVENT_TAGS.iter().find(|(tag, _, _)| line.contains(tag))?;
    let t = extract_tokens(line);
    let tok = |k: &str| t.get(k).map(String::as_str);
    let s = |k: &str| t.get(k).filter(|v| !v.is_empty()).cloned();
    let mut ev = Event {
        kind,
        verified,
        timestamp: leading_timestamp(line),
        ..Event::default()
    };
    match kind {
        Kind::BuyItemKiosk | Kind::BuyItemStandard => {
            let (q, unit) = parse_quantity(tok("quantity"));
            ev.shop_id = s("shopId");
            ev.shop_archetype = s("shopName");
            ev.kiosk_id = s("kioskId");
            ev.amount = to_number(tok("client_price").or(tok("price")));
            ev.item_class = s("itemClassGUID");
            ev.quantity = q;
            ev.quantity_unit = Some(unit.unwrap_or_else(|| "each".into()));
        }
        Kind::BuyCommodity | Kind::SellCommodity => {
            let (q, unit) = parse_quantity(tok("quantity"));
            ev.shop_id = s("shopId");
            ev.shop_archetype = s("shopName");
            ev.kiosk_id = s("kioskId");
            if kind == Kind::BuyCommodity {
                ev.amount = to_number(tok("price"));
                ev.unit_price = to_number(tok("shopPricePerCentiSCU"));
            } else {
                ev.amount = to_number(tok("amount"));
            }
            ev.resource_guid = s("resourceGUID");
            ev.quantity = q;
            ev.quantity_unit = Some(unit.unwrap_or_else(|| "cSCU".into()));
        }
        Kind::RefineryOrder => {
            ev.shop_id = s("shopId");
            ev.shop_archetype = s("shopName");
            ev.kiosk_id = s("kioskId");
            ev.amount = to_number(tok("price"));
        }
        Kind::ShopFlowResponse => {
            ev.shop_id = s("shopId");
            ev.shop_archetype = s("shopName");
            ev.kiosk_id = s("kioskId");
            ev.result = s("result");
        }
        Kind::LocationRequest => {
            ev.location_id = bracket_value(line, "Location").map(str::to_string);
        }
        Kind::CommodityNameHint => {
            ev.resource_guid = s("resourceGUID");
            ev.commodity_name = commodity_name(line);
        }
    }
    Some(ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_ignore_separators() {
        let t =
            extract_tokens("shopId[123] price[45.6] Cargo Box Data: boxSize[8.0] | unitAmount[32]");
        assert_eq!(t["shopId"], "123");
        assert_eq!(t["price"], "45.6");
        assert_eq!(t["boxSize"], "8.0");
        assert_eq!(t["unitAmount"], "32");
    }

    #[test]
    fn tokens_follow_the_js_regex_edges() {
        let t = extract_tokens("9abc[x] 99[y] a[b[c] k[]");
        assert_eq!(t["abc"], "x");
        assert_eq!(t["a"], "b[c");
        assert_eq!(t["k"], "");
        assert_eq!(t.len(), 3);
        assert!(extract_tokens("open[ never closed").is_empty());
    }

    #[test]
    fn quantity_splits_value_and_unit() {
        assert_eq!(
            parse_quantity(Some("25600.000000 cSCU")),
            (Some(25600.0), Some("cSCU".into()))
        );
        assert_eq!(parse_quantity(Some("12")), (Some(12.0), None));
        assert_eq!(parse_quantity(None), (None, None));
        assert_eq!(parse_quantity(Some("12 x9")), (None, None));
    }

    #[test]
    fn parse_float_takes_the_numeric_prefix() {
        assert_eq!(js_parse_float("2523136.000000"), Some(2523136.0));
        assert_eq!(js_parse_float(" 12abc"), Some(12.0));
        assert_eq!(js_parse_float("-.5e2x"), Some(-50.0));
        assert_eq!(js_parse_float("abc"), None);
        assert_eq!(js_parse_float("."), None);
        assert_eq!(to_number(Some("Infinity")), None);
        assert_eq!(js_num(2523136.0), "2523136");
        assert_eq!(js_num(98.559998), "98.559998");
        assert_eq!(js_num(-0.0), "0");
    }

    #[test]
    fn unknown_tag_is_not_a_ledger_line() {
        assert!(
            parse_ledger_line("<2026-09-06T08:00:00.000Z> [Notice] <SomeOtherThing> nothing")
                .is_none()
        );
    }
}
