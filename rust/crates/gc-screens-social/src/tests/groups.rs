//! Groups tab and group page.

use super::*;
use crate::groups::{GroupPage, GroupPageFactory, GroupsScreen};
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
        json!({"type": "GroupWallet", "data": wallet_data(true)}),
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
    f
}

/// x-only key of a placeholder pubkey (what GroupWallets.js reports).
fn xk(c: char) -> String {
    c.to_string().repeat(64)
}

const FED: &str = "fed0000000000000000000000000000000000000000000000000000000000001";
const OLD_FED: &str = "fed0000000000000000000000000000000000000000000000000000000000000";
const WD: &str = "ab00000000000000000000000000000000000000000000000000000000000001";

/// `GET P/groups/:id/wallet` as GroupWallets.js `wallet()` plus the relay's
/// balance fields; the viewer (`me()`) signs the current and the earlier vault.
fn wallet_data(signer: bool) -> Value {
    json!({
        "groupId": "grp00001", "mode": "federation", "federationId": FED,
        "address": "tb1qtestvault", "network": "regtest", "threshold": 2,
        "keys": [xk('a'), xk('b'), xk('c')],
        "viewerIsSigner": signer, "viewerKey": if signer { Value::String(xk('a')) } else { Value::Null },
        "previous": [{"federationId": OLD_FED, "address": "tb1qoldvault", "threshold": 1,
                      "keys": [format!("02{}", xk('a'))], "balanceSats": 7000}],
        "bitcoinEnable": true, "balanceSats": 50000, "balanceSource": "payouts",
        "utxos": [], "history": [{"txid": "c".repeat(64), "vout": 1, "amountSats": 50000, "height": 101}]
    })
}

fn withdrawal(status: &str, signers: &[String]) -> Value {
    json!({"id": WD, "requestId": WD, "groupId": "grp00001", "federationId": FED,
           "destinationAddress": "tb1qtestpayee", "amountSats": 12000, "feeSats": 1000,
           "status": status, "signers": signers, "threshold": 2,
           "createdAt": "2026-11-20T10:00:00.000Z"})
}

/// A member page with the proposals list empty (so "Sign" is the withdrawal's).
fn wallet_page(fake: &Arc<FakeTransport>) -> H<GroupPage> {
    fake.on(
        &format!("GET {P}/groups/grp00001/proposals"),
        200,
        json!({"type": "Collection", "data": []}),
    );
    // Tall enough that the wallet panel (last on the page) is on screen.
    harness_sized(GroupPage::new("grp00001"), fake, egui::vec2(1200.0, 2600.0))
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
}

/// A page opened by its slug knows the group's id once it has loaded, so
/// the shell can compare it with the voice room (which is by id).
#[test]
fn a_group_page_opened_by_slug_reports_the_group_id() {
    let fake = group_fake("member", pk('b'));
    fake.on(
        &format!("GET {P}/groups/ops-wing"),
        200,
        json!({"type": "Group", "data": {
            "id": "grp00001", "slug": "ops-wing", "name": "Ops Wing", "role": "member",
            "visibility": "private", "members": [me(), pk('b')], "threshold": 2,
            "creator": pk('b')
        }}),
    );
    let page = GroupPageFactory
        .open("/groups/ops-wing")
        .expect("route opens");
    assert_eq!(page.record_id(), None, "not known before it loads");
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "group", |h| has_label(h, "Ops Wing"));
    assert_eq!(h.state().screen.record_id().as_deref(), Some("grp00001"));
}

#[test]
fn group_wallet_shows_vault_balance_and_history() {
    let fake = group_fake("member", pk('b'));
    let mut h = wallet_page(&fake);
    settle(&mut h, "wallet", |h| has_label(h, "tb1qtestvault"));
    // The group's own k-of-n pill and the vault's.
    assert_eq!(h.query_all_by_label("2-of-3").count(), 2);
    // Balance line and the one UTXO row.
    assert_eq!(h.query_all_by_label("50,000 sats").count(), 2);
    assert!(has_label(&h, "payouts"));
    assert!(has_label(&h, "cccccccc…cccccc:1"));
    assert!(has_label(&h, "Earlier vaults (before a signer change)"));
    assert!(has_label(&h, "tb1qoldvault"));
    assert!(has_label(&h, "7,000 sats"));
    assert!(sent(&fake, "POST", P).is_empty(), "nothing posted on open");
    // The withdrawal list is read once the vault has a federation id.
    settle(&mut h, "withdrawals read", |_| {
        !sent(&fake, "GET", &format!("{P}/groups/grp00001/withdrawals")).is_empty()
    });
}

#[test]
fn group_withdrawal_request_posts_the_form() {
    let fake = group_fake("member", pk('b'));
    fake.on(
        &format!("POST {P}/groups/grp00001/withdrawals"),
        200,
        json!({"type": "GroupWithdrawal", "data": withdrawal("pending", &[xk('a')])}),
    );
    let mut h = wallet_page(&fake);
    // Any signer may withdraw, not only the creator.
    settle(&mut h, "wallet", |h| {
        h.query_all_by_label("Withdraw…").count() == 2
    });
    h.query_all_by_label("Withdraw…").next().unwrap().click();
    settle(&mut h, "form", |h| has_label(h, "Request"));
    h.run_steps(1);
    assert!(
        h.query_all_by_label("Withdraw…").next().is_none(),
        "form replaces the buttons"
    );
    // Request stays disabled until an address and an amount are filled.
    h.get_by_label("Request").click();
    h.run_steps(3);
    std::thread::sleep(Duration::from_millis(50));
    assert!(sent(&fake, "POST", P).is_empty());

    let form = h.state_mut().screen_form();
    form.destination = "tb1qtestpayee".into();
    form.amount = "12000".into();
    h.run_steps(2);
    h.get_by_label("Request").click();
    settle(&mut h, "request", |_| !sent(&fake, "POST", P).is_empty());
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/groups/grp00001/withdrawals"));
    assert_eq!(
        posts[0].1,
        Some(json!({"destinationAddress": "tb1qtestpayee", "amountSats": 12000, "feeSats": 1000}))
    );
    settle(&mut h, "notice", |h| {
        has_label(
            h,
            "Withdrawal requested — signed by you; waiting for the other signers.",
        )
    });
}

#[test]
fn earlier_vault_withdrawal_names_its_federation() {
    let fake = group_fake("member", pk('b'));
    fake.on(
        &format!("POST {P}/groups/grp00001/withdrawals"),
        200,
        json!({"type": "GroupWithdrawal", "data": {"status": "broadcast", "broadcastTxid": "d".repeat(64)}}),
    );
    let mut h = wallet_page(&fake);
    settle(&mut h, "wallet", |h| {
        h.query_all_by_label("Withdraw…").count() == 2
    });
    h.query_all_by_label("Withdraw…").nth(1).unwrap().click();
    settle(&mut h, "form", |h| has_label(h, "Request"));
    let form = h.state_mut().screen_form();
    assert_eq!(form.federation_id.as_deref(), Some(OLD_FED));
    form.destination = "tb1qtestpayee".into();
    form.amount = "5000".into();
    h.run_steps(2);
    h.get_by_label("Request").click();
    settle(&mut h, "request", |_| !sent(&fake, "POST", P).is_empty());
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts[0].1.as_ref().unwrap()["federationId"], OLD_FED);
    settle(&mut h, "broadcast notice", |h| {
        has_label(h, "Broadcast dddddddd…dddddd.")
    });
}

#[test]
fn pending_withdrawal_can_be_signed_once() {
    let fake = group_fake("member", pk('b'));
    fake.on(
        &format!("GET {P}/groups/grp00001/withdrawals"),
        200,
        json!({"type": "GroupWithdrawalList", "data": [withdrawal("pending", &[xk('b')])]}),
    );
    fake.on(
        &format!("POST {P}/groups/grp00001/withdrawals/{WD}/signatures"),
        200,
        json!({"type": "GroupWithdrawal", "data": withdrawal("pending", &[xk('a'), xk('b')])}),
    );
    let mut h = wallet_page(&fake);
    settle(&mut h, "withdrawal row", |h| {
        has_label(h, "waiting for signatures")
    });
    assert!(has_label(&h, "1 of 2"));
    assert!(has_label(&h, "12,000 sats"));
    // The table's first frame is egui's sizing pass; let the layout settle.
    h.run_steps(2);
    h.get_by_label("Sign").click();
    settle(&mut h, "sign", |_| !sent(&fake, "POST", P).is_empty());
    let posts = sent(&fake, "POST", P);
    assert_eq!(
        posts[0].0,
        format!("{P}/groups/grp00001/withdrawals/{WD}/signatures")
    );
    assert_eq!(posts[0].1, Some(json!({})));
    settle(&mut h, "notice", |h| has_label(h, "Signed."));
}

#[test]
fn non_signer_sees_no_withdraw_or_sign() {
    let fake = group_fake("member", pk('b'));
    fake.on(
        &format!("GET {P}/groups/grp00001/wallet"),
        200,
        json!({"type": "GroupWallet", "data": wallet_data(false)}),
    );
    fake.on(
        &format!("GET {P}/groups/grp00001/withdrawals"),
        200,
        json!({"type": "GroupWithdrawalList", "data": [withdrawal("pending", &[xk('b')])]}),
    );
    let mut h = wallet_page(&fake);
    settle(&mut h, "withdrawal row", |h| {
        has_label(h, "waiting for signatures")
    });
    assert!(!has_label(&h, "Withdraw…"));
    assert!(!has_label(&h, "Sign"));
}

#[test]
fn wallet_without_vault_shows_the_note() {
    let fake = group_fake("member", pk('b'));
    fake.on(
        &format!("GET {P}/groups/grp00001/wallet"),
        200,
        json!({"type": "GroupWallet", "data": {
            "groupId": "grp00001", "mode": "federation", "address": null, "keys": [],
            "threshold": null, "viewerIsSigner": false, "previous": [], "bitcoinEnable": false,
            "note": "Waiting for 2 signer(s) to unlock GoonCitizen, which shares their wallet key with the group."
        }}),
    );
    let mut h = wallet_page(&fake);
    settle(&mut h, "note", |h| {
        has_label(h, "Waiting for 2 signer(s) to unlock GoonCitizen, which shares their wallet key with the group.")
    });
    assert!(has_label(
        &h,
        "Enable settings.bitcoin.enable to show on-chain balance and receive history."
    ));
    std::thread::sleep(Duration::from_millis(50));
    h.run_steps(2);
    assert!(
        sent(&fake, "GET", &format!("{P}/groups/grp00001/withdrawals")).is_empty(),
        "no vault, no withdrawal list"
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

#[test]
fn raw_hex_paste_is_refused_without_a_request() {
    // feature/passport reads only `fabric:` links (GroupOfferModal.js).
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/groups"),
        200,
        json!({"type": "Collection", "data": []}),
    );
    let mut h = harness(GroupsScreen::new(), &fake);
    settle(&mut h, "empty list", |h| {
        has_label(h, "No groups yet. Create one or paste an invite.")
    });
    h.state_mut().screen.join_text = "0a0b0c".into();
    h.run_steps(1);
    h.get_by_label("Read share").click();
    settle(&mut h, "error", |h| has_label(h, "Paste a fabric: message"));
    assert!(sent(&fake, "POST", P).is_empty());
}

impl App<GroupPage> {
    /// The open withdrawal form on a group page under test.
    fn screen_form(&mut self) -> &mut crate::group_wallet::WithdrawForm {
        self.screen
            .detail
            .vault
            .form
            .as_mut()
            .expect("withdraw form open")
    }
}

#[test]
fn a_link_from_outside_only_fills_the_join_box() {
    let fake = FakeTransport::new();
    let mut screen = GroupsScreen::new();
    screen.on_shell(&gc_screen::ShellEvent::FabricLink("fabric:abcd".into()));
    assert_eq!(screen.join_text, "fabric:abcd");
    let mut h = harness(screen, &fake);
    settle(&mut h, "the join box", |h| has_label(h, "Read share"));
    assert!(fake.requests().iter().all(|(m, _, _)| m == "GET"));
}
