//! The user's own presence and the account switch.

use crate::identity::{AccountPage, Section};
use crate::ui_tests::{
    click, harness, has_request, keys_in, settle, signed_in, type_into, wait_label,
};
use egui_kittest::kittest::Queryable;
use gc_screen::testing::FakeTransport;
use gc_screen::P;
use serde_json::{json, Value};
use std::sync::Arc;

type H = egui_kittest::Harness<'static, crate::ui_tests::St<AccountPage>>;

fn presence_fake(settings: Value) -> Arc<FakeTransport> {
    let me = signed_in().identity.unwrap().pubkey;
    let fake = FakeTransport::new();
    fake.on("GET /settings", 200, json!({ "settings": {} }));
    fake.on(
        &format!("GET {P}/presence"),
        200,
        json!({ "data": {
            "online": true, "settings": settings,
            "presence": { "online": true, "statusText": "busy", "ship": { "name": "Test Hauler" } },
            "shipOverride": { "slug": "test-hauler", "name": "Test Hauler" },
            "locationOverride": { "slug": "__none__", "cleared": true }
        } }),
    );
    fake.on(&format!("PUT {P}/presence"), 200, json!({ "data": {} }));
    fake.on(
        &format!("PUT {P}/presence/ship"),
        200,
        json!({ "data": {} }),
    );
    fake.on(
        &format!("GET {P}/groups"),
        200,
        // Members in the short key form too.
        json!({ "data": [
            { "id": "g1", "name": "Test Group", "members": [&me[2..]] },
            { "id": "g2", "name": "Second Group", "members": [me] },
            { "id": "g3", "name": "Not Mine", "members": ["02aa"] }
        ] }),
    );
    fake
}

fn privacy(fake: &Arc<FakeTransport>) -> (tempfile::TempDir, H) {
    let d = tempfile::tempdir().unwrap();
    let page = AccountPage::new(keys_in(d.path()), Section::Privacy);
    let mut h = harness(page, fake, signed_in());
    wait_label(&mut h, "Share my online status");
    (d, h)
}

/// The body of the last PUT once `n` were sent.
fn put(h: &mut H, fake: &FakeTransport, path: &str, n: usize) -> Value {
    let path = format!("{P}{path}");
    let puts = || -> Vec<Value> {
        fake.requests()
            .into_iter()
            .filter(|(m, p, _)| m == "PUT" && *p == path)
            .filter_map(|r| r.2)
            .collect()
    };
    settle(h, "put", |_| puts().len() >= n);
    for _ in 0..20 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    puts().pop().unwrap()
}

#[test]
fn presence_says_what_others_see() {
    let fake = presence_fake(json!({ "sharePresence": true, "presenceVisibility": "peers" }));
    let (_d, mut h) = privacy(&fake);
    h.get_by_label("Others see: online · Test Hauler · busy");
    click(&mut h, "Nobody");
    let b = put(&mut h, &fake, "/presence", 1);
    assert_eq!(b, json!({ "presenceVisibility": "private" }));

    let fake = presence_fake(json!({ "sharePresence": false, "presenceVisibility": "peers" }));
    let (_d, h) = privacy(&fake);
    h.get_by_label("Nobody else sees your status.");
}

#[test]
fn choosing_groups_never_widens_by_accident() {
    let fake = presence_fake(json!({ "sharePresence": true, "presenceVisibility": "groups" }));
    let (_d, mut h) = privacy(&fake);
    click(&mut h, "Only these groups");
    wait_label(&mut h, "Test Group");
    assert!(h.query_by_label("Not Mine").is_none());
    h.get_by_label("Until you tick a group, all your groups see it.");
    assert!(has_request(&fake, "PUT", &format!("{P}/presence")).is_none());
    click(&mut h, "Test Group");
    let b = put(&mut h, &fake, "/presence", 1);
    assert_eq!(b, json!({ "presenceGroupIds": ["g1"] }));

    // The last ticked group can't be unticked: an empty list means all.
    let fake = presence_fake(
        json!({ "sharePresence": true, "presenceVisibility": "groups",
        "presenceGroupIds": ["g1"] }),
    );
    let (_d, mut h) = privacy(&fake);
    wait_label(&mut h, "Test Group");
    click(&mut h, "Test Group");
    assert!(has_request(&fake, "PUT", &format!("{P}/presence")).is_none());
    click(&mut h, "Second Group");
    let b = put(&mut h, &fake, "/presence", 1);
    assert_eq!(b, json!({ "presenceGroupIds": ["g1", "g2"] }));
}

#[test]
fn status_text_can_be_cleared_and_survives_a_failure() {
    let fake = presence_fake(json!({ "presenceStatusText": "busy" }));
    fake.on(
        &format!("PUT {P}/presence"),
        500,
        json!({ "error": "not saved" }),
    );
    let (_d, mut h) = privacy(&fake);
    type_into(&mut h, "Status message", "back soon");
    click(&mut h, "Save status");
    wait_label(&mut h, "not saved");
    let v = h.get_by_label("Status message").value();
    assert_eq!(v.as_deref(), Some("back soon"));

    h.get_by_label("Status message").focus();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.key_press(egui::Key::Backspace);
    h.step();
    click(&mut h, "Save status");
    let b = put(&mut h, &fake, "/presence", 2);
    assert_eq!(b, json!({ "presenceStatusText": "" }));
}

#[test]
fn ship_and_places_go_back_to_automatic() {
    let fake = presence_fake(json!({}));
    let (_d, mut h) = privacy(&fake);
    // One button for the ship; the location is cleared by hand, so it has one too.
    let first = h.get_all_by_label("Autodetect").next().unwrap();
    first.click();
    h.step();
    let b = put(&mut h, &fake, "/presence/ship", 1);
    assert_eq!(b, json!({ "autodetect": true }));
    h.get_all_by_label("Autodetect").nth(1).unwrap().click();
    h.step();
    let b = put(&mut h, &fake, "/presence", 1);
    assert_eq!(b, json!({ "locationOverrideSlug": null }));
}
