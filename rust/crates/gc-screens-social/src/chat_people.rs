//! People in chat (JS `functions/chatMemberSort.js`,
//! `functions/chatPeopleSearch.js`, `Chat.js` `refreshMembers` /
//! `renderMemberCard`): who is in the open channel, who is online, a search
//! over everyone this app knows of, and a card per person.
//!
//! Polls `P/presence/roster` every 10 s while the panel is shown (the JS
//! asks every 3 s). `P/profiles/<key>` is fetched when a card is opened.
//! Not ported: private notes and inviting someone to a group from the card.

use crate::chat::ChannelRow;
use crate::chat_keys::{discord_user, dm_peer, person_key, plain, same_key, x_only};
use crate::chat_search::normalize;
use crate::util::{self, arr, enc, err_text, opt, p, s};
use egui::{RichText, ScrollArea, Sense, Ui};
use gc_screen::{Cx, Poller};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel_frame, pill, primary_button, section_label};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

pub const ROSTER_EVERY: Duration = Duration::from_secs(10);
const PROFILE_EVERY: Duration = Duration::from_secs(60);
/// JS `DIRECTORY_LIMIT`.
const SEARCH_LIMIT: usize = 24;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    /// Compressed key when known, else x-only, or `discord:<user id>`.
    pub key: String,
    pub name: Option<String>,
    pub online: bool,
    pub ship: Option<String>,
    pub place: Option<String>,
    pub destination: Option<String>,
    /// Your own entry while you do not share your presence.
    pub private: bool,
    /// `creator`, `signer` or `member` of the open group.
    pub role: Option<&'static str>,
    pub discord_id: Option<String>,
    pub bot: bool,
    pub guilds: Vec<String>,
    pub groups: Vec<String>,
    /// Time of the last message in the open channel (ISO text), or "".
    pub last: String,
}

impl Person {
    pub fn fabric(&self) -> bool {
        x_only(&self.key).is_some()
    }
    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| {
            if self.fabric() {
                util::short_key(&self.key)
            } else {
                "Discord user".into()
            }
        })
    }
    fn matches(&self, q: &str) -> bool {
        let mut hay = vec![self.key.as_str()];
        hay.extend(self.name.as_deref());
        hay.extend(self.discord_id.as_deref());
        hay.extend(self.role);
        hay.extend(self.ship.as_deref());
        hay.extend(self.guilds.iter().map(String::as_str));
        hay.extend(self.groups.iter().map(String::as_str));
        hay.join(" ").to_lowercase().contains(q)
    }
}

/// People by [`person_key`]; adding the same person again fills the gaps.
#[derive(Default)]
struct People(BTreeMap<String, Person>);

impl People {
    fn at(&mut self, key: &str) -> &mut Person {
        let e = self.0.entry(person_key(key)).or_default();
        if e.key.len() < key.trim().len() {
            e.key = key.trim().to_string();
        }
        e
    }
    fn name(&mut self, key: &str, name: Option<&str>) {
        let e = self.at(key);
        if e.name.is_none() {
            e.name = name
                .map(|n| plain(n).trim().to_string())
                .filter(|n| !n.is_empty());
        }
    }
    fn presence(&mut self, key: &str, v: &Value) {
        self.name(key, opt(v, "nickname"));
        let e = self.at(key);
        e.online = v.get("online").and_then(Value::as_bool) == Some(true);
        e.ship = thing(v, "ship");
        e.place = thing(v, "location");
        e.destination = thing(v, "destination");
        e.private = v.get("sharing").and_then(Value::as_bool) == Some(false);
    }
    fn sorted(self) -> Vec<Person> {
        let mut v: Vec<Person> = self.0.into_values().collect();
        v.sort_by(|a, b| {
            b.online
                .cmp(&a.online)
                .then_with(|| b.last.cmp(&a.last))
                .then_with(|| {
                    let n = |p: &Person| p.name.as_ref().unwrap_or(&p.key).to_lowercase();
                    n(a).cmp(&n(b))
                })
        });
        v
    }
}

/// Name of a ship or place in a presence answer.
fn thing(v: &Value, key: &str) -> Option<String> {
    let t = v.get(key)?;
    opt(t, "name")
        .or_else(|| opt(t, "slug"))
        .or_else(|| opt(t, "token"))
        .map(plain)
}

/// Everything the lists are built from.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub me: &'a str,
    pub nickname: Option<&'a str>,
    pub channel: &'a str,
    pub row: Option<&'a ChannelRow>,
    pub messages: &'a [Value],
    pub groups: &'a [Value],
    /// The `/discord/guilds` answer's data.
    pub catalog: Option<&'a Value>,
    /// The open Discord channel's answer's data.
    pub discord: Option<&'a Value>,
}

fn roster_map(roster: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
    roster
        .map(gc_screen::data)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
}

fn linked_key<'a>(catalog: Option<&'a Value>, discord_id: &str) -> Option<&'a str> {
    arr(catalog?, "identityLinks")
        .iter()
        .find(|l| s(l, "discordUserId") == discord_id)
        .and_then(|l| opt(l, "pubkey"))
}

fn add_discord(people: &mut People, m: &Value, catalog: Option<&Value>, guild: Option<&str>) {
    let id = match m.get("id") {
        Some(Value::String(t)) if !t.is_empty() => t.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return,
    };
    let key = linked_key(catalog, &id)
        .map(str::to_string)
        .unwrap_or_else(|| format!("discord:{id}"));
    people.name(&key, opt(m, "displayName").or_else(|| opt(m, "username")));
    let e = people.at(&key);
    e.online |= matches!(s(m, "status"), "online" | "idle" | "dnd");
    e.bot |= m.get("bot").and_then(Value::as_bool) == Some(true);
    e.discord_id = Some(id);
    if let Some(g) = guild {
        if !e.guilds.iter().any(|x| x == g) {
            e.guilds.push(g.to_string());
        }
    }
}

/// The people of the open channel and the list's title.
pub fn members(src: Sources<'_>, roster: Option<&Value>) -> (&'static str, Vec<Person>) {
    let mut people = People::default();
    let authors = |people: &mut People| {
        for m in src.messages {
            let Some(a) = opt(m, "author") else { continue };
            people.name(a, opt(m, "handle"));
            let ts = s(m, "ts");
            let e = people.at(a);
            if let Some(id) = discord_user(a) {
                e.discord_id = Some(id.to_string());
            }
            if ts > e.last.as_str() {
                e.last = ts.to_string();
            }
        }
    };
    let group = src
        .row
        .and_then(|r| r.group_id.as_deref())
        .or_else(|| src.channel.strip_prefix("group:"));
    let title;
    if let Some(peer) = dm_peer(src.channel, src.me) {
        title = "In this conversation";
        people.at(&peer);
        people.at(src.me);
        authors(&mut people);
    } else if let Some(id) = src.channel.strip_prefix("discord:dm:") {
        title = "In this conversation";
        let key = linked_key(src.catalog, id)
            .map(str::to_string)
            .unwrap_or_else(|| format!("discord:{id}"));
        people.at(src.me);
        people.at(&key).discord_id = Some(id.to_string());
        authors(&mut people);
    } else if src.channel.starts_with("discord:") {
        title = "On this server";
        for m in src.discord.map(|d| arr(d, "members")).unwrap_or_default() {
            add_discord(&mut people, m, src.catalog, None);
        }
        authors(&mut people);
    } else if let Some(gid) = group {
        title = "Group members";
        authors(&mut people);
        if let Some(g) = src.groups.iter().find(|g| s(g, "id") == gid) {
            let signers = arr(g, "validators");
            for pk in arr(g, "members").iter().filter_map(Value::as_str) {
                people.at(pk).role = Some(if same_key(pk, s(g, "creator")) {
                    "creator"
                } else if signers
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|v| same_key(v, pk))
                {
                    "signer"
                } else {
                    "member"
                });
            }
        }
    } else {
        title = "People";
        authors(&mut people);
        for (key, _) in roster_map(roster) {
            people.at(key);
        }
        people.at(src.me);
    }
    // What we know about them from presence, for those already listed.
    for (key, v) in roster_map(roster) {
        if people.0.contains_key(&person_key(key)) {
            people.presence(key, v);
        }
    }
    people.name(src.me, src.nickname);
    (title, people.sorted())
}

/// Everyone this app knows of: presence, chat, Discord servers, groups.
pub fn directory(src: Sources<'_>, roster: Option<&Value>, shown: &[Person]) -> Vec<Person> {
    let mut people = People::default();
    for m in shown {
        people.0.insert(person_key(&m.key), m.clone());
    }
    for (key, v) in roster_map(roster) {
        people.presence(key, v);
    }
    for g in src.catalog.map(|c| arr(c, "guilds")).unwrap_or_default() {
        for m in arr(g, "members") {
            add_discord(
                &mut people,
                m,
                src.catalog,
                opt(g, "name").or_else(|| opt(g, "id")),
            );
        }
    }
    for g in src.groups {
        let Some(name) = opt(g, "name").or_else(|| opt(g, "id")) else {
            continue;
        };
        for pk in arr(g, "members").iter().filter_map(Value::as_str) {
            let e = people.at(pk);
            if !e.groups.iter().any(|x| x == name) {
                e.groups.push(name.to_string());
            }
        }
    }
    people.sorted()
}

/// People outside the open channel that match the search.
pub fn search_others(everyone: &[Person], shown: &[Person], query: &str) -> Vec<Person> {
    let q = normalize(query);
    if q.is_empty() {
        return vec![];
    }
    let here: Vec<String> = shown.iter().map(|m| person_key(&m.key)).collect();
    everyone
        .iter()
        .filter(|m| !here.contains(&person_key(&m.key)) && m.matches(&q))
        .take(SEARCH_LIMIT)
        .cloned()
        .collect()
}

/// Groups both people are in (all of that person's groups when it is you),
/// as `(id, name)`.
pub fn common_groups(groups: &[Value], me: &str, who: &str) -> Vec<(String, String)> {
    let has = |g: &Value, k: &str| {
        arr(g, "members")
            .iter()
            .filter_map(Value::as_str)
            .any(|m| same_key(m, k))
    };
    groups
        .iter()
        .filter(|g| has(g, me) && has(g, who))
        .filter_map(|g| {
            let id = opt(g, "id")?;
            Some((id.to_string(), opt(g, "name").unwrap_or(id).to_string()))
        })
        .collect()
}

/// What the player asked for in the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeopleEvent {
    Message { key: String, name: Option<String> },
    Discord { id: String, name: Option<String> },
    Open(String),
}

pub struct PeoplePanel {
    pub query: String,
    pub(crate) selected: Option<String>,
    roster: Poller,
    profile: Option<Poller>,
}

impl Default for PeoplePanel {
    fn default() -> Self {
        PeoplePanel {
            query: String::new(),
            selected: None,
            roster: Poller::new(p("/presence/roster"), ROSTER_EVERY),
            profile: None,
        }
    }
}

impl PeoplePanel {
    /// Open (or close, when it is open already) someone's card.
    pub fn select(&mut self, key: &str) {
        let k = person_key(key);
        if self.selected.as_ref() == Some(&k) {
            self.close_card();
        } else {
            self.profile = x_only(key)
                .is_some()
                .then(|| Poller::new(p(&format!("/profiles/{}", enc(key))), PROFILE_EVERY));
            self.selected = Some(k);
        }
    }

    pub fn show_card(&mut self, key: &str) {
        if self.selected.as_ref() != Some(&person_key(key)) {
            self.select(key);
        }
    }

    pub fn close_card(&mut self) {
        self.selected = None;
        self.profile = None;
    }

    /// Published names by [`person_key`], for direct-message titles.
    pub fn names(&self) -> BTreeMap<String, String> {
        roster_map(self.roster.value())
            .filter_map(|(k, v)| Some((person_key(k), plain(opt(v, "nickname")?))))
            .collect()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        src: Sources<'_>,
        bot_ready: bool,
    ) -> Option<PeopleEvent> {
        self.roster.tick(ui.ctx(), cx.remote, cx.now);
        if let Some(pr) = self.profile.as_mut() {
            pr.tick(ui.ctx(), cx.remote, cx.now);
        }
        let (title, here) = members(src, self.roster.value());
        let everyone = directory(src, self.roster.value(), &here);
        let q = normalize(&self.query);
        let mut event = None;

        let online = here.iter().filter(|m| m.online).count();
        section_label(ui, title);
        util::muted(ui, format!("{} people, {online} online", here.len()));
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .id_salt("chat-people-search")
                .hint_text("Search people")
                .desired_width(f32::INFINITY),
        );
        if let Some(e) = self.roster.error() {
            ui.label(
                RichText::new(format!("Could not load who is online: {}", err_text(e)))
                    .small()
                    .color(theme::hostile()),
            );
        }
        if let Some(k) = self.selected.clone() {
            let who = everyone
                .iter()
                .find(|m| person_key(&m.key) == k)
                .cloned()
                .unwrap_or_else(|| Person {
                    discord_id: discord_user(&k).map(str::to_string),
                    key: k,
                    ..Person::default()
                });
            // Leaves room for the list below, however much the card holds.
            event = ScrollArea::vertical()
                .id_salt("chat-person-card")
                .max_height(ui.available_height() * 0.65)
                .show(ui, |ui| self.card(ui, src, &who, bot_ready))
                .inner;
        }
        ScrollArea::vertical()
            .id_salt("chat-people")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let visible: Vec<&Person> = here
                    .iter()
                    .filter(|m| q.is_empty() || m.matches(&q))
                    .collect();
                if visible.is_empty() && !q.is_empty() {
                    util::muted(ui, "No one here matches.");
                }
                for m in visible {
                    self.person(ui, m, src.me);
                }
                let others = search_others(&everyone, &here, &self.query);
                if !others.is_empty() {
                    ui.add_space(6.0);
                    section_label(ui, "Elsewhere");
                    for m in &others {
                        self.person(ui, m, src.me);
                    }
                }
            });
        event
    }

    fn person(&mut self, ui: &mut Ui, m: &Person, me: &str) {
        let open = self.selected.as_deref() == Some(person_key(&m.key).as_str());
        ui.horizontal(|ui| {
            dot(ui, m.online);
            let color = if same_key(&m.key, me) {
                theme::accent_ink()
            } else {
                theme::ink()
            };
            if ui
                .selectable_label(open, RichText::new(m.label()).color(color))
                .on_hover_text(&m.key)
                .clicked()
            {
                self.select(&m.key);
            }
            if let Some(r) = m.role.filter(|r| *r != "member") {
                pill(ui, r, theme::neutral());
            }
            if m.bot {
                pill(ui, "bot", theme::neutral());
            } else if !m.fabric() {
                pill(ui, "discord", theme::neutral());
            }
        });
        if let Some(ship) = &m.ship {
            ui.label(RichText::new(ship).small().color(theme::faint()));
        }
    }

    fn card(
        &mut self,
        ui: &mut Ui,
        src: Sources<'_>,
        m: &Person,
        bot_ready: bool,
    ) -> Option<PeopleEvent> {
        let mut event = None;
        let detail = self
            .profile
            .as_ref()
            .and_then(Poller::value)
            .map(gc_screen::data);
        let profile = detail.and_then(|d| d.get("profile"));
        let field = |k: &str| {
            profile
                .and_then(|v| opt(v, k))
                .map(|t| plain(t).trim().to_string())
                .filter(|t| !t.is_empty())
        };
        let name = field("nickname").or_else(|| m.name.clone());
        let handle = field("scHandle");
        let bio = field("bio");
        let failed = self.profile.as_ref().and_then(Poller::error).map(err_text);
        let is_me = same_key(&m.key, src.me);
        let mut close = false;

        panel_frame().inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                dot(ui, m.online);
                ui.label(
                    RichText::new(name.clone().unwrap_or_else(|| m.label()))
                        .strong()
                        .color(theme::ink()),
                );
                ui.label(
                    RichText::new(if m.online { "online" } else { "offline" })
                        .small()
                        .color(theme::muted()),
                );
            });
            let key = m.discord_id.as_deref().filter(|_| !m.fabric());
            let key = key.unwrap_or(&m.key);
            ui.add(
                egui::Label::new(
                    RichText::new(key)
                        .font(egui::FontId::new(10.5, theme::mono()))
                        .color(theme::muted()),
                )
                .wrap_mode(egui::TextWrapMode::Wrap),
            );
            let mut line = |label: &str, v: &Option<String>| {
                if let Some(v) = v {
                    ui.label(RichText::new(format!("{label}: {v}")).color(theme::muted()));
                }
            };
            line("Star Citizen handle", &handle);
            line("Ship", &m.ship);
            line("Place", &m.place);
            line("Going to", &m.destination);
            let known = m.ship.is_some() || m.place.is_some() || m.destination.is_some();
            if m.private && known {
                line(
                    "Only on this computer",
                    &Some("you are not sharing your ship and place".into()),
                );
            }
            line("In this group", &m.role.map(str::to_string));
            if m.fabric() && m.discord_id.is_some() {
                line("Discord", &Some("linked".into()));
            }
            if let Some(b) = &bio {
                ui.label(RichText::new(b).color(theme::ink()));
            }
            if let Some(e) = &failed {
                ui.label(
                    RichText::new(format!("Could not load the profile: {e}"))
                        .small()
                        .color(theme::hostile()),
                );
            }
            ui.horizontal_wrapped(|ui| {
                if m.fabric() {
                    if !is_me && primary_button(ui, "Message").clicked() {
                        event = Some(PeopleEvent::Message {
                            key: m.key.clone(),
                            name: name.clone(),
                        });
                    }
                } else if let Some(id) = &m.discord_id {
                    let r = ui
                        .add_enabled_ui(bot_ready, |ui| primary_button(ui, "Message"))
                        .inner
                        .on_disabled_hover_text("Needs the Discord bot, which is not running.");
                    if r.clicked() {
                        event = Some(PeopleEvent::Discord {
                            id: id.clone(),
                            name: name.clone(),
                        });
                    }
                }
                if ghost_button(ui, "Profile").clicked() {
                    event = Some(PeopleEvent::Open(format!("/profiles/{}", enc(&m.key))));
                }
                if ghost_button(ui, "Copy key").clicked() {
                    ui.ctx().copy_text(key.to_string());
                }
                if ghost_button(ui, "Close").clicked() {
                    close = true;
                }
            });
            let shared = common_groups(src.groups, src.me, &m.key);
            if !shared.is_empty() {
                section_label(
                    ui,
                    if is_me {
                        "Your groups"
                    } else {
                        "Groups you share"
                    },
                );
                ui.horizontal_wrapped(|ui| {
                    for (id, name) in &shared {
                        if ghost_button(ui, &format!("Open {name}")).clicked() {
                            event = Some(PeopleEvent::Open(format!("/groups/{}", enc(id))));
                        }
                    }
                });
            }
            if !m.guilds.is_empty() {
                ui.label(
                    RichText::new(format!("Discord servers: {}", m.guilds.join(", ")))
                        .small()
                        .color(theme::muted()),
                );
            }
        });
        ui.add_space(6.0);
        if close {
            self.close_card();
        }
        event
    }
}

fn dot(ui: &mut Ui, online: bool) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
    let color = if online {
        theme::success()
    } else {
        theme::faint()
    };
    ui.painter().circle_filled(rect.center(), 3.5, color);
    r.on_hover_text(if online { "Online" } else { "Offline" });
}
