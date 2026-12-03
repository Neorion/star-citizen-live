//! Files tab.

use super::*;
use crate::files_tab::{FilesScreen, FOLLOW_EVERY, FOLLOW_FIRST, PICK_FILE};
use crate::model::b64_encode;
use egui_kittest::kittest::Queryable;
use gc_screen::{PickKind, ShellEvent};
use serde_json::json;

fn catalog() -> Value {
    json!({"type": "DocumentList", "local": true, "data": {"documents": [
        {"id": "doc00001", "name": "Readme.txt", "mime": "text/plain", "published": false, "size": 12},
        {"id": "doc00002", "name": "logo.png", "mime": "image/png", "published": true, "purchasePriceSats": 1500, "profilePinned": true},
        {"id": "doc00003", "name": "route.json", "mime": "application/json", "local": false, "peerAlias": "TestPilot", "published": true}
    ], "offers": []}})
}

fn fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(&format!("GET {P}/documents"), 200, catalog());
    f.on(
        &format!("GET {P}/documents/doc00001"),
        200,
        json!({"type": "Document", "local": true, "data": {
            "document": {"id": "doc00001", "name": "Readme.txt", "mime": "text/plain",
                         "size": 12, "contentBase64": b64_encode(b"hello pilots")},
            "offers": [{"local": true, "purchasePriceSats": 0},
                       {"peerAlias": "TestPilot", "purchasePriceSats": 10, "published": false}],
            "local": true
        }}),
    );
    f.on(
        &format!("POST {P}/documents/doc00001/publish"),
        200,
        json!({"type": "DocumentPublish", "data": {"document": {"id": "doc00001"}}}),
    );
    f.on(
        &format!("POST {P}/files/doc00001/pin"),
        200,
        json!({"type": "FilePin", "data": {}}),
    );
    f.on(
        &format!("POST {P}/documents"),
        200,
        json!({"type": "DocumentCreate", "data": {"document": {"id": "doc00009"}}}),
    );
    f.on(
        &format!("GET {P}/documents/doc00009"),
        200,
        json!({"type": "Document", "data": {"document": {"id": "doc00009", "name": "flight.txt"}, "offers": [], "local": true}}),
    );
    f
}

#[test]
fn lists_the_catalog_once_on_open() {
    let fake = fake();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| {
        has_label(h, "Readme.txt") && has_label(h, "route.json")
    });
    assert!(has_label(&h, "3 listings"));
    assert!(has_label(&h, "1,500 sats"));
    assert!(has_label(&h, "TestPilot"), "peer listing source");
    assert_eq!(h.query_all_by_label("this node").count(), 2);
    h.run_steps(5);
    assert_eq!(fake.requests().len(), 1, "one GET, no polling");
    assert!(sent(&fake, "POST", P).is_empty(), "nothing posted on open");
}

#[test]
fn type_chip_and_search_filter_rows() {
    let fake = fake();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "logo.png"));
    h.get_by_label("Images 1").click();
    h.run_steps(2);
    assert!(has_label(&h, "logo.png"));
    assert!(!has_label(&h, "Readme.txt"));
    assert!(has_label(&h, "1 shown / 3"));
    h.get_by_label("Clear search").click();
    h.run_steps(2);
    h.state_mut().screen.criteria.query = "testpilot".into();
    h.run_steps(2);
    assert!(has_label(&h, "route.json"));
    assert!(!has_label(&h, "logo.png"));
    h.state_mut().screen.criteria.query = "nothing-matches".into();
    h.run_steps(2);
    assert!(has_label(
        &h,
        "No documents match these search criteria — clear filters or try another type."
    ));
}

#[test]
fn publish_only_on_press_with_the_typed_price() {
    let fake = fake();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    // Peer rows have no Pin; this node's rows do.
    assert_eq!(h.query_all_by_label("Details").count(), 3);
    h.query_all_by_label("Details").next().unwrap().click();
    settle(&mut h, "detail", |h| has_label(h, "hello pilots"));
    assert!(has_label(&h, "text/plain · 12 bytes"));
    assert!(has_label(&h, "lowest"));
    assert!(has_label(&h, "unpublished"));
    assert!(has_label(&h, "10 sats"));
    assert!(sent(&fake, "POST", P).is_empty());
    h.state_mut().screen.publish_price = "40".into();
    h.run_steps(1);
    h.get_by_label("Publish").click();
    settle(&mut h, "publish", |h| has_label(h, "Published at 40 sats"));
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/documents/doc00001/publish"));
    assert_eq!(posts[0].1, Some(json!({"purchasePriceSats": 40})));
    // The catalog and the detail were read again after the write.
    settle(&mut h, "reloads", |_| {
        sent(&fake, "GET", &format!("{P}/documents")).len() >= 4
    });
}

#[test]
fn pin_from_a_row() {
    let fake = fake();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    // logo.png is pinned already (Unpin); Readme.txt is not.
    assert_eq!(h.query_all_by_label("Unpin").count(), 1);
    h.get_by_label("Pin").click();
    settle(&mut h, "pin", |h| has_label(h, "Pinned to your profile"));
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/files/doc00001/pin"));
    assert_eq!(posts[0].1, Some(json!({"pinned": true})));
}

#[test]
fn open_navigates_to_the_file_page() {
    let fake = fake();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    h.query_all_by_label("Open").next().unwrap().click();
    h.run_steps(1);
    assert_eq!(navigations(&h.state().env), vec!["/files/doc00001"]);
}

#[test]
fn new_file_from_disk_uses_the_picker_and_posts_base64() {
    let fake = fake();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flight.txt");
    std::fs::write(&path, b"wing up at 1900").unwrap();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    h.get_by_label("New file").click();
    h.run_steps(2);
    h.get_by_label("Choose file…").click();
    h.run_steps(1);
    assert!(h.state().env.actions.iter().any(|a| matches!(
        a,
        Action::Pick {
            id: PICK_FILE,
            kind: PickKind::File
        }
    )));
    assert!(sent(&fake, "POST", P).is_empty(), "picking sends nothing");
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id: PICK_FILE,
        paths: vec![path.to_string_lossy().into_owned()],
    });
    settle(&mut h, "file read", |h| {
        has_label(h, "Selected: flight.txt (15 bytes)")
    });
    assert_eq!(h.state().screen.create.name, "flight.txt");
    assert!(sent(&fake, "POST", P).is_empty(), "reading sends nothing");
    h.get_by_label("Create on this node").click();
    settle(&mut h, "created", |h| has_label(h, "Created doc00009"));
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/documents"));
    assert_eq!(
        posts[0].1,
        Some(json!({
            "name": "flight.txt",
            "mime": "text/plain",
            "contentBase64": b64_encode(b"wing up at 1900")
        }))
    );
    // The new file is selected (its detail is read), as in the JS.
    settle(&mut h, "new detail", |_| {
        !sent(&fake, "GET", &format!("{P}/documents/doc00009")).is_empty()
    });
}

#[test]
fn pasted_text_posts_with_cluster_sync() {
    let fake = fake();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    h.get_by_label("New file").click();
    h.run_steps(1);
    h.get_by_label("Create on this node").click();
    h.run_steps(2);
    std::thread::sleep(Duration::from_millis(30));
    assert!(sent(&fake, "POST", P).is_empty(), "nothing to create yet");
    {
        let s = &mut h.state_mut().screen.create;
        s.text = "o7".into();
        s.cluster_sync = true;
    }
    h.run_steps(1);
    h.get_by_label("Create on this node").click();
    settle(&mut h, "post", |_| !sent(&fake, "POST", P).is_empty());
    assert_eq!(
        sent(&fake, "POST", P)[0].1,
        Some(json!({"name": "note.txt", "mime": "text/plain",
                    "contentBase64": b64_encode(b"o7"), "clusterSync": true}))
    );
}

#[test]
fn oversized_file_is_refused_before_upload() {
    let fake = fake();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.bin");
    let f = std::fs::File::create(&path).unwrap();
    f.set_len(crate::model::MAX_UPLOAD_BYTES + 1).unwrap();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    h.get_by_label("New file").click();
    h.run_steps(1);
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id: PICK_FILE,
        paths: vec![path.to_string_lossy().into_owned()],
    });
    settle(&mut h, "refused", |h| {
        has_label(h, "File is larger than 32 MiB — choose a smaller file.")
    });
    assert!(h.state().screen.create.file_b64.is_none());
    assert!(sent(&fake, "POST", P).is_empty());
}

#[test]
fn other_pickers_are_ignored() {
    let mut s = FilesScreen::new();
    s.on_shell(&ShellEvent::Picked {
        id: PICK_FILE + 1,
        paths: vec!["/tmp/x".into()],
    });
    let fake = fake();
    let mut h = harness(s, &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    assert!(!has_label(&h, "Reading file…"));
    assert!(h.state().screen.create.file_b64.is_none());
}

/// Query peers re-reads the catalog four times (800 ms, then every second),
/// only from `show`: while the tab is not drawn nothing is sent.
#[test]
fn query_peers_follows_up_four_times_while_shown() {
    let fake = fake();
    fake.on(
        &format!("POST {P}/documents/inventory"),
        200,
        json!({"type": "DocumentInventory", "data": {"requested": 2, "ready": true}}),
    );
    let lists = || sent(&fake, "GET", &format!("{P}/documents")).len();
    let mut c = Clocked::new(&fake);
    let mut s = FilesScreen::new();
    let t0 = Instant::now();
    c.until(&mut s, t0, "first list", || lists() == 1);
    std::thread::sleep(Duration::from_millis(30));
    c.frame(&mut s, t0);
    assert_eq!(s.docs.len(), 3);
    s.query_peers(&c.env.remote);
    c.until(&mut s, t0, "re-read after the answer", || lists() == 2);
    assert_eq!(
        s.flash.notice.as_deref(),
        Some("Asked 2 peers for inventories…")
    );
    // Not drawn: nothing goes out, however long it waits.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(lists(), 2);
    // Drawn again, but before 800 ms: nothing yet.
    c.frame(&mut s, t0 + FOLLOW_FIRST - Duration::from_millis(100));
    std::thread::sleep(Duration::from_millis(30));
    c.frame(&mut s, t0 + FOLLOW_FIRST - Duration::from_millis(100));
    assert_eq!(lists(), 2);
    let mut at = t0 + FOLLOW_FIRST;
    for n in 3..=6 {
        c.until(&mut s, at, &format!("follow-up {}", n - 2), || lists() == n);
        std::thread::sleep(Duration::from_millis(20));
        c.frame(&mut s, at);
        at += FOLLOW_EVERY;
    }
    for k in 0..5 {
        c.frame(&mut s, at + FOLLOW_EVERY * k);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(lists(), 6, "four follow-ups, then none");
    assert_eq!(sent(&fake, "POST", P).len(), 1);
}

#[test]
fn query_peers_button_reports_no_peers() {
    let fake = fake();
    fake.on(
        &format!("POST {P}/documents/inventory"),
        200,
        json!({"type": "DocumentInventory", "data": {"requested": 0, "ready": false}}),
    );
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    h.get_by_label("Query peers").click();
    settle(&mut h, "notice", |h| {
        has_label(h, "Fabric peer is not up — showing cached offers")
    });
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/documents/inventory"));
    assert_eq!(posts[0].1, None);
}

const ROOT: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const B0: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const B1: &str = "3333333333333333333333333333333333333333333333333333333333333333";

/// A fake whose doc00002 detail carries a sealed blob tree (feature/passport).
fn sealed_fake(want_status: u16) -> Arc<FakeTransport> {
    let f = fake();
    f.on(
        &format!("GET {P}/documents/doc00002"),
        200,
        json!({"type": "Document", "local": true, "data": {
            "document": {"id": "doc00002", "name": "logo.png", "mime": "image/png",
                         "merkleRootHex": ROOT, "sealed": true, "size": 2048,
                         "blobHashes": [B0, B1]},
            "offers": [], "local": true
        }}),
    );
    f.on(
        &format!("GET {P}/documents/market/chunks"),
        200,
        json!({"type": "MarketChunkIndex", "data": {"filter": {"merkleRootHex": ROOT}, "chunks": {
            B0: [{"sellerId": "seller-slow", "rateSats": 900, "latencyMs": 80},
                 {"sellerId": "seller-fast", "rateSats": 716, "latencyMs": 20}]
        }}}),
    );
    f.on(
        &format!("POST {P}/documents/market/agent/wants"),
        want_status,
        if want_status == 201 {
            json!({"type": "MarketWant", "data": {"documentId": "doc00002"}})
        } else {
            json!({"type": "MarketWant", "error": "market disabled"})
        },
    );
    f
}

fn open_sealed(fake: &Arc<FakeTransport>) -> H<FilesScreen> {
    let mut h = harness(FilesScreen::new(), fake);
    settle(&mut h, "rows", |h| has_label(h, "logo.png"));
    h.query_all_by_label("Details").nth(1).unwrap().click();
    settle(&mut h, "providers", |h| {
        has_label(h, "seller-fast 716 sats 20ms")
    });
    // The tree's table is laid out on its first frame; let it settle.
    h.run_steps(2);
    h
}

#[test]
fn sealed_tree_lists_ranked_providers() {
    let fake = sealed_fake(201);
    let h = open_sealed(&fake);
    assert!(has_label(&h, "11111111…11111111"));
    assert!(has_label(&h, "sealed"));
    assert!(has_label(&h, "2 blobs"));
    assert!(has_label(&h, "2048 bytes"));
    assert!(has_label(&h, "0/2 opened"));
    assert!(has_label(&h, "no providers yet"), "second blob has none");
    // Ranked: the nearer provider is listed first.
    let fast = h.get_by_label("seller-fast 716 sats 20ms").rect().top();
    let slow = h.get_by_label("seller-slow 900 sats 80ms").rect().top();
    assert!(fast < slow);
    let gets = sent(&fake, "GET", &format!("{P}/documents/market/chunks"));
    assert_eq!(
        gets[0].0,
        format!("{P}/documents/market/chunks?merkleRootHex={ROOT}")
    );
    assert!(sent(&fake, "POST", P).is_empty(), "nothing posted on open");
}

#[test]
fn want_with_budget_agent_posts_the_tree() {
    let fake = sealed_fake(201);
    let mut h = open_sealed(&fake);
    h.get_by_label("Want with budget agent").click();
    settle(&mut h, "notice", |h| {
        has_label(
            h,
            "Budget agent will acquire 2 blob(s) when a plan fits its cap.",
        )
    });
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/documents/market/agent/wants"));
    assert_eq!(
        posts[0].1,
        Some(json!({"documentId": "doc00002", "merkleRootHex": ROOT, "blobTotal": 2}))
    );
}

#[test]
fn budget_agent_off_says_so() {
    let fake = sealed_fake(503);
    let mut h = open_sealed(&fake);
    h.get_by_label("Want with budget agent").click();
    settle(&mut h, "error", |h| {
        has_label(
            h,
            "Budget agent is disabled (settings.market.agent.enable, regtest/signet only).",
        )
    });
}

#[test]
fn plain_detail_has_no_tree_and_no_market_read() {
    let fake = fake();
    let mut h = harness(FilesScreen::new(), &fake);
    settle(&mut h, "rows", |h| has_label(h, "Readme.txt"));
    h.query_all_by_label("Details").next().unwrap().click();
    settle(&mut h, "detail", |h| has_label(h, "hello pilots"));
    assert!(!has_label(&h, "Want with budget agent"));
    assert!(sent(&fake, "GET", &format!("{P}/documents/market")).is_empty());
}
