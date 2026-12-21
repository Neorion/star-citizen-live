//! The profile page against a fake sidecar.

use super::*;
use crate::profile::ProfilePageFactory;
use gc_screen::PageFactory;

pub(super) const PK2: &str = "03bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub(super) fn page(id: &str) -> Boxed {
    Boxed(
        ProfilePageFactory
            .open(&crate::profile_route(id))
            .expect("profile route"),
    )
}

fn peer() -> Value {
    json!({"type": "PeerProfileDetail", "data": {
        "pubkey": PK2, "self": false,
        "profile": {"nickname": "OtherPilot", "scHandle": "TestHandle", "bio": "Test bio."},
        "presence": {"online": true, "statusText": "busy",
                     "ship": {"name": "Test Hauler", "type": "Cargo", "source": "override"},
                     "location": {"name": "Area18", "system": "Stanton"}},
        "peering": {"string": "03bb@peer.example:7777", "signaling": false},
        "playtimes": {"cells": [{"ym": "2026-06", "d": 2, "h": 20, "n": 4}], "sampleCount": 4},
        "files": {"files": [
            {"id": "ab12", "name": "TestApp-Setup.exe", "size": 2048, "mime": "application/x-msdownload"},
            {"id": "cd34", "name": "map.png", "size": 512, "href": "/files/cd34", "purchasePriceSats": 21}
        ]},
        "notes": {"notes": [{"id": "n1", "body": "Test note body."}]},
        "actor": {"platforms": [
            {"platform": "fabric", "key": PK2, "nativeId": PK2},
            {"platform": "discord", "key": "discord:42", "nativeId": "42", "handle": "testuser"}
        ], "requested": {"key": PK2}, "cluster": {"members": [PK2, PK]}},
        "linkedDevice": {"members": [PK2, PK]}
    }})
}

pub(super) fn own() -> Value {
    json!({"type": "PeerProfileDetail", "data": {
        "pubkey": PK, "self": true, "sharePlaytimes": false,
        "profile": {"nickname": "TestPilot"},
        "presence": null, "peering": {"string": ""},
        "files": {"files": []}, "notes": {"notes": []}
    }})
}

pub(super) fn peer_fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(&format!("GET {P}/profiles/{PK2}"), 200, peer());
    f.on(
        &format!("GET {P}/rsi/citizens/TestHandle"),
        200,
        json!({"type": "RsiCitizen", "data": {
            "handle": "TestHandle", "displayName": "Test Handle", "badge": "Test Badge",
            "enlisted": "2020-01-01", "mainOrgSid": "TESTORG", "mainOrgName": "Test Org"
        }, "ownership": {"verified": true}}),
    );
    f
}

#[test]
fn peer_profile_shows_identity_rsi_files_notes_and_heatmap() {
    let fake = peer_fake();
    let mut h = harness(page(PK2), &fake, signed_in());
    settle(&mut h, "profile", |h| {
        has_label(h, "Test bio.") && has_label(h, "verified")
    });
    assert!(gets(&fake, P).contains(&format!("{P}/rsi/citizens/TestHandle?pubkey={PK2}")));
    assert!(has_label(&h, "online"));
    assert!(has_label(&h, "Test Handle · Test Badge"));
    // feature/passport wording (ProfilePage.js): linked signers, not devices.
    assert!(has_label(&h, "Linked signers (2)"));
    assert!(has_label(&h, "Identity cluster: 2 apps"));
    assert!(has_label(&h, "enlisted 2020-01-01"));
    assert!(has_label(
        &h,
        "connection · play times (4 samples) · 2 pinned files · 1 desktop app · 1 public note"
    ));
    assert!(has_label(&h, "online · busy"));
    assert!(has_label(&h, "ship Test Hauler · Cargo (manual)"));
    assert!(has_label(&h, "location Area18 · Stanton"));
    assert!(has_label(&h, "Desktop applications") && has_label(&h, "Pinned files"));
    assert!(has_text(&h, "21 sats"));
    assert!(has_label(&h, "Test note body."));
    assert!(has_label(&h, "When they fly"));
    assert!(has_text(&h, "When you fly: busiest"), "heatmap drawn");
    assert!(
        !has_text(&h, "Publish when I fly"),
        "not on a peer's profile"
    );

    h.get_by_label("RSI ↗").click();
    h.run_steps(1);
    h.get_by_label("Test Org").click();
    h.run_steps(1);
    h.get_by_label("map.png").click();
    h.run_steps(1);
    h.get_by_label("TestApp-Setup.exe").click();
    h.run_steps(1);
    h.get_by_label("DISCORD testuser").click();
    h.run_steps(1);
    h.get_by_label("Open in Chat").click();
    h.run_steps(1);
    let urls: Vec<String> = h
        .state()
        .env
        .actions
        .iter()
        .filter_map(|a| match a {
            Action::OpenUrl(u) => Some(u.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        urls,
        vec![
            "https://robertsspaceindustries.com/citizens/TestHandle".to_string(),
            "https://robertsspaceindustries.com/orgs/TESTORG".to_string()
        ]
    );
    assert_eq!(
        navigations(&h),
        vec![
            "/files/cd34".to_string(),
            "/files/ab12".to_string(),
            "/profiles/discord%3A42".to_string(),
            "chat".to_string()
        ]
    );

    h.get_by_label("Copy peering string").click();
    h.run_steps(2);
    assert!(has_label(&h, "Copied"));
    h.get_by_label("← Back").click();
    h.run_steps(1);
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Back)));
    assert!(sent(&fake, "PUT", "/").is_empty());
}

#[test]
fn own_profile_toggles_share_playtimes() {
    let fake = FakeTransport::new();
    fake.on(&format!("GET {P}/profiles/{PK}"), 200, own());
    fake.on("PUT /settings/sharePlaytimes", 200, json!({"value": true}));
    let local = FakeLocal::new();
    local.set(
        "analytics",
        json!({"heatcells": [{"ym": "2026-06", "d": 1, "h": 5, "n": 2}], "missions": []}),
    );
    let mut h = harness_full(page(PK), fake.remote(), local, signed_in());
    settle(&mut h, "own profile", |h| has_label(h, "When you fly"));
    assert!(has_label(&h, "you"));
    assert!(
        has_text(&h, "When you fly: busiest"),
        "own heatmap from the game log"
    );
    assert!(has_text(&h, "No dialable peering string yet"));
    assert!(has_text(&h, "Off: this heatmap stays on this machine."));
    assert!(
        gets(&fake, &format!("{P}/analytics")).is_empty(),
        "read in process"
    );

    h.get_by_label("Publish when I fly to Federation groups I belong to")
        .click();
    settle(&mut h, "reloaded", |_| {
        gets(&fake, &format!("{P}/profiles/")).len() == 2
    });
    let puts = sent(&fake, "PUT", "/settings/sharePlaytimes");
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0].1, Some(json!({"value": true})));
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::SettingsChanged)));

    // A failed save reverts the box and says why.
    fake.on(
        "PUT /settings/sharePlaytimes",
        500,
        json!({"error": "settings locked"}),
    );
    settle(&mut h, "reload answered", |h| {
        has_text(h, "Off: this heatmap")
    });
    h.get_by_label("Publish when I fly to Federation groups I belong to")
        .click();
    settle(&mut h, "error", |h| has_label(h, "settings locked"));
    assert!(has_text(&h, "Off: this heatmap stays on this machine."));
}

#[test]
fn own_profile_in_offline_mode_has_no_share_toggle() {
    let fake = FakeTransport::new();
    fake.on(&format!("GET {P}/profiles/{PK}"), 200, own());
    let mut g = signed_in();
    g.offline = true;
    let mut h = harness(page(PK), &fake, g);
    settle(&mut h, "own profile", |h| has_label(h, "When you fly"));
    assert!(!has_text(&h, "Publish when I fly"));
}

#[test]
fn discord_only_actor_skips_fabric_panels() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/profiles/discord%3A42"),
        200,
        json!({"type": "PeerProfileDetail", "data": {
            "pubkey": "discord:42", "self": false,
            "profile": {"nickname": null}, "meshAlias": null,
            "discord": {"displayName": "Test Discord User", "guilds": [{"id": "g", "name": "Test Server"}]},
            "presence": null, "peering": {"string": ""}, "playtimes": null, "files": null, "notes": null,
            "actor": {"platforms": [{"platform": "discord", "key": "discord:42", "nativeId": "42"}]}
        }}),
    );
    let mut h = harness(page("discord:42"), &fake, signed_in());
    settle(&mut h, "profile", |h| has_label(h, "discord"));
    assert!(has_text(&h, "Test Discord User"));
    assert!(has_label(&h, "Discord servers: Test Server"));
    assert!(!has_label(&h, "When they fly"));
    assert!(!has_text(&h, "No public notes"));
    assert!(!has_text(&h, "Star Citizen handle"));
    assert!(gets(&fake, &format!("{P}/rsi")).is_empty());
}

#[test]
fn missing_profile_and_no_sidecar() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/profiles/{PK2}"),
        404,
        json!({"error": "Profile not found"}),
    );
    let mut h = harness(page(PK2), &fake, signed_in());
    settle(&mut h, "error", |h| has_label(h, "Profile not found"));

    let mut h = harness_full(page(PK2), Remote::offline(), FakeLocal::new(), signed_in());
    h.run_steps(3);
    assert!(has_label(&h, "Profiles need the sidecar"));
}
