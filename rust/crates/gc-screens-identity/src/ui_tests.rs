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

pub(crate) fn expected() -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{FIX}/expected.json")).unwrap()).unwrap()
}

/// A key folder holding the Electron-made test identity (same file format).
pub(crate) fn dir_with_identity() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::copy(
        format!("{FIX}/electron-identity.json"),
        d.path().join(crate::keyfile::FILE_NAME),
    )
    .unwrap();
    d
}

pub(crate) fn keys_in(dir: &Path) -> Arc<Keys> {
    Keys::new(dir.to_path_buf(), Vec::new())
}

pub(crate) struct St<S> {
    pub screen: S,
    pub env: TestEnv,
    themed: bool,
}

pub(crate) fn harness<S: Screen + 'static>(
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

pub(crate) fn up() -> Gates {
    Gates {
        sidecar_up: true,
        ..Gates::default()
    }
}

pub(crate) fn signed_in() -> Gates {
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
pub(crate) fn settle<S>(
    h: &mut Harness<'static, St<S>>,
    what: &str,
    mut done: impl FnMut(&St<S>) -> bool,
) {
    for _ in 0..1500 {
        h.step();
        if done(h.state()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

pub(crate) fn has_request(f: &FakeTransport, method: &str, path: &str) -> Option<Option<Value>> {
    f.requests()
        .into_iter()
        .find(|(m, p, _)| m == method && p == path)
        .map(|(_, _, b)| b)
}

/// Focus a field, select what is there and type over it.
pub(crate) fn type_into<S>(h: &mut Harness<'static, St<S>>, label: &str, text: &str) {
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

pub(crate) fn click<S>(h: &mut Harness<'static, St<S>>, label: &str) {
    h.get_by_label(label).click();
    h.step();
    h.step();
}

pub(crate) fn unlocked_xprv<S>(st: &St<S>) -> Option<String> {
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
        // Passport v2 shape: no xpub; account and network are kept.
        json!({ "type": "IdentityKeys", "data": {
            "mnemonic": e["mnemonic"], "xprv": e["xprv"], "pubkey": e["pubkey"],
            "id": e["pubkey"], "account": 0, "network": "regtest" } }),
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
    let sum = keys.summary().unwrap();
    assert_eq!(sum.pubkey, e["pubkey"].as_str().unwrap());
    assert_eq!(sum.account, Some(0));
    assert_eq!(sum.network.as_deref(), Some("regtest"));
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

#[test]
fn unlock_carries_the_files_account_and_network() {
    // Passport v2: the key file names the account and network under the
    // master key; the shell must pass both to the sidecar's unlock.
    let d = tempfile::tempdir().unwrap();
    let e = expected();
    let fake = FakeTransport::new();
    fake.on(
        &format!("POST {P}/identity/derive"),
        200,
        json!({ "type": "IdentityKeys", "data": {
            "mnemonic": e["mnemonic"], "xprv": e["xprv"], "pubkey": e["pubkey"],
            "id": e["pubkey"], "account": 2, "network": "testnet" } }),
    );
    let mut h = harness(Onboarding::new(keys_in(d.path())), &fake, up());
    click(&mut h, "Create new identity");
    type_into(&mut h, "Password (min 8 characters)", "test-password-only");
    type_into(&mut h, "Confirm password", "test-password-only");
    click(&mut h, "Create identity");
    settle(&mut h, "unlock after create", |st| {
        unlocked_xprv(st).is_some()
    });
    assert_eq!(
        unlocked_account(h.state()),
        Some((Some(2), Some("testnet".to_string())))
    );

    // The next start unlocks the stored file with the same account.
    let fake = FakeTransport::new();
    let mut h = harness(Onboarding::new(keys_in(d.path())), &fake, Gates::default());
    assert_eq!(h.state().screen.step(), Some(Step::Unlock));
    type_into(&mut h, "Password", "test-password-only");
    click(&mut h, "Unlock");
    settle(&mut h, "unlock", |st| unlocked_xprv(st).is_some());
    assert_eq!(
        unlocked_account(h.state()),
        Some((Some(2), Some("testnet".to_string())))
    );
}

pub(crate) fn unlocked_account<S>(st: &St<S>) -> Option<(Option<u32>, Option<String>)> {
    st.env.actions.iter().find_map(|a| match a {
        Action::Unlock {
            account, network, ..
        } => Some((*account, network.clone())),
        _ => None,
    })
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
    // Unlocked, the sidecar watches its own wallet and names the xpub.
    fake.on(
        &format!("GET {P}/bitcoin/wallet"),
        200,
        json!({ "type": "BitcoinWallet", "data": { "balanceSats": 0 },
                "watchXpub": "xpub-watch-test-only" }),
    );
    let mut g = signed_in();
    g.features.insert("wallet".into(), true);
    let mut h = harness(WalletTab::new(keys_in(d.path())), &fake, g);
    settle(&mut h, "wallet answer", |_| {
        has_request(&fake, "GET", &format!("{P}/bitcoin/wallet")).is_some()
    });
    // No xpub in the query while unlocked.
    assert!(!fake.requests().iter().any(|r| r.1.contains("xpub=")));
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
    assert_eq!(body["xpub"], "xpub-watch-test-only");
}

#[test]
fn wallet_group_rows_use_the_group_withdrawal_panel() {
    // Electron `Wallet.js` (feature/passport) draws `GroupBitcoinPanel` in
    // each group row: the vault, its withdrawals, and Sign for a signer.
    let fake = FakeTransport::new();
    let key = "a".repeat(64);
    let fed = format!("fed{}", "0".repeat(61));
    let wd = format!("ab{}", "0".repeat(62));
    fake.on(
        &format!("GET {P}/groups"),
        200,
        json!({ "type": "Collection", "data": [{
            "id": "grp00001", "name": "Ops Wing", "members": ["m1", "m2", "m3"],
            "threshold": 2 }] }),
    );
    fake.on(
        &format!("GET {P}/groups/grp00001/wallet"),
        200,
        json!({ "type": "GroupWallet", "data": {
            "groupId": "grp00001", "mode": "federation", "federationId": fed,
            "address": "tb1qtestvault", "threshold": 2,
            "keys": [key, "b".repeat(64), "c".repeat(64)],
            "viewerIsSigner": true, "viewerKey": key, "previous": [],
            "bitcoinEnable": false } }),
    );
    fake.on(
        &format!("GET {P}/groups/grp00001/withdrawals"),
        200,
        json!({ "type": "GroupWithdrawalList", "data": [{
            "id": wd, "requestId": wd, "groupId": "grp00001", "federationId": fed,
            "destinationAddress": "tb1qtestpayee", "amountSats": 12000, "feeSats": 1000,
            "status": "pending", "signers": ["b".repeat(64)], "threshold": 2,
            "createdAt": "2026-11-20T10:00:00.000Z" }] }),
    );
    fake.on(
        &format!("POST {P}/groups/grp00001/withdrawals/{wd}/signatures"),
        200,
        json!({ "type": "GroupWithdrawal", "data": { "status": "pending" } }),
    );
    let d = tempfile::tempdir().unwrap();
    let mut g = signed_in();
    g.features.insert("wallet".into(), true);
    let mut h = harness(WalletTab::new(keys_in(d.path())), &fake, g);
    settle(&mut h, "withdrawal list", |_| {
        has_request(&fake, "GET", &format!("{P}/groups/grp00001/withdrawals")).is_some()
    });
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    h.get_by_label("Ops Wing");
    h.get_by_label("waiting for signatures");
    h.get_by_label("Withdraw…");
    click(&mut h, "Sign");
    let path = format!("{P}/groups/grp00001/withdrawals/{wd}/signatures");
    settle(&mut h, "signature post", |_| {
        has_request(&fake, "POST", &path).is_some()
    });
    assert_eq!(has_request(&fake, "POST", &path), Some(Some(json!({}))));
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

/// egui's next scheduled redraw after the last frame.
fn next_redraw<S>(h: &Harness<'static, St<S>>) -> Duration {
    h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

/// Review finding 7: the bell and Network > Peers keep a redraw scheduled
/// at their interval, so they refresh while nobody touches the window.
#[test]
fn bell_and_peers_schedule_their_next_refresh() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/inbox?scope=notifications&pending=1"),
        200,
        json!({ "pending": 1, "data": [] }),
    );
    let mut h = harness(Bell::new(), &fake, signed_in());
    wait_label(&mut h, "Notifications (1)");
    let d = next_redraw(&h);
    assert!(d <= Duration::from_secs(10), "bell: next redraw {d:?}");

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
    let mut h = harness(PeersView::new(), &fake, signed_in());
    wait_label(&mut h, "Share logs Alpha");
    h.step();
    let d = next_redraw(&h);
    assert!(d <= Duration::from_secs(5), "peers: next redraw {d:?}");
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
fn broadcast_banner_ignore_posts_and_shows_the_next_offer() {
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
    wait_label(&mut h, "Cargo haul");
    // Pop-ups come from gc-app, also while the window is hidden.
    assert!(!h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Notify { .. })));
}

#[test]
fn notification_switches_default_on_and_save() {
    let fake = settings_fake();
    fake.on(
        "PUT /settings/notifyChatGroups",
        200,
        json!({ "success": true }),
    );
    let mut h = harness(
        SettingsSection::new(Kind::Notifications),
        &fake,
        signed_in(),
    );
    wait_label(&mut h, "Group chat messages");
    settle(&mut h, "settings", |st| st.screen.is_editable());
    click(&mut h, "Group chat messages");
    settle(&mut h, "the switch", |_| {
        has_request(&fake, "PUT", "/settings/notifyChatGroups").is_some()
    });
    assert_eq!(
        has_request(&fake, "PUT", "/settings/notifyChatGroups"),
        Some(Some(json!({ "value": false })))
    );
}

// ------------------------------------------------------------ settings

fn settings_fake() -> Arc<FakeTransport> {
    let fake = FakeTransport::new();
    fake.on(
        "GET /settings",
        200,
        // An older settings file may still hold the removed key.
        json!({ "settings": { "fabricShareEncoding": "hex" }, "editable": true, "runtime": {} }),
    );
    fake.on(
        "PUT /settings/groupChatSeal",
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

pub(crate) fn wait_label<S>(h: &mut Harness<'static, St<S>>, label: &str) {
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
    let mut h = harness(SettingsSection::new(Kind::Privacy), &fake, signed_in());
    let label = "Seal outbound group chat (recommended)";
    wait_label(&mut h, label);
    settle(&mut h, "editable", |st| st.screen.is_editable());
    click(&mut h, label);
    settle(&mut h, "SettingsChanged", |st| {
        st.env
            .actions
            .iter()
            .any(|a| matches!(a, Action::SettingsChanged))
    });
    assert_eq!(
        has_request(&fake, "PUT", "/settings/groupChatSeal"),
        Some(Some(json!({ "value": true })))
    );
}

#[test]
fn no_settings_section_writes_the_removed_share_encoding() {
    // Upstream (feature/passport) removed `fabricShareEncoding`: shares are
    // always `fabric:` links. No section offers or writes it any more; a
    // settings file that still holds it is read without harm.
    for kind in Kind::ALL {
        let fake = settings_fake();
        let mut h = harness(SettingsSection::new(kind), &fake, signed_in());
        settle(&mut h, "settings read", |_| {
            kind == Kind::Identity || has_request(&fake, "GET", "/settings").is_some()
        });
        for _ in 0..10 {
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_ne!(h.state().screen.title(), "Share encoding");
        assert!(h.query_by_label("hex body").is_none(), "{kind:?}");
        assert!(
            has_request(&fake, "PUT", "/settings/fabricShareEncoding").is_none(),
            "{kind:?}"
        );
    }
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

// ------------------------------------------------------------ Passport v2

#[test]
fn restore_body_takes_a_derivation_password_except_for_xprv() {
    use crate::onboarding::restore_body;
    let e = expected();
    let words = e["mnemonic"].as_str().unwrap();
    assert_eq!(restore_body(words, ""), json!({ "mnemonic": words }));
    assert_eq!(
        restore_body(&format!("  {words} "), "test-pass-only"),
        json!({ "mnemonic": words, "passphrase": "test-pass-only" })
    );
    let x = e["xprv"].as_str().unwrap();
    assert_eq!(restore_body(x, "ignored"), json!({ "xprv": x }));
    assert_eq!(
        restore_body("00".repeat(32).as_str(), ""),
        json!({ "seed": "00".repeat(32) })
    );
}

fn vault_preview() -> Value {
    let e = expected();
    json!({ "type": "MasterSeedVault", "data": {
        "mnemonic": e["mnemonic"], "network": "regtest", "account": 0,
        "identity": { "path": "m/44'/7778'/0'/0/0", "pubkey": e["pubkey"] },
        "wallet": {
            "segwit": { "path": "m/84'/1'/0'", "xpub": "xpub-segwit-test-only" },
            "taproot": { "path": "m/86'/1'/0'", "xpub": "xpub-taproot-test-only" },
            "standard": { "path": "m/44'/1'/0'", "xpub": "xpub-standard-test-only" },
            "receive": "segwit"
        },
        "cosigner": { "path": "m/87'/1'/0'/0/0", "pubkey": "03cc" }
    } })
}

#[test]
fn master_seed_wizard_previews_public_keys_then_installs_by_deriving_again() {
    let d = tempfile::tempdir().unwrap();
    let e = expected();
    let fake = FakeTransport::new();
    // One route answers both calls: the vault preview first, the install after.
    fake.on(&format!("POST {P}/identity/derive"), 200, vault_preview());
    let keys = keys_in(d.path());
    let mut h = harness(Onboarding::new(keys.clone()), &fake, up());
    click(&mut h, "Master seed wizard");
    click(&mut h, "Continue");
    type_into(
        &mut h,
        "Derivation password (min 8 characters)",
        "test-pass-only",
    );
    type_into(&mut h, "Confirm derivation password", "test-pass-only");
    // The unlock password must differ from the derivation password.
    type_into(&mut h, "Password (min 8 characters)", "test-pass-only");
    type_into(&mut h, "Confirm password", "test-pass-only");
    h.get_by_label_contains("different unlock password");
    type_into(&mut h, "Password (min 8 characters)", "test-password-only");
    type_into(&mut h, "Confirm password", "test-password-only");
    click(&mut h, "Generate seed and keys");
    wait_label(&mut h, "I wrote down the seed phrase.");
    assert_eq!(
        has_request(&fake, "POST", &format!("{P}/identity/derive")),
        Some(Some(json!({ "vault": { "passphrase": "test-pass-only" } })))
    );
    // Seed words, identity pubkey, wallet xpubs and cosigner are shown.
    h.get_by_label("12. about");
    h.get_by_label(e["pubkey"].as_str().unwrap());
    h.get_by_label_contains("Wallet m/84'/1'/0' (SegWit)");
    h.get_by_label("03cc");

    fake.on(
        &format!("POST {P}/identity/derive"),
        200,
        json!({ "type": "IdentityKeys", "data": {
            "mnemonic": e["mnemonic"], "xprv": e["xprv"], "pubkey": e["pubkey"],
            "id": e["pubkey"], "account": 0, "network": "regtest" } }),
    );
    click(&mut h, "I wrote down the seed phrase.");
    click(&mut h, "I wrote down the derivation password with it.");
    click(&mut h, "Use this seed here");
    settle(&mut h, "unlock after install", |st| {
        unlocked_xprv(st).is_some()
    });
    let bodies: Vec<Value> = fake
        .requests()
        .into_iter()
        .filter(|r| r.0 == "POST" && r.1 == format!("{P}/identity/derive"))
        .filter_map(|r| r.2)
        .collect();
    assert_eq!(
        bodies.last(),
        Some(
            &json!({ "mnemonic": e["mnemonic"], "passphrase": "test-pass-only",
                      "account": 0, "network": "regtest" })
        )
    );
    let sum = keys.summary().unwrap();
    assert_eq!(sum.pubkey, e["pubkey"].as_str().unwrap());
    let w = sum.wallet.unwrap();
    assert_eq!(w.segwit.as_deref(), Some("xpub-segwit-test-only"));
    assert_eq!(w.standard.as_deref(), Some("xpub-standard-test-only"));
    // The seed words are not stored with the master key.
    let blob = crate::keyfile::KeyFile::new(d.path())
        .load()
        .unwrap()
        .unwrap();
    let secret = crate::keyfile::open(&blob, "test-password-only").unwrap();
    assert!(secret.mnemonic.is_none());
    assert!(!h.state().screen.blocking(&signed_in()));
}

#[test]
fn master_seed_install_refuses_a_key_that_does_not_match_the_preview() {
    let d = tempfile::tempdir().unwrap();
    let e = expected();
    let fake = FakeTransport::new();
    fake.on(&format!("POST {P}/identity/derive"), 200, vault_preview());
    let keys = keys_in(d.path());
    let mut h = harness(Onboarding::new(keys.clone()), &fake, up());
    click(&mut h, "Master seed wizard");
    click(&mut h, "Continue");
    type_into(
        &mut h,
        "Derivation password (min 8 characters)",
        "test-pass-only",
    );
    type_into(&mut h, "Confirm derivation password", "test-pass-only");
    type_into(&mut h, "Password (min 8 characters)", "test-password-only");
    type_into(&mut h, "Confirm password", "test-password-only");
    click(&mut h, "Generate seed and keys");
    wait_label(&mut h, "I wrote down the seed phrase.");
    fake.on(
        &format!("POST {P}/identity/derive"),
        200,
        json!({ "type": "IdentityKeys", "data": {
            "xprv": e["xprv"], "pubkey": "03dd", "account": 0, "network": "regtest" } }),
    );
    click(&mut h, "I wrote down the seed phrase.");
    click(&mut h, "I wrote down the derivation password with it.");
    click(&mut h, "Use this seed here");
    settle(&mut h, "mismatch error", |st| {
        st.screen.error_text().is_some()
    });
    assert!(h
        .state()
        .screen
        .error_text()
        .unwrap()
        .contains("does not match"));
    assert!(unlocked_xprv(h.state()).is_none());
    assert!(keys.summary().is_none());
}

#[test]
fn wallet_watches_stored_vault_xpubs_while_locked() {
    use crate::keyfile::WalletXpubs;
    use crate::wallet::wallet_query;
    assert_eq!(wallet_query(true, None).as_deref(), Some(""));
    assert_eq!(wallet_query(false, None), None);
    let w = WalletXpubs {
        segwit: Some("xpub-a".into()),
        standard: Some("xpub-b".into()),
    };
    assert_eq!(
        wallet_query(false, Some(&w)).as_deref(),
        Some("xpub=xpub-a&standardXpub=xpub-b")
    );
    assert_eq!(wallet_query(true, Some(&w)).as_deref(), Some(""));
}

fn signers_view(pairing: Value) -> Value {
    json!({ "type": "LinkedSigners", "data": {
        "pubkey": "02df",
        "mailboxes": ["https://relay.example.test"],
        "pairing": pairing,
        "pending": [ { "hash": "aa11", "title": "Sign a message", "summary": "Test request",
                       "from": { "label": "Passport" } } ],
        "signers": [ {
            "pubkey": "03ee00000000000000000000000000000000000000000000000000000000000001",
            "label": "Passport", "sameIdentity": true, "linkedAt": "2026-01-01T00:00:00.000Z",
            "given": [ { "hash": "bb22", "direction": "given", "scopes": ["identity", "passport"],
                         "revoked": false } ],
            "received": [ { "hash": "cc33", "direction": "received", "scopes": ["identity"],
                            "revoked": false } ]
        } ]
    } })
}

fn signers_page(fake: &Arc<FakeTransport>) -> Harness<'static, St<crate::identity::AccountPage>> {
    let d = tempfile::tempdir().unwrap();
    let page =
        crate::identity::AccountPage::new(keys_in(d.path()), crate::identity::Section::Signers);
    harness(page, fake, signed_in())
}

#[test]
fn account_routes_open_linked_signers() {
    use crate::identity::Section;
    assert_eq!(
        Section::from_route("/account/signers"),
        Some(Section::Signers)
    );
    // The old Devices route still lands on Linked signers.
    assert_eq!(
        Section::from_route("/account/devices"),
        Some(Section::Signers)
    );
}

#[test]
fn linked_signers_lists_and_posts_the_delegation_routes() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/delegation"),
        200,
        signers_view(Value::Null),
    );
    for r in [
        "invitations",
        "invitations/accept",
        "requests/aa11/sign",
        "requests/aa11/decline",
        "grants/bb22/revoke",
        "signers/03ee00000000000000000000000000000000000000000000000000000000000001/unlink",
    ] {
        fake.on(
            &format!("POST {P}/delegation/{r}"),
            200,
            json!({ "ok": true }),
        );
    }
    let mut h = signers_page(&fake);
    wait_label(&mut h, "Unlink Passport");
    h.get_by_label("Same player");
    h.get_by_label("You allow: Act as this player, Sign in to websites");
    h.get_by_label("It allows you: Act as this player");
    h.get_by_label("Passport · Test request");

    let post = |r: &str| format!("{P}/delegation/{r}");
    let wait = |h: &mut Harness<'static, St<crate::identity::AccountPage>>, r: &str| {
        let path = post(r);
        settle(h, r, |_| has_request(&fake, "POST", &path).is_some());
        settle(h, "idle", |st| !st.screen.signers_busy());
    };
    click(&mut h, "Show an invitation");
    wait(&mut h, "invitations");
    assert_eq!(
        has_request(&fake, "POST", &post("invitations")),
        Some(Some(json!({ "hub": "https://relay.example.test" })))
    );
    type_into(&mut h, "Invitation", "fabric:test-invitation-only");
    click(&mut h, "Use invitation");
    wait(&mut h, "invitations/accept");
    assert_eq!(
        has_request(&fake, "POST", &post("invitations/accept")),
        Some(Some(json!({ "invitation": "fabric:test-invitation-only" })))
    );
    click(&mut h, "Sign");
    wait(&mut h, "requests/aa11/sign");
    click(&mut h, "Decline");
    wait(&mut h, "requests/aa11/decline");
    click(&mut h, "Revoke");
    wait(&mut h, "grants/bb22/revoke");
    click(&mut h, "Unlink Passport");
    wait(
        &mut h,
        "signers/03ee00000000000000000000000000000000000000000000000000000000000001/unlink",
    );
    // Nothing from the removed Passport v1 routes.
    assert!(!fake
        .requests()
        .iter()
        .any(|r| r.1.contains("fabric-login") || r.1.contains("cross-sign")));
}

#[test]
fn linked_signers_pairing_confirms_the_chosen_scopes() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/delegation"),
        200,
        signers_view(json!({ "mode": "offer", "status": "confirm", "sas": "123456",
                              "peerLabel": "Passport", "rendezvous": "https://relay.example.test" })),
    );
    fake.on(
        &format!("POST {P}/delegation/pairing/confirm"),
        200,
        json!({ "ok": true }),
    );
    fake.on(
        &format!("POST {P}/delegation/pairing/cancel"),
        200,
        json!({ "ok": true }),
    );
    let mut h = signers_page(&fake);
    wait_label(&mut h, "123456");
    // The add form is hidden while a pairing is open.
    assert_eq!(h.query_all_by_label("Show an invitation").count(), 0);
    click(&mut h, "Sign in to websites");
    click(&mut h, "The codes match");
    let path = format!("{P}/delegation/pairing/confirm");
    settle(&mut h, "confirm", |_| {
        has_request(&fake, "POST", &path).is_some()
    });
    assert_eq!(
        has_request(&fake, "POST", &path),
        Some(Some(json!({ "scopes": ["identity", "passport"] })))
    );
    settle(&mut h, "idle", |st| !st.screen.signers_busy());
    click(&mut h, "Cancel");
    let cancel = format!("{P}/delegation/pairing/cancel");
    settle(&mut h, "cancel", |_| {
        has_request(&fake, "POST", &cancel).is_some()
    });
}

#[test]
fn linked_signers_show_the_invitation_as_a_qr_code() {
    // Upstream LinkedSigners.js shows the waiting invitation as a QR code
    // (functions/protocolQr.js) beside the text and Copy.
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/delegation"),
        200,
        signers_view(json!({ "mode": "offer", "status": "waiting",
                              "invitation": "fabric:test-invitation-only",
                              "rendezvous": "https://relay.example.test" })),
    );
    let mut h = signers_page(&fake);
    wait_label(&mut h, "Copy invitation");
    h.get_by_label("Invitation QR code");
}

#[test]
fn invitation_qr_is_a_square_module_image_with_a_quiet_border() {
    use crate::signers::invitation_qr;
    assert!(invitation_qr("").is_none());
    let img = invitation_qr("fabric:test-invitation-only").unwrap();
    let [w, h] = img.resolution();
    assert_eq!(w, h);
    // version 3 (29 modules: 27 bytes at level M), plus one module of margin
    // on each side (protocolQr.js `margin: 1`)
    assert_eq!(w, 29 + 2);
    let px = |x: usize, y: usize| img.pixels()[y * w + x];
    for i in 0..w {
        for p in [px(i, 0), px(0, i), px(i, w - 1), px(w - 1, i)] {
            assert_eq!(p, egui::Color32::WHITE);
        }
    }
    // the finder pattern's dark corner sits just inside the margin
    assert_eq!(px(1, 1), egui::Color32::BLACK);
    assert_eq!(px(w - 2, 1), egui::Color32::BLACK);
    assert_eq!(px(1, w - 2), egui::Color32::BLACK);
}

#[test]
fn linked_signers_show_the_locked_answer() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/delegation"),
        503,
        json!({ "error": "Unlock your identity to manage linked signers.", "locked": true }),
    );
    let mut h = signers_page(&fake);
    wait_label(&mut h, "Unlock your identity to manage linked signers.");
}

#[test]
fn notifications_sign_a_delegation_request() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/inbox?scope=notifications"),
        200,
        json!({ "data": [
            { "id": "delegation:aa11", "kind": "DelegationRequest", "status": "pending",
              "title": "Sign a message", "refs": { "request": "aa11" } }
        ] }),
    );
    fake.on(
        &format!("POST {P}/delegation/requests/aa11/sign"),
        200,
        json!({ "ok": true, "status": "signed" }),
    );
    let mut h = harness(NotificationsPage::new(), &fake, signed_in());
    wait_label(&mut h, "Sign");
    h.get_by_label("signing request");
    click(&mut h, "Sign");
    let path = format!("{P}/delegation/requests/aa11/sign");
    settle(&mut h, "sign", |_| {
        has_request(&fake, "POST", &path).is_some()
    });
}

#[test]
fn wallet_history_amounts_are_read_as_btc() {
    use crate::wallet::tx_sats;
    assert_eq!(tx_sats(&json!({"ourAmount": 0.00012345})), Some(12_345));
    assert_eq!(tx_sats(&json!({"ourAmount": 1})), Some(100_000_000));
    assert_eq!(tx_sats(&json!({"amountSats": 500})), Some(500));
    assert_eq!(tx_sats(&json!({"txid": "a"})), None);
}
