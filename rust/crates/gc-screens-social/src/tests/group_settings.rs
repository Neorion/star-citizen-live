//! The creator's group settings.

use super::group_page::{collection, inbox_proposal, page, refusing, row, P};
use super::*;
use crate::group_settings::{color, color32, rsi_tag, slug};
use gc_screen::Action;
use serde_json::json;

#[test]
fn typed_settings_are_cleaned_like_the_js_does() {
    assert_eq!(slug("  Ops Wing! "), Ok(Some("ops-wing".into())));
    assert_eq!(slug(""), Ok(None));
    assert!(slug("!!").is_err());
    assert!(slug("group-x").is_err());
    assert_eq!(color("#AABBCC"), Ok(Some("#aabbcc".into())));
    assert_eq!(color(" "), Ok(None));
    assert!(color("red").is_err());
    assert_eq!(
        color32("#102030"),
        Some(egui::Color32::from_rgb(16, 32, 48))
    );
    assert_eq!(rsi_tag("testorg"), Ok(Some("TESTORG".into())));
    assert!(rsi_tag("bad tag").is_err());
}

fn put_answers(fake: &Arc<FakeTransport>, group: Value) {
    fake.on(
        &format!("PUT {P}/groups/grp00001"),
        200,
        json!({"type": "Group", "data": group}),
    );
}

#[test]
fn saving_the_address_sends_the_actor_and_says_saved() {
    let fake = refusing(row(me(), 1));
    let mut after = row(me(), 1);
    after["slug"] = json!("ops-wing");
    put_answers(&fake, after);
    let mut h = page(&fake);
    settle(&mut h, "settings", |h| has_label(h, "Group settings"));
    // Unchanged: the button does nothing.
    h.get_by_label("Save address").click();
    h.run_steps(3);
    assert!(sent(&fake, "PUT", P).is_empty());

    h.state_mut().screen.detail.settings.slug = Some("Ops Wing".into());
    h.run_steps(2);
    assert!(has_label(&h, "Will be saved as ops-wing."));
    h.get_by_label("Save address").click();
    settle(&mut h, "saved", |h| has_label(h, "Saved."));
    assert_eq!(
        sent(&fake, "PUT", P),
        vec![(
            format!("{P}/groups/grp00001"),
            Some(json!({"slug": "ops-wing", "actor": me()}))
        )]
    );
}

#[test]
fn a_failed_save_shows_why_and_keeps_the_text() {
    let fake = refusing(row(me(), 1));
    fake.on(
        &format!("PUT {P}/groups/grp00001"),
        400,
        json!({"error": "slug already in use"}),
    );
    let mut h = page(&fake);
    settle(&mut h, "settings", |h| has_label(h, "Group settings"));
    h.state_mut().screen.detail.settings.slug = Some("ops-wing".into());
    h.run_steps(2);
    h.get_by_label("Save address").click();
    settle(&mut h, "error", |h| {
        h.query_by_label_contains("slug already in use").is_some()
    });
    assert_eq!(
        h.state().screen.detail.settings.slug.as_deref(),
        Some("ops-wing")
    );
}

#[test]
fn a_change_that_needs_more_signatures_is_not_called_saved() {
    let fake = refusing(row(me(), 2));
    // The sidecar answers with the group as it still is.
    put_answers(&fake, row(me(), 2));
    let mut h = page(&fake);
    settle(&mut h, "settings", |h| has_label(h, "Make public"));
    h.get_by_label("Make public").click();
    settle(&mut h, "proposed", |h| {
        has_label(
            h,
            "Proposed. It applies once 2 of 2 signers have signed it under Proposals.",
        )
    });
    assert!(!has_label(&h, "Saved."));
}

#[test]
fn a_waiting_change_is_pointed_out_at_its_setting() {
    let fake = refusing(row(me(), 2));
    fake.on(
        &format!("GET {P}/inbox"),
        200,
        collection(inbox_proposal("{\"slug\":\"ops-wing\"}")),
    );
    let mut h = page(&fake);
    settle(&mut h, "note", |h| {
        has_label(
            h,
            "A change to this is waiting for signatures under Proposals.",
        )
    });
}

#[test]
fn only_the_creator_gets_the_settings() {
    let fake = refusing(row(pk('b'), 1));
    let mut h = page(&fake);
    settle(&mut h, "note", |h| {
        has_label(h, "Only the group's creator can change its settings.")
    });
    assert!(!has_label(&h, "Group settings"));
}

#[test]
fn a_discord_pin_warns_that_it_links_the_chats() {
    let fake = refusing(row(me(), 1));
    fake.on(
        &format!("GET {P}/discord/guilds"),
        200,
        json!({"type": "DiscordGuilds", "data": {"botReady": true, "guilds": [
            {"id": "1", "name": "Test Guild", "channels": [
                {"id": "42", "name": "ops", "chatInsight": true},
                {"id": "43", "name": "voice", "chatInsight": false}]}]}}),
    );
    let mut after = row(me(), 1);
    after["pinnedChannels"] = json!(["discord:42"]);
    put_answers(&fake, after);
    let mut h = page(&fake);
    settle(&mut h, "settings", |h| has_label(h, "Group settings"));
    assert!(sent(&fake, "GET", &format!("{P}/discord")).is_empty());
    h.get_by_label("List Discord channels").click();
    settle(&mut h, "channels", |h| has_label(h, "Test Guild · #ops"));
    assert!(!has_label(&h, "Test Guild · #voice"));
    h.get_by_label("Test Guild · #ops").click();
    settle(&mut h, "warning", |h| {
        h.query_by_label_contains("people outside the group can read it")
            .is_some()
    });
    assert!(
        sent(&fake, "PUT", P).is_empty(),
        "ticking alone sends nothing"
    );
    h.get_by_label("Save pinned channels").click();
    settle(&mut h, "saved", |h| has_label(h, "Saved."));
    assert_eq!(
        sent(&fake, "PUT", P)[0].1,
        Some(json!({"pinnedChannels": ["discord:42"], "actor": me()}))
    );
}

#[test]
fn rsi_is_asked_only_on_a_click() {
    let mut g = row(me(), 1);
    g["rsiTag"] = json!("TESTORG");
    let fake = refusing(g);
    fake.on(
        &format!("GET {P}/rsi/orgs/TESTORG"),
        200,
        json!({"type": "RsiOrganization", "data": {"sid": "TESTORG", "name": "Test Org", "memberCount": 12}}),
    );
    let mut h = page(&fake);
    settle(&mut h, "settings", |h| has_label(h, "Look up on RSI"));
    h.run_steps(5);
    assert!(sent(&fake, "GET", &format!("{P}/rsi")).is_empty());
    h.get_by_label("Look up on RSI").click();
    settle(&mut h, "organisation", |h| {
        has_label(h, "Test Org [TESTORG] · 12 members")
    });
    h.get_by_label("RSI org TESTORG").click();
    h.run_steps(2);
    assert!(h.state().env.actions.iter().any(|a| matches!(a,
        Action::OpenUrl(u) if u == "https://robertsspaceindustries.com/en/orgs/TESTORG")));
}
