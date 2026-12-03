//! The Fleets tab against a fake sidecar.

use super::*;
use crate::fleet::FleetScreen;
use gc_screen::{PickKind, ShellEvent, ToastKind};

fn screen() -> FleetScreen {
    FleetScreen::new()
}

/// Wait for the list, then open "Wing One".
fn open_wing<S>(h: &mut H<S>) {
    settle(h, "fleet list", |h| has_label(h, "Wing One"));
    h.get_by_label("Wing One").click();
    settle(h, "fleet detail", |h| {
        has_label(h, "pilot-a") && has_label(h, "Test Hauler")
    });
}

#[test]
fn lists_fleets_and_shows_the_roster_without_sharing_when_signed_out() {
    let fake = fleet_fake();
    let mut h = harness(screen(), &fake, gates());
    open_wing(&mut h);
    let got = gets(&fake, P);
    assert!(got.contains(&format!("{P}/fleets?scope=all")));
    assert!(got.contains(&format!("{P}/fleets/samples")));
    assert!(got.contains(&format!("{P}/ships?limit=30")));
    assert!(got.contains(&format!("{P}/fleets/f1")));
    // Fabric-only reads stay off without an identity.
    assert!(gets(&fake, &format!("{P}/groups")).is_empty());
    assert!(gets(&fake, &format!("{P}/presence")).is_empty());

    assert!(has_text(&h, "3 ships · 2 unique · 2 owners"));
    assert!(has_text(&h, "Showing 2 of 2 lines · 2 owners"));
    assert!(has_text(&h, "test-hauler · Large · Test Works"));
    assert!(has_label(&h, "Add ship (295 known)"));
    assert!(has_label(&h, "Test Scout"), "catalog hits");
    assert!(has_text(&h, "Unlock your identity to share"));
    assert!(!has_label(&h, "Share now") && !has_label(&h, "Save private"));
    assert!(!has_label(&h, "Visibility"));
    assert!(has_label(&h, "Save") && has_label(&h, "Delete"));

    // The roster filter runs locally (no request).
    let before = fake.requests().len();
    input(&h, "Search roster: name, slug, owner…").focus();
    h.run_steps(1);
    input(&h, "Search roster: name, slug, owner…").type_text("fighter");
    settle(&mut h, "filtered roster", |h| !has_label(h, "Test Hauler"));
    assert!(has_label(&h, "Test Fighter"));
    assert!(has_text(&h, "Showing 1 of 2 lines"));
    assert_eq!(fake.requests().len(), before);
}

#[test]
fn signed_in_shows_presence_and_shares_through_fabric() {
    let fake = fleet_fake();
    let peers = fleet(
        "f1",
        "Wing One",
        vec![line(
            "test-hauler",
            "Test Hauler",
            Some("pilot-a"),
            2,
            "Cargo",
        )],
        json!({"visibility": "peers"}),
    );
    fake.on(
        &format!("GET {P}/fleets/f1"),
        200,
        json!({"type": "Fleet", "data": peers}),
    );
    fake.on(
        &format!("PATCH {P}/fleets/f1"),
        200,
        json!({"type": "Fleet", "data": peers}),
    );
    fake.on(
        &format!("POST {P}/fleets/f1/share"),
        200,
        json!({"type": "FleetShare", "data": {
            "fleet": peers,
            "published": {"peers": true, "groups": ["g1"], "public": false}
        }}),
    );
    let mut h = harness(screen(), &fake, signed_in());
    settle(&mut h, "presence", |h| has_text(h, "Flying Test Scout"));
    assert!(has_label(&h, "you · online"));
    assert!(has_text(&h, "Flying Test Scout · Exploration (autodetect)"));
    assert!(has_label(&h, "sharing → groups"));
    assert!(has_label(&h, "1 mesh peer online"));
    assert!(has_label(&h, "OtherPilot · Test Hauler"));
    assert_eq!(gets(&fake, &format!("{P}/groups")).len(), 1);

    settle(&mut h, "fleet list", |h| has_label(h, "Wing One"));
    h.get_by_label("Wing One").click();
    settle(&mut h, "share button", |h| has_label(h, "Share now"));
    assert!(has_label(&h, "Visibility"));
    h.get_by_label("Share now").click();
    settle(&mut h, "share notice", |h| {
        has_label(h, "Shared to peers · 1 group(s)")
    });
    let patch = sent(&fake, "PATCH", &format!("{P}/fleets/f1"));
    assert_eq!(
        patch[0].1,
        Some(json!({"name": "Wing One", "visibility": "peers", "groupIds": []}))
    );
    let share = sent(&fake, "POST", &format!("{P}/fleets/f1/share"));
    assert_eq!(
        share[0].1,
        Some(json!({"visibility": "peers", "groupIds": [], "includeExport": true}))
    );
    h.get_by_label("Browse Test Group fleets").click();
    h.run_steps(2);
    assert_eq!(navigations(&h), vec!["/groups/g1".to_string()]);

    // Presence refreshes every 30 s, not every frame.
    idle(&mut h);
    assert_eq!(gets(&fake, &format!("{P}/presence/roster")).len(), 1);
}

#[test]
fn offline_mode_keeps_fleets_but_drops_sharing_and_presence() {
    let fake = fleet_fake();
    let mut g = signed_in();
    g.offline = true;
    let mut h = harness(screen(), &fake, g);
    open_wing(&mut h);
    assert!(gets(&fake, &format!("{P}/presence")).is_empty());
    assert!(gets(&fake, &format!("{P}/groups")).is_empty());
    assert!(!has_label(&h, "Share now") && !has_label(&h, "Save private"));
    assert!(!has_text(&h, "Unlock your identity"));
    assert!(has_label(&h, "Save"));
}

#[test]
fn create_then_add_bump_and_remove_ships() {
    let fake = fleet_fake();
    let empty = fleet("f2", "Ops", vec![], json!({}));
    let one = fleet(
        "f2",
        "Ops",
        vec![line(
            "test-scout",
            "Test Scout",
            Some("pilot-a"),
            1,
            "Exploration",
        )],
        json!({"ownerCount": 1}),
    );
    fake.on(
        &format!("POST {P}/fleets"),
        200,
        json!({"type": "Fleet", "data": empty}),
    );
    fake.on(
        &format!("GET {P}/fleets/f2"),
        200,
        json!({"type": "Fleet", "data": empty}),
    );
    fake.on(
        &format!("POST {P}/fleets/f2/ships"),
        200,
        json!({"type": "Fleet", "data": one}),
    );
    let mut h = harness(screen(), &fake, gates());
    settle(&mut h, "fleet list", |h| has_label(h, "Wing One"));

    h.get_by_label("New fleet").click();
    settle(&mut h, "created", |h| {
        has_label(h, "Created “Ops”: add ships from the catalog") && has_label(h, "No ships yet")
    });
    let created = sent(&fake, "POST", &format!("{P}/fleets"));
    assert_eq!(
        created[0].1,
        Some(json!({"custom": true, "name": "My fleet", "ships": [], "visibility": "private"}))
    );
    assert!(gets(&fake, P).contains(&format!("{P}/fleets/f2")));

    input(&h, "optional pilot handle").focus();
    h.run_steps(1);
    input(&h, "optional pilot handle").type_text("pilot-a");
    h.run_steps(2);
    h.get_by_label("Test Scout").click();
    settle(&mut h, "ship added", |h| has_label(h, "×1"));
    let ops = sent(&fake, "POST", &format!("{P}/fleets/f2/ships"));
    let add = ops[0].1.clone().unwrap();
    assert_eq!(add["slug"], "test-scout");
    assert_eq!(add["owner"], "pilot-a");
    assert_eq!(add["count"], 1);
    assert_eq!(add["type"], "Exploration");

    // The +/- buttons are named for screen readers, not just "+" (review
    // finding 17, item 6).
    assert!(h.query_by_label("+").is_none());
    h.get_by_label("One fewer Test Scout");
    h.get_by_label("One more Test Scout").click();
    settle(&mut h, "bump sent", |_| {
        sent(&fake, "POST", &format!("{P}/fleets/f2/ships")).len() == 2
    });
    settle(&mut h, "bump answered", |h| {
        h.query_by_label("Remove").is_some()
    });
    h.get_by_label("Remove").click();
    settle(&mut h, "remove sent", |_| {
        sent(&fake, "POST", &format!("{P}/fleets/f2/ships")).len() == 3
    });
    let ops = sent(&fake, "POST", &format!("{P}/fleets/f2/ships"));
    assert_eq!(ops[1].1.as_ref().unwrap()["count"], 2);
    let rm = ops[2].1.clone().unwrap();
    assert_eq!(rm["remove"], true);
    assert_eq!(rm["slug"], "test-scout");
    assert_eq!(rm["owner"], "pilot-a");
}

fn picked_id<S>(h: &H<S>) -> u64 {
    h.state()
        .env
        .actions
        .iter()
        .find_map(|a| match a {
            Action::Pick { id, kind } => {
                assert_eq!(*kind, PickKind::File);
                Some(*id)
            }
            _ => None,
        })
        .expect("a pick request")
}

#[test]
fn import_reads_the_picked_file_and_posts_it() {
    let fake = fleet_fake();
    let imported = fleet(
        "f3",
        "Test Export",
        vec![
            line(
                "test-assault",
                "Test Assault",
                Some("pilot-a"),
                1,
                "Gunship",
            ),
            line("test-hauler", "Test Hauler", Some("pilot-a"), 1, "Cargo"),
        ],
        json!({"source": "starjump", "sourceFile": "starjump-pilot-a.json"}),
    );
    fake.on(
        &format!("POST {P}/fleets"),
        200,
        json!({"type": "Fleet", "data": imported}),
    );
    fake.on(
        &format!("GET {P}/fleets/f3"),
        200,
        json!({"type": "Fleet", "data": imported}),
    );
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("starjump-pilot-a.json");
    std::fs::write(
        &good,
        json!({"type": "starjumpFleetviewer", "version": 2, "name": "Test Export",
        "backgroundImageBase64": "AAAA",
        "canvasItems": [
            {"itemType": "SHIP", "shipSlug": "test-assault", "defaultText": "Test Assault"},
            {"itemType": "SHIP", "shipSlug": "test-hauler", "defaultText": "Test Hauler"}
        ]})
        .to_string(),
    )
    .unwrap();
    let bad = dir.path().join("notes.json");
    std::fs::write(&bad, r#"{"hello": 1}"#).unwrap();

    let mut h = harness(screen(), &fake, gates());
    settle(&mut h, "fleet list", |h| has_label(h, "Wing One"));
    h.get_by_label("Import JSON…").click();
    h.run_steps(1);
    let id = picked_id(&h);

    // Another screen's pick is not ours.
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id: id + 1000,
        paths: vec![good.to_string_lossy().into_owned()],
    });
    idle(&mut h);
    assert!(sent(&fake, "POST", &format!("{P}/fleets")).is_empty());

    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id,
        paths: vec![good.to_string_lossy().into_owned()],
    });
    settle(&mut h, "imported", |h| {
        has_label(h, "Imported “Test Export” · 2 ships") && has_label(h, "Test Assault")
    });
    let posts = sent(&fake, "POST", &format!("{P}/fleets"));
    assert_eq!(posts.len(), 1);
    let body = posts[0].1.clone().unwrap();
    assert_eq!(body["sourceFile"], "starjump-pilot-a.json");
    assert_eq!(body["json"]["backgroundImageBase64"], "");
    assert_eq!(body["json"]["canvasItems"].as_array().unwrap().len(), 2);
    assert!(
        body.get("name").is_none(),
        "the sidecar names it, as for Electron"
    );

    // A file that is not an export never reaches the sidecar.
    h.get_by_label("Import JSON…").click();
    h.run_steps(1);
    let id2 = h
        .state()
        .env
        .actions
        .iter()
        .filter_map(|a| match a {
            Action::Pick { id, .. } => Some(*id),
            _ => None,
        })
        .next_back()
        .unwrap();
    assert_ne!(id2, id);
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id: id2,
        paths: vec![bad.to_string_lossy().into_owned()],
    });
    settle(&mut h, "import error", |h| {
        has_text(h, "not a Starjump / FleetViewer export")
    });
    assert_eq!(sent(&fake, "POST", &format!("{P}/fleets")).len(), 1);

    // A cancelled picker does nothing.
    h.state_mut().screen.on_shell(&ShellEvent::Picked {
        id: id2,
        paths: vec![],
    });
    idle(&mut h);
    assert_eq!(sent(&fake, "POST", &format!("{P}/fleets")).len(), 1);
}

#[test]
fn delete_asks_first() {
    let fake = fleet_fake();
    fake.on(
        &format!("DELETE {P}/fleets/f1"),
        200,
        json!({"success": true}),
    );
    let mut h = harness(screen(), &fake, gates());
    open_wing(&mut h);
    h.get_by_label("Delete").click();
    h.run_steps(2);
    assert!(has_label(&h, "Delete this fleet from local storage?"));
    assert!(sent(&fake, "DELETE", P).is_empty());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(!has_label(&h, "Yes, delete"));
    h.get_by_label("Delete").click();
    h.run_steps(2);
    h.get_by_label("Yes, delete").click();
    settle(&mut h, "deleted", |h| has_label(h, "Fleet deleted"));
    assert_eq!(sent(&fake, "DELETE", P)[0].0, format!("{P}/fleets/f1"));
    assert!(has_text(&h, "Select a fleet, create a custom one"));
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Toast(t) if t.kind == ToastKind::Success)));
}

#[test]
fn scopes_samples_and_errors() {
    let fake = fleet_fake();
    fake.on(
        &format!("GET {P}/fleets/samples"),
        200,
        json!({"type": "Collection", "data": [
            {"name": "starjump-pilot-a.json", "shipCount": 4, "uniqueShips": 3}
        ]}),
    );
    fake.on(
        &format!("POST {P}/fleets"),
        400,
        json!({"error": "export contains no SHIP items", "code": "EMPTY_FLEET"}),
    );
    let mut h = harness(screen(), &fake, gates());
    settle(&mut h, "samples", |h| has_label(h, "starjump-pilot-a"));
    h.get_by_label("Public").click();
    settle(&mut h, "public scope", |_| {
        gets(&fake, P).contains(&format!("{P}/fleets?scope=public"))
    });
    h.get_by_label("starjump-pilot-a").click();
    settle(&mut h, "error shown", |h| {
        has_label(h, "export contains no SHIP items")
    });
    assert_eq!(
        sent(&fake, "POST", &format!("{P}/fleets"))[0].1,
        Some(json!({"sample": "starjump-pilot-a.json"}))
    );
    // Refresh reloads the list and the samples.
    let lists = gets(&fake, &format!("{P}/fleets?")).len();
    h.get_by_label("Refresh").click();
    settle(&mut h, "refreshed", |_| {
        gets(&fake, &format!("{P}/fleets?")).len() > lists
    });
}

#[test]
fn no_sidecar_shows_an_empty_state() {
    let mut h = harness_full(screen(), Remote::offline(), FakeLocal::new(), gates());
    h.run_steps(3);
    assert!(has_label(&h, "Fleets need the sidecar"));

    // A sidecar that stops answering (503) shows the same.
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/fleets"),
        503,
        json!({"error": "sidecar not running"}),
    );
    let mut h = harness(screen(), &fake, gates());
    settle(&mut h, "empty state", |h| {
        has_label(h, "Fleets need the sidecar")
    });
}

#[test]
fn the_empty_list_sits_under_its_title_inside_the_column() {
    let fake = FakeTransport::new();
    for path in ["fleets", "fleets/samples"] {
        fake.on(
            &format!("GET {P}/{path}"),
            200,
            json!({"type": "Collection", "data": []}),
        );
    }
    fake.on(&format!("GET {P}/ships"), 200, catalog());
    let mut h = harness(screen(), &fake, gates());
    let empty = "No fleets yet. Create one or import a Starjump JSON.";
    settle(&mut h, "empty list", |h| has_label(h, empty));
    let r = h.get_by_label(empty).rect();
    // The list column is 320 pt wide from the left edge; the message used to
    // sit beside the panel title and stretch the column past it.
    assert!(r.left() < 60.0, "message starts at {r:?}, beside the title");
    assert!(
        r.right() <= 340.0,
        "message {r:?} runs past the 320 pt column"
    );
}
