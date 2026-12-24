//! The two side lists of the Chat tab: channels and direct messages on the
//! left (with search and "New direct message"), people on the right.

use crate::chat::{parse_discord_dm, ChannelRow, ChatScreen};
use crate::chat_keys::{discord_user, dm_key, pasted_key, person_key, plain, same_key};
use crate::chat_open::{self, ChatTarget};
use crate::chat_people::{PeopleEvent, Sources};
use crate::chat_search::{filter_channels, KIND_FILTERS};
use crate::util::{self, list, s};
use egui::{Key, RichText, ScrollArea, Ui};
use gc_screen::{Action, Cx, Poller};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, pill, primary_button, section_label};
use serde_json::{json, Value};

fn direct(r: &ChannelRow) -> bool {
    r.kind == "dm" || r.kind == "discord-dm"
}

impl ChatScreen {
    /// Open the direct conversation with someone. Sends nothing. An existing
    /// conversation is reused even when another app named its channel with
    /// the longer form of the keys.
    pub(crate) fn open_dm(&mut self, me: &str, peer: &str, name: Option<&str>) {
        let existing = list(self.channels.value())
            .iter()
            .filter(|c| s(c, "kind") == "dm" && same_key(s(c, "peerPubkey"), peer))
            .max_by_key(|c| s(c, "lastTs"))
            .map(|c| s(c, "key").to_string());
        if let Some(k) = existing {
            return self.pick(&k);
        }
        let Some(key) = dm_key(me, peer) else {
            return self
                .flash
                .err("Can't open a direct message with that person.");
        };
        let who = name
            .map(plain)
            .unwrap_or_else(|| util::short_key(&person_key(peer)));
        self.remember(json!({
            "key": key, "label": format!("DM {who}"), "kind": "dm", "peerPubkey": peer,
        }));
        self.pick(&key);
    }

    fn open_discord_dm(&mut self, id: &str, name: Option<&str>) {
        let key = format!("discord:dm:{id}");
        if parse_discord_dm(&key).is_none() {
            return;
        }
        let label = format!("DM {}", plain(name.unwrap_or(id)));
        self.remember(json!({ "key": key, "label": label, "kind": "discord-dm" }));
        self.pick(&key);
    }

    /// Keep a conversation in the list before its first message.
    fn remember(&mut self, row: Value) {
        if !self.opened.iter().any(|c| s(c, "key") == s(&row, "key")) {
            self.opened.push(row);
        }
    }

    /// Open what another screen asked for (see [`chat_open`]).
    pub(crate) fn take_request(&mut self, cx: &mut Cx<'_>, me: Option<&str>) {
        match chat_open::take(cx.prefs) {
            None => {}
            Some(ChatTarget::Channel(c)) => self.pick(&c),
            Some(ChatTarget::People(q)) => {
                self.people.query = q;
                self.people_open = Some(true);
            }
            Some(ChatTarget::Person { key, name }) => {
                if let Some(id) = discord_user(&key) {
                    self.open_discord_dm(id, name.as_deref());
                } else if let Some(me) = me {
                    self.open_dm(me, &key, name.as_deref());
                }
            }
        }
    }

    pub(crate) fn rail(
        &mut self,
        ui: &mut Ui,
        rows: &[ChannelRow],
        me: Option<&str>,
    ) -> Option<String> {
        let mut picked = None;
        self.dm_form(ui, me);
        ui.add(
            egui::TextEdit::singleline(&mut self.channel_query)
                .id_salt("chat-channel-search")
                .hint_text("Search channels")
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (k, label) in KIND_FILTERS {
                ui.selectable_value(&mut self.channel_kind, k, RichText::new(label).small());
            }
        });
        let shown = filter_channels(rows, &self.channel_query, self.channel_kind, &self.channel);
        ScrollArea::vertical()
            .id_salt("chat-rail")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                section_label(ui, "Channels");
                if rows.is_empty() {
                    util::muted(ui, "No channels yet.");
                } else if shown.is_empty() {
                    util::muted(ui, "No channels match.");
                }
                for row in shown.iter().filter(|r| !direct(r)) {
                    self.rail_row(ui, row, &mut picked);
                }
                if shown.iter().any(direct) {
                    ui.add_space(6.0);
                    section_label(ui, "Direct messages");
                }
                for row in shown.iter().filter(|r| direct(r)) {
                    self.rail_row(ui, row, &mut picked);
                }
            });
        picked
    }

    fn rail_row(&self, ui: &mut Ui, row: &ChannelRow, picked: &mut Option<String>) {
        let active = row.matches(&self.channel);
        ui.horizontal(|ui| {
            let text = RichText::new(&row.label).color(if active {
                theme::ink_strong()
            } else {
                theme::muted()
            });
            let mut r = ui.selectable_label(active, text);
            if let Some(k) = &row.peer {
                r = r.on_hover_text(k);
            }
            if r.clicked() {
                *picked = Some(row.pick_key());
            }
            if row.bridged {
                pill(ui, "bridged", theme::accent_ink());
            } else if row.discord_only() || row.kind == "discord-dm" {
                pill(ui, "discord", theme::neutral());
            }
        });
        if let Some(g) = &row.guild_name {
            ui.label(RichText::new(g).small().color(theme::faint()));
        }
    }

    /// "New direct message": paste someone's public key.
    fn dm_form(&mut self, ui: &mut Ui, me: Option<&str>) {
        let Some(me) = me else { return };
        let Some((text, error)) = self.new_dm.as_mut() else {
            if ghost_button(ui, "New direct message").clicked() {
                self.new_dm = Some((String::new(), None));
            }
            return;
        };
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .id_salt("chat-new-dm")
                .hint_text("Paste a public key")
                .desired_width(f32::INFINITY),
        );
        if r.changed() {
            *error = None;
        }
        let mut go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let mut cancel = false;
        if let Some(e) = error {
            ui.label(RichText::new(*e).small().color(theme::hostile()));
        }
        ui.horizontal_wrapped(|ui| {
            go |= ui
                .add_enabled_ui(!text.trim().is_empty(), |ui| {
                    primary_button(ui, "Open conversation")
                })
                .inner
                .clicked();
            cancel = ghost_button(ui, "Cancel").clicked();
        });
        util::muted(ui, "Nothing is sent until you write a message.");
        ui.add_space(6.0);
        if cancel {
            self.new_dm = None;
        } else if go {
            match pasted_key(text, me) {
                Ok(peer) => {
                    self.new_dm = None;
                    self.open_dm(me, &peer, None);
                }
                Err(e) => *error = Some(e),
            }
        }
    }

    pub(crate) fn people_panel(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        row: Option<&ChannelRow>,
        messages: &[Value],
    ) {
        let Some(me) = cx.gates.identity.clone() else {
            return;
        };
        let catalog = self.discord.value().map(gc_screen::data);
        let bot_ready = catalog
            .and_then(|c| c.get("botReady"))
            .and_then(Value::as_bool)
            == Some(true);
        let src = Sources {
            me: &me.pubkey,
            nickname: me.nickname.as_deref(),
            channel: &self.channel,
            row,
            messages,
            groups: list(self.groups.value()),
            catalog,
            discord: self
                .insight
                .as_ref()
                .and_then(Poller::value)
                .map(gc_screen::data),
        };
        match self.people.show(ui, cx, src, bot_ready) {
            None => return,
            Some(PeopleEvent::Message { key, name }) => {
                self.open_dm(&me.pubkey, &key, name.as_deref())
            }
            Some(PeopleEvent::Discord { id, name }) => self.open_discord_dm(&id, name.as_deref()),
            Some(PeopleEvent::Open(route)) => cx.actions.push(Action::Navigate(route)),
        }
        ui.ctx().request_repaint();
    }
}
