//! Discord settings: the bot's own setup.

use super::*;
use crate::discord::DiscordSettings;
use serde_json::json;

const P: &str = "/services/star-citizen";

fn fake(discord: Value) -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        "GET /settings",
        200,
        json!({"settings": {}, "runtime": {"discord": discord}}),
    );
    f.on(
        &format!("GET {P}/discord/guilds"),
        200,
        json!({"type": "DiscordCatalog", "data": {"botReady": false, "guilds": []}}),
    );
    f.on(
        "PUT /settings/discord/secrets",
        200,
        json!({"success": true}),
    );
    f.on(
        "PUT /settings/discordBotEnable",
        200,
        json!({"success": true}),
    );
    f
}

#[test]
fn a_token_is_saved_once_and_not_kept_on_screen() {
    let f = fake(json!({"enable": false, "botConfigured": false}));
    let mut h = harness(DiscordSettings::new(), &f);
    settle(&mut h, "settings", |h| {
        has_label(h, "Save a bot token or webhook first.")
    });
    settle(&mut h, "catalog", |h| {
        has_label(h, "The Discord bot is not connected. Add its token above.")
    });
    h.get_by_label("Bot token").focus();
    h.run_steps(2);
    h.get_by_label("Bot token").type_text("placeholder-token");
    h.run_steps(3);
    h.get_by_label("Save token and webhook").click();
    settle(&mut h, "saved", |h| has_label(h, "Saved on this PC."));
    let puts = sent(&f, "PUT", "/settings/discord/secrets");
    assert_eq!(puts.len(), 1);
    assert_eq!(
        puts[0].1,
        Some(json!({"token": "placeholder-token", "webhook": ""}))
    );
}

#[test]
fn the_bot_can_be_switched_on_when_configured() {
    let f = fake(json!({"enable": false, "botConfigured": true, "appId": "123"}));
    let mut h = harness(DiscordSettings::new(), &f);
    settle(&mut h, "settings", |h| {
        has_label(h, "Remove saved token and webhook")
    });
    assert!(!has_label(&h, "Save App ID"));
    h.get_by_label("Use the bot").click();
    settle(&mut h, "the switch", |_| {
        !sent(&f, "PUT", "/settings/discordBotEnable").is_empty()
    });
    assert_eq!(
        sent(&f, "PUT", "/settings/discordBotEnable")[0].1,
        Some(json!({"value": true}))
    );
    f.on(
        "PUT /settings/discordAnnounceKills",
        200,
        json!({"success": true}),
    );
    settle(&mut h, "saved", |h| has_label(h, "Bot settings saved."));
    h.run_steps(3);
    h.get_by_label("Kills").click();
    settle(&mut h, "the kills switch", |_| {
        !sent(&f, "PUT", "/settings/discordAnnounceKills").is_empty()
    });
}

#[test]
fn account_link_members_and_missing_permissions() {
    let f = fake(json!({"enable": true, "botConfigured": true, "botReady": true}));
    f.on(
        &format!("GET {P}/discord/guilds"),
        200,
        json!({"data": {"botReady": true, "appId": "123", "guilds": [{
            "id": "9", "name": "Test server", "memberCount": 2,
            "channels": [{"id": "5", "name": "general", "chatInsight": true, "canAnnounce": true,
                          "bot": {"view": true, "send": false}}],
            "members": [{"id": "1", "username": "testpilot", "displayName": "TestPilot"},
                        {"id": "2", "username": "helper", "displayName": "Helper", "bot": true}]
        }]}}),
    );
    f.on(
        &format!("GET {P}/discord/link"),
        200,
        json!({"data": {"linked": null, "pending": null}}),
    );
    f.on(
        &format!("POST {P}/discord/link"),
        200,
        json!({"data": {"code": "ABCD2345"}}),
    );
    let mut h = harness(DiscordSettings::new(), &f);
    settle(&mut h, "the missing permission", |h| {
        has_label(h, "The bot may not send messages.")
    });
    h.get_by_label("Fix on Discord…").click();
    h.run_steps(2);
    assert!(h.state().env.actions.iter().any(|a| matches!(
        a, gc_screen::Action::OpenUrl(u) if u.starts_with("https://discord.com/oauth2/authorize?client_id=123")
    )));
    f.on(
        &format!("GET {P}/discord/link"),
        200,
        json!({"data": {"linked": null, "pending": {"code": "ABCD2345"}}}),
    );
    h.get_by_label("Get a link code").click();
    settle(&mut h, "the code", |h| has_label(h, "!link ABCD2345"));
    assert!(!has_label(&h, "TestPilot"));
    h.get_by_label("Members (2)").click();
    settle(&mut h, "members", |h| has_label(h, "TestPilot"));
}
