//! Pure helpers ported from the JS functions.

use crate::chat::{bot_dm_row, discord_rows, flatten, merge_discord, pinned_channels};
use crate::contracts::ContractPageFactory;
use crate::discord::set_direction;
use crate::groups::{decode, GroupPageFactory, GroupsScreen};
use gc_screen::PageFactory;
use serde_json::json;

fn catalog() -> serde_json::Value {
    json!({
        "botReady": true,
        "botUserId": "123456789",
        "botUser": "TestBot#0001",
        "guilds": [{
            "id": "900001", "name": "Test Wing",
            "channels": [
                {"id": "700001", "name": "ops", "chatInsight": true, "canAnnounce": true},
                {"id": "700002", "name": "general", "chatInsight": true},
                {"id": "700003", "name": "Voice", "chatInsight": false}
            ]
        }]
    })
}

#[test]
fn flatten_bridges_pinned_discord_channels() {
    let fabric = vec![
        json!({"key": "global", "label": "Global", "kind": "global"}),
        json!({"key": "group:grp00001", "label": "Ops", "kind": "group", "groupId": "grp00001"}),
    ];
    let groups =
        vec![json!({"id": "grp00001", "name": "Ops", "pinnedChannels": ["discord:700001"]})];
    let cat = catalog();
    let drows = discord_rows(&cat);
    assert_eq!(drows.len(), 2, "voice channel skipped");
    let bot = bot_dm_row(&cat);
    let rows = flatten(&fabric, &drows, &groups, bot.as_ref());
    let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "global",
            "group:grp00001",
            "discord:700002",
            "discord:dm:123456789"
        ]
    );
    let ops = &rows[1];
    assert!(ops.bridged);
    assert_eq!(ops.discord_keys, vec!["discord:700001".to_string()]);
    assert_eq!(ops.guild_name.as_deref(), Some("Test Wing"));
    assert!(ops.matches("discord:700001"));
    assert_eq!(rows[3].label, "DM TestBot");
    assert!(rows[2].discord_only());
}

#[test]
fn bridged_discord_row_picks_the_group_thread() {
    // Group pins a Discord channel but the group is not in the Fabric list.
    let groups = vec![json!({"id": "grp00002", "name": "Wing", "pinnedChannels": "700001"})];
    let drows = discord_rows(&catalog());
    let rows = flatten(&[], &drows, &groups, None);
    let row = rows.iter().find(|r| r.key == "discord:700001").unwrap();
    assert!(row.bridged);
    assert_eq!(row.pick_key(), "group:grp00002");
}

#[test]
fn pinned_channels_normalise() {
    let v = json!(["discord:1", "12345", "group:abcdefgh", "group:x", {"key": "discord:777777"}, "12345"]);
    assert_eq!(
        pinned_channels(Some(&v)),
        vec![
            "discord:1",
            "discord:12345",
            "group:abcdefgh",
            "discord:777777"
        ]
    );
    assert!(pinned_channels(None).is_empty());
}

#[test]
fn merge_prefers_stored_rows_and_sorts() {
    let stored = vec![
        json!({"id": "m1", "discordMessageId": "55", "body": "stored", "ts": "2026-01-01T00:00:02Z"}),
    ];
    let insight = vec![
        json!({"id": "discord-msg:55", "body": "insight", "ts": "2026-01-01T00:00:02Z", "handle": "TestPilot"}),
        json!({"id": "discord-msg:54", "body": "older", "ts": "2026-01-01T00:00:01Z"}),
    ];
    let m = merge_discord(&stored, &insight);
    assert_eq!(m.len(), 2);
    assert_eq!(m[0]["body"], "older");
    assert_eq!(m[1]["body"], "stored");
    assert_eq!(m[1]["handle"], "TestPilot", "fields from insight kept");
}

#[test]
fn ingest_body_takes_only_fabric_links() {
    assert_eq!(
        GroupsScreen::ingest_body(" fabric:ab c "),
        Ok(json!({"protocolUrl": "fabric:abc"}))
    );
    assert_eq!(
        GroupsScreen::ingest_body("FABRIC:abc"),
        Ok(json!({"protocolUrl": "FABRIC:abc"}))
    );
    // Raw hex / base64 pastes are refused before anything is sent.
    assert!(GroupsScreen::ingest_body("0a0b 0c").is_err());
    assert!(GroupsScreen::ingest_body("SGVsbG8=").is_err());
}

#[test]
fn direction_map_keeps_only_listen_entries() {
    let cur = json!({"700001": "listen", "700002": "bidirectional"});
    assert_eq!(
        set_direction(Some(&cur), "700003", true),
        json!({"700001": "listen", "700003": "listen"})
    );
    assert_eq!(set_direction(Some(&cur), "700001", false), json!({}));
}

#[test]
fn page_factories_parse_routes() {
    assert!(GroupPageFactory.open("/groups/").is_none());
    let g = GroupPageFactory
        .open("/groups/test%2Dwing?tab=chat")
        .unwrap();
    assert_eq!(g.id(), "/groups/test-wing");
    let m = ContractPageFactory.open("/missions/m-1").unwrap();
    assert_eq!(m.id(), "/missions/m-1");
    assert_eq!(m.title(), "Contract");
    assert_eq!(decode("a%3Ab%zz"), "a:b%zz");
}

#[test]
fn group_wallet_helpers_follow_the_js() {
    use crate::group_wallet::{can_sign, short_tx, status_label, viewer_signs};
    assert_eq!(short_tx(""), "—");
    assert_eq!(short_tx("abcd"), "abcd");
    assert_eq!(short_tx(&"0123456789".repeat(3)), "01234567…456789");
    assert_eq!(status_label("signed"), "signed — not broadcast");
    assert_eq!(status_label("odd"), "odd");
    let a = "a".repeat(64);
    let w = json!({
        "federationId": "f1", "viewerIsSigner": true, "viewerKey": a,
        "previous": [{"federationId": "f0", "keys": [format!("02{a}")]},
                     {"federationId": "f9", "keys": ["02".to_string() + &"b".repeat(64)]}]
    });
    assert!(viewer_signs(&w, "f1"));
    assert!(
        viewer_signs(&w, "f0"),
        "earlier vault matched by x-only key"
    );
    assert!(!viewer_signs(&w, "f9"));
    let pending = json!({"status": "pending", "federationId": "f1", "signers": []});
    assert!(can_sign(&w, &pending));
    let signed = json!({"status": "pending", "federationId": "f1", "signers": [a]});
    assert!(!can_sign(&w, &signed), "already signed");
    let done = json!({"status": "broadcast", "federationId": "f1", "signers": []});
    assert!(!can_sign(&w, &done));
    assert!(!can_sign(
        &json!({"federationId": "f1", "viewerIsSigner": true}),
        &pending
    ));
}
