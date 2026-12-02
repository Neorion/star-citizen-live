//! Contracts board and contract page.

use super::*;
use crate::contracts::{ContractPageFactory, ContractsScreen};
use gc_screen::PageFactory;
use serde_json::json;

const P: &str = "/services/star-citizen";

fn mission(escrow: Value) -> Value {
    json!({
        "id": "m-1", "title": "Escort the Hull-C", "status": "completed", "reward": 25000,
        "createdBy": me(), "participantIds": [pk('b')], "escrow": escrow
    })
}

fn page_fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/missions/m-1"),
        200,
        json!({"type": "Mission", "data": mission(json!({
            "status": "payable", "amountSats": 25000, "mode": "bitcoin", "network": "testnet",
            "threshold": 1, "keys": [me()], "payeeKind": "individual",
            "payeeAddress": "tb1qtestpayee", "address": "tb1qtestescrow"
        }))}),
    );
    for r in ["/missions/m-1/applications", "/claims", "/inbox", "/groups"] {
        f.on(
            &format!("GET {P}{r}"),
            200,
            json!({"type": "Collection", "data": []}),
        );
    }
    f.on(
        &format!("POST {P}/missions/m-1/payout"),
        200,
        json!({"type": "PayoutPsbt", "data": {"psbt": "cHNidP8BAHQCAAAAAQ=="}}),
    );
    f
}

#[test]
fn payout_needs_the_confirm_step_before_any_post() {
    let fake = page_fake();
    let page = ContractPageFactory
        .open("/missions/m-1")
        .expect("route opens");
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "escrow", |h| has_label(h, "Build payout PSBT"));

    // First press only asks.
    h.get_by_label("Build payout PSBT").click();
    h.run_steps(3);
    std::thread::sleep(Duration::from_millis(50));
    assert!(sent(&fake, "POST", P).is_empty(), "no POST before Confirm");
    assert!(has_label(&h, "Build the payout for this escrow?"));
    // Amount on the escrow panel and again on the confirm step.
    assert_eq!(h.query_all_by_label("25,000 sats").count(), 2);

    // Cancel sends nothing.
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!has_label(&h, "Build the payout for this escrow?"));
    assert!(sent(&fake, "POST", P).is_empty());

    // Confirm sends exactly one payout request.
    h.get_by_label("Build payout PSBT").click();
    h.run_steps(2);
    h.get_by_label("Confirm").click();
    settle(&mut h, "payout", |_| !sent(&fake, "POST", P).is_empty());
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/missions/m-1/payout"));
    assert_eq!(posts[0].1, Some(json!({"toAddress": "tb1qtestpayee"})));
    settle(&mut h, "psbt notice", |h| {
        has_label(
            h,
            "Payout PSBT built — authorities sign it with their own wallets.",
        )
    });
}

#[test]
fn page_fetches_the_js_routes() {
    let fake = page_fake();
    let page = ContractPageFactory.open("/missions/m-1").unwrap();
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "title", |h| has_label(h, "Escort the Hull-C"));
    let gets: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|(m, _, _)| m == "GET")
        .map(|(_, p, _)| p)
        .collect();
    for want in [
        format!("{P}/missions/m-1"),
        format!("{P}/missions/m-1/applications"),
        format!("{P}/claims"),
        format!("{P}/inbox?missionId=m-1"),
        format!("{P}/groups"),
    ] {
        assert!(gets.contains(&want), "missing GET {want}: {gets:?}");
    }
}

fn board_fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/missions"),
        200,
        json!({"type": "Collection", "data": [
            {"id": "m-2", "title": "Mine Aaron Halo", "status": "open", "reward": 1000,
             "createdBy": pk('b')}
        ]}),
    );
    for r in ["/groups", "/applications", "/claims"] {
        f.on(
            &format!("GET {P}{r}"),
            200,
            json!({"type": "Collection", "data": []}),
        );
    }
    f.on(
        &format!("POST {P}/missions"),
        200,
        json!({"type": "Mission", "data": {"id": "m-3"}}),
    );
    f.on(
        &format!("POST {P}/missions/m-3/escrow"),
        200,
        json!({"type": "Escrow", "data": {"status": "pending"}}),
    );
    f.on(
        &format!("POST {P}/missions/m-2/apply"),
        200,
        json!({"type": "Application", "data": {"id": "a1"}}),
    );
    f
}

#[test]
fn board_lists_contracts_and_apply_posts() {
    let fake = board_fake();
    let mut h = harness(ContractsScreen::new(), &fake);
    settle(&mut h, "board", |h| has_label(h, "Mine Aaron Halo"));
    h.get_by_label("Apply").click();
    settle(&mut h, "apply", |_| !sent(&fake, "POST", P).is_empty());
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts[0].0, format!("{P}/missions/m-2/apply"));
    assert_eq!(posts[0].1, Some(json!({"applicantId": me()})));
}

#[test]
fn create_with_escrow_confirms_the_amount_first() {
    let fake = board_fake();
    let mut h = harness(ContractsScreen::new(), &fake);
    settle(&mut h, "board", |h| has_label(h, "Mine Aaron Halo"));
    h.get_by_label("New contract").click();
    h.run_steps(2);
    {
        let s = &mut h.state_mut().screen;
        s.title = "Haul Quantanium".into();
        s.reward = "5000".into();
        s.attach_escrow = true;
    }
    h.run_steps(1);
    h.get_by_label("Post contract").click();
    h.run_steps(3);
    std::thread::sleep(Duration::from_millis(50));
    assert!(sent(&fake, "POST", P).is_empty(), "no POST before Confirm");
    assert!(has_label(&h, "5,000 sats"));
    h.get_by_label("Confirm").click();
    settle(&mut h, "create + escrow", |_| {
        sent(&fake, "POST", P).len() == 2
    });
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts[0].0, format!("{P}/missions"));
    assert_eq!(
        posts[0].1,
        Some(
            json!({"title": "Haul Quantanium", "reward": 5000, "groupId": null, "createdBy": me()})
        )
    );
    assert_eq!(posts[1].0, format!("{P}/missions/m-3/escrow"));
    assert_eq!(posts[1].1, Some(json!({"amountSats": 5000, "actor": me()})));
}

/// A contract with an authorities set (this identity alone) and one
/// pending completion claim.
fn authority_fake(sign_ok: bool) -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/missions/m-4"),
        200,
        json!({"type": "Mission", "data": {
            "id": "m-4", "title": "Haul the Quantainium", "status": "assigned", "reward": 5000,
            "createdBy": me(), "participantIds": [pk('b')],
            "authorities": {"keys": [me()], "threshold": 1}
        }}),
    );
    f.on(
        &format!("GET {P}/claims"),
        200,
        json!({"type": "Collection", "data": [
            {"id": "c-1", "missionId": "m-4", "claimantId": pk('b'), "status": "pending",
             "note": "delivered"}
        ]}),
    );
    for r in ["/missions/m-4/applications", "/inbox", "/groups"] {
        f.on(
            &format!("GET {P}{r}"),
            200,
            json!({"type": "Collection", "data": []}),
        );
    }
    if sign_ok {
        f.on(
            &format!("POST {P}/identity/sign"),
            200,
            json!({"type": "IdentitySignature", "data": {
                "kind": "mission.accept", "message": "{}", "pubkey": me(),
                "signature": "ab".repeat(64)
            }}),
        );
    } else {
        f.on(
            &format!("POST {P}/identity/sign"),
            409,
            json!({"error": "Identity is locked — unlock it to sign."}),
        );
    }
    f.on(
        &format!("POST {P}/claims/c-1/validate"),
        200,
        json!({"type": "Validation", "data": {"id": "v-1", "decision": "approve"}}),
    );
    f
}

#[test]
fn approving_with_authorities_signs_then_validates() {
    let fake = authority_fake(true);
    let page = ContractPageFactory.open("/missions/m-4").unwrap();
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "review", |h| has_label(h, "Review completions"));

    h.get_by_label("Approve").click();
    h.run_steps(3);
    std::thread::sleep(Duration::from_millis(50));
    assert!(sent(&fake, "POST", P).is_empty(), "no POST before Confirm");
    h.get_by_label("Confirm").click();
    settle(&mut h, "approval", |_| sent(&fake, "POST", P).len() == 2);
    settle(&mut h, "notice", |h| {
        has_label(h, "Completion approved — reward unlocked.")
    });
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts[0].0, format!("{P}/identity/sign"));
    assert_eq!(
        posts[0].1,
        Some(json!({"kind": "mission.accept", "claimId": "c-1"}))
    );
    assert_eq!(posts[1].0, format!("{P}/claims/c-1/validate"));
    assert_eq!(
        posts[1].1,
        Some(json!({
            "decision": "approve", "officerId": me(),
            "signatures": { me(): "ab".repeat(64) }
        }))
    );
}

#[test]
fn approving_while_locked_shows_the_error_and_validates_nothing() {
    let fake = authority_fake(false);
    let page = ContractPageFactory.open("/missions/m-4").unwrap();
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "review", |h| has_label(h, "Review completions"));
    h.get_by_label("Approve").click();
    h.run_steps(3);
    h.get_by_label("Confirm").click();
    settle(&mut h, "error", |h| {
        h.query_all_by_label_contains("Identity is locked")
            .next()
            .is_some()
    });
    let posts = sent(&fake, "POST", P);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/identity/sign"));
}
