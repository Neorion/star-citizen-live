//! Network ▸ Peers and Network ▸ Messages against the fake sidecar.

use crate::messages::{decoded, plain, MessagesView};
use crate::network::PeersView;
use crate::ui_tests::{click, harness, has_request, settle, signed_in, type_into, wait_label};
use egui_kittest::kittest::Queryable;
use gc_screen::testing::FakeTransport;
use gc_screen::{Action, P};
use serde_json::json;
use std::sync::Arc;

const PK2: &str = "03bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn peers_fake() -> Arc<FakeTransport> {
    let fake = FakeTransport::new();
    fake.on(
        "GET /peers",
        200,
        json!({ "data": [
            { "id": "p1", "address": "peer.example:7777", "label": "Alpha", "enabled": true,
              "connected": true, "status": "connected", "pubkey": PK2, "discovered": true },
            { "id": "p2", "address": "hub.example:7777", "label": "Beta", "enabled": true,
              "status": "offline", "primary": true, "pubkey": null }
        ] }),
    );
    fake.on(
        "GET /settings",
        200,
        json!({ "settings": {}, "runtime": {} }),
    );
    fake.on(
        &format!("GET {P}/network/observe"),
        200,
        json!({ "data": { "hubs": [
            { "origin": "https://up.example", "ok": true, "p2pConnections": 3, "p2pMaxPeers": 32 },
            { "origin": "https://down.example", "ok": false, "error": "timed out" }
        ], "summary": { "online": 1, "observed": 2 } } }),
    );
    fake
}

#[test]
fn peers_show_state_hubs_and_open_a_profile() {
    let fake = peers_fake();
    let mut h = harness(PeersView::new(), &fake, signed_in());
    wait_label(&mut h, "3 of 32 peers");
    wait_label(&mut h, "Profile Alpha");
    for l in [
        "connected",
        "offline",
        "hub",
        "discovered",
        "reachable",
        "unreachable",
        "timed out",
    ] {
        assert!(h.query_by_label(l).is_some(), "{l}");
    }
    // No key known, no profile to open.
    assert!(h.query_by_label("Profile Beta").is_none());
    click(&mut h, "Profile Alpha");
    let route = format!("/profiles/{PK2}");
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Navigate(r) if *r == route)));
}

#[test]
fn a_refused_peer_keeps_the_typed_address() {
    const ADDR: &str = "Peer address (host:port or pubkey@host:port)";
    let fake = peers_fake();
    fake.on("POST /peers", 400, json!({ "error": "bad address" }));
    let mut h = harness(PeersView::new(), &fake, signed_in());
    wait_label(&mut h, "Profile Alpha");
    type_into(&mut h, ADDR, "peer2.example:1");
    click(&mut h, "Add peer");
    wait_label(&mut h, "bad address");
    assert_eq!(
        h.get_by_label(ADDR).value().as_deref(),
        Some("peer2.example:1")
    );
    fake.on("POST /peers", 200, json!({ "ok": true }));
    click(&mut h, "Add peer");
    settle(&mut h, "added", |st| !st.screen.is_busy());
    h.step();
    assert_eq!(h.get_by_label(ADDR).value().unwrap_or_default(), "");
}

#[test]
fn message_text_is_plain_and_cut() {
    assert_eq!(plain("a\u{202e}b\u{200b}c\u{7}\nd", 10), "abc\nd");
    assert_eq!(plain("abcdef", 3), "abc… (cut)");
    assert_eq!(
        decoded(&json!("{\"a\":1,\"b\":{\"c\":true}}")),
        Some(vec![
            ("a".to_string(), "1".to_string()),
            ("b".to_string(), "{\"c\":true}".to_string())
        ])
    );
    assert_eq!(decoded(&json!("not json")), None);
}

#[test]
fn messages_filter_by_type_and_show_details() {
    let fake = FakeTransport::new();
    let base = format!("{P}/fabric/messages?limit=200");
    let row = json!({ "id": "m1", "ts": "2026-06-01T10:00:00Z", "direction": "in",
        "type": "P2P_BASE", "appType": "ChatMessage", "peer": PK2, "bodyBytes": 20, "hash": "ab12",
        "body": "{\"content\":\"hi\u{202e} there\"}" });
    // Paused by someone else: the view must show it.
    let meta =
        |paused: bool| json!({ "paused": paused, "types": [{ "type": "ChatMessage", "n": 4 }] });
    let answer = json!({ "data": [row], "meta": meta(true) });
    let typed = format!("{base}&type=ChatMessage");
    fake.on(&format!("GET {base}"), 200, answer.clone());
    fake.on(&format!("GET {typed}"), 200, answer);
    let resume = format!("{P}/fabric/messages/resume");
    fake.on(
        &format!("POST {resume}"),
        200,
        json!({ "meta": meta(false) }),
    );
    let mut h = harness(MessagesView::new(), &fake, signed_in());
    wait_label(&mut h, "Resume");
    click(&mut h, "Details");
    assert!(h.query_by_label("content: hi there").is_some());
    click(&mut h, "Hide");
    assert!(h.query_by_label("content: hi there").is_none());
    click(&mut h, "ChatMessage (4)");
    settle(&mut h, "type filter", |_| {
        has_request(&fake, "GET", &typed).is_some()
    });
    click(&mut h, "Resume");
    settle(&mut h, "resume", |_| {
        has_request(&fake, "POST", &resume).is_some()
    });
    let pause = format!("{P}/fabric/messages/pause");
    assert!(has_request(&fake, "POST", &pause).is_none());
}
