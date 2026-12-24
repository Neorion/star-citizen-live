//! Discord chat settings (JS `DiscordChatSettings.js`), as a settings
//! section: per-channel chat direction (bi-directional or listen-only,
//! `PUT /settings/discordChatDirections`) and the announce channel
//! (`PUT /settings/discordChannel`), from the bot's guild catalog
//! (`P/discord/guilds`). Fetched when the section opens and on Refresh.
//! Not ported yet: the Discord identity link, member/role browser, voice.
//! Bot setup writes the token to the sidecar's own secrets file
//! (`PUT /settings/discord/secrets`); it is never read back or shown.

use crate::discord_people::{self, DiscordPeople};
use crate::util::{self, arr, err_text, opt, p, s, Busy, Flash, Reopen};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Gates, Poller, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, pill, secondary_button};
use serde_json::{json, Map, Value};
use std::time::Duration;
use zeroize::Zeroizing;

/// Only fetched on open and on demand.
const EVERY: Duration = Duration::from_secs(3600);

/// What the bot can post: label, key in the runtime summary, setting.
const ANNOUNCE: [(&str, &str, &str); 6] = [
    ("Kills", "announceKills", "discordAnnounceKills"),
    (
        "Player logins",
        "announcePlayerJoins",
        "discordAnnouncePlayerJoins",
    ),
    ("Missions", "announceMissions", "discordAnnounceMissions"),
    ("Combat", "announceCombat", "discordAnnounceCombat"),
    ("Player down", "announceIncaps", "discordAnnounceIncaps"),
    (
        "Every log line",
        "announceActivities",
        "discordAnnounceActivities",
    ),
];

pub(crate) enum DiscordOp {
    Direction,
    Announce,
    Bot,
    Secrets,
}

pub struct DiscordSettings {
    catalog: Poller,
    settings: Poller,
    busy: Busy<DiscordOp>,
    flash: Flash,
    reopen: Reopen,
    /// Typed secrets, cleared as soon as they are sent or the page reopens.
    token: Zeroizing<String>,
    webhook: Zeroizing<String>,
    /// `None` until the saved id is known or typed over.
    app_id: Option<String>,
    people: crate::discord_people::DiscordPeople,
}

impl Default for DiscordSettings {
    fn default() -> Self {
        Self::new()
    }
}

/// JS `setChannelDirection`: listen-only entries are kept, bi-directional
/// is the default and removes the entry.
pub fn set_direction(current: Option<&Value>, channel_id: &str, listen: bool) -> Value {
    let mut next: Map<String, Value> = current
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter(|(_, v)| matches!(v.as_str(), Some("listen") | Some("listen-only")))
                .map(|(k, _)| (k.clone(), json!("listen")))
                .collect()
        })
        .unwrap_or_default();
    if listen {
        next.insert(channel_id.to_string(), json!("listen"));
    } else {
        next.remove(channel_id);
    }
    Value::Object(next)
}

impl DiscordSettings {
    pub fn new() -> Self {
        DiscordSettings {
            catalog: Poller::new(p("/discord/guilds"), EVERY),
            settings: Poller::new("/settings", EVERY),
            busy: Busy::default(),
            flash: Flash::default(),
            reopen: Reopen::default(),
            token: Zeroizing::default(),
            webhook: Zeroizing::default(),
            app_id: None,
            people: Default::default(),
        }
    }

    fn settings_obj(&self) -> Option<&Value> {
        self.settings.value().and_then(|v| v.get("settings"))
    }

    fn put(&mut self, cx: &mut Cx<'_>, op: DiscordOp, name: &str, value: Value) {
        if self.busy.is_busy() {
            return;
        }
        let pending = cx
            .remote
            .put(&format!("/settings/{name}"), &json!({ "value": value }));
        self.flash.clear();
        self.busy.start(op, pending);
    }

    /// Token, webhook, app id and the on/off switch.
    fn show_bot(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let rt = self
            .settings
            .value()
            .map(|v| v["runtime"]["discord"].clone())
            .unwrap_or_default();
        let on = |k: &str| rt.get(k).and_then(Value::as_bool) == Some(true);
        let (saved_token, saved_hook) = (on("botConfigured"), on("webhookConfigured"));
        let saved_id = opt(&rt, "appId").unwrap_or("").to_string();
        let busy = self.busy.is_busy() || self.settings.value().is_none();
        panel(ui, "Discord bot", |ui| {
            ui.horizontal(|ui| {
                if on("botReady") {
                    pill(ui, "connected", theme::success());
                } else if on("enable") {
                    pill(ui, "not connected", theme::warning());
                } else {
                    pill(ui, "off", theme::dim());
                }
                if let Some(u) = opt(&rt, "botUser") {
                    ui.label(u);
                }
            });
            ui.add_enabled_ui(!busy, |ui| {
                let mut enable = on("enable");
                let can = saved_token || saved_hook;
                let r = ui.add_enabled(can, egui::Checkbox::new(&mut enable, "Use the bot"));
                if r.changed() {
                    self.put(cx, DiscordOp::Bot, "discordBotEnable", json!(enable));
                }
                if !can {
                    util::muted(ui, "Save a bot token or webhook first.");
                }
                let secret = |ui: &mut Ui, name: &str, saved: bool, text: &mut String| {
                    let label = ui.label(name);
                    ui.add(
                        egui::TextEdit::singleline(text)
                            .password(true)
                            .hint_text(if saved { "saved" } else { "not set" })
                            .desired_width(360.0),
                    )
                    .labelled_by(label.id);
                };
                secret(ui, "Bot token", saved_token, &mut self.token);
                secret(ui, "Webhook address", saved_hook, &mut self.webhook);
                util::muted(
                    ui,
                    "Stored on this PC only. Saving replaces both: a box left empty is removed. The bot \
                     starts as soon as you save and posts what is ticked below.",
                );
                let typed = !self.token.trim().is_empty() || !self.webhook.trim().is_empty();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled_ui(typed, |ui| secondary_button(ui, "Save token and webhook"))
                        .inner
                        .clicked()
                    {
                        self.save_secrets(cx);
                    }
                    if can && ghost_button(ui, "Remove saved token and webhook").clicked() {
                        self.token = Zeroizing::default();
                        self.webhook = Zeroizing::default();
                        self.save_secrets(cx);
                    }
                });
                ui.label("Post to Discord:");
                ui.horizontal_wrapped(|ui| {
                    for (name, key, setting) in ANNOUNCE {
                        let mut yes = on(key);
                        if ui.checkbox(&mut yes, name).changed() {
                            self.put(cx, DiscordOp::Bot, setting, json!(yes));
                        }
                    }
                });
                let label = ui.label("App ID (optional)");
                let mut id = self.app_id.clone().unwrap_or_else(|| saved_id.clone());
                ui.horizontal(|ui| {
                    if ui
                        .add(egui::TextEdit::singleline(&mut id).desired_width(220.0))
                        .labelled_by(label.id)
                        .changed()
                    {
                        self.app_id = Some(id.clone());
                    }
                    if id.trim() != saved_id && secondary_button(ui, "Save App ID").clicked() {
                        self.put(cx, DiscordOp::Bot, "discordAppId", json!(id.trim()));
                    }
                });
            });
        });
        ui.add_space(6.0);
    }

    fn save_secrets(&mut self, cx: &mut Cx<'_>) {
        if self.busy.is_busy() {
            return;
        }
        let pending = cx.remote.put(
            "/settings/discord/secrets",
            &json!({ "token": self.token.trim(), "webhook": self.webhook.trim() }),
        );
        self.token = Zeroizing::default();
        self.webhook = Zeroizing::default();
        self.flash.clear();
        self.busy.start(DiscordOp::Secrets, pending);
    }
}

impl Screen for DiscordSettings {
    fn id(&self) -> &str {
        crate::DISCORD_SETTINGS.0
    }
    fn title(&self) -> &str {
        "Discord chat"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, gates: &Gates) -> bool {
        !gates.offline
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.reopen.check(ui.ctx()) {
            self.catalog.refresh();
            self.settings.refresh();
            self.token = Zeroizing::default();
            self.webhook = Zeroizing::default();
            self.app_id = None;
        }
        self.catalog.tick(ui.ctx(), cx.remote, cx.now);
        self.settings.tick(ui.ctx(), cx.remote, cx.now);
        if let Some((op, r)) = self.busy.poll() {
            match r {
                Err(e) => self.flash.err(err_text(&e)),
                Ok(_) => {
                    self.flash.ok(match op {
                        DiscordOp::Direction => "Chat direction saved.",
                        DiscordOp::Announce => "Announce channel saved.",
                        DiscordOp::Bot => "Bot settings saved.",
                        DiscordOp::Secrets => "Saved on this PC.",
                    });
                    if matches!(op, DiscordOp::Bot | DiscordOp::Secrets) {
                        self.app_id = None;
                        self.catalog.refresh();
                    }
                    self.settings.refresh();
                    cx.actions.push(Action::SettingsChanged);
                }
            }
        }

        ui.horizontal(|ui| {
            util::heading(ui, "Discord chat");
            if ghost_button(ui, "Refresh").clicked() {
                self.catalog.set_path(p("/discord/guilds?refresh=1"));
                self.catalog.refresh();
                self.settings.refresh();
            }
        });
        util::muted(
            ui,
            "Choose which Discord channels Chat may post to, and where contract offers are announced.",
        );
        self.flash.show(ui);
        self.show_bot(ui, cx);
        if let Some(e) = self.catalog.error() {
            ui.label(RichText::new(err_text(e)).color(theme::hostile()));
            return;
        }
        let Some(cat) = self.catalog.value().map(gc_screen::data).cloned() else {
            util::muted(ui, "Loading Discord catalog…");
            return;
        };
        if cat.get("botReady").and_then(Value::as_bool) == Some(false) {
            util::muted(ui, "The Discord bot is not connected. Add its token above.");
        }
        let bot_ready = cat["botReady"] == true;
        self.people.show_link(ui, cx, bot_ready);
        let app_id = opt(&cat, "appId").unwrap_or("").to_string();
        ui.horizontal(|ui| {
            DiscordPeople::show_invite(ui, cx, &app_id, None, "Add the bot to a server…");
            if !arr(&cat, "guilds").is_empty() {
                self.people.show_search(ui);
            }
        });
        let dirs = self
            .settings_obj()
            .and_then(|st| st.get("discordChatDirections"))
            .cloned();
        let announce = self
            .settings_obj()
            .and_then(|st| st.get("discordChannel"))
            .map(|v| match v {
                Value::String(t) => t.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let busy = self.busy.is_busy();
        let guilds = arr(&cat, "guilds").to_vec();
        if guilds.is_empty() {
            util::muted(ui, "No Discord servers found for the bot.");
        }
        for g in &guilds {
            panel(ui, opt(g, "name").unwrap_or("Server"), |ui| {
                for ch in arr(g, "channels") {
                    if ch.get("chatInsight").and_then(Value::as_bool) != Some(true) {
                        continue;
                    }
                    if !self.people.matches(s(ch, "name")) {
                        continue;
                    }
                    let cid = s(ch, "id").to_string();
                    let listen = dirs
                        .as_ref()
                        .and_then(|d| d.get(&cid))
                        .and_then(Value::as_str)
                        .is_some_and(|d| d == "listen" || d == "listen-only");
                    ui.horizontal(|ui| {
                        ui.label(format!("#{}", s(ch, "name")));
                        if listen {
                            pill(ui, "listen-only", theme::warning());
                        } else {
                            pill(ui, "bi-directional", theme::friendly());
                        }
                        if announce == cid {
                            pill(ui, "announce", theme::accent_ink());
                        }
                        ui.add_enabled_ui(!busy, |ui| {
                            let label = if listen {
                                "Allow posting"
                            } else {
                                "Make listen-only"
                            };
                            if ghost_button(ui, label).clicked() {
                                let next = set_direction(dirs.as_ref(), &cid, !listen);
                                self.put(cx, DiscordOp::Direction, "discordChatDirections", next);
                            }
                            let can_announce =
                                ch.get("canAnnounce").and_then(Value::as_bool) == Some(true);
                            if can_announce
                                && announce != cid
                                && secondary_button(ui, "Announce here").clicked()
                            {
                                self.put(cx, DiscordOp::Announce, "discordChannel", json!(cid));
                            }
                        });
                        let missing = discord_people::missing(ch);
                        if !missing.is_empty() {
                            ui.label(
                                RichText::new(format!("The bot may not {}.", missing.join(", ")))
                                    .small()
                                    .color(theme::warning()),
                            );
                            DiscordPeople::show_invite(
                                ui,
                                cx,
                                &app_id,
                                opt(g, "id"),
                                "Fix on Discord…",
                            );
                        }
                    });
                }
                self.people.show_members(ui, g);
            });
            ui.add_space(6.0);
        }
    }
}
