//! Headless egui tests against the fake sidecar (`gc_screen::testing`).
//! Every key here is a published test vector (BIP39 "abandon … about").

use crate::keys::Keys;
use crate::network::PeersView;
use crate::notifications::{Bell, BroadcastBanner, NotificationsPage};
use crate::onboarding::{Onboarding, Step, PREF_SKIP};
use crate::settings::{Kind, SettingsSection};
use crate::wallet::{SendStep, WalletTab};
use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_screen::testing::{FakeLocal, FakeTransport, TestEnv};
use gc_screen::{Action, Gates, Identity, Screen, P};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn expected() -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{FIX}/expected.json")).unwrap()).unwrap()
}

/// A key folder holding the Electron-made test identity (same file format).
fn dir_with_identity() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::copy(
        format!("{FIX}/electron-identity.json"),
        d.path().join(crate::keyfile::FILE_NAME),
    )
    .unwrap();
    d
}

fn keys_in(dir: &Path) -> Arc<Keys> {
    Keys::new(dir.to_path_buf(), Vec::new())
}

struct St<S> {
    screen: S,
    env: TestEnv,
    themed: bool,
}

fn harness<S: Screen + 'static>(
    screen: S,
    fake: &Arc<FakeTransport>,
    gates: Gates,
) -> Harness<'static, St<S>> {
    let mut env = TestEnv::new(FakeLocal::new(), fake.remote());
    env.gates = gates;
    let mut h = Harness::builder()
        .with_size(vec2(1000.0, 1600.0))
        .build_ui_state(
            |ui, st: &mut St<S>| {
                // The kit's fonts take effect on the next frame.
                if !st.themed {
                    gc_ui_kit::theme::apply(ui.ctx());
                    st.themed = true;
                    return;
                }
                let mut cx = st.env.cx();
                st.screen.show(ui, &mut cx);
            },
            St {
                screen,
                env,
                themed: false,
            },
        );
    h.step();
    h.step();
    h
}

fn up() -> Gates {
    Gates {
        sidecar_up: true,
        ..Gates::default()
    }
}

fn signed_in() -> Gates {
    Gates {
        sidecar_up: true,
        identity: Some(Identity {
            pubkey: "02df008d546bf3138f3a4e6bf73f262bb167eba6508734f5a78c02ed5a04788574".into(),
            nickname: None,
        }),
        ..Gates::default()
    }
}

/// Step frames until `done` holds (answers come from worker threads).
fn settle<S>(h: &mut Harness<'static, St<S>>, what: &str, mut done: impl FnMut(&St<S>) -> bool) {
    for _ in 0..1500 {
        h.step();
        if done(h.state()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

fn has_request(f: &FakeTransport, method: &str, path: &str) -> Option<Option<Value>> {
    f.requests()
        .into_iter()
        .find(|(m, p, _)| m == method && p == path)
        .map(|(_, _, b)| b)
}

/// Focus a field, select what is there and type over it.
fn type_into<S>(h: &mut Harness<'static, St<S>>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.step();
    h.event(egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    });
    h.step();
    h.get_by_label(label).type_text(text);
    h.step();
}

fn click<S>(h: &mut Harness<'static, St<S>>, label: &str) {
    h.get_by_label(label).click();
    h.step();
    h.step();
}

fn unlocked_xprv<S>(st: &St<S>) -> Option<String> {
    st.env.actions.iter().find_map(|a| match a {
        Action::Unlock { xprv, .. } => {
            // The key travels in a wiping type.
            let z: &Zeroizing<String> = xprv;
            Some(z.to_string())
        }
        _ => None,
    })
}

// ------------------------------------------------------------ onboarding

#[test]
fn onboarding_blocks_until_skipped_and_remembers_it() {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeTransport::new();
    let mut h = harness(Onboarding::new(keys_in(d.path())), &fake, Gates::default());
    assert!(h.state().screen.blocking(&Gates::default()));
    // Sidecar down: making keys is off, local-only stays possible.
    h.get_by_label_contains("sidecar is not running");
    click(&mut h, "Create new identity");
    assert_eq!(h.state().screen.step(), Some(Step::Choice));
    click(&mut h, "Continue without an identity");
    assert!(h.state().env.prefs.bool(PREF_SKIP));
    assert!(!h.state().screen.blocking(&Gates::default()));

    // A fresh start with the saved choice does not block.
    let mut env = TestEnv::new(FakeLocal::new(), fake.remote());
    env.prefs.set(PREF_SKIP, Value::Bool(true));
    let mut again = Onboarding::new(keys_in(d.path()));
    let ctx = egui::Context::default();
    gc_ui_kit::theme::apply(&ctx);
    ctx.run_ui(Default::default(), |_| {})
        .textures_delta
        .clear();
    ctx.run_ui(Default::default(), |ui| again.show(ui, &mut env.cx()))
        .textures_delta
        .clear();
    assert!(!again.blocking(&Gates::default()));
    assert!(fake.requests().is_empty());
}

#[test]
fn onboarding_create_stores_key_unlocks_and_unblocks() {
    let d = tempfile::tempdir().unwrap();
    let e = expected();
    let fake = FakeTransport::new();
    fake.on(
        &format!("POST {P}/identity/derive"),
        200,
        json!({ "type": "IdentityKeys", "data": {
            "mnemonic": e["mnemonic"], "xprv": e["xprv"], "xpub": e["xpub"],
            "pubkey": e["pubkey"], "network": "regtest" } }),
    );
    let keys = keys_in(d.path());
    let mut h = harness(Onboarding::new(keys.clone()), &fake, up());
    click(&mut h, "Create new identity");
    type_into(&mut h, "Password (min 8 characters)", "test-password-only");
    type_into(&mut h, "Confirm password", "test-password-only");
    click(&mut h, "Create identity");
    settle(&mut h, "unlock after create", |st| {
        unlocked_xprv(st).is_some()
    });
    assert_eq!(unlocked_xprv(h.state()).as_deref(), e["xprv"].as_str());
    assert_eq!(
        has_request(&fake, "POST", &format!("{P}/identity/derive")),
        Some(Some(json!({ "create": true })))
    );
    assert!(d.path().join(crate::keyfile::FILE_NAME).exists());
    assert_eq!(
        keys.summary().unwrap().pubkey,
        e["pubkey"].as_str().unwrap()
    );
    // The seed backup holds the gate even once the shell is unlocked.
    assert_eq!(h.state().screen.step(), Some(Step::Backup));
    assert!(h.state().screen.blocking(&signed_in()));
    h.get_by_label("12. about");
    click(
        &mut h,
        "I wrote down my seed phrase and understand it cannot be shown again.",
    );
    click(&mut h, "Done — enter GoonCitizen");
    assert!(!h.state().screen.blocking(&signed_in()));
}

#[test]
fn onboarding_unlock_pushes_the_key_and_wrong_password_fails() {
    let d = dir_with_identity();
    let fake = FakeTransport::new();
    let mut h = harness(Onboarding::new(keys_in(d.path())), &fake, Gates::default());
    assert!(h.state().screen.blocking(&Gates::default()));
    assert_eq!(h.state().screen.step(), Some(Step::Unlock));
    type_into(&mut h, "Password", "not-the-password");
    click(&mut h, "Unlock");
    settle(&mut h, "wrong password error", |st| {
        st.screen.error_text().is_some()
    });
    assert!(unlocked_xprv(h.state()).is_none());
    h.get_by_label_contains("wrong password");

    type_into(&mut h, "Password", "test-password-only");
    click(&mut h, "Unlock");
    settle(&mut h, "unlock", |st| unlocked_xprv(st).is_some());
    assert_eq!(
        unlocked_xprv(h.state()).as_deref(),
        expected()["xprv"].as_str()
    );
    assert!(!h.state().screen.blocking(&Gates::default()));
    // Nothing went over the wire: unlocking is local.
    assert!(fake.requests().is_empty());
}

// ------------------------------------------------------------ wallet

#[test]
fn wallet_hidden_offline_and_when_the_feature_is_off() {
    let d = tempfile::tempdir().unwrap();
    let w = WalletTab::new(keys_in(d.path()));
    let mut g = signed_in();
    assert!(!w.visible(&g));
    g.features.insert("wallet".into(), true);
    assert!(w.visible(&g));
    g.offline = true;
    assert!(!w.visible(&g));
    assert_eq!(w.id(), "wallet");
    assert_eq!(w.class(), gc_screen::ScreenClass::Fabric);
}

#[test]
fn wallet_send_confirms_before_posting() {
    let d = dir_with_identity();
    let fake = FakeTransport::new();
    fake.on(
        &format!("POST {P}/bitcoin/send"),
        200,
        json!({ "data": { "txid": "00" } }),
    );
    let mut g = signed_in();
    g.features.insert("wallet".into(), true);
    let mut h = harness(WalletTab::new(keys_in(d.path())), &fake, g);
    h.step();
    click(&mut h, "Send");
    type_into(&mut h, "Send to address", "bcrt1qfakeaddressfortestsonly");
    type_into(&mut h, "Amount (sats)", "1500");
    click(&mut h, "Review send");
    assert!(matches!(
        h.state().screen.send,
        SendStep::Confirm {
            amount_sats: 1500,
            ..
        }
    ));
    h.get_by_label_contains("bcrt1qfakeaddressfortestsonly");
    std::thread::sleep(Duration::from_millis(100));
    assert!(has_request(&fake, "POST", &format!("{P}/bitcoin/send")).is_none());
    click(&mut h, "Confirm send");
    settle(&mut h, "send POST", |_| {
        has_request(&fake, "POST", &format!("{P}/bitcoin/send")).is_some()
    });
    let body = has_request(&fake, "POST", &format!("{P}/bitcoin/send"))
        .unwrap()
        .unwrap();
    assert_eq!(body["to"], "bcrt1qfakeaddressfortestsonly");
    assert_eq!(body["amountSats"], 1500);
    assert_eq!(body["xpub"], expected()["xpub"]);
}

#[test]
fn wallet_explains_an_unreachable_hub_and_retries() {
    let d = dir_with_identity();
    let fake = FakeTransport::new();
    for route in ["status", "wallet"] {
        fake.on(
            &format!("GET {P}/bitcoin/{route}"),
            502,
            json!({ "error": "fetch failed" }),
        );
    }
    let mut g = signed_in();
    g.features.insert("wallet".into(), true);
    let mut h = harness(WalletTab::new(keys_in(d.path())), &fake, g);
    wait_label(&mut h, "Retry");
    h.get_by_label_contains("wallet service (Hub) is offline or unreachable");
    h.get_by_label("Details: fetch failed");
    // One message, not one per failed request.
    assert_eq!(
        h.query_all_by_label_contains("offline or unreachable")
            .count(),
        1
    );
    let before = fake
        .requests()
        .iter()
        .filter(|r| r.0 == "GET" && r.1.ends_with("/bitcoin/status"))
        .count();
    click(&mut h, "Retry");
    settle(&mut h, "a fresh status request", |_| {
        fake.requests()
            .iter()
            .filter(|r| r.0 == "GET" && r.1.ends_with("/bitcoin/status"))
            .count()
            > before
    });
}

#[test]
fn wallet_error_messages_are_plain() {
    use crate::wallet::wallet_error_message;
    let e = |status, msg: &str| gc_model::ApiError {
        status,
        body: json!({ "error": msg }),
    };
    let (m, d) = wallet_error_message(&e(500, "fetch failed"));
    assert!(m.contains("offline or unreachable"), "{m}");
    assert_eq!(d.as_deref(), Some("fetch failed"));
    let (m, _) = wallet_error_message(&e(503, "sidecar not running"));
    assert!(m.contains("offline or unreachable"));
    let (m, _) = wallet_error_message(&e(403, "forbidden"));
    assert!(m.contains("Unlock your identity"));
    let (m, d) = wallet_error_message(&e(400, "bad xpub"));
    assert_eq!(m, "The wallet could not load right now.");
    assert_eq!(d.as_deref(), Some("bad xpub"));
}

// ------------------------------------------------------------ peers

#[test]
fn peers_list_and_toggles_send_the_right_requests() {
    let fake = FakeTransport::new();
    fake.on(
        "GET /peers",
        200,
        json!({ "data": [ { "id": "p1", "address": "02aa@peer.example:7777", "label": "Alpha",
                             "enabled": true, "shareLogs": false } ] }),
    );
    fake.on(
        "GET /settings",
        200,
        json!({ "settings": {}, "editable": true, "runtime": {} }),
    );
    fake.on("POST /peers/p1", 200, json!({ "ok": true }));
    fake.on("DELETE /peers/p1", 200, json!({ "ok": true }));
    let mut h = harness(PeersView::new(), &fake, signed_in());
    wait_label(&mut h, "Share logs Alpha");
    h.get_by_label("Enabled Alpha");
    click(&mut h, "Share logs Alpha");
    settle(&mut h, "patch", |_| {
        has_request(&fake, "POST", "/peers/p1").is_some()
    });
    assert_eq!(
        has_request(&fake, "POST", "/peers/p1"),
        Some(Some(json!({ "shareLogs": true })))
    );
    // Buttons come back once the write has been answered.
    settle(&mut h, "write answered", |st| !st.screen.is_busy());
    click(&mut h, "Remove Alpha");
    settle(&mut h, "delete", |_| {
        has_request(&fake, "DELETE", "/peers/p1").is_some()
    });
}

// ------------------------------------------------------------ notifications

#[test]
fn bell_shows_count_and_opens_the_page() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/inbox?scope=notifications&pending=1"),
        200,
        json!({ "pending": 3, "data": [] }),
    );
    let mut h = harness(Bell::new(), &fake, signed_in());
    wait_label(&mut h, "Notifications (3)");
    click(&mut h, "Notifications (3)");
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Navigate(r) if r == "/notifications")));
}

#[test]
fn notifications_page_actions_post_the_right_routes() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/inbox?scope=notifications"),
        200,
        json!({ "data": [
            { "id": "n1", "kind": "MissionBroadcast", "status": "pending", "title": "Escort run",
              "refs": { "broadcastId": "b1" } },
            { "id": "n2", "kind": "GroupApplication", "status": "pending", "title": "Join request",
              "source": "03bb", "refs": { "applicationId": "a1", "groupId": "g1" } }
        ] }),
    );
    fake.on(
        &format!("POST {P}/missionbroadcasts/b1/accept"),
        200,
        json!({ "ok": true }),
    );
    fake.on(
        &format!("POST {P}/group-applications/a1/decision"),
        200,
        json!({ "ok": true }),
    );
    let mut h = harness(NotificationsPage::new(), &fake, signed_in());
    wait_label(&mut h, "Join mission");
    click(&mut h, "Join mission");
    let accept = format!("{P}/missionbroadcasts/b1/accept");
    settle(&mut h, "accept", |_| {
        has_request(&fake, "POST", &accept).is_some()
    });
    settle(&mut h, "write answered", |st| !st.screen.is_busy());
    click(&mut h, "Reject");
    let decision = format!("{P}/group-applications/a1/decision");
    settle(&mut h, "decision", |_| {
        has_request(&fake, "POST", &decision).is_some()
    });
    assert_eq!(
        has_request(&fake, "POST", &decision),
        Some(Some(json!({ "decision": "reject" })))
    );
}

#[test]
fn broadcast_banner_ignore_posts_and_new_offers_notify() {
    let fake = FakeTransport::new();
    let list = format!("GET {P}/missionbroadcasts?pending=1");
    fake.on(
        &list,
        200,
        json!({ "data": [ { "id": "b2", "handle": "TestPilot",
                            "mission": { "id": "m2", "title": "Mining op", "reward": 5000 } } ] }),
    );
    fake.on(
        &format!("POST {P}/missionbroadcasts/b2/ignore"),
        200,
        json!({ "ok": true }),
    );
    let mut h = harness(BroadcastBanner::new(), &fake, signed_in());
    wait_label(&mut h, "Ignore");
    // Offers present at start do not raise desktop notifications.
    assert!(!h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Notify { .. })));
    fake.on(
        &list,
        200,
        json!({ "data": [ { "id": "b3", "handle": "TestPilot",
                            "mission": { "id": "m3", "title": "Cargo haul" } } ] }),
    );
    click(&mut h, "Ignore");
    let ignore = format!("{P}/missionbroadcasts/b2/ignore");
    settle(&mut h, "ignore", |_| {
        has_request(&fake, "POST", &ignore).is_some()
    });
    settle(&mut h, "notify for the new offer", |st| {
        st.env
            .actions
            .iter()
            .any(|a| matches!(a, Action::Notify { body, .. } if body.contains("Cargo haul")))
    });
}

// ------------------------------------------------------------ settings

fn settings_fake() -> Arc<FakeTransport> {
    let fake = FakeTransport::new();
    fake.on(
        "GET /settings",
        200,
        json!({ "settings": { "fabricShareEncoding": "base64" }, "editable": true, "runtime": {} }),
    );
    fake.on(
        "PUT /settings/fabricShareEncoding",
        200,
        json!({ "success": true }),
    );
    fake.on(
        "PUT /settings/shareLogsGlobal",
        200,
        json!({ "success": true }),
    );
    fake
}

fn wait_label<S>(h: &mut Harness<'static, St<S>>, label: &str) {
    for _ in 0..300 {
        h.step();
        if h.query_by_label(label).is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no {label}");
}

#[test]
fn settings_put_then_settings_changed() {
    let fake = settings_fake();
    let mut h = harness(
        SettingsSection::new(Kind::ShareEncoding),
        &fake,
        signed_in(),
    );
    wait_label(&mut h, "hex body");
    settle(&mut h, "editable", |st| st.screen.is_editable());
    click(&mut h, "hex body");
    settle(&mut h, "SettingsChanged", |st| {
        st.env
            .actions
            .iter()
            .any(|a| matches!(a, Action::SettingsChanged))
    });
    assert_eq!(
        has_request(&fake, "PUT", "/settings/fabricShareEncoding"),
        Some(Some(json!({ "value": "hex" })))
    );
}

#[test]
fn privacy_share_all_logs_needs_a_second_click() {
    let fake = settings_fake();
    let mut h = harness(SettingsSection::new(Kind::Privacy), &fake, signed_in());
    wait_label(&mut h, "Share game logs with every connected peer");
    settle(&mut h, "editable", |st| st.screen.is_editable());
    click(&mut h, "Share game logs with every connected peer");
    std::thread::sleep(Duration::from_millis(100));
    assert!(has_request(&fake, "PUT", "/settings/shareLogsGlobal").is_none());
    click(&mut h, "Share with all peers");
    settle(&mut h, "put", |_| {
        has_request(&fake, "PUT", "/settings/shareLogsGlobal").is_some()
    });
    assert_eq!(
        has_request(&fake, "PUT", "/settings/shareLogsGlobal"),
        Some(Some(json!({ "value": true })))
    );
}

#[test]
fn registry_has_everything() {
    let d = tempfile::tempdir().unwrap();
    let mut r = gc_screen::Registry::default();
    crate::register_with(
        &mut r,
        crate::IdentityConfig {
            identity_dir: d.path().join("identity"),
            electron_files: Vec::new(),
        },
    );
    assert!(r.tabs.iter().any(|(o, s)| *o == 70 && s.id() == "wallet"));
    assert!(r
        .network
        .iter()
        .any(|(o, s)| *o == 10 && s.id() == "network/peers"));
    let msgs = r.network.iter().find(|(o, _)| *o == 20).unwrap();
    assert!(!msgs.1.visible(&signed_in()));
    assert!(msgs.1.visible(&Gates {
        advanced: true,
        ..signed_in()
    }));
    assert_eq!(r.settings.len(), 5);
    assert!(r.pages.iter().any(|p| p.prefix() == "/account/"));
    assert!(r.pages.iter().any(|p| p.open("/notifications").is_some()));
    assert!(r.chrome.iter().any(|(s, _)| *s == gc_screen::Slot::Gate));
    assert!(r.chrome.iter().any(|(s, _)| *s == gc_screen::Slot::Banner));
}
