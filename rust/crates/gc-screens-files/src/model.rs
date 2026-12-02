//! Pure logic ported from the JS helpers: document search and type chips
//! (`functions/documentSearch.js`), the Files tab labels
//! (`components/DocumentExchange.js`), search-hit routing
//! (`functions/appSearch.js` `hrefOfHit`), collection kind labels
//! (`functions/collectionRecords.js`), base64 and small formatters.

use serde_json::Value;

/// Fabric MIME for a Bitcoin block document.
pub const BITCOIN_BLOCK_MIME: &str = "application/x-fabric-bitcoin-block+json";
/// Fabric MIME for a Bitcoin transaction document.
pub const BITCOIN_TX_MIME: &str = "application/x-fabric-bitcoin-transaction+json";

/// Type chips (`DOCUMENT_TYPE_FILTERS`), in order.
pub const TYPE_FILTERS: [(&str, &str); 7] = [
    ("all", "All types"),
    ("text", "Text"),
    ("image", "Images"),
    ("json", "JSON"),
    ("bitcoin-block", "BTC blocks"),
    ("bitcoin-tx", "BTC txs"),
    ("other", "Other"),
];

/// Status chips (`DOCUMENT_STATUS_FILTERS`), in order.
pub const STATUS_FILTERS: [(&str, &str); 6] = [
    ("all", "Any status"),
    ("published", "Published"),
    ("local", "Local"),
    ("peers", "From peers"),
    ("priced", "Priced"),
    ("free", "Free / unset"),
];

/// MIME choices in the New file form (`MIME_OPTIONS`).
pub const MIME_OPTIONS: [&str; 9] = [
    "text/plain",
    "text/markdown",
    "application/json",
    "text/html",
    "image/png",
    "image/jpeg",
    "application/pdf",
    "application/zip",
    "application/octet-stream",
];

/// Upload cap for a file read from disk (`MAX_UPLOAD_BYTES`, 32 MiB).
pub const MAX_UPLOAD_BYTES: u64 = 32 * 1024 * 1024;

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// JS truthiness of a field (`!!doc.published`).
pub fn truthy(v: &Value, key: &str) -> bool {
    match v.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `Number(x)` for a field: numbers and numeric strings; NaN otherwise.
pub fn number(v: &Value, key: &str) -> f64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) if s.trim().is_empty() => 0.0,
        Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        None | Some(Value::Null) => 0.0,
        Some(_) => f64::NAN,
    }
}

/// `Number(x || 0)` as a whole, non-negative count (NaN is 0).
pub fn count(v: &Value, key: &str) -> u64 {
    let n = number(v, key);
    if n.is_finite() && n > 0.0 {
        n as u64
    } else {
        0
    }
}

/// The field as display text (strings as is, numbers printed).
pub fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// Array field or an empty slice.
pub fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// `documentTypeKey`.
pub fn type_key(doc: &Value) -> &'static str {
    let mime = str_of(doc, "mime")
        .filter(|m| !m.is_empty())
        .unwrap_or("application/octet-stream")
        .to_lowercase();
    if mime == BITCOIN_BLOCK_MIME {
        "bitcoin-block"
    } else if mime == BITCOIN_TX_MIME {
        "bitcoin-tx"
    } else if mime.starts_with("image/") {
        "image"
    } else if mime.starts_with("text/") {
        "text"
    } else if mime == "application/json"
        || (mime.starts_with("application/") && mime.ends_with("+json"))
    {
        "json"
    } else {
        "other"
    }
}

/// Chip label for a type key.
pub fn type_label(key: &str) -> &str {
    TYPE_FILTERS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, l)| *l)
        .unwrap_or(key)
}

/// A listing from a peer, not this node.
pub fn is_peer(doc: &Value) -> bool {
    doc.get("local") == Some(&Value::Bool(false)) || str_of(doc, "source") == Some("peer")
}

/// `documentSearchHaystack`.
pub fn haystack(doc: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    for key in ["name", "id", "sha256", "mime", "document"] {
        if let Some(t) = text(doc, key) {
            parts.push(t);
        }
    }
    parts.push(type_key(doc).to_string());
    parts.push(
        if truthy(doc, "published") {
            "published"
        } else {
            "local"
        }
        .to_string(),
    );
    if is_peer(doc) {
        parts.push("peer peers".to_string());
    }
    for key in ["peerAlias", "peerPubkey", "peerAddress"] {
        if let Some(t) = text(doc, key) {
            parts.push(t);
        }
    }
    match doc.get("purchasePriceSats") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s.is_empty() => {}
        Some(Value::String(s)) => parts.push(s.clone()),
        Some(other) => parts.push(other.to_string()),
    }
    parts.join(" ").to_lowercase()
}

/// `normalizeDocumentKeywords`: lower case, split on whitespace and commas.
pub fn keywords(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// The Files tab search box and chips (`searchQuery`, `searchType`,
/// `searchStatus`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Criteria {
    pub query: String,
    pub kind: String,
    pub status: String,
}

impl Default for Criteria {
    fn default() -> Self {
        Criteria {
            query: String::new(),
            kind: "all".into(),
            status: "all".into(),
        }
    }
}

impl Criteria {
    /// Any filter set (the JS shows a clear button and keeps the controls).
    pub fn active(&self) -> bool {
        !self.query.trim().is_empty() || self.kind != "all" || self.status != "all"
    }
}

/// `documentMatchesCriteria`.
pub fn matches(doc: &Value, c: &Criteria) -> bool {
    if !doc.is_object() {
        return false;
    }
    if c.kind != "all" && !c.kind.is_empty() && type_key(doc) != c.kind {
        return false;
    }
    if c.status != "all" && !c.status.is_empty() {
        let published = truthy(doc, "published");
        let price = number(doc, "purchasePriceSats");
        let priced = price > 0.0;
        let ok = match c.status.as_str() {
            "published" => published,
            "local" => !published,
            "peers" => is_peer(doc),
            "priced" => published && priced,
            "free" => !priced,
            _ => true,
        };
        if !ok {
            return false;
        }
    }
    let kws = keywords(&c.query);
    if kws.is_empty() {
        return true;
    }
    let hay = haystack(doc);
    kws.iter().all(|k| hay.contains(k.as_str()))
}

/// `filterDocuments`.
pub fn filter<'a>(docs: &'a [Value], c: &Criteria) -> Vec<&'a Value> {
    docs.iter().filter(|d| matches(d, c)).collect()
}

/// `documentTypeCounts`, in [`TYPE_FILTERS`] order.
pub fn type_counts(docs: &[Value]) -> Vec<(&'static str, usize)> {
    TYPE_FILTERS
        .iter()
        .map(|(k, _)| {
            let n = if *k == "all" {
                docs.len()
            } else {
                docs.iter().filter(|d| type_key(d) == *k).count()
            };
            (*k, n)
        })
        .collect()
}

/// `pickDocuments`: the document list out of any of the route's shapes.
pub fn pick_documents(payload: &Value) -> Vec<Value> {
    let raw = payload
        .get("documents")
        .or_else(|| payload.get("data"))
        .unwrap_or(payload);
    if let Some(a) = raw.as_array() {
        return a.clone();
    }
    if let Some(a) = raw.get("documents").and_then(Value::as_array) {
        return a.clone();
    }
    if let Some(o) = raw.as_object() {
        return o
            .iter()
            .map(|(id, v)| {
                let mut row = serde_json::Map::new();
                row.insert("id".into(), Value::String(id.clone()));
                if let Some(fields) = v.as_object() {
                    for (k, x) in fields {
                        row.insert(k.clone(), x.clone());
                    }
                }
                Value::Object(row)
            })
            .collect();
    }
    Vec::new()
}

/// Row id: `id || sha256 || document`.
pub fn doc_id(doc: &Value) -> Option<String> {
    ["id", "sha256", "document"]
        .iter()
        .find_map(|k| text(doc, k))
}

/// `shortId`: 8 chars, an ellipsis and the last 6 when longer than 18.
pub fn short_id(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 18 {
        return id.to_string();
    }
    let head: String = chars[..8].iter().collect();
    let tail: String = chars[chars.len() - 6..].iter().collect();
    format!("{head}…{tail}")
}

/// FilePage `shortKey`: 10 chars, an ellipsis and the last 6.
pub fn short_key(pk: &str) -> String {
    let chars: Vec<char> = pk.chars().collect();
    if chars.is_empty() {
        return "—".into();
    }
    if chars.len() <= 16 {
        return pk.to_string();
    }
    let head: String = chars[..10].iter().collect();
    let tail: String = chars[chars.len() - 6..].iter().collect();
    format!("{head}…{tail}")
}

/// `1,234` (JS `toLocaleString` for en-US).
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `sourceLabel`: where a listing comes from.
pub fn source_label(doc: &Value) -> String {
    let n = count(doc, "peerCount");
    if is_peer(doc) {
        let who = text(doc, "peerAlias")
            .or_else(|| text(doc, "peerPubkey").map(|k| short_id(&k)))
            .unwrap_or_else(|| "peer".into());
        if n > 1 {
            return format!("{n} peers · from {who}");
        }
        return who;
    }
    if n > 0 {
        return format!("this node + {n} peer{}", if n == 1 { "" } else { "s" });
    }
    "this node".into()
}

/// `priceLabel`: `1,000 sats` or `free`.
pub fn price_label(doc: &Value) -> String {
    let p = number(doc, "purchasePriceSats");
    if p.is_finite() && p > 0.0 {
        format!("{} sats", thousands(p as u64))
    } else {
        "free".into()
    }
}

/// The publish price box: `Math.max(0, Math.floor(Number(x) || 0))`.
pub fn parse_price(s: &str) -> u64 {
    let t = s.trim();
    if t.is_empty() {
        return 0;
    }
    match t.parse::<f64>() {
        Ok(f) if f.is_finite() && f > 0.0 => f.floor() as u64,
        _ => 0,
    }
}

/// FilePage `formatBytes`.
pub fn format_bytes(v: Option<&Value>) -> String {
    let n = match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    match n {
        Some(size) if size.is_finite() && size >= 0.0 => {
            if size >= 1_048_576.0 {
                format!("{:.1} MB", size / 1_048_576.0)
            } else if size >= 1024.0 {
                format!("{} KB", (size / 1024.0).round() as u64)
            } else {
                format!("{} B", size as u64)
            }
        }
        _ => "—".into(),
    }
}

/// `encodeURIComponent` (keeps `A-Z a-z 0-9 - _ . ! ~ * ' ( )`).
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `decodeURIComponent`, keeping the raw text when it is not valid.
pub fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            match h {
                Some(x) => {
                    out.push(x);
                    i += 3;
                    continue;
                }
                None => return s.to_string(),
            }
        } else if b[i] == b'%' {
            return s.to_string();
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding (what `btoa` / `readAsDataURL` produce).
pub fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = match chunk.len() {
            3 => (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]),
            2 => (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8),
            _ => u32::from(chunk[0]) << 16,
        };
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Decode standard base64 (padding optional, whitespace ignored). `None`
/// for anything else, like `atob` throwing.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(s.len());
    let mut pad = 0;
    for c in s.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            pad += 1;
            continue;
        }
        if pad > 0 {
            return None;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        vals.push(v);
    }
    if pad > 2 || vals.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        let mut n: u32 = 0;
        for (i, v) in chunk.iter().enumerate() {
            n |= u32::from(*v) << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// `base64ToUtf8`: text preview of a document's content, or `None` when
/// it is not base64 or not UTF-8 (the JS `TextDecoder` would substitute;
/// a binary file shows "Binary content" instead of mojibake).
pub fn b64_text(s: &str) -> Option<String> {
    b64_decode(s).and_then(|b| String::from_utf8(b).ok())
}

/// A MIME type from a file name, for a file picked from disk (the browser
/// fills `file.type` from the extension). Unknown extensions give `None`
/// and the form keeps its current choice, like the JS.
pub fn mime_for_name(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        _ => return None,
    })
}

/// The file name part of a path (either separator).
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Collection kind label (`collectionRecords.kindLabel`).
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "person" => "Person",
        "note" => "Note",
        "group" => "Group",
        "local-tag" => "Local tag",
        "guild" => "Discord",
        "channel" => "Channel",
        "message" => "Message",
        "mission" => "Mission",
        "fleet" => "Fleet",
        "peer" => "Peer",
        "player" => "Pilot",
        "snapshot" => "Library",
        "inbox" => "Inbox",
        "playtimes" => "When they fly",
        "file" | "document" => "File",
        "location" => "Location",
        "fabric-message" => "Fabric message",
        other => other,
    }
}

/// Where a search hit, collection action or collection link goes, as an
/// [`gc_screen::Action::Navigate`] route: a page (`/files/x`) or a tab id
/// (`chat`, `network/peers`). Port of `hrefOfHit` / `applySearchHit` (the
/// JS side effects that preselect a chat channel or people filter have no
/// Rust reader yet and are not ported). `None` when it goes nowhere.
pub fn hit_route(hit: &Value) -> Option<String> {
    if let Some(href) = str_of(hit, "href").filter(|h| !h.is_empty()) {
        return route_of_href(href);
    }
    if let Some(hash) = str_of(hit, "hash") {
        if !hash.is_empty() {
            return Some(route_of_hash(hash));
        }
    }
    match str_of(hit, "tab").filter(|t| !t.is_empty()) {
        Some("home") => Some("home".into()),
        Some(t) => Some(route_of_hash(t)),
        None => None,
    }
}

/// `/files/x` stays a page route; `/#chat` and `#chat` become the tab id;
/// `/` is Home. Only same-app paths are accepted (no scheme, no `//`).
pub fn route_of_href(href: &str) -> Option<String> {
    let h = href.trim();
    if let Some(hash) = h.strip_prefix("/#").or_else(|| h.strip_prefix('#')) {
        return Some(route_of_hash(hash));
    }
    if h == "/" {
        return Some("home".into());
    }
    if h.starts_with('/') && !h.starts_with("//") {
        let path = h.split(['?', '#']).next().unwrap_or(h);
        return Some(path.trim_end_matches('/').to_string());
    }
    None
}

/// A dashboard hash (`groups?id=x`, `network/peers`, ``) as a tab route.
/// The query part only preselected something in the SPA; it is dropped.
pub fn route_of_hash(hash: &str) -> String {
    let h = hash.trim().trim_start_matches('#');
    let h = h.split('?').next().unwrap_or("");
    if h.is_empty() {
        "home".into()
    } else {
        h.to_string()
    }
}

/// The search request path (`P/search?q=<q>&limit=24`).
pub fn search_path(query: &str) -> String {
    format!("{}/search?q={}&limit=24", gc_screen::P, enc(query.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn type_keys_follow_mime_families() {
        assert_eq!(type_key(&json!({"mime": "text/plain"})), "text");
        assert_eq!(type_key(&json!({"mime": "IMAGE/PNG"})), "image");
        assert_eq!(type_key(&json!({"mime": "application/json"})), "json");
        assert_eq!(type_key(&json!({"mime": "application/ld+json"})), "json");
        assert_eq!(
            type_key(&json!({"mime": BITCOIN_BLOCK_MIME})),
            "bitcoin-block"
        );
        assert_eq!(type_key(&json!({"mime": BITCOIN_TX_MIME})), "bitcoin-tx");
        assert_eq!(type_key(&json!({})), "other");
        assert_eq!(type_key(&json!({"mime": "application/pdf"})), "other");
    }

    fn docs() -> Vec<Value> {
        vec![
            json!({"id": "a1", "name": "Readme.txt", "mime": "text/plain", "published": true, "purchasePriceSats": 25}),
            json!({"id": "b2", "name": "logo.png", "mime": "image/png", "published": false}),
            json!({"id": "c3", "name": "route.json", "mime": "application/json", "local": false, "peerAlias": "TestPilot", "published": true}),
        ]
    }

    #[test]
    fn filter_by_type_status_and_keywords() {
        let d = docs();
        let mut c = Criteria::default();
        assert!(!c.active());
        assert_eq!(filter(&d, &c).len(), 3);
        c.kind = "image".into();
        assert_eq!(filter(&d, &c).len(), 1);
        c.kind = "all".into();
        c.status = "published".into();
        assert_eq!(filter(&d, &c).len(), 2);
        c.status = "priced".into();
        assert_eq!(filter(&d, &c).len(), 1);
        c.status = "free".into();
        assert_eq!(filter(&d, &c).len(), 2);
        c.status = "peers".into();
        assert_eq!(filter(&d, &c).len(), 1);
        c.status = "local".into();
        assert_eq!(filter(&d, &c).len(), 1);
        c.status = "all".into();
        c.query = "TESTPILOT, json".into();
        assert!(c.active());
        let got = filter(&d, &c);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["id"], "c3");
        c.query = "25".into();
        assert_eq!(filter(&d, &c)[0]["id"], "a1");
        c.query = "peers".into();
        assert_eq!(filter(&d, &c).len(), 1);
    }

    #[test]
    fn counts_per_type() {
        let c = type_counts(&docs());
        assert_eq!(c[0], ("all", 3));
        assert!(c.contains(&("text", 1)));
        assert!(c.contains(&("image", 1)));
        assert!(c.contains(&("json", 1)));
        assert!(c.contains(&("other", 0)));
    }

    #[test]
    fn pick_documents_shapes() {
        let list = json!({"documents": [{"id": "x"}], "offers": []});
        assert_eq!(pick_documents(&list).len(), 1);
        assert_eq!(pick_documents(&json!([{"id": "y"}]))[0]["id"], "y");
        let map = pick_documents(&json!({"documents": {"z": {"name": "n"}}}));
        assert_eq!(map[0]["id"], "z");
        assert_eq!(map[0]["name"], "n");
        assert!(pick_documents(&Value::Null).is_empty());
    }

    #[test]
    fn labels() {
        assert_eq!(short_id("short"), "short");
        assert_eq!(short_id("0123456789abcdefghijkl"), "01234567…ghijkl");
        assert_eq!(
            price_label(&json!({"purchasePriceSats": 1500})),
            "1,500 sats"
        );
        assert_eq!(price_label(&json!({"purchasePriceSats": 0})), "free");
        assert_eq!(price_label(&json!({})), "free");
        assert_eq!(source_label(&json!({})), "this node");
        assert_eq!(source_label(&json!({"peerCount": 1})), "this node + 1 peer");
        assert_eq!(
            source_label(&json!({"peerCount": 3})),
            "this node + 3 peers"
        );
        assert_eq!(
            source_label(&json!({"local": false, "peerAlias": "TestPilot"})),
            "TestPilot"
        );
        assert_eq!(
            source_label(&json!({"source": "peer", "peerCount": 2, "peerAlias": "TestPilot"})),
            "2 peers · from TestPilot"
        );
        assert_eq!(source_label(&json!({"local": false})), "peer");
        assert_eq!(
            short_key(&format!("02{}", "a".repeat(64))),
            "02aaaaaaaa…aaaaaa"
        );
        assert_eq!(short_key(""), "—");
    }

    #[test]
    fn price_box_parses_like_js() {
        assert_eq!(parse_price("25"), 25);
        assert_eq!(parse_price(" 25.9 "), 25);
        assert_eq!(parse_price("-4"), 0);
        assert_eq!(parse_price("abc"), 0);
        assert_eq!(parse_price(""), 0);
    }

    #[test]
    fn bytes_format() {
        assert_eq!(format_bytes(Some(&json!(512))), "512 B");
        assert_eq!(format_bytes(Some(&json!(2048))), "2 KB");
        assert_eq!(format_bytes(Some(&json!(3_145_728))), "3.0 MB");
        assert_eq!(format_bytes(None), "—");
        assert_eq!(format_bytes(Some(&json!(-1))), "—");
    }

    #[test]
    fn base64_round_trips() {
        for s in ["", "f", "fo", "foo", "foob", "fooba", "foobar", "héllo ✓"] {
            let e = b64_encode(s.as_bytes());
            assert_eq!(b64_decode(&e).unwrap(), s.as_bytes(), "{s}");
        }
        assert_eq!(b64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64_encode(b"fo"), "Zm8=");
        assert_eq!(b64_text("aGVsbG8="), Some("hello".into()));
        assert_eq!(b64_decode("!!"), None);
        assert_eq!(b64_text("//79"), None); // not UTF-8
    }

    #[test]
    fn uri_component() {
        assert_eq!(enc("a b/c?d"), "a%20b%2Fc%3Fd");
        assert_eq!(dec("a%20b%2Fc"), "a b/c");
        assert_eq!(dec("100%"), "100%");
        assert_eq!(dec("%zz"), "%zz");
        assert_eq!(dec(&enc("héllo")), "héllo");
    }

    #[test]
    fn hits_route_to_pages_and_tabs() {
        assert_eq!(
            hit_route(&json!({"href": "/files/abc", "tab": "documents"})),
            Some("/files/abc".into())
        );
        assert_eq!(hit_route(&json!({"href": "/#chat"})), Some("chat".into()));
        assert_eq!(
            hit_route(&json!({"hash": "groups?id=g1"})),
            Some("groups".into())
        );
        assert_eq!(
            hit_route(&json!({"hash": "network/peers"})),
            Some("network/peers".into())
        );
        assert_eq!(
            hit_route(&json!({"hash": "", "tab": "home"})),
            Some("home".into())
        );
        assert_eq!(hit_route(&json!({"tab": "map"})), Some("map".into()));
        assert_eq!(hit_route(&json!({})), None);
        assert_eq!(
            hit_route(&json!({"href": "https://example.invalid/x"})),
            None
        );
        assert_eq!(hit_route(&json!({"href": "//example.invalid/x"})), None);
        assert_eq!(hit_route(&json!({"href": "/"})), Some("home".into()));
    }

    #[test]
    fn mime_from_name() {
        assert_eq!(mime_for_name("notes.MD"), Some("text/markdown"));
        assert_eq!(mime_for_name("shot.jpeg"), Some("image/jpeg"));
        assert_eq!(mime_for_name("blob"), None);
        assert_eq!(mime_for_name("a.xyz"), None);
        assert_eq!(file_name("C:\\dir\\a.txt"), "a.txt");
        assert_eq!(file_name("/tmp/b.png"), "b.png");
    }

    #[test]
    fn search_path_encodes() {
        assert_eq!(
            search_path(" ops wing "),
            "/services/star-citizen/search?q=ops%20wing&limit=24"
        );
    }

    #[test]
    fn kind_labels() {
        assert_eq!(kind_label("guild"), "Discord");
        assert_eq!(kind_label("document"), "File");
        assert_eq!(kind_label("custom"), "custom");
    }
}
