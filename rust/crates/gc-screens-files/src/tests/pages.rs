//! File page and collection record page.

use super::*;
use crate::collection_page::CollectionPageFactory;
use crate::file_page::FilePageFactory;
use serde_json::json;

fn file_fake(is_self: bool, local: bool) -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/files/doc00001"),
        200,
        json!({"type": "FileRecord", "data": {
            "id": "doc00001", "self": is_self, "local": local,
            "profilePinned": false, "clusterSync": false,
            "publisher": pk('b'),
            "record": {"id": "doc00001", "name": "Readme.txt", "mime": "text/plain",
                       "size": 2048, "published": true, "purchasePriceSats": 25,
                       "merkleRootHex": "ab12", "blobTotal": 2, "chunkBytes": 1024},
            "offers": [{"peerAlias": "TestPilot", "purchasePriceSats": 25}]
        }}),
    );
    f.on(
        &format!("POST {P}/files/doc00001/pin"),
        200,
        json!({"type": "FilePin", "data": {
            "id": "doc00001", "self": true, "local": true, "profilePinned": true,
            "record": {"id": "doc00001", "name": "Readme.txt"}
        }}),
    );
    f.on(
        &format!("POST {P}/files/doc00001/cluster-sync"),
        200,
        json!({"type": "FileClusterSync", "data": {}}),
    );
    f
}

fn open_file(fake: &Arc<FakeTransport>, g: Gates) -> H<Boxed> {
    let page = FilePageFactory
        .open("/files/doc00001")
        .expect("route opens");
    harness_with(Boxed(page), fake, g)
}

#[test]
fn file_page_shows_the_listing() {
    let fake = file_fake(true, true);
    let mut h = open_file(&fake, gates());
    settle(&mut h, "file", |h| has_label(h, "Readme.txt"));
    for l in [
        "published",
        "2 KB",
        "25 sats",
        "ab12",
        "2 × 1024 B",
        "02bbbbbbbb…bbbbbb",
        "TestPilot · 25 sats",
        "Pin to profile",
        "Sync to my other devices",
        "Files catalog",
    ] {
        assert!(has_label(&h, l), "missing {l}");
    }
    assert!(sent(&fake, "POST", P).is_empty(), "nothing posted on open");
    assert_eq!(fake.requests().len(), 1);
    h.get_by_label("Publisher profile").click();
    h.get_by_label("Files catalog").click();
    h.run_steps(1);
    assert_eq!(
        navigations(&h.state().env),
        vec![format!("/profiles/{}", pk('b')), "documents".to_string()]
    );
}

#[test]
fn pin_and_device_sync_post_only_on_press() {
    let fake = file_fake(true, true);
    let mut h = open_file(&fake, gates());
    settle(&mut h, "file", |h| has_label(h, "Pin to profile"));
    h.get_by_label("Pin to profile").click();
    settle(&mut h, "pinned", |h| {
        has_label(h, "Pinned to your profile for Federation groups.")
    });
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/files/doc00001/pin"));
    assert_eq!(posts[0].1, Some(json!({"pinned": true})));
    // Reloaded after the write.
    settle(&mut h, "reload", |_| {
        sent(&fake, "GET", &format!("{P}/files/doc00001")).len() == 2
    });
    settle(&mut h, "reloaded", |h| has_label(h, "Pin to profile"));
    h.get_by_label("Sync to my other devices").click();
    settle(&mut h, "sync", |h| {
        has_label(
            h,
            "This file will copy to your other linked devices over Fabric.",
        )
    });
    let posts = sent(&fake, "POST", &format!("{P}/files/doc00001/cluster-sync"));
    assert_eq!(posts[0].1, Some(json!({"clusterSync": true})));
}

#[test]
fn peer_listing_has_no_pin_and_offline_hides_offers() {
    let fake = file_fake(false, false);
    let mut h = open_file(&fake, gates());
    settle(&mut h, "file", |h| has_label(h, "Readme.txt"));
    assert!(has_label(&h, "peer listing"));
    assert!(!has_label(&h, "Pin to profile"));
    assert!(!has_label(&h, "Sync to my other devices"));

    let fake = file_fake(true, true);
    let mut g = gates();
    g.offline = true;
    let mut h = open_file(&fake, g);
    settle(&mut h, "file", |h| has_label(h, "Readme.txt"));
    assert!(!has_label(&h, "Pin to profile"), "no pin offline");
    assert!(!has_label(&h, "TestPilot · 25 sats"), "no offers offline");
    assert!(
        !has_label(&h, "Files catalog"),
        "Files tab is hidden offline"
    );
}

#[test]
fn collection_record_page() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/collections/guild/g%3A1"),
        200,
        json!({"type": "CollectionRecord", "data": {
            "kind": "guild", "id": "g:1", "title": "Test Guild", "subtitle": "Discord server",
            "record": {"id": "1", "name": "Test Guild", "memberCount": 3},
            "actions": [{"rel": "chat", "title": "Open in Chat", "hash": "chat", "href": "/#chat"}],
            "links": [{"rel": "profile", "href": format!("/profiles/{}", pk('c')), "title": "TestPilot"},
                      {"rel": "bad", "href": "https://example.invalid/", "title": "Elsewhere"}]
        }}),
    );
    let page = CollectionPageFactory
        .open("/collections/guild/g%3A1")
        .unwrap();
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "record", |h| has_label(h, "Test Guild"));
    assert!(has_label(&h, "Discord server"));
    assert!(h.query_by_label_contains("\"memberCount\": 3").is_some());
    assert!(
        !has_label(&h, "Elsewhere"),
        "links leave the app: not shown"
    );
    h.get_by_label("Open in Chat").click();
    h.get_by_label("TestPilot").click();
    h.run_steps(1);
    assert_eq!(
        navigations(&h.state().env),
        vec!["chat".to_string(), format!("/profiles/{}", pk('c'))]
    );
    assert_eq!(fake.requests().len(), 1);
}
