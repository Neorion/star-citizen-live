//! Private notes and groups in common on the profile page.

use super::profile::{own, page, peer_fake, PK2};
use super::*;

fn note(extra: Value) -> Value {
    let mut n = json!({"id": "note-1", "subject": &PK2[2..], "subjectHandle": "OtherPilot",
        "body": "Flies well.", "author": &PK[2..], "updatedAt": "2026-06-01T10:00:00.000Z",
        "revision": 1, "visibility": "private", "inbound": false, "profilePinned": false});
    for (k, v) in extra.as_object().unwrap() {
        n[k] = v.clone();
    }
    n
}

fn fake_with(notes: Vec<Value>) -> Arc<FakeTransport> {
    let f = peer_fake();
    f.on(
        &format!("GET {P}/notes?subject={PK2}"),
        200,
        json!({"type": "Collection", "data": notes}),
    );
    f.on(
        &format!("GET {P}/groups"),
        200,
        json!({"type": "Collection", "data": [
            {"id": "g1", "name": "Test Group", "members": [PK, PK2]},
            {"id": "g2", "name": "Only Me", "members": [PK]},
            {"id": "g3", "name": "Only Them", "members": [PK2]}
        ]}),
    );
    f
}

/// Tall enough for the whole page: a click needs the button on screen.
fn tall(id: &str, fake: &Arc<FakeTransport>, g: Gates) -> H<Boxed> {
    let mut h = harness(page(id), fake, g);
    h.set_size(egui::vec2(1280.0, 3200.0));
    h
}

fn click(h: &mut H<Boxed>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(2);
}

fn posts(f: &FakeTransport) -> usize {
    sent(f, "POST", "/").len() + sent(f, "PUT", "/").len()
}

#[test]
fn groups_in_common_and_claimed_handle() {
    let fake = fake_with(vec![]);
    fake.on(
        &format!("GET {P}/rsi/citizens/TestHandle"),
        200,
        json!({"data": {"handle": "TestHandle"}, "ownership": {"verified": false}}),
    );
    let mut h = tall(PK2, &fake, signed_in());
    settle(&mut h, "groups", |h| has_label(h, "Test Group"));
    assert!(!has_label(&h, "Only Me") && !has_label(&h, "Only Them"));
    settle(&mut h, "claimed", |h| has_label(h, "claimed"));
    click(&mut h, "Test Group");
    assert_eq!(navigations(&h), vec!["/groups/g1".to_string()]);
}

#[test]
fn a_note_is_written_and_survives_a_failed_save() {
    let fake = fake_with(vec![]);
    fake.on(
        &format!("POST {P}/notes"),
        400,
        json!({"error": "Too many notes"}),
    );
    let mut h = tall(PK2, &fake, signed_in());
    settle(&mut h, "empty", |h| has_label(h, "No notes yet."));
    h.get_by_label("New note").focus();
    h.run_steps(1);
    h.get_by_label("New note").type_text("Test text");
    h.run_steps(2);
    click(&mut h, "Save note");
    settle(&mut h, "error", |h| has_label(h, "Too many notes"));
    assert_eq!(
        h.get_by_label("New note").value().as_deref(),
        Some("Test text")
    );

    fake.on(
        &format!("POST {P}/notes"),
        200,
        json!({"data": note(json!({}))}),
    );
    click(&mut h, "Save note");
    settle(&mut h, "cleared", |h| {
        h.get_by_label("New note")
            .value()
            .unwrap_or_default()
            .is_empty()
    });
    assert_eq!(
        sent(&fake, "POST", &format!("{P}/notes"))[1].1,
        Some(json!({"subject": PK2, "handle": "OtherPilot", "body": "Test text"}))
    );
}

#[test]
fn sharing_and_pinning_need_a_second_click_that_names_the_receivers() {
    let fake = fake_with(vec![note(json!({}))]);
    let share = format!("{P}/notes/note-1/share");
    let pin = format!("{P}/notes/note-1/pin");
    fake.on(&format!("POST {share}"), 200, json!({"data": {}}));
    fake.on(&format!("POST {pin}"), 200, json!({"data": {}}));
    let mut h = tall(PK2, &fake, signed_in());
    settle(&mut h, "note", |h| {
        has_label(h, "Flies well.") && has_label(h, "Test Group")
    });
    // The sidecar refuses edits of notes stored under the bare key.
    assert!(!has_label(&h, "Edit"));

    click(&mut h, "Share…");
    // Only groups the user is in.
    assert!(has_label(&h, "Group Only Me") && !has_label(&h, "Group Only Them"));
    click(&mut h, "Group Test Group");
    assert!(has_text(
        &h,
        "Everyone in the group Test Group will get this note."
    ));
    assert_eq!(posts(&fake), 0);
    click(&mut h, "Send to Test Group");
    settle(&mut h, "shared", |h| has_text(h, "Handed to the network"));
    assert_eq!(
        sent(&fake, "POST", &share)[0].1,
        Some(json!({"scope": "group", "groupId": "g1"}))
    );

    click(&mut h, "Share…");
    click(&mut h, "OtherPilot, who it is about");
    assert!(has_text(&h, "the person this note is about, will get it"));
    fake.on(&format!("POST {share}"), 403, json!({"error": "refused"}));
    click(&mut h, "Send to OtherPilot");
    settle(&mut h, "refused", |h| has_label(h, "refused"));
    assert_eq!(
        sent(&fake, "POST", &share)[1].1,
        Some(json!({"scope": "peer", "peerPubkey": PK2}))
    );
    click(&mut h, "Cancel");

    click(&mut h, "Pin to public profile…");
    assert!(has_text(&h, "Members of every group you are in"));
    assert!(sent(&fake, "POST", &pin).is_empty());
    click(&mut h, "Pin for all my groups");
    settle(&mut h, "pinned", |h| has_text(h, "Pinned. Your groups"));
    assert_eq!(
        sent(&fake, "POST", &pin)[0].1,
        Some(json!({"pinned": true}))
    );
}

#[test]
fn received_notes_are_read_only_and_local_ones_editable() {
    let fake = fake_with(vec![
        note(json!({"id": "note-2", "body": "From a peer.", "inbound": true, "author": &PK2[2..]})),
        note(json!({"author": "local", "profilePinned": true})),
    ]);
    fake.on(&format!("PUT {P}/notes/note-1"), 200, json!({"data": {}}));
    fake.on(
        &format!("POST {P}/notes/note-1/pin"),
        200,
        json!({"data": {}}),
    );
    let mut h = tall(PK2, &fake, signed_in());
    settle(&mut h, "notes", |h| has_label(h, "From a peer."));
    // One set of buttons for two notes.
    assert!(has_label(&h, "received"));
    click(&mut h, "Edit");
    h.get_by_label("Edit note").focus();
    h.run_steps(1);
    h.get_by_label("Edit note").type_text("!");
    h.run_steps(2);
    click(&mut h, "Save changes");
    settle(&mut h, "saved", |h| has_label(h, "Edit"));
    let body = sent(&fake, "PUT", &format!("{P}/notes/note-1"))[0]
        .1
        .clone()
        .unwrap();
    assert!(body["body"].as_str().unwrap().contains('!'));
    click(&mut h, "Unpin");
    settle(&mut h, "unpinned", |h| has_text(h, "can keep it"));
}

#[test]
fn own_profile_lists_my_notes_and_signed_out_has_none() {
    let fake = FakeTransport::new();
    fake.on(&format!("GET {P}/profiles/{PK}"), 200, own());
    fake.on(&format!("GET {P}/groups"), 200, json!({"data": []}));
    fake.on(
        &format!("GET {P}/notes?mine=1"),
        200,
        json!({"data": [note(json!({}))]}),
    );
    let mut h = tall(PK, &fake, signed_in());
    settle(&mut h, "my notes", |h| has_text(h, "about OtherPilot"));
    assert!(!has_label(&h, "New note"));

    let fake = fake_with(vec![note(json!({}))]);
    let mut h = tall(PK2, &fake, gates());
    settle(&mut h, "profile", |h| has_label(h, "Test bio."));
    idle(&mut h);
    assert!(!has_label(&h, "Private notes"));
    assert!(gets(&fake, &format!("{P}/notes")).is_empty());
}

#[test]
fn a_64_hex_route_finds_the_person_under_the_full_key() {
    let fake = fake_with(vec![note(json!({}))]);
    let empty = |pk: &str| {
        json!({"data": {"pubkey": pk, "self": false, "peer": null, "presence": null,
            "profile": {"nickname": null, "pubkey": pk}}})
    };
    let bare = &PK2[2..];
    let other = format!("02{bare}");
    fake.on(&format!("GET {P}/profiles/{bare}"), 200, empty(bare));
    fake.on(&format!("GET {P}/profiles/{other}"), 200, empty(&other));
    let mut h = tall(bare, &fake, signed_in());
    settle(&mut h, "full profile", |h| {
        has_label(h, "Test bio.") && has_label(h, "Flies well.") && has_label(h, "Test Group")
    });
}

#[test]
fn keys_match_in_either_form() {
    use crate::notes::groups_with;
    let g = json!([{"id": "g1", "name": "Test Group", "members": [&PK[2..], PK2]}]);
    assert_eq!(groups_with(&g, PK, Some(&PK2[2..])).len(), 1);
    assert!(groups_with(&g, PK, Some("02cc")).is_empty());

    // My own key in the short form is still me.
    let fake = FakeTransport::new();
    let mut d = own();
    d["data"]["pubkey"] = json!(&PK[2..]);
    d["data"]["self"] = json!(false);
    d["data"]["profile"]["nickname"] = json!("TestPilot");
    fake.on(&format!("GET {P}/profiles/{PK}"), 200, d);
    fake.on(&format!("GET {P}/groups"), 200, g);
    fake.on(&format!("GET {P}/notes?mine=1"), 200, json!({"data": []}));
    let mut h = tall(PK, &fake, signed_in());
    settle(&mut h, "me", |h| {
        has_label(h, "you") && has_label(h, "My notes")
    });
}
