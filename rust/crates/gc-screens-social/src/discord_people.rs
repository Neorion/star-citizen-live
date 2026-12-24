//! Discord page, second half: linking your Discord account to this identity,
//! what the bot is not allowed to do, and who is on each server (ports of the
//! link, permission and member parts of `DiscordChatSettings.js`,
//! `functions/discordBotAuthorize.js`).

use crate::util::{self, arr, err_text, opt, p, s, Busy, Flash};
use egui::Ui;
use gc_screen::{Action, Cx, Poller};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, pill, secondary_button};
use serde_json::{json, Value};
use std::time::Duration;

/// While a code waits, look often enough to notice the `!link` message.
const LINK_EVERY: Duration = Duration::from_secs(10);
/// View, send, embed links, attach, read history.
const BOT_PERMISSIONS: u64 = (1 << 10) | (1 << 11) | (1 << 14) | (1 << 15) | (1 << 16);
const MEMBERS_SHOWN: usize = 200;

fn snowflake(t: &str) -> Option<&str> {
    let t = t.trim();
    ((1..=32).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit())).then_some(t)
}

/// The page where a server's administrator adds the bot or gives it what it
/// needs. `None` without an App ID.
pub fn invite_url(app_id: &str, guild: Option<&str>) -> Option<String> {
    let app = snowflake(app_id)?;
    let mut url = format!(
        "https://discord.com/oauth2/authorize?client_id={app}&permissions={BOT_PERMISSIONS}\
         &scope=bot&integration_type=0"
    );
    if let Some(g) = guild.and_then(snowflake) {
        url.push_str(&format!("&guild_id={g}&disable_guild_select=true"));
    }
    Some(url)
}

/// What the bot is known not to be allowed in a channel.
pub fn missing(ch: &Value) -> Vec<&'static str> {
    [
        ("view", "see the channel"),
        ("send", "send messages"),
        ("readHistory", "read history"),
        ("attach", "attach files"),
    ]
    .into_iter()
    .filter(|(k, _)| ch["bot"][*k] == false)
    .map(|(_, t)| t)
    .collect()
}

pub struct DiscordPeople {
    link: Poller,
    busy: Busy<bool>,
    flash: Flash,
    query: String,
}

impl Default for DiscordPeople {
    fn default() -> Self {
        DiscordPeople {
            link: Poller::new(p("/discord/link"), LINK_EVERY),
            busy: Busy::default(),
            flash: Flash::default(),
            query: String::new(),
        }
    }
}

impl DiscordPeople {
    /// "Your Discord account": the one-time code that proves both are yours.
    pub fn show_link(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, bot_ready: bool) {
        self.link.tick(ui.ctx(), cx.remote, cx.now);
        if let Some((linking, r)) = self.busy.poll() {
            match r {
                Err(e) => self.flash.err(err_text(&e)),
                Ok(_) if linking => self.flash.clear(),
                Ok(_) => self.flash.ok("Discord account unlinked on this PC."),
            }
            self.link.refresh();
        }
        let st = self
            .link
            .value()
            .map(gc_screen::data)
            .cloned()
            .unwrap_or_default();
        panel(ui, "Your Discord account", |ui| {
            self.flash.show(ui);
            if let Some(e) = self.link.error() {
                util::muted(ui, err_text(e));
            }
            let linked = &st["linked"];
            if linked.is_object() {
                let name = opt(linked, "username")
                    .or_else(|| opt(linked, "discordUserId"))
                    .unwrap_or("linked");
                ui.horizontal(|ui| {
                    pill(ui, "linked", theme::success());
                    ui.label(name);
                    ui.add_enabled_ui(!self.busy.is_busy(), |ui| {
                        if ghost_button(ui, "Unlink").clicked() {
                            let pd = cx.remote.delete(&p("/discord/link"));
                            self.busy.start(false, pd);
                        }
                    });
                });
                return;
            }
            util::muted(
                ui,
                "Link it so your Discord messages show under your own name in this app's Chat.",
            );
            let code = s(&st["pending"], "code");
            if !code.is_empty() {
                let cmd = format!("!link {code}");
                ui.label("Post this in a Discord channel the bot can read, within 10 minutes:");
                ui.horizontal(|ui| {
                    ui.monospace(&cmd);
                    if ghost_button(ui, "Copy").clicked() {
                        ui.ctx().copy_text(cmd.clone());
                    }
                });
            }
            let label = if code.is_empty() {
                "Get a link code"
            } else {
                "New code"
            };
            ui.add_enabled_ui(bot_ready && !self.busy.is_busy(), |ui| {
                if secondary_button(ui, label).clicked() {
                    let pd = cx.remote.post(&p("/discord/link"), &json!({}));
                    self.busy.start(true, pd);
                }
            });
            if !bot_ready {
                util::muted(ui, "Needs the Discord bot to be connected.");
            }
        });
        ui.add_space(6.0);
    }

    /// A button to Discord's own page for adding the bot to a server.
    pub fn show_invite(ui: &mut Ui, cx: &mut Cx<'_>, app_id: &str, guild: Option<&str>, t: &str) {
        if let Some(url) = invite_url(app_id, guild) {
            if ghost_button(ui, t).clicked() {
                cx.actions.push(Action::OpenUrl(url));
            }
        }
    }

    pub fn show_search(&mut self, ui: &mut Ui) {
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Find a channel or member")
                .desired_width(260.0),
        );
    }

    /// Does `name` match what was typed?
    pub fn matches(&self, name: &str) -> bool {
        let q = self.query.trim().to_lowercase();
        q.is_empty() || name.to_lowercase().contains(&q)
    }

    /// Who is on a server, closed until asked for or searched.
    pub fn show_members(&self, ui: &mut Ui, g: &Value) {
        let all = arr(g, "members");
        let shown: Vec<&Value> = all
            .iter()
            .filter(|m| self.matches(s(m, "displayName")) || self.matches(s(m, "username")))
            .collect();
        if shown.is_empty() {
            return;
        }
        let total = g["memberCount"].as_u64().unwrap_or(all.len() as u64);
        let searching = !self.query.trim().is_empty();
        egui::CollapsingHeader::new(format!("Members ({total})"))
            .id_salt(("discord-members", s(g, "id")))
            .open(searching.then_some(true))
            .show(ui, |ui| {
                for m in shown.iter().take(MEMBERS_SHOWN) {
                    ui.horizontal(|ui| {
                        ui.label(s(m, "displayName"));
                        if s(m, "username") != s(m, "displayName") {
                            util::muted(ui, format!("@{}", s(m, "username")));
                        }
                        if m["bot"] == true {
                            pill(ui, "bot", theme::neutral());
                        }
                        if let Some(st) = opt(m, "status").filter(|x| *x != "offline") {
                            pill(ui, st, theme::success());
                        }
                    });
                }
                if (all.len() as u64) < total || shown.len() > MEMBERS_SHOWN {
                    util::muted(ui, "Large server: not everyone is listed.");
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_links_are_discords_and_take_digits_only() {
        assert_eq!(
            invite_url("123", Some("9")).unwrap(),
            "https://discord.com/oauth2/authorize?client_id=123&permissions=117760\
             &scope=bot&integration_type=0&guild_id=9&disable_guild_select=true"
        );
        assert!(!invite_url("123", Some("9&x=1")).unwrap().contains("guild"));
        assert_eq!(invite_url("12a", None), None);
        assert_eq!(invite_url("", None), None);
    }

    #[test]
    fn only_known_refusals_are_missing() {
        assert_eq!(
            missing(&json!({"bot": {"view": true, "send": false}})),
            ["send messages"]
        );
        assert!(missing(&json!({"bot": null})).is_empty());
    }
}
