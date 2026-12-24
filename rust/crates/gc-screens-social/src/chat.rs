//! Chat tab (JS `components/Chat.js`): one flattened channel rail (Fabric
//! global, group channels, DMs, Discord channels, bridged group+Discord
//! rows, the local bot DM), the selected channel's messages, send, pin and
//! delivery receipts.
//!
//! Polls `P/chat/channels` and `P/chat/messages?channel=&limit=200` every
//! 3 s while shown (Chat.js:427,636). The Discord catalog (`P/discord/guilds`,
//! 30 s; JS caches 25 s), the group list (`P/groups`, 15 s, for bridged pins)
//! and `/settings` (60 s, for listen-only Discord channels) are slower.
//! People, search, files, slash commands and direct messages live in the
//! `chat_*` modules. Not ported: creating channels from the rail (Groups tab).

use crate::chat_attach::{self as files, FileNews, Files, PendingFile};
use crate::chat_keys::{person_key, plain, same_key};
use crate::chat_people::PeoplePanel;
use crate::chat_search::KindFilter;
use crate::util::{self, arr, enc, err_text, list, opt, p, s, Busy, Flash, Reopen};
use egui::{Align, Layout, RichText, ScrollArea, Sense, Ui};
use gc_screen::{Cx, Gates, Poller, Screen, ScreenClass, ShellEvent};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{badge, ghost_button};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

pub const CHAT_EVERY: Duration = Duration::from_secs(3);
const DISCORD_EVERY: Duration = Duration::from_secs(30);
const GROUPS_EVERY: Duration = Duration::from_secs(15);
const SETTINGS_EVERY: Duration = Duration::from_secs(60);
const MAX_PINNED_CHANNELS: usize = 20;

/// One row of the channel rail (JS `flattenChatChannels`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRow {
    pub key: String,
    pub label: String,
    /// `global`, `group`, `dm`, `discord`, `discord-dm`.
    pub kind: String,
    pub fabric_key: Option<String>,
    pub discord_keys: Vec<String>,
    pub bridged: bool,
    pub guild_name: Option<String>,
    pub group_id: Option<String>,
    /// The other person's key in a direct conversation.
    pub peer: Option<String>,
}

impl ChannelRow {
    pub fn matches(&self, key: &str) -> bool {
        self.key == key
            || self.fabric_key.as_deref() == Some(key)
            || self.discord_keys.iter().any(|k| k == key)
    }
    /// Key to open: bridged Discord rows open the Fabric group thread.
    pub fn pick_key(&self) -> String {
        if self.bridged {
            if let Some(f) = &self.fabric_key {
                return f.clone();
            }
        }
        self.key.clone()
    }
    pub fn discord_only(&self) -> bool {
        self.fabric_key.is_none() && !self.discord_keys.is_empty()
    }
}

/// `discord:<id>` (not `discord:dm:`) → `<id>`.
pub fn parse_discord_chat(key: &str) -> Option<&str> {
    let id = key.strip_prefix("discord:")?;
    if id.starts_with("dm:") {
        return None;
    }
    let id = id.trim();
    (!id.is_empty()).then_some(id)
}

/// `discord:dm:<id>` → `<id>` when the id looks valid.
pub fn parse_discord_dm(key: &str) -> Option<&str> {
    let id = key.strip_prefix("discord:dm:")?.trim();
    let ok = (2..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok.then_some(id)
}

fn pinned_channel_key(v: &Value) -> Option<String> {
    let raw = match v {
        Value::Object(_) => ["key", "channel", "channelId", "id"]
            .iter()
            .find_map(|k| v.get(*k).filter(|x| !x.is_null()))
            .map(|x| match x {
                Value::String(t) => t.clone(),
                other => other.to_string(),
            })?,
        Value::String(t) => t.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let t = raw.trim();
    if let Some(id) = parse_discord_chat(t) {
        return Some(format!("discord:{id}"));
    }
    if (5..=32).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()) {
        return Some(format!("discord:{t}"));
    }
    if let Some(g) = t.strip_prefix("group:") {
        if (8..=128).contains(&g.len())
            && g.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Some(t.to_string());
        }
    }
    None
}

/// JS `sanitizePinnedChannels`.
pub fn pinned_channels(v: Option<&Value>) -> Vec<String> {
    let items: Vec<&Value> = match v {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.iter().collect(),
        Some(other) => vec![other],
    };
    let mut out: Vec<String> = Vec::new();
    for it in items {
        if let Some(k) = pinned_channel_key(it) {
            if !out.contains(&k) {
                out.push(k);
                if out.len() >= MAX_PINNED_CHANNELS {
                    break;
                }
            }
        }
    }
    out
}

/// Discord rail rows from the `/discord/guilds` catalog (JS
/// `chatChannelsFromCatalog`).
pub fn discord_rows(catalog: &Value) -> Vec<Value> {
    let mut rows = Vec::new();
    for g in arr(catalog, "guilds") {
        for ch in arr(g, "channels") {
            if ch.get("chatInsight").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let id = match ch.get("id") {
                Some(Value::String(t)) => t.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => continue,
            };
            rows.push(json!({
                "key": format!("discord:{id}"),
                "label": format!("#{}", s(ch, "name")),
                "kind": "discord",
                "guildId": g.get("id"),
                "guildName": g.get("name"),
                "channelId": id,
            }));
        }
    }
    rows
}

/// The local bot's DM row (JS `botDmChannelFromCatalog`).
pub fn bot_dm_row(catalog: &Value) -> Option<Value> {
    if catalog.get("botReady").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let id = match catalog.get("botUserId") {
        Some(Value::String(t)) => t.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return None,
    };
    let key = format!("discord:dm:{id}");
    parse_discord_dm(&key)?;
    let label = match opt(catalog, "botUser") {
        Some(u) => {
            let base = match u.rfind('#') {
                Some(i) if i + 1 < u.len() && u[i + 1..].bytes().all(|b| b.is_ascii_digit()) => {
                    &u[..i]
                }
                _ => u,
            };
            format!("DM {base}")
        }
        None => "DM Bot".to_string(),
    };
    Some(json!({ "key": key, "label": label, "kind": "discord-dm" }))
}

/// JS `flattenChatChannels`: Fabric channels (with Discord merged onto
/// groups that pin a Discord channel), then leftover Discord channels, then
/// the bot DM.
pub fn flatten(
    fabric: &[Value],
    discord: &[Value],
    groups: &[Value],
    bot_dm: Option<&Value>,
) -> Vec<ChannelRow> {
    // Bridges from group pins.
    let mut by_group: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut by_discord: BTreeMap<String, (String, String)> = BTreeMap::new();
    for g in groups {
        let Some(id) = opt(g, "id") else { continue };
        let mut keys = Vec::new();
        for k in pinned_channels(g.get("pinnedChannels")) {
            if parse_discord_chat(&k).is_none() {
                continue;
            }
            by_discord
                .entry(k.clone())
                .or_insert_with(|| (id.to_string(), opt(g, "name").unwrap_or(id).to_string()));
            keys.push(k);
        }
        if !keys.is_empty() {
            by_group.insert(id.to_string(), keys);
        }
    }
    let discord_by_key: BTreeMap<&str, &Value> = discord
        .iter()
        .filter_map(|d| opt(d, "key").map(|k| (k, d)))
        .collect();

    let mut out: Vec<ChannelRow> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for ch in fabric {
        let Some(key) = opt(ch, "key") else { continue };
        if seen.iter().any(|x| x == key) {
            continue;
        }
        let kind = s(ch, "kind").to_string();
        let group_id = opt(ch, "groupId").map(str::to_string);
        let mut row = ChannelRow {
            key: key.to_string(),
            label: opt(ch, "label").unwrap_or(key).to_string(),
            kind: kind.clone(),
            fabric_key: Some(key.to_string()),
            discord_keys: vec![],
            bridged: false,
            guild_name: None,
            group_id: group_id.clone(),
            peer: opt(ch, "peerPubkey").map(str::to_string),
        };
        if kind == "group" {
            if let Some(keys) = group_id.as_ref().and_then(|g| by_group.get(g)) {
                row.bridged = true;
                row.discord_keys = keys.clone();
                row.guild_name = discord_by_key
                    .get(keys[0].as_str())
                    .and_then(|d| opt(d, "guildName"))
                    .map(str::to_string);
            }
        }
        seen.push(row.key.clone());
        out.push(row);
    }
    let consumed: Vec<String> = out.iter().flat_map(|r| r.discord_keys.clone()).collect();
    for ch in discord {
        let Some(key) = opt(ch, "key") else { continue };
        if consumed.iter().any(|x| x == key) || seen.iter().any(|x| x == key) {
            continue;
        }
        let mut row = ChannelRow {
            key: key.to_string(),
            label: opt(ch, "label").unwrap_or(key).to_string(),
            kind: opt(ch, "kind").unwrap_or("discord").to_string(),
            fabric_key: None,
            discord_keys: vec![key.to_string()],
            bridged: false,
            guild_name: opt(ch, "guildName").map(str::to_string),
            group_id: None,
            peer: None,
        };
        if let Some((gid, _gname)) = by_discord.get(key) {
            let fk = format!("group:{gid}");
            if seen.contains(&fk) {
                continue;
            }
            row.bridged = true;
            row.fabric_key = Some(fk);
            row.group_id = Some(gid.clone());
        }
        seen.push(row.key.clone());
        out.push(row);
    }
    if let Some(dm) = bot_dm {
        if let Some(key) = opt(dm, "key") {
            if !seen.iter().any(|x| x == key) {
                out.push(ChannelRow {
                    key: key.to_string(),
                    label: s(dm, "label").to_string(),
                    kind: "discord-dm".into(),
                    fabric_key: None,
                    discord_keys: vec![key.to_string()],
                    bridged: false,
                    guild_name: None,
                    group_id: None,
                    peer: None,
                });
            }
        }
    }
    out
}

/// JS `mergeDiscordThreadMessages`: stored rows win over the Discord
/// insight rows for the same message; sorted by `ts`, then id.
pub fn merge_discord(stored: &[Value], insight: &[Value]) -> Vec<Value> {
    fn key_of(m: &Value) -> Option<String> {
        if let Some(d) = opt(m, "discordMessageId") {
            return Some(format!("d:{d}"));
        }
        let id = s(m, "id");
        if let Some(rest) = id.strip_prefix("discord-msg:") {
            return Some(format!("d:{rest}"));
        }
        (!id.is_empty()).then(|| format!("id:{id}"))
    }
    let mut by: BTreeMap<String, Value> = BTreeMap::new();
    for m in insight {
        if let Some(k) = key_of(m) {
            by.insert(k, m.clone());
        }
    }
    for m in stored {
        if let Some(k) = key_of(m) {
            let merged = match (by.remove(&k), m) {
                (Some(Value::Object(mut prev)), Value::Object(next)) => {
                    for (a, b) in next {
                        prev.insert(a.clone(), b.clone());
                    }
                    Value::Object(prev)
                }
                _ => m.clone(),
            };
            by.insert(k, merged);
        }
    }
    let mut v: Vec<Value> = by.into_values().collect();
    v.sort_by(|a, b| {
        let ta = a.get("ts").map(Value::to_string).unwrap_or_default();
        let tb = b.get("ts").map(Value::to_string).unwrap_or_default();
        ta.cmp(&tb).then_with(|| s(a, "id").cmp(s(b, "id")))
    });
    v
}

/// What a finished chat request was for.
pub(crate) enum ChatOp {
    Send { file: bool },
    Pin { id: String, pinned: bool },
    Receipt,
}

pub struct ChatScreen {
    pub(crate) channel: String,
    pub(crate) channels: Poller,
    messages: Poller,
    pub(crate) insight: Option<Poller>,
    pub(crate) discord: Poller,
    pub(crate) groups: Poller,
    pub(crate) settings: Poller,
    pub(crate) draft: String,
    pub(crate) busy: Busy<ChatOp>,
    pin_override: BTreeMap<String, bool>,
    pub(crate) flash: Flash,
    reopen: Reopen,
    pub(crate) people: PeoplePanel,
    /// `None`: shown when the window is wide enough.
    pub(crate) people_open: Option<bool>,
    /// Conversations opened here that may have no messages yet.
    pub(crate) opened: Vec<Value>,
    /// The "paste a key" form, when open, and its error.
    pub(crate) new_dm: Option<(String, Option<&'static str>)>,
    pub(crate) channel_query: String,
    pub(crate) channel_kind: KindFilter,
    pub(crate) files: Files,
    /// A file read from disk, waiting for Send.
    pub(crate) file: Option<PendingFile>,
    /// Download fee typed by the player; `None` uses the sidecar's default.
    pub(crate) fee: Option<String>,
    pub(crate) slash_at: usize,
    pub(crate) slash_closed: bool,
    pub(crate) help_open: bool,
    pins_open: bool,
    /// Message to scroll to on this frame, and the one kept marked.
    pub(crate) jump: Option<String>,
    pub(crate) highlight: Option<String>,
}

fn messages_path(channel: &str) -> String {
    p(&format!(
        "/chat/messages?channel={}&limit=200",
        enc(channel)
    ))
}

impl Default for ChatScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatScreen {
    pub fn new() -> Self {
        ChatScreen {
            channel: "global".into(),
            channels: Poller::new(p("/chat/channels"), CHAT_EVERY),
            messages: Poller::new(messages_path("global"), CHAT_EVERY),
            insight: None,
            discord: Poller::new(p("/discord/guilds"), DISCORD_EVERY),
            groups: Poller::new(p("/groups"), GROUPS_EVERY),
            settings: Poller::new("/settings", SETTINGS_EVERY),
            draft: String::new(),
            busy: Busy::default(),
            pin_override: BTreeMap::new(),
            flash: Flash::default(),
            reopen: Reopen::default(),
            people: PeoplePanel::default(),
            people_open: None,
            opened: Vec::new(),
            new_dm: None,
            channel_query: String::new(),
            channel_kind: KindFilter::All,
            files: Files::default(),
            file: None,
            fee: None,
            slash_at: 0,
            slash_closed: false,
            help_open: false,
            pins_open: false,
            jump: None,
            highlight: None,
        }
    }

    /// Open a channel (rail click). Drops any answer still in flight for
    /// the previous channel.
    pub(crate) fn pick(&mut self, key: &str) {
        if key == self.channel {
            return;
        }
        self.channel = key.to_string();
        self.messages = Poller::new(messages_path(key), CHAT_EVERY);
        self.insight = parse_discord_chat(key).map(|id| {
            Poller::new(
                p(&format!("/discord/channels/{}?limit=50", enc(id))),
                CHAT_EVERY,
            )
        });
        self.pin_override.clear();
        self.flash.clear();
        self.jump = None;
        self.highlight = None;
    }

    fn rows(&self) -> Vec<ChannelRow> {
        let catalog = self.discord.value().map(gc_screen::data);
        let drows = catalog.map(discord_rows).unwrap_or_default();
        let bot = catalog.and_then(bot_dm_row);
        let mut fabric = list(self.channels.value()).to_vec();
        // `flatten` keeps the first row of each key: the sidecar's wins.
        fabric.extend(self.opened.iter().cloned());
        let mut rows = flatten(&fabric, &drows, list(self.groups.value()), bot.as_ref());
        let names = self.people.names();
        for r in rows.iter_mut().filter(|r| r.kind == "dm") {
            let name = r.peer.as_deref().and_then(|k| names.get(&person_key(k)));
            if let Some(n) = name {
                r.label = format!("DM {n}");
            }
        }
        rows
    }

    fn listen_only(&self, row: Option<&ChannelRow>) -> bool {
        let Some(row) = row else { return false };
        if !row.discord_only() {
            return false;
        }
        let Some(id) = parse_discord_chat(&row.key) else {
            return false;
        };
        self.settings
            .value()
            .and_then(|v| v.get("settings"))
            .and_then(|st| st.get("discordChatDirections"))
            .and_then(|d| d.get(id))
            .and_then(Value::as_str)
            .is_some_and(|d| d == "listen" || d == "listen-only")
    }

    fn current_messages(&self) -> Vec<Value> {
        let stored = list(self.messages.value());
        let mut msgs = match &self.insight {
            Some(ins) => {
                let im = ins
                    .value()
                    .map(gc_screen::data)
                    .map(|d| arr(d, "messages").to_vec())
                    .unwrap_or_default();
                merge_discord(stored, &im)
            }
            None => stored.to_vec(),
        };
        for m in &mut msgs {
            if let Some(p) = self.pin_override.get(s(m, "id")) {
                m["pinned"] = Value::Bool(*p);
            }
        }
        msgs
    }

    fn finish(&mut self) {
        let Some((op, res)) = self.busy.poll() else {
            return;
        };
        match (op, res) {
            (_, Err(e)) => self.flash.err(err_text(&e)),
            (ChatOp::Send { file }, Ok(v)) => {
                self.draft.clear();
                self.file = None;
                self.messages.refresh();
                self.channels.refresh();
                if file && files::attachment(gc_screen::data(&v)).is_none() {
                    self.flash
                        .err("The message was sent, but without the file.");
                }
            }
            (ChatOp::Pin { id, pinned }, Ok(v)) => {
                let got = gc_screen::data(&v)
                    .get("pinned")
                    .and_then(Value::as_bool)
                    .unwrap_or(pinned);
                self.pin_override.insert(id, got);
            }
            (ChatOp::Receipt, Ok(_)) => self.messages.refresh(),
        }
    }

    fn message(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, m: &Value, me: Option<&str>) {
        let id = s(m, "id").to_string();
        let author = s(m, "author");
        let who = opt(m, "handle")
            .map(str::to_string)
            .unwrap_or_else(|| util::short_key(author));
        let who = plain(&who);
        let pinned = m.get("pinned").and_then(Value::as_bool) == Some(true);
        let mine = me.is_some_and(|k| same_key(k, author));
        let top = ui.cursor().min;
        ui.horizontal(|ui| {
            let name = egui::Label::new(RichText::new(&who).strong().color(if mine {
                theme::accent_ink()
            } else {
                theme::ink()
            }))
            .sense(Sense::click());
            if ui.add(name).on_hover_text(author).clicked() && !author.is_empty() {
                self.people_open = Some(true);
                self.people.show_card(author);
            }
            ui.label(RichText::new(util::short_time(&m["ts"])).color(theme::faint()))
                .on_hover_text(m["ts"].as_str().unwrap_or(""));
            if pinned {
                badge(ui, "pinned", theme::Status::Warning);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can_pin = me.is_some() && !id.is_empty() && !id.starts_with("discord-msg:");
                if can_pin {
                    ui.add_enabled_ui(!self.busy.is_busy(), |ui| {
                        let label = if pinned { "Unpin" } else { "Pin" };
                        let who_sees = if self.channel.starts_with("group:") {
                            "Pins are shared with the group."
                        } else {
                            "Pins in this channel stay on this computer."
                        };
                        if ghost_button(ui, label).on_hover_text(who_sees).clicked() {
                            let pending = cx.remote.post(
                                &p(&format!("/chat/messages/{}/pin", enc(&id))),
                                &json!({ "pinned": !pinned }),
                            );
                            self.busy.start(
                                ChatOp::Pin {
                                    id: id.clone(),
                                    pinned: !pinned,
                                },
                                pending,
                            );
                        }
                    });
                }
            });
        });
        let text = files::caption(m);
        if !text.is_empty() {
            ui.label(RichText::new(text).color(theme::ink()));
        }
        if let Some(a) = files::attachment(m) {
            self.file_card(ui, cx, &a);
        }
        if let Some(d) = m.get("delivery").filter(|d| d.get("aggregate").is_some()) {
            self.delivery(ui, cx, &id, d);
        } else if s(m, "channel").starts_with("group:")
            && s(m, "kind") != "discord"
            && opt(m, "wireHash").is_none()
        {
            ui.label(
                RichText::new("not on the network yet")
                    .small()
                    .color(theme::faint()),
            );
        }
        let area =
            egui::Rect::from_min_max(top, egui::pos2(ui.max_rect().right(), ui.cursor().min.y));
        if self.jump.as_deref() == Some(id.as_str()) {
            self.jump = None;
            ui.scroll_to_rect(area, Some(Align::Center));
        }
        if self.highlight.as_deref() == Some(id.as_str()) {
            ui.painter()
                .rect_filled(area, theme::radius(), theme::wash_selected());
        }
        ui.add_space(4.0);
    }

    /// Delivery ticks (JS `DeliverySync`): received / receipt aggregate,
    /// with a "send receipt" action when this reader has not receipted.
    fn delivery(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, chat_id: &str, d: &Value) {
        let agg = &d["aggregate"];
        let local = &d["local"];
        let readers = util::num(d, "readers");
        let tick = |on: bool| if on { "✔" } else { "○" };
        let recv_on = agg.get("received").and_then(Value::as_bool) == Some(true);
        let rcpt_on = agg.get("receipt").and_then(Value::as_bool) == Some(true);
        let wire = opt(d, "wireHash").map(str::to_string);
        let can_ack = wire.is_some() && local.get("receipt").and_then(Value::as_bool) != Some(true);
        ui.horizontal(|ui| {
            let c = |on: bool| if on { theme::success() } else { theme::faint() };
            ui.label(
                RichText::new(format!(
                    "{} received {}/{}",
                    tick(recv_on),
                    util::num(d, "receivedCount"),
                    readers
                ))
                .small()
                .color(c(recv_on)),
            );
            ui.label(
                RichText::new(format!(
                    "{} receipt {}/{}",
                    tick(rcpt_on),
                    util::num(d, "receiptCount"),
                    readers
                ))
                .small()
                .color(c(rcpt_on)),
            );
            if wire.is_none() {
                ui.label(RichText::new("awaiting wire").small().color(theme::faint()));
            }
            if can_ack {
                ui.add_enabled_ui(!self.busy.is_busy(), |ui| {
                    if ui
                        .small_button("Send receipt")
                        .on_hover_text("Tells the group, signed with your key, that you got this.")
                        .clicked()
                    {
                        let hash = wire.clone().unwrap_or_default().to_lowercase();
                        let mut body = json!({ "chatMessageId": chat_id });
                        if let Some(c) = opt(d, "contractId") {
                            body["contractId"] = json!(c);
                        }
                        let pending = cx
                            .remote
                            .post(&p(&format!("/delivery/{}/receipt", enc(&hash))), &body);
                        self.busy.start(ChatOp::Receipt, pending);
                    }
                });
            }
        });
    }
}

impl Screen for ChatScreen {
    fn id(&self) -> &str {
        crate::CHAT_TAB.0
    }
    fn title(&self) -> &str {
        "Chat"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, gates: &Gates) -> bool {
        !gates.offline
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        match ev {
            ShellEvent::Picked { id, paths } => self.files.on_picked(*id, paths),
            ShellEvent::IdentityChanged => {
                // Conversations and an unsent file belong to the old identity.
                self.opened.clear();
                self.file = None;
                self.people.close_card();
                self.pick("global");
            }
            ShellEvent::SettingsChanged => self.settings.refresh(),
            // A group or contract share: the Groups tab takes it.
            ShellEvent::FabricLink(_) => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let me = util::me(cx);
        self.take_request(cx, me.as_deref());
        if self.reopen.check(ui.ctx()) {
            self.channels.refresh();
            self.messages.refresh();
        }
        let now = cx.now;
        util::tick(ui, &mut self.channels, cx.remote, now);
        if self.messages.tick(ui.ctx(), cx.remote, now) {
            self.pin_override.clear();
        }
        if let Some(ins) = self.insight.as_mut() {
            ins.tick(ui.ctx(), cx.remote, now);
        }
        self.discord.tick(ui.ctx(), cx.remote, now);
        self.groups.tick(ui.ctx(), cx.remote, now);
        self.settings.tick(ui.ctx(), cx.remote, now);
        self.finish();
        match self.files.pump(ui.ctx(), cx.actions) {
            Some(FileNews::Ready(f)) => self.file = Some(f),
            Some(FileNews::Saved(path)) => self.flash.ok(format!("Saved to {}", path.display())),
            Some(FileNews::Failed(e)) => self.flash.err(e),
            None => {}
        }

        let rows = self.rows();
        let msgs = self.current_messages();
        let row = rows.iter().find(|r| r.matches(&self.channel)).cloned();
        let people_open = self
            .people_open
            .unwrap_or_else(|| ui.available_width() >= 900.0);
        let mut picked = None;
        egui::Panel::left("chat-channels")
            .resizable(false)
            .exact_size(220.0)
            .show(ui, |ui| picked = self.rail(ui, &rows, me.as_deref()));
        if people_open {
            egui::Panel::right("chat-people-panel")
                .resizable(false)
                .exact_size(240.0)
                .show(ui, |ui| {
                    // A child of fixed size: something too wide (a long
                    // name) is cut at the right edge instead of widening the
                    // panel, which would push its left edge out of sight.
                    let rect = ui.available_rect_before_wrap();
                    ui.allocate_rect(rect, egui::Sense::hover());
                    let mut fixed = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    self.people_panel(&mut fixed, cx, row.as_ref(), &msgs);
                });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.conversation(ui, cx, row.as_ref(), &msgs, people_open)
        });
        if let Some(k) = picked {
            self.pick(&k);
            ui.ctx().request_repaint();
        }
    }
}

impl ChatScreen {
    fn conversation(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        row: Option<&ChannelRow>,
        msgs: &[Value],
        people_open: bool,
    ) {
        let me = util::me(cx);
        let listen_only = self.listen_only(row);
        let title = row
            .map(|r| r.label.clone())
            .unwrap_or_else(|| self.channel.clone());
        let pinned: Vec<&Value> = msgs
            .iter()
            .filter(|m| m.get("pinned").and_then(Value::as_bool) == Some(true))
            .collect();
        ui.horizontal(|ui| {
            util::heading(ui, &title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if people_open {
                    "Hide people"
                } else {
                    "Show people"
                };
                if ghost_button(ui, label).clicked() {
                    self.people_open = Some(!people_open);
                }
                if ghost_button(ui, &format!("Pinned ({})", pinned.len())).clicked() {
                    self.pins_open = !self.pins_open;
                }
            });
        });
        self.flash.show(ui);
        if let Some(e) = self.messages.error() {
            ui.label(RichText::new(err_text(e)).color(theme::hostile()));
        }
        if self.pins_open {
            self.pins(ui, &pinned);
        }
        egui::Panel::bottom("chat-compose")
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                if listen_only {
                    util::muted(
                        ui,
                        "Channel is listen-only — Chat → Discord posting is disabled.",
                    );
                } else {
                    self.composer(ui, cx, row);
                }
            });
        ScrollArea::vertical()
            .id_salt("chat-messages")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.messages.loading() {
                    util::muted(ui, "Loading…");
                } else if msgs.is_empty() && self.messages.error().is_none() {
                    util::muted(ui, "No messages yet. Say hello.");
                }
                for m in msgs {
                    self.message(ui, cx, m, me.as_deref());
                }
            });
    }
}
