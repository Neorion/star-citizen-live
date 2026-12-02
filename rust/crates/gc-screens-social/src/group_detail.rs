//! One Federation group (JS `GroupPage.js` and the detail pane of
//! `Groups.js`): header, members, invites and shares, proposals and votes,
//! join applications, the visitor "apply" form, creator settings and the
//! group bitcoin wallet (`GroupBitcoinPanel.js`).
//!
//! Fetches `P/groups/:key` on open, after every action and every 15 s while
//! shown; members also fetch `/proposals` and `/wallet`, the creator also
//! `/applications` (GroupPage.js:206-250).

use crate::util::{self, arr, enc, err_text, list, num, opt, p, s, Busy, Flash, Reopen};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Poller};
use gc_ui_kit::theme::{self, Status};
use gc_ui_kit::widgets::{badge, ghost_button, panel, pill, primary_button, secondary_button};
use serde_json::{json, Value};
use std::time::Duration;

pub const GROUP_EVERY: Duration = Duration::from_secs(15);

pub(crate) enum GroupOp {
    Vote,
    Decide { accept: bool },
    Invite,
    Share,
    Apply,
    Member { remove: bool },
    Visibility,
    Withdraw,
}

pub struct GroupDetail {
    /// Id or slug from the route.
    pub key: String,
    group: Poller,
    proposals: Option<Poller>,
    applications: Option<Poller>,
    wallet: Option<Poller>,
    loaded_for: Option<(String, String)>,
    invite_key: String,
    add_key: String,
    apply_msg: String,
    last_share: Option<String>,
    confirm_withdraw: bool,
    busy: Busy<GroupOp>,
    pub(crate) flash: Flash,
    reopen: Reopen,
}

impl GroupDetail {
    pub fn new(key: &str) -> Self {
        GroupDetail {
            key: key.to_string(),
            group: Poller::new(p(&format!("/groups/{}", enc(key))), GROUP_EVERY),
            proposals: None,
            applications: None,
            wallet: None,
            loaded_for: None,
            invite_key: String::new(),
            add_key: String::new(),
            apply_msg: String::new(),
            last_share: None,
            confirm_withdraw: false,
            busy: Busy::default(),
            flash: Flash::default(),
            reopen: Reopen::default(),
        }
    }

    pub fn group(&self) -> Option<&Value> {
        self.group.value().map(gc_screen::data)
    }

    fn refresh_all(&mut self) {
        self.group.refresh();
        for p in [
            &mut self.proposals,
            &mut self.applications,
            &mut self.wallet,
        ]
        .into_iter()
        .flatten()
        {
            p.refresh();
        }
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
        self.proposals = member.then(|| Poller::new(p(&format!("{base}/proposals")), GROUP_EVERY));
        self.wallet = member.then(|| Poller::new(p(&format!("{base}/wallet")), GROUP_EVERY));
        self.applications = (role == "creator")
            .then(|| Poller::new(p(&format!("{base}/applications")), GROUP_EVERY));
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
            GroupOp::Decide { accept: true } => "Member added.".into(),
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
                if remove {
                    "Member removed.".into()
                } else {
                    "Member added.".into()
                }
            }
            GroupOp::Visibility => "Visibility updated.".into(),
            GroupOp::Withdraw => {
                let tiers = d
                    .get("prepared")
                    .map(|pr| arr(pr, "activeTiers"))
                    .unwrap_or(&[]);
                match tiers.first() {
                    Some(t) => format!(
                        "Active tier: {} ({}-of-n). Address ready — fund UTXO then complete withdrawal.",
                        s(t, "id"),
                        num(t, "threshold")
                    ),
                    None => "Withdrawal proposed.".into(),
                }
            }
        };
        self.flash.ok(msg);
        self.refresh_all();
    }

    /// Draw the group. `embedded` adds an "Open page" button (Groups tab).
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, embedded: bool) {
        if self.reopen.check(ui.ctx()) {
            self.refresh_all();
        }
        let now = cx.now;
        util::tick(ui, &mut self.group, cx.remote, now, GROUP_EVERY);
        self.sync_children();
        for p in [
            &mut self.proposals,
            &mut self.applications,
            &mut self.wallet,
        ]
        .into_iter()
        .flatten()
        {
            p.tick(cx.remote, now);
        }
        self.finish(ui);

        let Some(g) = self.group().cloned() else {
            match self.group.error() {
                Some(e) => {
                    ui.label(RichText::new(err_text(e)).color(theme::HOSTILE));
                }
                None => util::muted(ui, "Loading group…"),
            }
            return;
        };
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
                theme::NEUTRAL,
            );
            pill(
                ui,
                &format!("{}-of-{}", num(&g, "threshold").max(1), members.len()),
                theme::ACCENT_INK,
            );
        });
        ui.label(RichText::new(&id).small().color(theme::FAINT));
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
                cx.actions.push(Action::Navigate(crate::CHAT_TAB.0.into()));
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
        panel(ui, &format!("Members ({})", members.len()), |ui| {
            let group_creator = s(&g, "creator").to_string();
            for m in &members {
                ui.horizontal(|ui| {
                    ui.monospace(util::short_key(m)).on_hover_text(m);
                    if *m == group_creator {
                        pill(ui, "creator", theme::ACCENT_INK);
                    }
                    if me.as_deref() == Some(m.as_str()) {
                        pill(ui, "you", theme::FRIENDLY);
                    }
                    if creator && *m != group_creator {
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
            let props = list(self.proposals.as_ref().and_then(Poller::value)).to_vec();
            panel(ui, &format!("Proposals ({})", props.len()), |ui| {
                if props.is_empty() {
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
                            .is_some_and(|o| o.contains_key(k) || o.contains_key(&k.to_lowercase()))
                    });
                    ui.horizontal(|ui| {
                        pill(ui, opt(pr, "action").unwrap_or("change"), theme::NEUTRAL);
                        let who = opt(pr, "member")
                            .map(|m| format!("{} · ", util::short_key(m)))
                            .unwrap_or_default();
                        ui.label(format!("{who}{sigs}/{need} votes"));
                        if voted {
                            badge(ui, "signed", Status::Success);
                        } else {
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
                }
            });
        }

        // Applications (creator).
        if creator {
            let apps: Vec<Value> = list(self.applications.as_ref().and_then(Poller::value))
                .iter()
                .filter(|a| s(a, "status") == "pending")
                .cloned()
                .collect();
            ui.add_space(8.0);
            panel(ui, &format!("Join requests ({})", apps.len()), |ui| {
                if apps.is_empty() {
                    util::muted(ui, "No pending applications.");
                }
                for a in &apps {
                    let aid = s(a, "id").to_string();
                    ui.monospace(s(a, "applicantId"));
                    if let Some(m) = opt(a, "message") {
                        ui.label(m);
                    }
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            for (label, accept) in [("Accept", true), ("Reject", false)] {
                                if secondary_button(ui, label).clicked() {
                                    self.post(
                                        cx,
                                        GroupOp::Decide { accept },
                                        &format!("/group-applications/{}/decision", enc(&aid)),
                                        json!({ "decision": if accept { "accept" } else { "reject" } }),
                                    );
                                }
                            }
                        });
                    });
                }
            });

            ui.add_space(8.0);
            panel(ui, "Group settings", |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    let next = if public { "private" } else { "public" };
                    let label = if public {
                        "Make private"
                    } else {
                        "Make public"
                    };
                    util::muted(
                        ui,
                        if public {
                            "Public — anyone with the link can view and apply to join."
                        } else {
                            "Private — only members can open this page."
                        },
                    );
                    if secondary_button(ui, label).clicked() {
                        if self.busy.is_busy() {
                            return;
                        }
                        let pending = cx.remote.put(
                            &p(&format!("/groups/{}", enc(&id))),
                            &json!({ "visibility": next }),
                        );
                        self.busy.start(GroupOp::Visibility, pending);
                    }
                });
            });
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
                self.wallet_panel(ui, cx, &w, &id, creator);
            } else if let Some(e) = self.wallet.as_ref().and_then(Poller::error) {
                ui.add_space(8.0);
                panel(ui, "Wallet", |ui| util::muted(ui, err_text(e)));
            }
        }
    }

    fn wallet_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, w: &Value, id: &str, creator: bool) {
        panel(ui, "Wallet", |ui| {
            if let Some(e) = opt(w, "error") {
                util::muted(ui, e);
                return;
            }
            let keys = arr(w, "keys").len();
            let balance = num(w, "balanceSats");
            ui.horizontal_wrapped(|ui| {
                if keys > 0 {
                    pill(
                        ui,
                        &format!("{}-of-{}", num(w, "threshold").max(1), keys),
                        theme::ACCENT_INK,
                    );
                }
                if let Some(m) = opt(w, "mode") {
                    pill(ui, m, theme::NEUTRAL);
                }
                ui.label(RichText::new(util::sats(balance)).strong());
            });
            if let Some(e) = opt(w, "balanceError") {
                ui.label(RichText::new(e).small().color(theme::WARNING));
            }
            if let Some(a) = opt(w, "address") {
                ui.horizontal(|ui| {
                    ui.label("Receive:");
                    ui.monospace(a);
                    if ghost_button(ui, "Copy").clicked() {
                        ui.ctx().copy_text(a.to_string());
                        self.flash.ok("Address copied.");
                    }
                });
            }
            if !creator {
                return;
            }
            let busy = self.busy.is_busy();
            if !self.confirm_withdraw {
                ui.add_enabled_ui(!busy, |ui| {
                    if secondary_button(ui, "Propose withdrawal").clicked() {
                        self.confirm_withdraw = true;
                    }
                });
                return;
            }
            // Money moves: confirm with the amount first.
            ui.label(
                RichText::new(format!(
                    "Propose spending the group wallet ({})? Members must co-sign before anything is sent.",
                    util::sats(balance)
                ))
                .color(theme::WARNING),
            );
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if primary_button(ui, "Confirm withdrawal").clicked() {
                        self.confirm_withdraw = false;
                        self.post(
                            cx,
                            GroupOp::Withdraw,
                            &format!("/groups/{}/withdrawals", enc(id)),
                            json!({ "action": "spend", "utxoAgeBlocks": 0 }),
                        );
                    }
                });
                if ghost_button(ui, "Cancel").clicked() {
                    self.confirm_withdraw = false;
                }
            });
        });
    }
}
