//! The user's own presence and the account switch.

use crate::identity::{AccountPage, IdentityChip, Section};
use crate::ui_tests::{
    click, dir_with_identity, harness, has_request, keys_in, settle, signed_in, type_into,
    unlocked_account, wait_label,
};
use egui_kittest::kittest::Queryable;
use gc_screen::testing::FakeTransport;
use gc_screen::{Identity, Screen, ShellEvent, P};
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

const NEW_PK: &str = "03bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn stored(dir: &std::path::Path) -> Value {
    let f = std::fs::read(dir.join(crate::keyfile::FILE_NAME)).unwrap();
    serde_json::from_slice(&f).unwrap()
}

/// The shell reports `pubkey` in use (or locked); one frame of the chip.
fn shell_reports(keys: &Arc<crate::keys::Keys>, pubkey: Option<&str>) {
    let mut chip = IdentityChip::new(keys.clone());
    chip.on_shell(&ShellEvent::IdentityChanged);
    let mut g = signed_in();
    g.identity = pubkey.map(|p| Identity {
        pubkey: p.into(),
        nickname: None,
    });
    harness(chip, &FakeTransport::new(), g);
}

#[test]
fn switching_the_account_asks_the_password_and_saves_only_after_the_unlock() {
    let d = dir_with_identity();
    let before = stored(d.path());
    let keys = keys_in(d.path());
    let fake = FakeTransport::new();
    let page = AccountPage::new(keys.clone(), Section::Keys);
    let mut h = harness(page, &fake, signed_in());
    // Nothing to switch to yet, so no password field and no button.
    assert!(h.query_by_label("Switch account").is_none());
    type_into(&mut h, "Account number", "x");
    assert!(h.query_by_label("Switch account").is_none());
    type_into(&mut h, "Account number", "3");
    h.get_by_label_contains("published under the new key too");
    type_into(&mut h, "Password for the switch", "not-the-password");
    click(&mut h, "Switch account");
    for _ in 0..300 {
        h.step();
        if h.query_by_label_contains("Could not decrypt").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.get_by_label_contains("Could not decrypt");
    assert!(unlocked_account(h.state()).is_none());

    type_into(&mut h, "Password for the switch", "test-password-only");
    click(&mut h, "Switch account");
    settle(&mut h, "unlock", |st| unlocked_account(st).is_some());
    let regtest = Some("regtest".to_string());
    assert_eq!(unlocked_account(h.state()), Some((Some(3), regtest)));
    // The shell has not confirmed yet: the file still names the old account.
    assert_eq!(stored(d.path()), before);

    shell_reports(&keys, Some(NEW_PK));
    let after = stored(d.path());
    assert_eq!(after["account"], 3);
    assert_eq!(after["pubkey"], NEW_PK);
    // The sealed secret is untouched; the old account can be found again.
    for k in ["ciphertext", "iv", "tag", "kdf"] {
        assert_eq!(after[k], before[k], "{k}");
    }
    assert_eq!(after["accounts"][0]["pubkey"], before["pubkey"]);
    assert_eq!(after["accounts"][1]["pubkey"], NEW_PK);
    assert_eq!(keys.summary().unwrap().account, Some(3));

    h.step();
    h.step();
    click(&mut h, "Choose Account 0 · regtest");
    let n = h.get_by_label("Account number").value();
    assert_eq!(n.as_deref(), Some("0"));
}

#[test]
fn a_lock_or_another_unlock_drops_a_waiting_switch() {
    let d = dir_with_identity();
    let before = stored(d.path());
    let keys = keys_in(d.path());
    keys.expect_switch(5, "signet".into());
    shell_reports(&keys, None);
    shell_reports(&keys, Some(NEW_PK));
    assert_eq!(stored(d.path()), before);

    keys.expect_switch(5, "signet".into());
    let pw = zeroize::Zeroizing::new("test-password-only".to_string());
    drop(keys.unlock(&egui::Context::default(), pw));
    shell_reports(&keys, Some(NEW_PK));
    assert_eq!(stored(d.path()), before);
}
