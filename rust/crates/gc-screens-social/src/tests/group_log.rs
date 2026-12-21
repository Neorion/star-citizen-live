//! Activity, fleets and the Fabric inspector on the group page.

use super::group_page::{collection, inbox_proposal, iso, page, refusing, row, P};
use super::*;
use crate::group_activity::{describe, from_journal};
use crate::group_data::now_ms;
use gc_screen::Action;
use serde_json::json;

fn name(k: &str) -> String {
    if k == me() {
        "You".into()
    } else {
        "TestWing".into()
    }
}

#[test]
fn journal_entries_read_as_sentences() {
    let entries = [
        json!({"type": "GroupChange", "acceptedAt": "t", "message": {
            "action": "member.add", "actor": me(), "member": pk('b')}}),
        json!({"type": "GroupChangeProposal", "message": {"action": "update", "proposedBy": pk('b'),
            "patch": {"slug": null, "rsiTag": "TESTORG"}}}),
        json!({"type": "FleetShare", "message": {"ownerPubkey": pk('b'), "name": "Test fleet"}}),
        // What a visitor of a public group gets.
        json!({"type": "GroupChange"}),
        json!({"type": "GroupChangeVote"}),
    ];
    let lines: Vec<String> = from_journal(&entries, &name)
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert_eq!(
        lines,
        [
            "You: add TestWing",
            "TestWing proposed: set the RSI org tag to TESTORG, clear the page address",
            "TestWing shared the fleet Test fleet",
            "The group was changed",
            "A proposal was signed",
        ]
    );
    let pins = json!({"action": "update", "patch": {"pinnedChannels": ["discord:1", "group:g"]}});
    assert_eq!(describe(&pins, &name), "set the pinned channels (2)");
}

#[test]
fn a_public_group_shows_its_journal() {
    let mut g = row(me(), 1);
    g["visibility"] = json!("public");
    let fake = refusing(g);
    let entries: Vec<Value> = (0..12)
        .map(|_| {
            json!({"type": "GroupChangeVote", "acceptedAt": iso(now_ms() - 120_000),
                   "message": {"voter": pk('b')}})
        })
        .collect();
    fake.on(
        &format!("GET {P}/groups/grp00001/statechain"),
        200,
        json!({"type": "GroupStatechain", "data": {"journal": {"entries": entries}}}),
    );
    let text = format!("{} signed a proposal", crate::util::short_key(&pk('b')));
    let mut h = page(&fake);
    settle(&mut h, "journal", |h| {
        h.query_all_by_label(&text).count() == 8
    });
    assert_eq!(h.query_all_by_label("2 min ago").count(), 8);
    h.get_by_label("Show all 12").click();
    settle(&mut h, "all", |h| h.query_all_by_label(&text).count() == 12);
}

#[test]
fn a_refused_journal_is_read_from_the_inbox() {
    let fake = refusing(row(pk('b'), 2));
    fake.on(
        &format!("GET {P}/inbox"),
        200,
        collection(inbox_proposal("{\"slug\":\"ops-wing\"}")),
    );
    let by = crate::util::short_key(&pk('b'));
    let mut h = page(&fake);
    settle(&mut h, "log", |h| {
        has_label(h, &format!("{by} created the group"))
    });
    // Once, though the inbox holds the proposal twice.
    let line = format!("{by} proposed: set the page address to ops-wing (waiting for signatures)");
    assert_eq!(h.query_all_by_label(&line).count(), 1);
}

#[test]
fn a_log_that_cannot_be_read_says_so() {
    let fake = refusing(row(me(), 1));
    fake.on(
        &format!("GET {P}/inbox"),
        503,
        json!({"error": "store unavailable"}),
    );
    let mut h = page(&fake);
    settle(&mut h, "reason", |h| {
        h.query_by_label_contains("The activity log could not be read:")
            .is_some()
    });
}

#[test]
fn shared_fleets_are_listed_and_the_tab_opens() {
    let mut g = row(pk('b'), 1);
    g["visibility"] = json!("public");
    let fake = refusing(g);
    fake.on(
        &format!("GET {P}/groups/grp00001/fleets"),
        200,
        json!({"type": "GroupFleets", "data": [
            {"fleetId": "f1", "name": "Test fleet", "shipCount": 5, "uniqueShips": 3,
             "ownerPubkey": pk('a'), "sharedAt": iso(now_ms() - 120_000)}]}),
    );
    let mut h = page(&fake);
    settle(&mut h, "fleet", |h| has_label(h, "Test fleet"));
    assert!(has_label(
        &h,
        "5 ships · 3 types · from You · shared 2 min ago"
    ));
    h.get_by_label("Open the Fleets tab").click();
    h.run_steps(2);
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Navigate(r) if r == "fleet")));
}

#[test]
fn refused_group_fleets_come_from_the_fleet_list() {
    let fake = refusing(row(pk('b'), 1));
    let f = |name: &str, remote: bool, group: &str| {
        json!({"id": name, "name": name, "groupIds": [group], "remote": remote, "shipCount": 1,
               "ownerPubkey": pk('c'), "sharedAt": null})
    };
    fake.on(
        &format!("GET {P}/fleets"),
        200,
        collection(json!([
            f("Shared here", true, "grp00001"),
            f("Shared elsewhere", true, "grp00009"),
            // Marked for the group, but never sent.
            f("Not sent", false, "grp00001")
        ])),
    );
    let mut h = page(&fake);
    settle(&mut h, "fleet", |h| has_label(h, "Shared here"));
    assert!(has_label(&h, "Fleets (1)"));
    assert!(!has_label(&h, "Shared elsewhere") && !has_label(&h, "Not sent"));
}
// (inspector)
