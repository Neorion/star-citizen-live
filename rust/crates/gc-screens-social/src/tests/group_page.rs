//! Group page parts: member state, the fallbacks for routes the sidecar
//! refuses, settings, subgroups, activity, fleets, pins and the inspector.
//! Answers have the shape the real sidecar gave (`SC_MODE=sidecar`), which
//! refuses the per-group routes of a private group with 403.

use super::*;
use crate::group_data::{ago, iso_ms, now_ms, same_key};
use crate::group_presence::{seen, Seen};
use crate::groups::{GroupPage, GroupsScreen};
use gc_screen::Action;
use serde_json::json;

pub(super) const P: &str = "/services/star-citizen";

pub(super) fn collection(rows: Value) -> Value {
    json!({ "type": "Collection", "data": rows })
}

/// The record `GET /groups` holds: no `role`, private parts included.
pub(super) fn row(creator: String, threshold: u64) -> Value {
    json!({
        "id": "grp00001", "name": "Ops Wing", "creator": creator, "visibility": "private",
        "members": [me(), pk('b'), pk('c')], "validators": [me(), pk('b')],
        "threshold": threshold, "slug": null, "parentId": null, "contractId": "c0c0",
        "primaryColor": null, "rsiTag": null, "pinnedChannels": []
    })
}

/// A sidecar without a web session: the group's own routes are refused.
pub(super) fn refusing(group: Value) -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(&format!("GET {P}/groups"), 200, collection(json!([group])));
    for rest in ["", "/proposals", "/applications", "/statechain", "/fleets"] {
        f.on(
            &format!("GET {P}/groups/grp00001{rest}"),
            403,
            json!({"error": "forbidden: this group is private"}),
        );
    }
    f.on(&format!("GET {P}/inbox"), 200, collection(json!([])));
    f.on(&format!("GET {P}/fleets"), 200, collection(json!([])));
    f.on(
        &format!("GET {P}/presence/roster"),
        200,
        json!({"type": "PresenceRoster", "data": {}}),
    );
    f
}

pub(super) fn page(fake: &Arc<FakeTransport>) -> H<GroupPage> {
    harness_sized(GroupPage::new("grp00001"), fake, egui::vec2(1200.0, 3200.0))
}

/// Now, as the sidecar writes times.
pub(super) fn iso(ms: i64) -> String {
    let (days, secs) = (ms / 86_400_000, ms / 1000 % 86_400);
    // Only the days since 2026-01-01 matter to these tests.
    let (mut left, mut year) = (days - 20_454, 2026);
    let len = |y: i64| {
        if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
            366
        } else {
            365
        }
    };
    while left >= len(year) {
        left -= len(year);
        year += 1;
    }
    let mut month = 1;
    for m in [31, len(year) - 337, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if left < m {
            break;
        }
        left -= m;
        month += 1;
    }
    format!(
        "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}.000Z",
        left + 1,
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

#[test]
fn times_are_read_and_worded() {
    assert_eq!(iso_ms("1970-01-02T00:00:01.500Z"), Some(86_401_000));
    assert_eq!(iso_ms("2026-01-01T00:00:00Z"), Some(20_454 * 86_400_000));
    assert_eq!(iso_ms("soon"), None);
    let now = now_ms() / 1000 * 1000;
    assert_eq!(iso_ms(&iso(now)), Some(now));
    assert_eq!(ago(&iso(now - 5_000), now), "just now");
    assert_eq!(ago(&iso(now - 300_000), now), "5 min ago");
    assert_eq!(ago(&iso(now - 3 * 3_600_000), now), "3 h ago");
    assert_eq!(ago("", now), "");
}

#[test]
fn keys_match_in_either_form() {
    let x = "ab".repeat(32);
    assert!(same_key(&format!("02{x}"), &x));
    assert!(same_key(
        &format!("03{}", x.to_uppercase()),
        &format!("02{x}")
    ));
    assert!(!same_key(&pk('a'), &pk('b')));
    assert!(!same_key("", ""));
}

#[test]
fn a_silent_member_is_not_called_online() {
    let now = now_ms();
    let on = |t: i64| json!({"online": true, "updatedAt": iso(t)});
    assert_eq!(seen(None, now), Seen::NotShared);
    assert_eq!(seen(Some(&json!({"online": false})), now), Seen::Offline);
    assert_eq!(seen(Some(&on(now - 60_000)), now), Seen::Online);
    assert_eq!(seen(Some(&on(now - 11 * 60_000)), now), Seen::Quiet);
}

#[test]
fn a_refused_private_group_is_read_from_the_list_with_member_state() {
    let fake = refusing(row(pk('b'), 1));
    let now = now_ms();
    fake.on(
        &format!("GET {P}/presence/roster"),
        200,
        json!({"type": "PresenceRoster", "data": {
            me(): {"online": true, "sharing": false, "updatedAt": iso(now)},
            // The same person as pk('b'), by the x-only form of the key.
            "b".repeat(64): {"online": true, "nickname": "TestWing", "updatedAt": iso(now),
                "ship": {"name": "Cutlass Black"}, "location": {"name": "Port Tressler"},
                "destination": {"name": "Area18"}}
        }}),
    );
    let mut h = page(&fake);
    settle(&mut h, "members", |h| {
        has_label(h, "TestWing") && has_label(h, "not shared")
    });
    assert!(has_label(&h, "member"));
    assert!(has_label(
        &h,
        "Cutlass Black · at Port Tressler · going to Area18"
    ));
    assert!(has_label(&h, "only you see this"));
    assert_eq!(h.query_all_by_label("not shared").count(), 1);
    assert_eq!(h.query_all_by_label("online").count(), 2);
    assert!(sent(&fake, "POST", P).is_empty() && sent(&fake, "PUT", P).is_empty());
    // A refusal is not asked again and again.
    h.run_steps(20);
    assert_eq!(
        sent(&fake, "GET", &format!("{P}/groups/grp00001/proposals")).len(),
        1
    );
}

#[test]
fn someone_elses_private_group_says_so() {
    let mut g = row(pk('b'), 1);
    g["members"] = json!([pk('b'), pk('c')]);
    let fake = refusing(g);
    let mut h = page(&fake);
    settle(&mut h, "refusal", |h| {
        has_label(h, "This group is private, and you are not a member of it.")
    });
    assert!(!has_label(&h, "Ops Wing"));
}

pub(super) fn inbox_proposal(patch: &str) -> Value {
    json!([
        {"id": "inbox-groupaudit-3", "kind": "GroupChangeVote", "status": "pending",
         "ts": "2026-12-01T10:00:02.000Z", "source": pk('b'),
         "refs": {"proposalId": "gprop-1", "action": "group.proposal.vote"}},
        {"id": "inbox-groupaudit-2", "kind": "GroupChangeProposal", "status": "pending",
         "ts": "2026-12-01T10:00:01.000Z", "source": pk('b'), "body": "group.proposal.update",
         "refs": {"proposalId": "gprop-1", "action": "group.proposal.update"}},
        {"id": "inbox-gcp-gprop-1", "kind": "GroupChangeProposal", "status": "pending",
         "ts": "2026-12-01T10:00:01.000Z", "source": pk('b'), "body": patch,
         "title": "Proposal update (1/2 votes)",
         "refs": {"proposalId": "gprop-1", "action": "update"}},
        {"id": "inbox-gapp-app-1", "kind": "GroupApplication", "status": "pending",
         "ts": "2026-12-01T09:00:00.000Z", "source": pk('d'),
         "refs": {"applicationId": "app-1", "applicantId": pk('d')}},
        {"id": "inbox-groupaudit-1", "kind": "GroupCreated", "status": "info",
         "ts": "2026-12-01T08:00:00.000Z", "source": pk('b'), "refs": {"action": "group.create"}}
    ])
}

#[test]
fn refused_proposals_come_from_the_inbox_and_can_be_signed() {
    let fake = refusing(row(pk('b'), 2));
    fake.on(
        &format!("GET {P}/inbox"),
        200,
        collection(inbox_proposal("{\"slug\":\"ops-wing\"}")),
    );
    fake.on(
        &format!("POST {P}/groups/grp00001/proposals/gprop-1/votes"),
        200,
        json!({"type": "Group", "adopted": true, "data": {}}),
    );
    let mut h = page(&fake);
    settle(&mut h, "proposal", |h| has_label(h, "1/2 votes"));
    assert!(has_label(&h, "Proposals (1)"));
    h.get_by_label("Sign").click();
    settle(&mut h, "adopted", |h| has_label(h, "Proposal adopted."));
    assert_eq!(sent(&fake, "POST", P).len(), 1);
}

#[test]
fn refused_join_requests_come_from_the_inbox_and_name_the_actor() {
    let fake = refusing(row(me(), 1));
    fake.on(
        &format!("GET {P}/inbox"),
        200,
        collection(inbox_proposal("{}")),
    );
    fake.on(
        &format!("POST {P}/group-applications/app-1/decision"),
        200,
        json!({"type": "GroupApplication", "data": {"id": "app-1"}}),
    );
    let mut h = page(&fake);
    settle(&mut h, "request", |h| has_label(h, "Join requests (1)"));
    h.get_by_label("Accept").click();
    settle(&mut h, "decision", |_| !sent(&fake, "POST", P).is_empty());
    assert_eq!(
        sent(&fake, "POST", P)[0].1,
        Some(json!({"decision": "accept", "actor": me()}))
    );
}

#[test]
fn a_group_needs_an_unlocked_creator() {
    let fake = refusing(row(me(), 1));
    let mut h = harness(GroupsScreen::new(), &fake);
    h.state_mut().env.gates.identity = None;
    h.state_mut().screen.name = "Test Wing".into();
    settle(&mut h, "tab", |h| has_label(h, "New"));
    h.get_by_label("New").click();
    settle(&mut h, "form", |h| {
        has_label(h, "Unlock your identity first: a group needs a creator.")
    });
    h.get_by_label("Create group").click();
    h.run_steps(3);
    assert!(sent(&fake, "POST", P).is_empty());
}

#[test]
fn the_tab_reads_the_group_list_once() {
    let fake = refusing(row(me(), 1));
    let mut h = harness(GroupsScreen::new(), &fake);
    settle(&mut h, "group", |h| has_label(h, "Proposals (0)"));
    h.run_steps(5);
    let lists = sent(&fake, "GET", &format!("{P}/groups"));
    assert_eq!(
        lists.iter().filter(|(p, _)| p.ends_with("/groups")).count(),
        1
    );
}

#[test]
fn a_profile_opens_from_a_member_row() {
    let fake = refusing(row(me(), 1));
    let mut h = page(&fake);
    settle(&mut h, "members", |h| {
        h.query_all_by_label("Profile").count() == 2
    });
    h.query_all_by_label("Profile").next().unwrap().click();
    h.run_steps(2);
    let want = format!("/profiles/{}", pk('b'));
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Navigate(r) if *r == want)));
}
