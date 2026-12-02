//! Groups tab and group page.

use super::*;
use crate::groups::{GroupPageFactory, GroupsScreen};
use gc_screen::PageFactory;
use serde_json::json;

const P: &str = "/services/star-citizen";

fn group_fake(role: &str, creator: String) -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/groups/grp00001"),
        200,
        json!({"type": "Group", "data": {
            "id": "grp00001", "name": "Ops Wing", "role": role, "visibility": "private",
            "members": [me(), pk('b'), pk('c')], "threshold": 2, "creator": creator
        }}),
    );
    f.on(
        &format!("GET {P}/groups/grp00001/proposals"),
        200,
        json!({"type": "Collection", "data": [
            {"id": "prop1", "action": "add", "member": pk('d'), "threshold": 2,
             "signatures": {pk('b'): "sig"}}
        ]}),
    );
    f.on(
        &format!("GET {P}/groups/grp00001/wallet"),
        200,
        json!({"type": "GroupWallet", "data": {
            "balanceSats": 50000, "address": "tb1qtestwallet", "threshold": 2,
            "keys": [me(), pk('b'), pk('c')], "mode": "bitcoin"
        }}),
    );
    f.on(
        &format!("GET {P}/groups/grp00001/applications"),
        200,
        json!({"type": "Collection", "data": []}),
    );
    f.on(
        &format!("POST {P}/groups/grp00001/proposals/prop1/votes"),
        200,
        json!({"type": "GroupChangeVote", "adopted": true, "data": {"id": "prop1"}}),
    );
    f.on(
        &format!("POST {P}/groups/grp00001/withdrawals"),
        200,
        json!({"type": "GroupWithdrawal", "data": {"prepared": {"activeTiers": []}}}),
    );
    f
}

#[test]
fn group_page_opens_from_route_and_vote_posts() {
    let fake = group_fake("member", pk('b'));
    let page = GroupPageFactory
        .open("/groups/grp00001")
        .expect("route opens");
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "group and proposal", |h| {
        has_label(h, "Ops Wing") && has_label(h, "Sign")
    });
    assert!(has_label(
        &h,
        &format!("{} · 1/2 votes", crate::util::short_key(&pk('d')))
    ));
    assert!(sent(&fake, "POST", P).is_empty(), "nothing posted on open");

    h.get_by_label("Sign").click();
    settle(&mut h, "vote", |_| !sent(&fake, "POST", P).is_empty());
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(
        posts[0].0,
        format!("{P}/groups/grp00001/proposals/prop1/votes")
    );
    assert_eq!(posts[0].1, Some(json!({})));
    settle(&mut h, "notice", |h| has_label(h, "Proposal adopted."));
    // Members only see the creator's withdrawal button when they created it.
    assert!(!has_label(&h, "Propose withdrawal"));
}

#[test]
fn group_withdrawal_needs_confirm() {
    let fake = group_fake("creator", me());
    let page = GroupPageFactory.open("/groups/grp00001").unwrap();
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "wallet", |h| has_label(h, "Propose withdrawal"));
    h.get_by_label("Propose withdrawal").click();
    h.run_steps(3);
    std::thread::sleep(Duration::from_millis(50));
    assert!(sent(&fake, "POST", P).is_empty());
    assert!(h
        .query_all_by_label_contains("50,000 sats")
        .next()
        .is_some());
    h.get_by_label("Confirm withdrawal").click();
    settle(&mut h, "withdrawal", |_| !sent(&fake, "POST", P).is_empty());
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts[0].0, format!("{P}/groups/grp00001/withdrawals"));
    assert_eq!(
        posts[0].1,
        Some(json!({"action": "spend", "utxoAgeBlocks": 0}))
    );
}

#[test]
fn join_with_a_fabric_share_asks_before_accepting() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/groups"),
        200,
        json!({"type": "Collection", "data": []}),
    );
    fake.on(
        &format!("POST {P}/groups/share/ingest"),
        200,
        json!({"type": "GroupShareIngest", "data": {
            "kind": "FederationContractInvite",
            "group": {"id": "grp00009", "name": "Test Wing"},
            "invite": {"inviteId": "inv1", "contractId": "grp00009"}
        }}),
    );
    fake.on(
        &format!("POST {P}/groups/grp00009/invites/inv1/accept"),
        200,
        json!({"type": "FederationContractInviteResponse", "data": {}}),
    );
    let mut h = harness(GroupsScreen::new(), &fake);
    settle(&mut h, "empty list", |h| {
        has_label(h, "No groups yet. Create one or paste an invite.")
    });
    h.state_mut().screen.join_text = "fabric:testinvite".into();
    h.run_steps(1);
    h.get_by_label("Read share").click();
    settle(&mut h, "accept prompt", |h| has_label(h, "Accept invite"));
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/groups/share/ingest"));
    assert_eq!(
        posts[0].1,
        Some(json!({"protocolUrl": "fabric:testinvite"}))
    );

    h.get_by_label("Accept invite").click();
    settle(&mut h, "accept", |_| sent(&fake, "POST", P).len() == 2);
    let posts = sent(&fake, "POST", P);
    assert_eq!(
        posts[1].0,
        format!("{P}/groups/grp00009/invites/inv1/accept")
    );
    assert_eq!(posts[1].1, Some(json!({})));
}
