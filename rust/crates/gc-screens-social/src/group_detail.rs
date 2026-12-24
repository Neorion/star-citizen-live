//! One Federation group (JS `GroupPage.js` and the detail pane of
//! `Groups.js`): header, members, invites and shares, proposals and votes,
//! join applications, the visitor "apply" form, creator settings and the
//! group bitcoin wallet (`GroupBitcoinPanel.js`, in [`crate::group_wallet`]).
//!
//! Fetches `P/groups/:key` on open, after every action and every 15 s while
//! shown; members also fetch `/proposals` and `/wallet` (and `/withdrawals`
//! once the wallet has a federation vault), the creator also
//! `/applications` (GroupPage.js:206-250). What the sidecar refuses to this
//! app is read from the group list and the inbox: see [`crate::group_data`].

use crate::group_activity::{self, describe};
use crate::group_data::{self, member_count, now_ms, same_key, signers, Guarded};
use crate::group_fleets;
use crate::group_inspector::Inspector;
use crate::group_presence::{self, presence_for, who};
use crate::group_settings::{color32, facts_ui, GroupSettings};
use crate::group_tree::{self, Subgroups};
use crate::group_wallet::GroupWallet;
use crate::util::{self, arr, enc, err_text, list, num, opt, p, s, Busy, Flash, Reopen};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Poller};
use gc_ui_kit::theme::{self, Status};
use gc_ui_kit::widgets::{badge, ghost_button, panel, pill, primary_button, secondary_button};
use serde_json::{json, Value};
use std::time::Duration;

pub const GROUP_EVERY: Duration = Duration::from_secs(15);
/// Sharing apps send their state once a minute.
const ROSTER_EVERY: Duration = Duration::from_secs(30);
const LOG_EVERY: Duration = Duration::from_secs(30);
const FLEETS_EVERY: Duration = Duration::from_secs(60);

pub(crate) enum GroupOp {
    Vote,
    Decide { accept: bool },
    Invite,
    Share,
    Apply,
    Member { remove: bool },
}

pub struct GroupDetail {
    /// Id or slug from the route.
    pub key: String,
    group: Guarded,
    /// The group list: the page reads its own, the tab hands its over.
    list: Option<Poller>,
    groups: Vec<Value>,
    /// The group as last resolved from the two.
    current: Option<Value>,
    changed: bool,
    proposals: Option<Guarded>,
    applications: Option<Guarded>,
    journal: Option<Guarded>,
    all_activity: bool,
    fleets: Option<Guarded>,
    /// Every fleet shared with us, when the group's own list is refused.
    shared_fleets: Option<Poller>,
    inbox: Option<Poller>,
    roster: Option<Poller>,
    wallet: Option<Poller>,
    loaded_for: Option<(String, String)>,
    invite_key: String,
    add_key: String,
    apply_msg: String,
    last_share: Option<String>,
    pub(crate) vault: GroupWallet,
    pub(crate) tree: Subgroups,
    pub(crate) settings: GroupSettings,
    pub(crate) inspector: Inspector,
    busy: Busy<GroupOp>,
    pub(crate) flash: Flash,
    reopen: Reopen,
}

impl GroupDetail {
    pub fn new(key: &str) -> Self {
        GroupDetail {
            key: key.to_string(),
            group: Guarded::new(Poller::new(
                p(&format!("/groups/{}", enc(key))),
                GROUP_EVERY,
            )),
            list: Some(Poller::new(p("/groups"), GROUP_EVERY)),
            groups: Vec::new(),
            current: None,
            changed: false,
            proposals: None,
            applications: None,
            journal: None,
            all_activity: false,
            fleets: None,
            shared_fleets: None,
            inbox: None,
            roster: None,
            wallet: None,
            loaded_for: None,
            invite_key: String::new(),
            add_key: String::new(),
            apply_msg: String::new(),
            last_share: None,
            vault: GroupWallet::default(),
            tree: Subgroups::default(),
            settings: GroupSettings::default(),
            inspector: Inspector::default(),
            busy: Busy::default(),
            flash: Flash::default(),
            reopen: Reopen::default(),
        }
    }

    /// For the Groups tab, which hands its own list over.
    pub fn embedded(key: &str) -> Self {
        let mut d = Self::new(key);
        d.list = None;
        d
    }

    pub fn set_groups(&mut self, groups: &[Value]) {
        self.groups = groups.to_vec();
    }

    /// Something here changed the group list.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Another group the player asked to open (Groups tab).
    pub fn take_open(&mut self) -> Option<String> {
        self.tree.open.take()
    }

    pub fn group(&self) -> Option<&Value> {
        self.current.as_ref()
    }

    fn refresh_all(&mut self) {
        self.group.retry();
        for g in [
            &mut self.proposals,
            &mut self.applications,
            &mut self.journal,
        ]
        .into_iter()
        .flatten()
        {
            g.refresh();
        }
        for p in [&mut self.list, &mut self.inbox, &mut self.wallet]
            .into_iter()
            .flatten()
        {
            p.refresh();
        }
        self.vault.refresh();
    }

    /// Fetch what is due and work out the group and our role in it.
    fn load(&mut self, ui: &Ui, cx: &Cx<'_>) {
        let (ctx, now) = (ui.ctx(), cx.now);
        ctx.request_repaint_after(GROUP_EVERY);
        self.group.tick(ctx, cx.remote, now);
        if let Some(l) = &mut self.list {
            l.tick(ctx, cx.remote, now);
            if l.value().is_some() {
                self.groups = list(l.value()).to_vec();
            }
        }
        self.current = group_data::resolve(
            self.group.value().map(gc_screen::data),
            &self.groups,
            &self.key,
            util::me(cx).as_deref(),
        );
        self.sync_children();
        let mut refused = false;
        for g in [
            &mut self.proposals,
            &mut self.applications,
            &mut self.journal,
        ]
        .into_iter()
        .flatten()
        {
            g.tick(ctx, cx.remote, now);
            refused |= g.denied();
        }
        if refused && self.inbox.is_none() {
            let id = self.group().map_or("", |g| s(g, "id"));
            let path = p(&format!("/inbox?groupId={}", enc(id)));
            self.inbox = Some(Poller::new(path, GROUP_EVERY));
        }
        if let Some(f) = &mut self.fleets {
            f.tick(ctx, cx.remote, now);
            if f.denied() && self.shared_fleets.is_none() {
                let path = p("/fleets?scope=shared");
                self.shared_fleets = Some(Poller::new(path, FLEETS_EVERY));
            }
        }
        for p in [
            &mut self.inbox,
            &mut self.roster,
            &mut self.wallet,
            &mut self.shared_fleets,
        ]
        .into_iter()
        .flatten()
        {
            p.tick(ctx, cx.remote, now);
        }
    }

    /// A page opened by its address must survive a change of that address.
    fn follow_id(&mut self) {
        let id = self.group().map_or("", |g| s(g, "id")).to_string();
        if !id.is_empty() && id != self.key {
            let path = p(&format!("/groups/{}", enc(&id)));
            self.group = Guarded::new(Poller::new(path, GROUP_EVERY));
            self.key = id;
        }
    }

    fn inbox_rows(&self) -> &[Value] {
        list(self.inbox.as_ref().and_then(Poller::value))
    }

    /// Open proposals, and why they could not be read.
    fn open_proposals(&self) -> (Vec<Value>, Option<String>) {
        let Some(own) = &self.proposals else {
            return (Vec::new(), None);
        };
        if !own.denied() {
            return (list(own.value()).to_vec(), own.error().map(err_text));
        }
        let threshold = self.group().map_or(1, |g| num(g, "threshold").max(1));
        (
            group_data::proposals_from_inbox(self.inbox_rows(), threshold),
            self.inbox_error(),
        )
    }

    /// The group's history in words, and why it could not be read.
    fn activity(
        &self,
        name: &dyn Fn(&str) -> String,
    ) -> (Vec<group_activity::Line>, Option<String>) {
        match &self.journal {
            Some(j) if !j.denied() => {
                let entries = j
                    .value()
                    .map(gc_screen::data)
                    .map_or(&[][..], group_activity::journal_entries);
                (
                    group_activity::from_journal(entries, name),
                    j.error().map(err_text),
                )
            }
            _ => (
                group_activity::from_inbox(self.inbox_rows(), name),
                self.inbox_error(),
            ),
        }
    }

    /// Fleets shared with the group, and why they could not be read.
    fn group_fleets(&self, id: &str) -> (Vec<Value>, Option<String>) {
        match (&self.fleets, &self.shared_fleets) {
            (Some(f), _) if !f.denied() => (list(f.value()).to_vec(), f.error().map(err_text)),
            (_, Some(all)) => (
                group_data::fleets_from_list(all.value(), id),
                all.error().map(err_text),
            ),
            _ => (Vec::new(), None),
        }
    }

    fn inbox_error(&self) -> Option<String> {
        self.inbox.as_ref().and_then(Poller::error).map(err_text)
    }

    /// Start the member / creator sub-fetches once the role is known.
    fn sync_children(&mut self) {
        let Some(g) = self.group() else { return };
        let id = s(g, "id").to_string();
        let role = s(g, "role").to_string();
        if id.is_empty() || self.loaded_for.as_ref() == Some(&(id.clone(), role.clone())) {
            return;
        }
        let member = role == "member" || role == "creator";
        let base = format!("/groups/{}", enc(&id));
        let guarded = |path: &str| Guarded::new(Poller::new(p(path), GROUP_EVERY));
        self.proposals = member.then(|| guarded(&format!("{base}/proposals")));
        self.inbox = None;
        self.journal = Some(Guarded::new(Poller::new(
            p(&format!("{base}/statechain?limit=100")),
            LOG_EVERY,
        )));
        self.fleets = Some(Guarded::new(Poller::new(
            p(&format!("{base}/fleets")),
            FLEETS_EVERY,
        )));
        self.shared_fleets = None;
        self.roster = member.then(|| Poller::new(p("/presence/roster"), ROSTER_EVERY));
        self.wallet = member.then(|| Poller::new(p(&format!("{base}/wallet")), GROUP_EVERY));
        self.applications = (role == "creator").then(|| guarded(&format!("{base}/applications")));
        self.loaded_for = Some((id, role));
    }

    fn post(&mut self, cx: &mut Cx<'_>, op: GroupOp, path: &str, body: Value) {
        if self.busy.is_busy() {
            return;
        }
        let pending = cx.remote.post(&p(path), &body);
        self.flash.clear();
        self.busy.start(op, pending);
    }

    fn finish(&mut self, ui: &Ui) {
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
        let d = gc_screen::data(&v);
        let msg = match op {
            GroupOp::Vote => {
                let adopted = v.get("adopted").or_else(|| d.get("adopted"));
                if adopted.and_then(Value::as_bool) == Some(true) {
                    "Proposal adopted.".to_string()
                } else {
                    "Vote recorded — waiting for more signatures.".to_string()
                }
            }
            GroupOp::Decide { accept: true } => "Request accepted.".into(),
            GroupOp::Decide { accept: false } => "Application rejected.".into(),
            GroupOp::Invite | GroupOp::Share => {
                let url = ["protocolUrl", "protocolUrlBase64", "protocolUrlHex"]
                    .iter()
                    .find_map(|k| opt(d, k))
                    .map(str::to_string);
                match url {
                    Some(u) => {
                        ui.ctx().copy_text(u.clone());
                        self.last_share = Some(u);
                        self.invite_key.clear();
                        "Invite copied — send it to the person joining.".into()
                    }
                    None => "Shared, but the answer had no fabric: link.".into(),
                }
            }
            GroupOp::Apply => {
                self.apply_msg.clear();
                "Application submitted — you will get a notification when the creator accepts."
                    .into()
            }
            GroupOp::Member { remove } => {
                self.add_key.clear();
                if v.get("adopted").and_then(Value::as_bool) == Some(false) {
                    "Proposed. It applies once enough signers have signed it under Proposals."
                        .into()
                } else if remove {
                    "Member removed.".into()
                } else {
                    "Member added.".into()
                }
            }
        };
        self.flash.ok(msg);
        self.changed = true;
        self.refresh_all();
    }

    /// Draw the group. `embedded` adds an "Open page" button (Groups tab).
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, embedded: bool) {
        if self.reopen.check(ui.ctx()) {
            self.refresh_all();
        }
        self.load(ui, cx);
        self.finish(ui);
        if self.tree.poll() {
            self.changed = true;
            if let Some(l) = &mut self.list {
                l.refresh();
            }
        }
        if self.settings.poll() {
            self.follow_id();
            self.changed = true;
            self.refresh_all();
        }
        let wallet_id = self
            .group()
            .map(|g| s(g, "id").to_string())
            .unwrap_or_default();
        let wallet_now = self
            .wallet
            .as_ref()
            .and_then(Poller::value)
            .map(gc_screen::data)
            .cloned();
        if self
            .vault
            .tick(ui.ctx(), cx, &wallet_id, wallet_now.as_ref(), GROUP_EVERY)
        {
            if let Some(w) = &mut self.wallet {
                w.refresh();
            }
        }

        let Some(g) = self.group().cloned() else {
            let waiting = self.list.as_ref().is_some_and(Poller::loading);
            if self.group.denied() && !waiting {
                ui.label(
                    RichText::new("This group is private, and you are not a member of it.")
                        .color(theme::hostile()),
                );
            } else if let Some(e) = self.group.error() {
                ui.label(RichText::new(err_text(e)).color(theme::hostile()));
            } else {
                util::muted(ui, "Loading group…");
            }
            return;
        };
        let now = now_ms();
        let roster = self
            .roster
            .as_ref()
            .and_then(Poller::value)
            .map(gc_screen::data)
            .cloned();
        let me = util::me(cx);
        let role = s(&g, "role").to_string();
        let member = role == "member" || role == "creator";
        let creator = role == "creator";
        let id = s(&g, "id").to_string();
        let members: Vec<String> = arr(&g, "members")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let public = s(&g, "visibility") == "public";

        // Header.
        ui.horizontal_wrapped(|ui| {
            if let Some(c) = opt(&g, "primaryColor").and_then(color32) {
                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 2.0, c);
            }
            util::heading(ui, opt(&g, "name").unwrap_or(&id));
            badge(
                ui,
                if role.is_empty() { "visitor" } else { &role },
                if member {
                    Status::Friendly
                } else {
                    Status::Neutral
                },
            );
            pill(
                ui,
                if public { "public" } else { "private" },
                theme::neutral(),
            );
            pill(
                ui,
                &match signers(&g).len() {
                    0 => format!("{}-of-n", num(&g, "threshold").max(1)),
                    n => format!("{}-of-{n}", num(&g, "threshold").max(1)),
                },
                theme::accent_ink(),
            );
        });
        ui.label(RichText::new(&id).small().color(theme::faint()));
        facts_ui(ui, cx, &g);
        self.flash.show(ui);
        let busy = self.busy.is_busy();

        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy && member, |ui| {
                let label = if public { "Share" } else { "Copy join invite" };
                if secondary_button(ui, label).clicked() {
                    let (path, body) = if public {
                        (
                            format!("/groups/{}/share", enc(&id)),
                            json!({ "relay": true }),
                        )
                    } else {
                        (
                            format!("/groups/{}/invites", enc(&id)),
                            json!({ "relay": false, "note": format!("Join {}", s(&g, "name")) }),
                        )
                    };
                    self.post(cx, GroupOp::Share, &path, body);
                }
            });
            if embedded && ghost_button(ui, "Open page").clicked() {
                let slug = opt(&g, "slug").unwrap_or(&id);
                cx.actions
                    .push(Action::Navigate(format!("/groups/{}", enc(slug))));
            }
            if member && ghost_button(ui, "Open chat").clicked() {
                let channel = format!("group:{id}");
                crate::chat_open::open_chat(cx, &crate::chat_open::ChatTarget::Channel(channel));
            }
        });
        if let Some(u) = &self.last_share {
            let mut t = u.clone();
            ui.add(
                egui::TextEdit::singleline(&mut t)
                    .desired_width(f32::INFINITY)
                    .interactive(true),
            );
        }
        ui.add_space(8.0);

        // Members.
        panel(ui, &format!("Members ({})", member_count(&g)), |ui| {
            let group_creator = s(&g, "creator").to_string();
            if !member {
                util::muted(ui, "Only members see who is in the group.");
            } else if let Some(e) = self.roster.as_ref().and_then(Poller::error) {
                let e = err_text(e);
                util::muted(ui, format!("Who is online could not be read: {e}"));
            }
            if creator && roster.is_some() {
                group_presence::summary_ui(ui, &members, roster.as_ref(), now);
            }
            for m in &members {
                ui.horizontal_wrapped(|ui| {
                    let is_me = me.as_deref().is_some_and(|k| same_key(k, m));
                    let state = presence_for(roster.as_ref(), m);
                    if let Some(n) = state.and_then(|p| opt(p, "nickname")) {
                        ui.label(n);
                    }
                    ui.monospace(util::short_key(m)).on_hover_text(m);
                    if same_key(m, &group_creator) {
                        pill(ui, "creator", theme::accent_ink());
                    }
                    if is_me {
                        pill(ui, "you", theme::friendly());
                    }
                    if roster.is_some() {
                        group_presence::state_ui(ui, state, now);
                    }
                    if !is_me && ghost_button(ui, "Profile").clicked() {
                        cx.actions
                            .push(Action::Navigate(format!("/profiles/{}", enc(m))));
                    }
                    if creator && !same_key(m, &group_creator) {
                        ui.add_enabled_ui(!busy, |ui| {
                            if ghost_button(ui, "Remove").clicked() {
                                let body = json!({ "pubkey": m, "remove": true, "actor": me });
                                self.post(
                                    cx,
                                    GroupOp::Member { remove: true },
                                    &format!("/groups/{}/members", enc(&id)),
                                    body,
                                );
                            }
                        });
                    }
                });
            }
            if member {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.invite_key)
                            .hint_text("Invite by public key (02… / 03…)")
                            .desired_width(360.0),
                    );
                    let ok = util::is_pubkey(self.invite_key.trim());
                    ui.add_enabled_ui(ok && !busy, |ui| {
                        if secondary_button(ui, "Invite").clicked() {
                            let body = json!({
                                "inviteePubkey": self.invite_key.trim(),
                                "note": format!("You're invited to join {}", s(&g, "name")),
                            });
                            self.post(
                                cx,
                                GroupOp::Invite,
                                &format!("/groups/{}/invites", enc(&id)),
                                body,
                            );
                        }
                    });
                });
            }
            if creator {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.add_key)
                            .hint_text("Add member directly by public key")
                            .desired_width(360.0),
                    );
                    let ok = util::is_pubkey(self.add_key.trim());
                    ui.add_enabled_ui(ok && !busy, |ui| {
                        if secondary_button(ui, "Add").clicked() {
                            let body = json!({
                                "pubkey": self.add_key.trim(),
                                "remove": false,
                                "actor": me,
                            });
                            self.post(
                                cx,
                                GroupOp::Member { remove: false },
                                &format!("/groups/{}/members", enc(&id)),
                                body,
                            );
                        }
                    });
                });
            }
        });

        ui.add_space(8.0);
        self.tree.show(ui, cx, &g, &self.groups, member);
        if !embedded {
            if let Some(id) = self.tree.open.take() {
                cx.actions
                    .push(Action::Navigate(format!("/groups/{}", enc(&id))));
            }
        }

        // Visitor apply.
        if role == "visitor" && g.get("canApply").and_then(Value::as_bool) == Some(true) {
            ui.add_space(8.0);
            panel(ui, "Join this group", |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.apply_msg)
                        .hint_text("Why you want to join…")
                        .desired_rows(2),
                );
                ui.add_enabled_ui(!busy && me.is_some(), |ui| {
                    if primary_button(ui, "Apply to join").clicked() {
                        let body = json!({ "message": self.apply_msg });
                        self.post(
                            cx,
                            GroupOp::Apply,
                            &format!("/groups/{}/applications", enc(&id)),
                            body,
                        );
                    }
                });
                util::muted(ui, "The creator reviews join requests in Notifications.");
            });
        }

        // Proposals.
        if member {
            ui.add_space(8.0);
            let (props, error) = self.open_proposals();
            let can_sign = me.as_deref().is_some_and(|k| {
                signers(&g)
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|v| same_key(v, k))
            });
            panel(ui, &format!("Proposals ({})", props.len()), |ui| {
                if let Some(e) = error {
                    util::muted(ui, format!("The proposals could not be read: {e}"));
                } else if props.is_empty() {
                    util::muted(ui, "No open proposals.");
                }
                for pr in &props {
                    let pid = s(pr, "id").to_string();
                    let sigs = pr
                        .get("signatures")
                        .and_then(Value::as_object)
                        .map(|o| o.len())
                        .unwrap_or(0);
                    let need = num(pr, "threshold").max(1);
                    let voted = me.as_deref().is_some_and(|k| {
                        pr.get("signatures")
                            .and_then(Value::as_object)
                            .is_some_and(|o| o.keys().any(|v| same_key(v, k)))
                    });
                    ui.horizontal(|ui| {
                        pill(ui, opt(pr, "action").unwrap_or("change"), theme::neutral());
                        let who = opt(pr, "member")
                            .map(|m| format!("{} · ", util::short_key(m)))
                            .unwrap_or_default();
                        ui.label(format!("{who}{sigs}/{need} votes"));
                        if voted {
                            badge(ui, "signed", Status::Success);
                        } else if can_sign {
                            ui.add_enabled_ui(!busy, |ui| {
                                if primary_button(ui, "Sign").clicked() {
                                    self.post(
                                        cx,
                                        GroupOp::Vote,
                                        &format!(
                                            "/groups/{}/proposals/{}/votes",
                                            enc(&id),
                                            enc(&pid)
                                        ),
                                        json!({}),
                                    );
                                }
                            });
                        }
                    });
                    let name = |k: &str| who(k, roster.as_ref(), me.as_deref());
                    let by = opt(pr, "proposedBy").map_or("Someone".into(), name);
                    util::muted(ui, format!("{by} proposed: {}", describe(pr, &name)));
                }
                if !can_sign && !props.is_empty() {
                    util::muted(ui, "Only the group's signers can sign these.");
                }
            });
        }

        // Applications (creator).
        if creator {
            let refused = self.applications.as_ref().is_some_and(Guarded::denied);
            let (rows, error) = match &self.applications {
                Some(a) if !refused => (list(a.value()).to_vec(), a.error().map(err_text)),
                _ => (
                    group_data::applications_from_inbox(self.inbox_rows()),
                    self.inbox_error(),
                ),
            };
            let apps: Vec<Value> = rows
                .into_iter()
                .filter(|a| s(a, "status") == "pending")
                .collect();
            ui.add_space(8.0);
            panel(ui, &format!("Join requests ({})", apps.len()), |ui| {
                if let Some(e) = error {
                    util::muted(ui, format!("The join requests could not be read: {e}"));
                } else if apps.is_empty() {
                    util::muted(ui, "No pending applications.");
                }
                for a in &apps {
                    let aid = s(a, "id").to_string();
                    ui.monospace(s(a, "applicantId"));
                    if let Some(m) = opt(a, "message") {
                        ui.label(m);
                    } else if refused {
                        util::muted(ui, "A message sent with it cannot be read here.");
                    }
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            for (label, accept) in [("Accept", true), ("Reject", false)] {
                                if secondary_button(ui, label).clicked() {
                                    self.post(
                                        cx,
                                        GroupOp::Decide { accept },
                                        &format!("/group-applications/{}/decision", enc(&aid)),
                                        json!({
                                            "decision": if accept { "accept" } else { "reject" },
                                            "actor": me,
                                        }),
                                    );
                                }
                            }
                        });
                    });
                }
            });

            ui.add_space(8.0);
            let kids: Vec<(String, String)> = group_tree::children(&self.groups, &id)
                .iter()
                .map(|k| {
                    let kid = s(k, "id");
                    (kid.to_string(), opt(k, "name").unwrap_or(kid).to_string())
                })
                .collect();
            let (props, _) = self.open_proposals();
            self.settings.show(ui, cx, &g, &props, &kids);
        } else if member {
            ui.add_space(8.0);
            util::muted(ui, "Only the group's creator can change its settings.");
        }

        ui.add_space(8.0);
        let (fleets, error) = self.group_fleets(&id);
        group_fleets::show(ui, cx, &fleets, error, roster.as_ref(), now);

        ui.add_space(8.0);
        let (lines, error) = self.activity(&|k: &str| who(k, roster.as_ref(), me.as_deref()));
        group_activity::show(ui, &lines, error, &mut self.all_activity, now);

        if member && cx.gates.advanced {
            ui.add_space(8.0);
            self.inspector.show(ui, cx, &g, now);
        }

        // Wallet.
        if member {
            if let Some(w) = self
                .wallet
                .as_ref()
                .and_then(Poller::value)
                .map(gc_screen::data)
                .cloned()
            {
                ui.add_space(8.0);
                let mut refresh = false;
                self.vault.show(ui, cx, &w, &id, &mut refresh);
                if refresh {
                    if let Some(w) = &mut self.wallet {
                        w.refresh();
                    }
                }
            } else if let Some(e) = self.wallet.as_ref().and_then(Poller::error) {
                ui.add_space(8.0);
                panel(ui, "Wallet", |ui| util::muted(ui, err_text(e)));
            }
        }
    }
}
