//! Groups tab (JS `Groups.js`, `GroupOfferModal.js` paste flow) and the
//! group page (`GroupPage.js`, route `/groups/:id`).
//!
//! The tab lists `P/groups` (on open, after actions, every 15 s while
//! shown), creates groups, joins with a pasted `fabric:` share
//! (`POST P/groups/share/ingest`, then an explicit Accept / Apply step), sets
//! the primary group (`PUT /settings/primaryGroupId`), and shows the
//! selected group with [`GroupDetail`]. A second view holds local tags
//! ([`LocalGroups`]).

use crate::group_data::member_count;
use crate::group_detail::GroupDetail;
use crate::group_tree;
use crate::local_groups::LocalGroups;
use crate::util::{self, enc, err_text, list, num, opt, p, s, Busy, Flash, Reopen};
use egui::{RichText, ScrollArea, Ui};
use gc_screen::{Action, Cx, Gates, PageFactory, Poller, Screen, ScreenClass, ShellEvent};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{
    ghost_button, panel, pill, primary_button, secondary_button, section_label, tab_bar,
};
use serde_json::{json, Value};
use std::time::Duration;

pub const GROUPS_EVERY: Duration = Duration::from_secs(15);
const SETTINGS_EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Groups,
    Tags,
}

pub(crate) enum ListOp {
    Create { name: String, public: bool },
    Ingest,
    JoinAccept,
    JoinApply,
    Primary,
}

pub struct GroupsScreen {
    list: Poller,
    settings: Poller,
    view: View,
    selected: Option<String>,
    detail: Option<GroupDetail>,
    show_create: bool,
    pub(crate) name: String,
    members_text: String,
    threshold: String,
    public: bool,
    pub(crate) join_text: String,
    /// What a pasted share turned out to be, waiting for Accept / Apply.
    pending_join: Option<Value>,
    busy: Busy<ListOp>,
    flash: Flash,
    reopen: Reopen,
    tags: LocalGroups,
}

impl Default for GroupsScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl GroupsScreen {
    pub fn new() -> Self {
        GroupsScreen {
            list: Poller::new(p("/groups"), GROUPS_EVERY),
            settings: Poller::new("/settings", SETTINGS_EVERY),
            view: View::Groups,
            selected: None,
            detail: None,
            show_create: false,
            name: String::new(),
            members_text: String::new(),
            threshold: "1".into(),
            public: false,
            join_text: String::new(),
            pending_join: None,
            busy: Busy::default(),
            flash: Flash::default(),
            reopen: Reopen::default(),
            tags: LocalGroups::new(),
        }
    }

    fn extra_members(&self) -> Vec<String> {
        self.members_text
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn create_valid(&self, me: Option<&str>) -> bool {
        let extras = self.extra_members();
        // Without a creator the sidecar refuses with 403.
        if me.is_none() || self.name.trim().is_empty() || extras.iter().any(|k| !util::is_pubkey(k))
        {
            return false;
        }
        let mut all: Vec<&str> = extras.iter().map(String::as_str).collect();
        if let Some(m) = me {
            all.push(m);
        }
        all.sort_unstable();
        all.dedup();
        let t: usize = self.threshold.trim().parse().unwrap_or(1);
        t >= 1 && t <= all.len().max(1)
    }

    fn primary_id(&self) -> Option<String> {
        let v = self.settings.value()?;
        v.get("settings")
            .and_then(|st| opt(st, "primaryGroupId"))
            .or_else(|| v.get("runtime").and_then(|r| opt(r, "primaryGroupId")))
            .map(str::to_string)
    }

    fn select(&mut self, id: &str) {
        if self.selected.as_deref() != Some(id) {
            self.selected = Some(id.to_string());
            self.detail = Some(GroupDetail::embedded(id));
        }
    }

    /// JS `ingestEncoded`: only a `fabric:` link is read (the sidecar takes
    /// `protocolUrl` alone since feature/passport); whitespace is removed.
    pub(crate) fn ingest_body(text: &str) -> Result<Value, &'static str> {
        let t = text.trim();
        if t.len() < 7 || !t[..7].eq_ignore_ascii_case("fabric:") {
            return Err("Paste a fabric: message");
        }
        let cleaned: String = t.chars().filter(|c| !c.is_whitespace()).collect();
        Ok(json!({ "protocolUrl": cleaned }))
    }

    fn finish(&mut self, cx: &mut Cx<'_>) {
        let Some((op, res)) = self.busy.poll() else {
            return;
        };
        let v = match res {
            Err(e) => {
                self.flash.err(err_text(&e));
                return;
            }
            Ok(v) => v,
        };
        let d = gc_screen::data(&v).clone();
        match op {
            ListOp::Create { name, public } => {
                self.show_create = false;
                self.name.clear();
                self.members_text.clear();
                self.threshold = "1".into();
                self.public = false;
                self.flash.ok(if public {
                    format!("\"{name}\" is public. Share so others can apply — join requests land in Notifications.")
                } else {
                    format!("\"{name}\" created. Share a join invite, or invite a pubkey from Members.")
                });
                if let Some(id) = opt(&d, "id") {
                    let id = id.to_string();
                    self.select(&id);
                }
            }
            ListOp::Ingest => {
                self.join_text.clear();
                let kind = s(&d, "kind");
                let name = d
                    .get("group")
                    .and_then(|g| opt(g, "name").or_else(|| opt(g, "id")))
                    .unwrap_or("group")
                    .to_string();
                let public = d
                    .get("group")
                    .map(|g| s(g, "visibility") == "public")
                    .unwrap_or(false);
                match kind {
                    "GroupOffer" if public => {
                        self.flash.ok(format!("\"{name}\" is public — apply to join?"));
                        self.pending_join = Some(d);
                    }
                    "GroupOffer" => self.flash.ok(format!(
                        "\"{name}\" is private — ask them to share a join invite, then paste it here."
                    )),
                    "FederationContractInvite" => {
                        self.flash.ok(format!("Invite to \"{name}\" — accept to join?"));
                        self.pending_join = Some(d);
                    }
                    "MissionBroadcast" => self
                        .flash
                        .ok("Contract offer imported — it is in Notifications."),
                    _ if d.get("group").is_some() => {
                        self.flash.ok(format!("Group \"{name}\" imported."))
                    }
                    _ => self.flash.ok("Fabric message ingested."),
                }
            }
            ListOp::JoinAccept => {
                self.pending_join = None;
                self.flash.ok("Joined — the group is in your list.");
            }
            ListOp::JoinApply => {
                self.pending_join = None;
                self.flash
                    .ok("Applied. The creator will get a notification to accept.");
            }
            ListOp::Primary => {
                self.settings.refresh();
                cx.actions.push(Action::SettingsChanged);
                self.flash.ok("Primary group updated.");
            }
        }
        self.list.refresh();
    }

    fn start(&mut self, cx: &mut Cx<'_>, op: ListOp, path: &str, body: Value) {
        if self.busy.is_busy() {
            return;
        }
        let pending = cx.remote.post(path, &body);
        self.flash.clear();
        self.busy.start(op, pending);
    }

    fn join_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let busy = self.busy.is_busy();
        panel(ui, "Join with a share", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.join_text)
                    .hint_text("Paste a fabric: invite or share")
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            ui.add_enabled_ui(!busy && !self.join_text.trim().is_empty(), |ui| {
                if secondary_button(ui, "Read share").clicked() {
                    match Self::ingest_body(&self.join_text) {
                        Ok(body) => {
                            self.start(cx, ListOp::Ingest, &p("/groups/share/ingest"), body)
                        }
                        Err(e) => self.flash.err(e),
                    }
                }
            });
            let Some(d) = self.pending_join.clone() else {
                return;
            };
            ui.add_space(4.0);
            let kind = s(&d, "kind");
            let me = util::me(cx);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if kind == "FederationContractInvite" {
                        if primary_button(ui, "Accept invite").clicked() {
                            let inv = d.get("invite").cloned().unwrap_or(Value::Null);
                            let gid = d
                                .get("group")
                                .and_then(|g| opt(g, "id"))
                                .or_else(|| opt(&inv, "contractId"))
                                .unwrap_or("")
                                .to_string();
                            let iid = s(&inv, "inviteId").to_string();
                            if gid.is_empty() || iid.is_empty() {
                                self.flash.err("Invite is missing its group or invite id.");
                            } else {
                                self.start(
                                    cx,
                                    ListOp::JoinAccept,
                                    &p(&format!(
                                        "/groups/{}/invites/{}/accept",
                                        enc(&gid),
                                        enc(&iid)
                                    )),
                                    json!({}),
                                );
                            }
                        }
                    } else if primary_button(ui, "Apply to join").clicked() {
                        let gid = d
                            .get("group")
                            .map(|g| s(g, "id"))
                            .unwrap_or("")
                            .to_string();
                        self.start(
                            cx,
                            ListOp::JoinApply,
                            &p(&format!("/groups/{}/applications", enc(&gid))),
                            json!({ "message": "Applied via Fabric GroupOffer", "applicantId": me }),
                        );
                    }
                });
                if ghost_button(ui, "Dismiss").clicked() {
                    self.pending_join = None;
                }
            });
        });
    }

    fn create_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let me = util::me(cx);
        let busy = self.busy.is_busy();
        panel(ui, "New group", |ui| {
            // Wide enough for a 66-character public key, never past the panel.
            let w = ui.available_width().min(560.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("Group name")
                    .desired_width(w),
            );
            ui.add(
                egui::TextEdit::multiline(&mut self.members_text)
                    .hint_text("Other members' public keys (optional, comma or space separated)")
                    .desired_rows(2)
                    .desired_width(w),
            );
            ui.horizontal(|ui| {
                ui.label("Signatures needed");
                ui.add(egui::TextEdit::singleline(&mut self.threshold).desired_width(40.0));
                ui.checkbox(&mut self.public, "Public (anyone can apply)");
            });
            util::muted(
                ui,
                "With the peer network on, the name and address of any group, also a private one, go to connected peers as readable text.",
            );
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy && self.create_valid(me.as_deref()), |ui| {
                    if primary_button(ui, "Create group").clicked() {
                        let name = self.name.trim().to_string();
                        let body = json!({
                            "name": name,
                            "members": self.extra_members(),
                            "threshold": self.threshold.trim().parse::<u64>().unwrap_or(1),
                            "visibility": if self.public { "public" } else { "private" },
                            "creator": me,
                        });
                        let public = self.public;
                        self.start(cx, ListOp::Create { name, public }, &p("/groups"), body);
                    }
                });
                if ghost_button(ui, "Cancel").clicked() {
                    self.show_create = false;
                }
            });
            if me.is_none() {
                util::muted(ui, "Unlock your identity first: a group needs a creator.");
            }
        });
    }
}

impl Screen for GroupsScreen {
    fn id(&self) -> &str {
        crate::GROUPS_TAB.0
    }
    fn title(&self) -> &str {
        "Groups"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, gates: &Gates) -> bool {
        !gates.offline
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        // A link from outside only fills the box in: the player still has to
        // press "Read share", then accept.
        if let ShellEvent::FabricLink(l) = ev {
            self.join_text = l.clone();
            self.pending_join = None;
            self.view = View::Groups;
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        tab_bar(
            ui,
            &mut self.view,
            &[
                (View::Groups, "Federation groups"),
                (View::Tags, "Local tags"),
            ],
        );
        if self.view == View::Tags {
            self.tags.show(ui, cx);
            return;
        }
        if self.reopen.check(ui.ctx()) {
            self.list.refresh();
        }
        util::tick(ui, &mut self.list, cx.remote, cx.now);
        self.settings.tick(ui.ctx(), cx.remote, cx.now);
        self.finish(cx);

        let groups = list(self.list.value()).to_vec();
        if self.selected.is_none() {
            if let Some(first) = groups.first().and_then(|g| opt(g, "id")) {
                let first = first.to_string();
                self.select(&first);
            }
        }
        let primary = self.primary_id();
        let busy = self.busy.is_busy();

        let mut pick = None;
        let mut set_primary: Option<Option<String>> = None;
        let mut open = None;
        let pins = group_tree::pinned(cx.prefs);
        egui::Panel::left("groups-list")
            .resizable(false)
            .exact_size(260.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    section_label(ui, &format!("Groups ({})", groups.len()));
                    if ghost_button(ui, "New").clicked() {
                        self.show_create = !self.show_create;
                    }
                });
                if let Some(e) = self.list.error() {
                    ui.label(RichText::new(err_text(e)).color(theme::hostile()));
                }
                ScrollArea::vertical()
                    .id_salt("groups-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.list.loading() {
                            util::muted(ui, "Loading…");
                        } else if groups.is_empty() {
                            util::muted(ui, "No groups yet. Create one or paste an invite.");
                        }
                        for row in group_tree::order(&groups, &pins) {
                            let g = row.group;
                            let id = s(g, "id");
                            let indent = 14.0 * row.depth as f32;
                            let active = self.selected.as_deref() == Some(id);
                            ui.horizontal(|ui| {
                                ui.add_space(indent);
                                let name = opt(g, "name").unwrap_or(id);
                                if ui.selectable_label(active, name).clicked() {
                                    pick = Some(id.to_string());
                                }
                                if primary.as_deref() == Some(id) {
                                    pill(ui, "primary", theme::accent_ink());
                                }
                                if row.pinned {
                                    pill(ui, "pinned", theme::neutral());
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.add_space(indent);
                                ui.label(
                                    RichText::new(format!(
                                        "{} members · {}-of-n · {}",
                                        member_count(g),
                                        num(g, "threshold").max(1),
                                        opt(g, "visibility").unwrap_or("private")
                                    ))
                                    .small()
                                    .color(theme::faint()),
                                );
                            });
                        }
                    });
            });
        if let Some(id) = pick {
            self.select(&id);
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("groups-main")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.flash.show(ui);
                    if self.show_create {
                        self.create_panel(ui, cx);
                        ui.add_space(8.0);
                    }
                    self.join_panel(ui, cx);
                    ui.add_space(8.0);
                    if let Some(sel) = self.selected.clone() {
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(!busy, |ui| {
                                let is_primary = primary.as_deref() == Some(sel.as_str());
                                let label = if is_primary {
                                    "Clear primary group"
                                } else {
                                    "Make primary group"
                                };
                                if ghost_button(ui, label).clicked() {
                                    set_primary =
                                        Some(if is_primary { None } else { Some(sel.clone()) });
                                }
                            });
                            let is_pinned = pins.contains(&sel);
                            let label = if is_pinned {
                                "Unpin from my list"
                            } else {
                                "Pin to my list"
                            };
                            if ghost_button(ui, label)
                                .on_hover_text("Keeps the group on top of the list on this PC.")
                                .clicked()
                            {
                                group_tree::toggle_pin(cx.prefs, &sel);
                            }
                        });
                    }
                    if let Some(d) = self.detail.as_mut() {
                        d.set_groups(&groups);
                        d.show(ui, cx, true);
                        if d.take_changed() {
                            self.list.refresh();
                        }
                        open = d.take_open();
                    }
                });
        });
        if let Some(id) = open {
            self.select(&id);
        }
        if let Some(value) = set_primary {
            if !self.busy.is_busy() {
                let pending = cx
                    .remote
                    .put("/settings/primaryGroupId", &json!({ "value": value }));
                self.flash.clear();
                self.busy.start(ListOp::Primary, pending);
            }
        }
    }
}

/// `/groups/:id` page.
pub struct GroupPage {
    route: String,
    pub(crate) detail: GroupDetail,
}

impl GroupPage {
    pub fn new(key: &str) -> Self {
        GroupPage {
            route: format!("/groups/{key}"),
            detail: GroupDetail::new(key),
        }
    }
}

impl Screen for GroupPage {
    fn id(&self) -> &str {
        &self.route
    }
    fn title(&self) -> &str {
        "Group"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, gates: &Gates) -> bool {
        !gates.offline
    }
    fn draws_back(&self) -> bool {
        true
    }
    /// The group's id once loaded (the page may be open by its slug).
    fn record_id(&self) -> Option<String> {
        let id = self.detail.group()?.get("id")?.as_str()?.trim();
        (!id.is_empty()).then(|| id.to_string())
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if ghost_button(ui, "← Back").clicked() {
            cx.actions.push(Action::Back);
        }
        ScrollArea::vertical()
            .id_salt("group-page")
            .auto_shrink([false, false])
            .show(ui, |ui| self.detail.show(ui, cx, false));
    }
}

/// Opens `/groups/<id or slug>`.
pub struct GroupPageFactory;

impl PageFactory for GroupPageFactory {
    fn prefix(&self) -> &str {
        "/groups/"
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix("/groups/")?;
        let key = rest.split(['/', '?', '#']).next().unwrap_or("");
        let key = decode(key);
        if key.is_empty() {
            return None;
        }
        Some(Box::new(GroupPage::new(&key)))
    }
}

/// Undo `%XX` escapes in a route segment (invalid escapes are kept).
pub(crate) fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
