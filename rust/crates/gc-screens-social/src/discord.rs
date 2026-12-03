//! Discord chat settings (JS `DiscordChatSettings.js`), as a settings
//! section: per-channel chat direction (bi-directional or listen-only,
//! `PUT /settings/discordChatDirections`) and the announce channel
//! (`PUT /settings/discordChannel`), from the bot's guild catalog
//! (`P/discord/guilds`). Fetched when the section opens and on Refresh.
//! Not ported yet: the Discord identity link, member/role browser, voice.

use crate::util::{self, arr, err_text, opt, p, s, Busy, Flash, Reopen};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Gates, Poller, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, pill, secondary_button};
use serde_json::{json, Map, Value};
use std::time::Duration;

/// Only fetched on open and on demand.
const EVERY: Duration = Duration::from_secs(3600);

pub(crate) enum DiscordOp {
    Direction,
    Announce,
}

pub struct DiscordSettings {
    catalog: Poller,
    settings: Poller,
    busy: Busy<DiscordOp>,
    flash: Flash,
    reopen: Reopen,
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
                    });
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
        if let Some(e) = self.catalog.error() {
            ui.label(RichText::new(err_text(e)).color(theme::HOSTILE));
            return;
        }
        let Some(cat) = self.catalog.value().map(gc_screen::data).cloned() else {
            util::muted(ui, "Loading Discord catalog…");
            return;
        };
        if cat.get("botReady").and_then(Value::as_bool) == Some(false) {
            util::muted(
                ui,
                "The Discord bot is not connected. Add its token under Settings first.",
            );
        }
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
                    let cid = s(ch, "id").to_string();
                    let listen = dirs
                        .as_ref()
                        .and_then(|d| d.get(&cid))
                        .and_then(Value::as_str)
                        .is_some_and(|d| d == "listen" || d == "listen-only");
                    ui.horizontal(|ui| {
                        ui.label(format!("#{}", s(ch, "name")));
                        if listen {
                            pill(ui, "listen-only", theme::WARNING);
                        } else {
                            pill(ui, "bi-directional", theme::FRIENDLY);
                        }
                        if announce == cid {
                            pill(ui, "announce", theme::ACCENT_INK);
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
                    });
                }
            });
            ui.add_space(6.0);
        }
    }
}
