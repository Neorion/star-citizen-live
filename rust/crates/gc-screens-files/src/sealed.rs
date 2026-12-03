//! The sealed blob tree on a file's detail (feature/passport
//! `DocumentExchange.js` `renderSealedTree`, drawn by `@fabric/http`
//! `functions/documentView.js`): the hash-only record of a document's blob
//! tree, the chunk providers the local market book knows for each blob, and
//! the "Want with budget agent" hand-off.
//!
//! Requests (LiveRelay.js `documents/market/*`):
//! - `GET P/documents/market/chunks?merkleRootHex=<root>` when a detail with
//!   a blob tree arrives (`{ data: { chunks: { <blobHash>: [offer…] } } }`);
//! - `POST P/documents/market/agent/wants` `{ documentId, merkleRootHex,
//!   blobTotal }` on the button only (503 = budget agent off).
//!
//! The JS also draws a per-blob "buy" button inside raw HTML with no
//! handler wired, so it does nothing there; it is left out here.

use crate::model::{self, thousands};
use serde_json::{json, Value};

/// A sanitized `Document#record()` (documentView.js `sanitizeRecord`).
#[derive(Clone, Debug, PartialEq)]
pub struct SealedRecord {
    pub document_id: String,
    pub merkle_root: String,
    pub blob_total: u64,
    pub sealed: bool,
    pub size: Option<u64>,
    pub publisher: Option<String>,
    pub blobs: Vec<Blob>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Blob {
    pub index: u64,
    pub hash: Option<String>,
    pub payment_hash: Option<String>,
}

/// 64 hex chars, lower-cased (documentView.js `hex64`).
pub fn hex64(v: Option<&Value>) -> Option<String> {
    let s = v.and_then(Value::as_str)?.trim().to_ascii_lowercase();
    (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}

/// documentView.js `shortHex`: 8 chars, an ellipsis, the last 8.
pub fn short_hex(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= 16 {
        return s.to_string();
    }
    let head: String = c[..8].iter().collect();
    let tail: String = c[c.len() - 8..].iter().collect();
    format!("{head}…{tail}")
}

fn num(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// JS `sealedRecordFor`: the record when the detail carries a Merkle root
/// and at least one blob (`blobs`, or `blobHashes`); else `None`.
pub fn record_for(detail: &Value, selected: Option<&str>) -> Option<SealedRecord> {
    let doc = detail
        .get("document")
        .filter(|d| d.is_object())
        .unwrap_or(detail);
    let root = hex64(doc.get("merkleRootHex").or_else(|| doc.get("merkleRoot")))?;
    let blobs: Vec<Value> = match doc.get("blobs").and_then(Value::as_array) {
        Some(b) => b.clone(),
        None => model::arr(doc, "blobHashes")
            .iter()
            .enumerate()
            .map(|(i, h)| json!({ "index": i, "blobHashHex": h }))
            .collect(),
    };
    if blobs.is_empty() {
        return None;
    }
    let blob_total = doc.get("blobTotal").and_then(num).filter(|n| *n > 0);
    Some(SealedRecord {
        document_id: model::text(doc, "id")
            .or_else(|| selected.map(str::to_string))
            .unwrap_or_default(),
        merkle_root: root,
        blob_total: blob_total.unwrap_or(blobs.len() as u64),
        sealed: doc.get("sealed") == Some(&Value::Bool(true))
            || doc.get("perBlob") == Some(&Value::Bool(true)),
        size: doc.get("size").and_then(num),
        publisher: model::text(doc, "publisher"),
        blobs: blobs
            .iter()
            .enumerate()
            .map(|(i, b)| Blob {
                index: b.get("index").and_then(num).unwrap_or(i as u64),
                hash: hex64(b.get("blobHashHex")),
                payment_hash: hex64(b.get("paymentHashHex").or_else(|| b.get("contentHashHex"))),
            })
            .collect(),
    })
}

/// JS `loadChunkOffers`: flatten `{ chunks: { hash: [row…] } }` into rows
/// that each carry their `blobHashHex`.
pub fn chunk_rows(body: &Value) -> Vec<Value> {
    let d = gc_screen::data(body);
    let Some(chunks) = d.get("chunks").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (hash, rows) in chunks {
        for row in rows.as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let mut r = json!({ "blobHashHex": hash });
            if let (Some(o), Some(src)) = (r.as_object_mut(), row.as_object()) {
                for (k, v) in src {
                    o.insert(k.clone(), v.clone());
                }
            }
            out.push(r);
        }
    }
    out
}

fn f(v: &Value, key: &str) -> f64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// documentView.js `offersForBlob`: best first by peer score, then latency
/// plus 50 ms per hop, then price.
pub fn offers_for_blob<'a>(offers: &'a [Value], blob_hash: &str) -> Vec<&'a Value> {
    let mut out: Vec<&Value> = offers
        .iter()
        .filter(|o| hex64(o.get("blobHashHex")).as_deref() == Some(blob_hash))
        .collect();
    out.sort_by(|a, b| {
        let score = f(b, "peerScore").total_cmp(&f(a, "peerScore"));
        let la = f(a, "latencyMs") + f(a, "hops") * 50.0;
        let lb = f(b, "latencyMs") + f(b, "hops") * 50.0;
        score
            .then(la.total_cmp(&lb))
            .then(f(a, "rateSats").total_cmp(&f(b, "rateSats")))
    });
    out
}

/// One provider as the JS lists it: who, price, latency.
pub fn offer_label(o: &Value) -> String {
    let who = [
        "sellerPubkey",
        "ampSignerPubkey",
        "sellerId",
        "sellerAddress",
    ]
    .iter()
    .find_map(|k| model::text(o, k))
    .unwrap_or_else(|| "peer".into());
    let price = f(o, "rateSats") as u64;
    let price = if price == 0 {
        "free".to_string()
    } else {
        format!("{} sats", thousands(price))
    };
    let lat = match o.get("latencyMs") {
        Some(Value::Number(n)) => n
            .as_f64()
            .map(|l| format!(" {}ms", l.round() as i64))
            .unwrap_or_default(),
        _ => String::new(),
    };
    format!("{} {price}{lat}", short_hex(&who))
}

/// The `POST P/documents/market/agent/wants` body.
pub fn want_body(r: &SealedRecord) -> Value {
    json!({
        "documentId": r.document_id,
        "merkleRootHex": r.merkle_root,
        "blobTotal": r.blob_total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(c: char) -> String {
        c.to_string().repeat(64)
    }

    #[test]
    fn record_needs_a_root_and_blobs() {
        assert!(record_for(&json!({"merkleRootHex": h('a')}), None).is_none());
        assert!(record_for(
            &json!({"merkleRootHex": "short", "blobHashes": [h('b')]}),
            None
        )
        .is_none());
        let r = record_for(
            &json!({"document": {"merkleRoot": h('A'), "perBlob": true,
                                 "blobs": [{"index": 3, "blobHashHex": h('b'), "contentHashHex": h('c')}]}}),
            Some("doc1"),
        )
        .unwrap();
        assert_eq!(r.merkle_root, h('a'), "lower-cased");
        assert_eq!(r.document_id, "doc1", "falls back to the selected id");
        assert!(r.sealed);
        assert_eq!(r.blob_total, 1);
        assert_eq!(r.blobs[0].index, 3);
        assert_eq!(r.blobs[0].payment_hash, Some(h('c')));
    }

    #[test]
    fn offers_rank_by_score_then_latency_then_price() {
        let b = h('b');
        let offers = vec![
            json!({"blobHashHex": b, "sellerId": "cheap-far", "rateSats": 1, "latencyMs": 100}),
            json!({"blobHashHex": b, "sellerId": "scored", "peerScore": 5, "latencyMs": 900}),
            json!({"blobHashHex": b, "sellerId": "near-hops", "latencyMs": 10, "hops": 3}),
            json!({"blobHashHex": h('c'), "sellerId": "other-blob"}),
        ];
        let ids: Vec<&str> = offers_for_blob(&offers, &b)
            .iter()
            .map(|o| o["sellerId"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["scored", "cheap-far", "near-hops"]);
    }

    #[test]
    fn labels_and_rows() {
        assert_eq!(short_hex(""), "");
        assert_eq!(short_hex(&h('d')), "dddddddd…dddddddd");
        assert_eq!(
            offer_label(&json!({"sellerPubkey": h('e')})),
            "eeeeeeee…eeeeeeee free"
        );
        let rows =
            chunk_rows(&json!({"data": {"chunks": {"x": [{"rateSats": 1}, {"rateSats": 2}]}}}));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["blobHashHex"], "x");
        assert_eq!(rows[1]["rateSats"], 2);
        assert!(chunk_rows(&json!({"error": "market disabled"})).is_empty());
    }
}
