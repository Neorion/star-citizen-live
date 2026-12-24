//! Contracts board (JS `Missions.js`: player-posted contracts with bitcoin
//! rewards, not the Game.log mission view), the contract page
//! (`MissionPage.js`, route `/missions/:id`) and its activity list
//! (`RegisterEventLog.js`).
//!
//! The board fetches `P/missions`, `P/groups`, `P/applications` and
//! `P/claims` on open, after each action and every 15 s while shown (the
//! JS polled every 8 s). Every action that moves or unlocks money (creating
//! an escrow, approving a completion, building a payout) shows a confirm
//! step with the amount before anything is sent.
//!
//! The register also holds a row per in-game contract (`source: gamelog`).
//! The board hides those until "From log" is ticked and points to the Game
//! contracts tab, which has their objectives and Resync (Neo, 2026-12-21).

use crate::groups::decode;
use crate::util::{self, arr, enc, err_text, list, num, opt, p, s, Busy, Flash, Reopen};
use egui::{RichText, ScrollArea, Ui};
use gc_screen::{Action, Cx, PageFactory, Poller, Screen, ScreenClass};
use gc_ui_kit::theme::{self, Status};
use gc_ui_kit::widgets::{
    badge, ghost_button, panel, panel_frame, pill, primary_button, secondary_button, section_label,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// The Game contracts tab's id (crate `gc-cargo`).
const GAME_CONTRACTS_TAB: &str = "game-contracts";

/// True for a row the sidecar made from `Game.log`.
fn is_from_log(m: &Value) -> bool {
    s(m, "source") == "gamelog"
}

/// A log row's title without the notice's opening words, its `<EM4>` tags
/// and closing colon: `Contract Accepted:  Run <EM4>[200 Rep]</EM4>:` is
/// `Run [200 Rep]`.
pub(crate) fn log_title(raw: &str) -> String {
    let mut t = raw.trim();
    for lead in [
        "Contract Accepted:",
        "Contract Complete:",
        "Contract Failed:",
    ] {
        t = t.strip_prefix(lead).unwrap_or(t);
    }
    let mut out = String::new();
    while let Some(i) = t.find('<') {
        out.push_str(&t[..i]);
        let rest = &t[i + 1..];
        let name = rest.strip_prefix('/').unwrap_or(rest);
        let tag = name.strip_prefix("EM").and_then(|n| {
            let end = n.find('>')?;
            n[..end].bytes().all(|b| b.is_ascii_digit()).then_some(end)
        });
        t = match tag {
            Some(end) => &name[2 + end + 1..],
            None => {
                out.push('<');
                rest
            }
        };
    }
    out.push_str(t);
    let words: Vec<&str> = out.split_whitespace().collect();
    words.join(" ").trim_end_matches([':', ' ']).to_string()
}

pub const CONTRACTS_EVERY: Duration = Duration::from_secs(15);

/// What a request was for (decides the notice and any follow-up).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MOp {
    /// Create, then lock `escrow` sats when set.
    Create {
        escrow: Option<u64>,
    },
    Escrow,
    Cancel,
    /// Cancel on a log row: it only leaves this app's list.
    Unlist,
    Apply,
    Accept,
    Claim {
        mission: String,
    },
    /// Step 1 of approving a contract that has authorities: the sidecar
    /// signs the acceptance message with the unlocked identity
    /// (`P/identity/sign`); step 2 sends `body` plus the signature to
    /// `/claims/{claim}/validate` as [`MOp::Approve`].
    SignApproval {
        claim: String,
        body: Value,
    },
    Approve,
    Reject,
    Broadcast,
    Payout {
        mission: String,
    },
    Share,
}

impl MOp {
    fn notice(&self) -> &'static str {
        match self {
            MOp::Create { .. } => "Contract created.",
            MOp::Escrow => "Escrow created.",
            MOp::Cancel => "Contract cancelled.",
            MOp::Unlist => "Removed from the list. Nothing changed in game.",
            MOp::Apply => "Applied.",
            MOp::Accept => "Participant accepted.",
            MOp::Claim { .. } => "Completion submitted — awaiting authority approval.",
            MOp::SignApproval { .. } => "Signed.",
            MOp::Approve => "Completion approved — reward unlocked.",
            MOp::Reject => "Completion rejected — claimant may resubmit.",
            MOp::Broadcast => "Shared.",
            MOp::Payout { .. } => "Payout PSBT built — authorities sign it with their own wallets.",
            MOp::Share => "Share link copied.",
        }
    }
}

/// A money step waiting for the user's yes.
#[derive(Debug, Clone)]
pub(crate) struct Confirm {
    pub title: String,
    pub amount_sats: u64,
    pub detail: String,
    pub op: MOp,
    pub path: String,
    pub body: Value,
}

pub(crate) enum Intent {
    Post { op: MOp, path: String, body: Value },
    Confirm(Confirm),
    Open(String),
}

/// Data a mission row reads besides the mission itself.
pub(crate) struct Ctx<'a> {
    pub me: Option<&'a str>,
    pub applications: &'a [Value],
    pub claims: &'a [Value],
    pub groups: &'a [Value],
    pub offline: bool,
    pub busy: bool,
}

/// Per-mission form fields, shared by the board and the page.
#[derive(Default)]
pub(crate) struct Forms {
    claim_open: BTreeMap<String, bool>,
    claim_note: BTreeMap<String, String>,
    claim_group: BTreeMap<String, String>,
    review_note: BTreeMap<String, String>,
    payout_addr: BTreeMap<String, String>,
    pub psbt: BTreeMap<String, String>,
}

/// Request state shared by the board and the page.
#[derive(Default)]
pub(crate) struct Engine {
    pub forms: Forms,
    pub busy: Busy<MOp>,
    pub confirm: Option<Confirm>,
    pub flash: Flash,
}

impl Engine {
    pub fn apply(&mut self, cx: &mut Cx<'_>, intents: Vec<Intent>) {
        for i in intents {
            match i {
                Intent::Open(route) => cx.actions.push(Action::Navigate(route)),
                Intent::Confirm(c) => {
                    self.flash.clear();
                    self.confirm = Some(c);
                }
                Intent::Post { op, path, body } => self.post(cx, op, &path, body),
            }
        }
    }

    fn post(&mut self, cx: &mut Cx<'_>, op: MOp, path: &str, body: Value) {
        if self.busy.is_busy() {
            return;
        }
        let pending = cx.remote.post(&p(path), &body);
        self.flash.clear();
        self.busy.start(op, pending);
    }

    /// Collect a finished request. True when data should be re-fetched.
    pub fn finish(&mut self, ui: &Ui, cx: &mut Cx<'_>) -> bool {
        let Some((op, res)) = self.busy.poll() else {
            return false;
        };
        let v = match res {
            Err(e) => {
                self.flash.err(err_text(&e));
                return true;
            }
            Ok(v) => v,
        };
        let d = gc_screen::data(&v);
        match &op {
            MOp::Create {
                escrow: Some(amount),
            } => {
                if let Some(id) = opt(d, "id") {
                    let path = format!("/missions/{}/escrow", enc(id));
                    let body = json!({ "amountSats": amount, "actor": util::me(cx) });
                    self.post(cx, MOp::Escrow, &path, body);
                    return true;
                }
            }
            MOp::Claim { mission } => {
                self.forms.claim_open.remove(mission);
                self.forms.claim_note.remove(mission);
                self.forms.claim_group.remove(mission);
            }
            MOp::SignApproval { claim, body } => {
                let (Some(key), Some(sig)) = (opt(d, "pubkey"), opt(d, "signature")) else {
                    self.flash
                        .err("The signature answer was incomplete; nothing was approved.");
                    return true;
                };
                let mut body = body.clone();
                body["signatures"] = json!({ key: sig });
                let path = format!("/claims/{}/validate", enc(claim));
                self.post(cx, MOp::Approve, &path, body);
                return true;
            }
            MOp::Payout { mission } => {
                if let Some(psbt) = opt(d, "psbt") {
                    self.forms.psbt.insert(mission.clone(), psbt.to_string());
                }
            }
            MOp::Share => {
                let url = ["protocolUrl", "protocolUrlBase64", "protocolUrlHex"]
                    .iter()
                    .find_map(|k| opt(d, k));
                match url {
                    Some(u) => ui.ctx().copy_text(u.to_string()),
                    None => {
                        self.flash
                            .err("Shared, but the answer had no fabric: link.");
                        return true;
                    }
                }
            }
            _ => {}
        }
        self.flash.ok(op.notice());
        true
    }

    /// The pending money step, with Confirm / Cancel. Nothing is sent
    /// until Confirm is pressed.
    pub fn confirm_ui(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(c) = self.confirm.clone() else {
            return;
        };
        panel_frame()
            .stroke(egui::Stroke::new(1.0, theme::warning()))
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(&c.title).strong().color(theme::warning()));
                ui.label(
                    RichText::new(util::sats(c.amount_sats))
                        .size(20.0)
                        .color(theme::ink_strong()),
                );
                if !c.detail.is_empty() {
                    util::muted(ui, &c.detail);
                }
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!self.busy.is_busy(), |ui| {
                        if primary_button(ui, "Confirm").clicked() {
                            self.confirm = None;
                            self.post(cx, c.op.clone(), &c.path, c.body.clone());
                        }
                    });
                    if ghost_button(ui, "Cancel").clicked() {
                        self.confirm = None;
                    }
                });
            });
        ui.add_space(8.0);
    }

    /// One contract: header, actions, completion form and review, escrow.
    pub fn mission_ui(&mut self, ui: &mut Ui, m: &Value, c: &Ctx<'_>, link: bool) -> Vec<Intent> {
        let mut out = Vec::new();
        let id = s(m, "id").to_string();
        let status = opt(m, "status").unwrap_or("open").to_string();
        let me = c.me;
        let participants: Vec<&str> = {
            let ps: Vec<&str> = arr(m, "participantIds")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if ps.is_empty() {
                opt(m, "assigneeId").into_iter().collect()
            } else {
                ps
            }
        };
        let created_by = opt(m, "createdBy");
        let is_creator = me.is_some() && created_by == me;
        let from_log = is_from_log(m);
        let auth_keys: Vec<&str> = m
            .get("authorities")
            .map(|a| arr(a, "keys").iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let is_approver = me.is_some_and(|k| {
            auth_keys.contains(&k) || (auth_keys.is_empty() && created_by == Some(k))
        });
        let is_participant = me.is_some_and(|k| participants.contains(&k));
        let joinable = !from_log && matches!(status.as_str(), "open" | "assigned" | "in_progress");
        let can_cancel = me.is_some()
            && status != "cancelled"
            && status != "completed"
            && (is_creator || created_by.is_none() || from_log);
        let mine_app = |a: &&Value| s(a, "missionId") == id && s(a, "status") == "pending";
        let apps: Vec<&Value> = c.applications.iter().filter(mine_app).collect();
        let applied = me.is_some_and(|k| apps.iter().any(|a| s(a, "applicantId") == k));
        let pending_claims: Vec<&Value> = c
            .claims
            .iter()
            .filter(|cl| s(cl, "missionId") == id && s(cl, "status") == "pending")
            .collect();
        let my_claim = me.is_some_and(|k| pending_claims.iter().any(|cl| s(cl, "claimantId") == k));
        let can_submit = joinable
            && me.is_some()
            && !my_claim
            && status != "completed"
            && (is_participant || is_creator);
        let reward = num(m, "reward");
        let busy = c.busy;

        // Header.
        ui.horizontal_wrapped(|ui| {
            let st = match status.as_str() {
                "completed" => Status::Success,
                "cancelled" => Status::Hostile,
                "open" => Status::Friendly,
                _ => Status::Warning,
            };
            badge(ui, &status, st);
            let raw = opt(m, "title").unwrap_or(&id);
            let cleaned = if from_log {
                log_title(raw)
            } else {
                String::new()
            };
            let title = if cleaned.is_empty() { raw } else { &cleaned };
            if link {
                if ui.link(RichText::new(title).strong()).clicked() {
                    out.push(Intent::Open(format!("/missions/{}", enc(&id))));
                }
            } else {
                ui.label(RichText::new(title).strong().size(16.0));
            }
            if reward > 0 {
                pill(ui, &format!("₿ {}", util::sats(reward)), theme::warning());
            }
            if opt(m, "groupId").is_some() {
                pill(ui, "group", theme::friendly());
            }
            if from_log {
                pill(ui, "from log", theme::neutral());
            } else if created_by.is_none() && status != "cancelled" {
                pill(ui, "orphan", theme::hostile());
            }
            if !participants.is_empty() {
                util::muted(ui, format!("{} in", participants.len()));
            }
            if !auth_keys.is_empty() {
                let t = m
                    .get("authorities")
                    .map(|a| num(a, "threshold"))
                    .unwrap_or(1);
                util::muted(ui, format!("{t}-of-{} authorities", auth_keys.len()));
            }
        });
        let you = if is_participant || is_creator {
            " · you’re in"
        } else {
            ""
        };
        ui.label(
            RichText::new(format!("{id}{you}"))
                .small()
                .color(theme::faint()),
        );
        // The contract's own page also says who opened it, when, and who asks
        // to join (JS `MissionPage` "Details" and "Pending applications").
        if !link {
            let mut facts = Vec::new();
            match created_by {
                Some(_) if is_creator => facts.push("Created by you".to_string()),
                Some(k) => facts.push(format!("Created by {}", util::short_key(k))),
                None => {}
            }
            if let Some(t) = opt(m, "createdAt") {
                let t: String = t.chars().take(16).collect();
                facts.push(format!("Opened {}", t.replace('T', " ")));
            }
            if let Some(g) = opt(m, "groupId") {
                let name = c
                    .groups
                    .iter()
                    .find(|x| s(x, "id") == g)
                    .and_then(|x| opt(x, "name"));
                facts.push(format!("Group {}", name.unwrap_or(g)));
            }
            if !facts.is_empty() {
                util::muted(ui, facts.join(" · "));
            }
            for a in &apps {
                let who = util::short_key(s(a, "applicantId"));
                ui.label(match opt(a, "message") {
                    Some(t) => format!("{who} asks to join: {t}"),
                    None => format!("{who} asks to join"),
                });
            }
        }

        // Actions.
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if joinable && is_creator && !c.offline {
                    if ghost_button(ui, "Share to network").clicked() {
                        out.push(Intent::Post {
                            op: MOp::Broadcast,
                            path: format!("/missions/{}/broadcast", enc(&id)),
                            body: json!({ "scope": "global" }),
                        });
                    }
                    if let Some(gid) = opt(m, "groupId") {
                        if ghost_button(ui, "Share to group").clicked() {
                            out.push(Intent::Post {
                                op: MOp::Broadcast,
                                path: format!("/missions/{}/broadcast", enc(&id)),
                                body: json!({ "scope": "group", "groupId": gid }),
                            });
                        }
                    }
                }
                if can_cancel {
                    let (op, clicked) = if from_log {
                        let r = secondary_button(ui, "Remove from list").on_hover_text(
                            "Only takes it off this app's list. To abandon the contract, use the \
                             contract manager in game.",
                        );
                        (MOp::Unlist, r.clicked())
                    } else {
                        let r = secondary_button(ui, "Cancel contract");
                        (MOp::Cancel, r.clicked())
                    };
                    if clicked {
                        out.push(Intent::Post {
                            op,
                            path: format!("/missions/{}/cancel", enc(&id)),
                            body: json!({ "officerId": me }),
                        });
                    }
                }
                if joinable
                    && me.is_some()
                    && !is_creator
                    && !applied
                    && !is_participant
                    && secondary_button(ui, "Apply").clicked()
                {
                    out.push(Intent::Post {
                        op: MOp::Apply,
                        path: format!("/missions/{}/apply", enc(&id)),
                        body: json!({ "applicantId": me }),
                    });
                }
                if applied {
                    util::muted(ui, "application pending");
                }
                if (is_participant || is_creator) && joinable {
                    ui.label(RichText::new("You’re in").color(theme::success()));
                }
                if is_creator || is_approver {
                    for a in &apps {
                        let who = util::short_key(s(a, "applicantId"));
                        if secondary_button(ui, &format!("Accept {who}")).clicked() {
                            out.push(Intent::Post {
                                op: MOp::Accept,
                                path: format!("/applications/{}/decision", enc(s(a, "id"))),
                                body: json!({ "decision": "accept", "officerId": me }),
                            });
                        }
                    }
                }
                if can_submit && primary_button(ui, "Submit completion").clicked() {
                    self.forms.claim_open.insert(id.clone(), true);
                }
                if my_claim {
                    ui.label(
                        RichText::new("Completion submitted — awaiting review")
                            .color(theme::warning()),
                    );
                }
            });
        });

        // Completion form.
        if self.forms.claim_open.get(&id).copied().unwrap_or(false) {
            let my_groups: Vec<&Value> = c
                .groups
                .iter()
                .filter(|g| {
                    me.is_some_and(|k| arr(g, "members").iter().any(|x| x.as_str() == Some(k)))
                })
                .collect();
            panel(ui, "Submit completion", |ui| {
                let note = self.forms.claim_note.entry(id.clone()).or_default();
                ui.add(egui::TextEdit::singleline(note).hint_text("Note (optional)"));
                let sel = self.forms.claim_group.entry(id.clone()).or_default();
                let label = if sel.is_empty() {
                    "Individual — pay me".to_string()
                } else {
                    my_groups
                        .iter()
                        .find(|g| s(g, "id") == sel.as_str())
                        .and_then(|g| opt(g, "name"))
                        .unwrap_or(sel.as_str())
                        .to_string()
                };
                egui::ComboBox::from_id_salt(("claim-group", &id))
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(sel, String::new(), "Individual — pay me");
                        for g in &my_groups {
                            let gid = s(g, "id").to_string();
                            let name = format!(
                                "{} ({}-of-{})",
                                opt(g, "name").unwrap_or(&gid),
                                num(g, "threshold").max(1),
                                arr(g, "members").len()
                            );
                            ui.selectable_value(sel, gid, name);
                        }
                    });
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        if primary_button(ui, "Send completion").clicked() {
                            let note = self.forms.claim_note.get(&id).cloned().unwrap_or_default();
                            let grp = self.forms.claim_group.get(&id).cloned().unwrap_or_default();
                            let mut body = json!({ "claimantId": me });
                            if !note.trim().is_empty() {
                                body["note"] = json!(note.trim());
                            }
                            if !grp.is_empty() {
                                body["completionGroupId"] = json!(grp);
                            }
                            out.push(Intent::Post {
                                op: MOp::Claim {
                                    mission: id.clone(),
                                },
                                path: format!("/missions/{}/claim", enc(&id)),
                                body,
                            });
                        }
                    });
                    if ghost_button(ui, "Cancel").clicked() {
                        self.forms.claim_open.remove(&id);
                    }
                });
            });
        }

        // Completion review.
        if !pending_claims.is_empty() {
            panel(
                ui,
                if is_approver {
                    "Review completions"
                } else {
                    "Pending completions"
                },
                |ui| {
                    for cl in &pending_claims {
                        let cid = s(cl, "id").to_string();
                        let mut line = util::short_key(s(cl, "claimantId"));
                        if opt(cl, "completionGroupId").is_some() {
                            line.push_str(" · group payee");
                        }
                        match opt(cl, "note") {
                            Some(n) => line.push_str(&format!(
                                " · “{}”",
                                n.chars().take(120).collect::<String>()
                            )),
                            None => line.push_str(" · (no note)"),
                        }
                        ui.label(RichText::new(line).small());
                        if !is_approver {
                            util::muted(ui, "Awaiting authority review");
                            continue;
                        }
                        let note = self.forms.review_note.entry(cid.clone()).or_default();
                        ui.add(
                            egui::TextEdit::singleline(note).hint_text("Review note (optional)"),
                        );
                        let note = note.trim().to_string();
                        let needs_sig = !auth_keys.is_empty();
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(!busy, |ui| {
                                if primary_button(ui, "Approve").clicked() {
                                    let mut body = json!({ "decision": "approve", "officerId": me });
                                    if !note.is_empty() {
                                        body["note"] = json!(note);
                                    }
                                    // With authorities, Confirm first gets the
                                    // identity's signature, then validates.
                                    let (op, path, body) = if needs_sig {
                                        (
                                            MOp::SignApproval { claim: cid.clone(), body },
                                            "/identity/sign".to_string(),
                                            json!({ "kind": "mission.accept", "claimId": cid }),
                                        )
                                    } else {
                                        (
                                            MOp::Approve,
                                            format!("/claims/{}/validate", enc(&cid)),
                                            body,
                                        )
                                    };
                                    out.push(Intent::Confirm(Confirm {
                                        title: "Approve this completion and unlock the reward?".into(),
                                        amount_sats: m
                                            .get("escrow")
                                            .map(|e| num(e, "amountSats"))
                                            .filter(|a| *a > 0)
                                            .unwrap_or(reward),
                                        detail: format!(
                                            "Claimant {}. The escrow becomes payable once approved.",
                                            util::short_key(s(cl, "claimantId"))
                                        ),
                                        op,
                                        path,
                                        body,
                                    }));
                                }
                            });
                            ui.add_enabled_ui(!busy, |ui| {
                                if secondary_button(ui, "Reject").clicked() {
                                    let mut body = json!({ "decision": "reject", "officerId": me });
                                    if !note.is_empty() {
                                        body["note"] = json!(note);
                                    }
                                    out.push(Intent::Post {
                                        op: MOp::Reject,
                                        path: format!("/claims/{}/validate", enc(&cid)),
                                        body,
                                    });
                                }
                            });
                        });
                        if needs_sig {
                            util::muted(
                                ui,
                                "Approving signs the acceptance with your identity (unlock it first).",
                            );
                        }
                    }
                },
            );
        }

        // Escrow.
        if let Some(e) = m.get("escrow").filter(|e| e.is_object()) {
            out.extend(self.escrow_ui(ui, m, e, c));
        } else if (is_creator || is_approver) && reward > 0 && !from_log && joinable {
            ui.add_enabled_ui(!busy, |ui| {
                if ghost_button(ui, "Lock reward in escrow").clicked() {
                    out.push(Intent::Confirm(Confirm {
                        title: "Create an escrow for this contract's reward?".into(),
                        amount_sats: reward,
                        detail: "Funds go to a k-of-n escrow address; authorities release them on completion.".into(),
                        op: MOp::Escrow,
                        path: format!("/missions/{}/escrow", enc(&id)),
                        body: json!({ "amountSats": reward, "actor": me }),
                    }));
                }
            });
        }
        out
    }

    fn escrow_ui(&mut self, ui: &mut Ui, m: &Value, e: &Value, c: &Ctx<'_>) -> Vec<Intent> {
        let mut out = Vec::new();
        let id = s(m, "id").to_string();
        let st = s(e, "status");
        let group_payee = s(e, "payeeKind") == "group";
        let amount = num(e, "amountSats");
        panel(ui, &format!("₿ Escrow {st}"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(util::sats(amount)).strong());
                util::muted(
                    ui,
                    format!(
                        "{}-of-{} · {} · {}",
                        num(e, "threshold"),
                        arr(e, "keys").len(),
                        s(e, "network"),
                        s(e, "mode")
                    ),
                );
            });
            match opt(e, "address") {
                Some(a) => {
                    ui.horizontal(|ui| {
                        ui.label("Fund:");
                        ui.monospace(a);
                    });
                }
                None => util::muted(
                    ui,
                    "Ledger obligation — settles out of band (connect bitcoind for on-chain escrow).",
                ),
            }
            if st == "payable" && group_payee {
                let payee = opt(e, "payeeAddress").unwrap_or("(deriving…)");
                ui.label(format!("Payee: group wallet {payee}"));
            }
            if st == "payable" && s(e, "mode") == "bitcoin" {
                let to = if group_payee {
                    opt(e, "payeeAddress").map(str::to_string)
                } else {
                    let a = self.forms.payout_addr.entry(id.clone()).or_default();
                    ui.add(
                        egui::TextEdit::singleline(a)
                            .hint_text("Payout address")
                            .desired_width(f32::INFINITY),
                    );
                    let t = a.trim().to_string();
                    if t.is_empty() {
                        opt(e, "payeeAddress").map(str::to_string)
                    } else {
                        Some(t)
                    }
                };
                ui.add_enabled_ui(!c.busy && to.is_some(), |ui| {
                    let label = if group_payee {
                        "Build payout PSBT (group wallet)"
                    } else {
                        "Build payout PSBT"
                    };
                    if primary_button(ui, label).clicked() {
                        let to = to.clone().unwrap_or_default();
                        out.push(Intent::Confirm(Confirm {
                            title: "Build the payout for this escrow?".into(),
                            amount_sats: amount,
                            detail: format!(
                                "To {to}. Builds an unsigned PSBT; authorities sign it with their own wallets."
                            ),
                            op: MOp::Payout {
                                mission: id.clone(),
                            },
                            path: format!("/missions/{}/payout", enc(&id)),
                            body: json!({ "toAddress": to }),
                        }));
                    }
                });
                if let Some(psbt) = self.forms.psbt.get(&id) {
                    let mut t = psbt.clone();
                    ui.add(
                        egui::TextEdit::multiline(&mut t)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .font(egui::TextStyle::Monospace),
                    );
                    if ghost_button(ui, "Copy PSBT").clicked() {
                        ui.ctx().copy_text(psbt.clone());
                    }
                }
            }
            if st == "paid" {
                ui.horizontal(|ui| {
                    ui.label("Paid — txid");
                    ui.monospace(s(e, "payoutTxid"));
                });
            }
        });
        out
    }
}

fn kind_label(kind: &str) -> &str {
    match kind {
        "MissionBroadcast" => "offer",
        "MissionApplication" => "apply",
        "MissionApplicationDecision" => "decision",
        "MissionClaim" => "completion",
        "MissionClaimDecision" => "completion decision",
        "MissionCreated" => "created",
        "MissionCancelled" => "cancelled",
        "GroupApplication" => "join apply",
        "GroupApplicationDecision" => "join decision",
        "GroupOffer" => "group offer",
        "FederationInvite" => "invite",
        "GroupChangeProposal" => "proposal",
        "GroupChangeVote" => "vote",
        "" => "event",
        k => k,
    }
}

/// JS `RegisterEventLog`.
pub(crate) fn event_log(ui: &mut Ui, items: &[Value]) {
    if items.is_empty() {
        util::muted(ui, "No activity recorded yet.");
        return;
    }
    for it in items {
        ui.horizontal_wrapped(|ui| {
            pill(ui, kind_label(s(it, "kind")), theme::neutral());
            pill(ui, opt(it, "status").unwrap_or("info"), theme::accent_ink());
            ui.label(s(it, "title"));
        });
        let body = s(it, "body");
        if !body.is_empty() && body != s(it, "title") {
            ui.label(
                RichText::new(body.chars().take(200).collect::<String>())
                    .small()
                    .color(theme::muted()),
            );
        }
        let ts = it
            .get("createdAt")
            .or_else(|| it.get("ts"))
            .cloned()
            .unwrap_or(Value::Null);
        ui.label(
            RichText::new(ts.as_str().unwrap_or(""))
                .small()
                .color(theme::faint()),
        );
        ui.add_space(4.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Mine,
}

pub struct ContractsScreen {
    missions: Poller,
    groups: Poller,
    applications: Poller,
    claims: Poller,
    pub(crate) engine: Engine,
    show_create: bool,
    pub(crate) title: String,
    pub(crate) reward: String,
    group_id: String,
    pub(crate) attach_escrow: bool,
    show_cancelled: bool,
    /// Also list the rows made from the game log.
    show_log: bool,
    filter: Filter,
    reopen: Reopen,
}

impl Default for ContractsScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl ContractsScreen {
    pub fn new() -> Self {
        ContractsScreen {
            missions: Poller::new(p("/missions"), CONTRACTS_EVERY),
            groups: Poller::new(p("/groups"), CONTRACTS_EVERY),
            applications: Poller::new(p("/applications"), CONTRACTS_EVERY),
            claims: Poller::new(p("/claims"), CONTRACTS_EVERY),
            engine: Engine::default(),
            show_create: false,
            title: String::new(),
            reward: String::new(),
            group_id: String::new(),
            attach_escrow: false,
            show_cancelled: false,
            show_log: false,
            filter: Filter::All,
            reopen: Reopen::default(),
        }
    }

    fn refresh(&mut self) {
        for p in [
            &mut self.missions,
            &mut self.groups,
            &mut self.applications,
            &mut self.claims,
        ] {
            p.refresh();
        }
    }

    /// The create request, or a confirm step when it locks money.
    pub(crate) fn create_intent(&self, me: Option<&str>) -> Option<Intent> {
        let title = self.title.trim();
        if title.is_empty() {
            return None;
        }
        let reward: u64 = self.reward.trim().parse().unwrap_or(0);
        let group = list(self.groups.value())
            .iter()
            .find(|g| !self.group_id.is_empty() && s(g, "id") == self.group_id);
        let mut body = json!({
            "title": title,
            "reward": reward,
            "groupId": group.map(|g| s(g, "id")),
        });
        if let Some(k) = me {
            body["createdBy"] = json!(k);
        }
        if let Some(g) = group {
            body["authorities"] = json!({
                "keys": arr(g, "members"),
                "threshold": num(g, "threshold").max(1),
            });
        }
        if self.attach_escrow && reward > 0 {
            Some(Intent::Confirm(Confirm {
                title: format!("Post \"{title}\" and lock its reward in escrow?"),
                amount_sats: reward,
                detail: "Creates the contract, then a k-of-n escrow for the reward.".into(),
                op: MOp::Create {
                    escrow: Some(reward),
                },
                path: "/missions".into(),
                body,
            }))
        } else {
            Some(Intent::Post {
                op: MOp::Create { escrow: None },
                path: "/missions".into(),
                body,
            })
        }
    }

    fn create_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let me = util::me(cx);
        let groups = list(self.groups.value()).to_vec();
        let busy = self.engine.busy.is_busy() || self.engine.confirm.is_some();
        let mut intent = None;
        panel(ui, "New contract", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.title)
                    .hint_text("Escort the Hull-C from Crusader…")
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                ui.label("Reward (sats)");
                ui.add(egui::TextEdit::singleline(&mut self.reward).desired_width(100.0));
                let label = groups
                    .iter()
                    .find(|g| s(g, "id") == self.group_id)
                    .and_then(|g| opt(g, "name"))
                    .unwrap_or("No group (you approve)")
                    .to_string();
                egui::ComboBox::from_id_salt("contract-group")
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.group_id,
                            String::new(),
                            "No group (you approve)",
                        );
                        for g in &groups {
                            let gid = s(g, "id").to_string();
                            let name = opt(g, "name").unwrap_or(&gid).to_string();
                            ui.selectable_value(&mut self.group_id, gid, name);
                        }
                    });
            });
            ui.checkbox(&mut self.attach_escrow, "Lock the reward in escrow");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy && !self.title.trim().is_empty(), |ui| {
                    if primary_button(ui, "Post contract").clicked() {
                        intent = self.create_intent(me.as_deref());
                    }
                });
                if ghost_button(ui, "Close").clicked() {
                    self.show_create = false;
                }
            });
        });
        if let Some(i) = intent {
            self.engine.apply(cx, vec![i]);
        }
    }
}

impl Screen for ContractsScreen {
    fn id(&self) -> &str {
        crate::CONTRACTS_TAB.0
    }
    fn title(&self) -> &str {
        "Contracts"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.reopen.check(ui.ctx()) {
            self.refresh();
        }
        let now = cx.now;
        util::tick(ui, &mut self.missions, cx.remote, now);
        self.groups.tick(ui.ctx(), cx.remote, now);
        self.applications.tick(ui.ctx(), cx.remote, now);
        self.claims.tick(ui.ctx(), cx.remote, now);
        if self.engine.finish(ui, cx) {
            if matches!(
                self.engine.flash.notice.as_deref(),
                Some("Contract created.") | Some("Escrow created.")
            ) {
                self.show_create = false;
                self.title.clear();
                self.reward.clear();
                self.group_id.clear();
                self.attach_escrow = false;
            }
            self.refresh();
        }

        ui.horizontal(|ui| {
            util::heading(ui, "Contracts");
            if secondary_button(ui, "New contract").clicked() {
                self.show_create = !self.show_create;
            }
            let mut mine = self.filter == Filter::Mine;
            if ui.checkbox(&mut mine, "Mine only").changed() {
                self.filter = if mine { Filter::Mine } else { Filter::All };
            }
            ui.checkbox(&mut self.show_cancelled, "Show cancelled");
            ui.checkbox(&mut self.show_log, "From log")
                .on_hover_text("Also list your in-game contracts, read from the game log.");
        });
        util::muted(
            ui,
            "Player-posted contracts with bitcoin rewards. Your own mission history is under Home.",
        );
        ui.horizontal_wrapped(|ui| {
            util::muted(ui, "Contracts you accept in game are on their own tab.");
            if ghost_button(ui, "Open Game contracts").clicked() {
                cx.actions.push(Action::Navigate(GAME_CONTRACTS_TAB.into()));
            }
        });
        self.engine.flash.show(ui);
        self.engine.confirm_ui(ui, cx);
        if self.show_create {
            self.create_panel(ui, cx);
            ui.add_space(8.0);
        }
        if let Some(e) = self.missions.error() {
            ui.label(RichText::new(err_text(e)).color(theme::hostile()));
        }

        let me = util::me(cx);
        let missions = list(self.missions.value()).to_vec();
        let applications = list(self.applications.value()).to_vec();
        let claims = list(self.claims.value()).to_vec();
        let groups = list(self.groups.value()).to_vec();
        let ctx = Ctx {
            me: me.as_deref(),
            applications: &applications,
            claims: &claims,
            groups: &groups,
            offline: cx.gates.offline,
            busy: self.engine.busy.is_busy() || self.engine.confirm.is_some(),
        };
        let shown: Vec<&Value> = missions
            .iter()
            .filter(|m| self.show_log || !is_from_log(m))
            .filter(|m| self.show_cancelled || s(m, "status") != "cancelled")
            .filter(|m| match (self.filter, me.as_deref()) {
                (Filter::All, _) => true,
                (Filter::Mine, None) => false,
                (Filter::Mine, Some(k)) => {
                    s(m, "createdBy") == k
                        || s(m, "assigneeId") == k
                        || arr(m, "participantIds")
                            .iter()
                            .any(|x| x.as_str() == Some(k))
                        || applications
                            .iter()
                            .any(|a| s(a, "missionId") == s(m, "id") && s(a, "applicantId") == k)
                }
            })
            .collect();
        let mut intents = Vec::new();
        ScrollArea::vertical()
            .id_salt("contracts")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                section_label(ui, &format!("Board ({})", shown.len()));
                if self.missions.loading() {
                    util::muted(ui, "Loading…");
                } else if shown.is_empty() {
                    util::muted(ui, "No contracts yet. Post one with New contract.");
                }
                for m in shown {
                    panel_frame().inner_margin(10).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        intents.extend(self.engine.mission_ui(ui, m, &ctx, true));
                    });
                    ui.add_space(6.0);
                }
            });
        self.engine.apply(cx, intents);
    }
}

/// `/missions/:id` page.
pub struct ContractPage {
    route: String,
    mission_id: String,
    mission: Poller,
    applications: Poller,
    claims: Poller,
    events: Poller,
    groups: Poller,
    pub(crate) engine: Engine,
    reopen: Reopen,
}

impl ContractPage {
    pub fn new(id: &str) -> Self {
        let e = enc(id);
        ContractPage {
            route: format!("/missions/{id}"),
            mission_id: id.to_string(),
            mission: Poller::new(p(&format!("/missions/{e}")), CONTRACTS_EVERY),
            applications: Poller::new(p(&format!("/missions/{e}/applications")), CONTRACTS_EVERY),
            claims: Poller::new(p("/claims"), CONTRACTS_EVERY),
            events: Poller::new(p(&format!("/inbox?missionId={e}")), CONTRACTS_EVERY),
            groups: Poller::new(p("/groups"), CONTRACTS_EVERY),
            engine: Engine::default(),
            reopen: Reopen::default(),
        }
    }

    fn refresh(&mut self) {
        for p in [
            &mut self.mission,
            &mut self.applications,
            &mut self.claims,
            &mut self.events,
            &mut self.groups,
        ] {
            p.refresh();
        }
    }
}

impl Screen for ContractPage {
    fn id(&self) -> &str {
        &self.route
    }
    fn title(&self) -> &str {
        "Contract"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }

    fn draws_back(&self) -> bool {
        true
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.reopen.check(ui.ctx()) {
            self.refresh();
        }
        let now = cx.now;
        util::tick(ui, &mut self.mission, cx.remote, now);
        for p in [
            &mut self.applications,
            &mut self.claims,
            &mut self.events,
            &mut self.groups,
        ] {
            p.tick(ui.ctx(), cx.remote, now);
        }
        if self.engine.finish(ui, cx) {
            self.refresh();
        }
        ui.horizontal(|ui| {
            if ghost_button(ui, "← Back").clicked() {
                cx.actions.push(Action::Back);
            }
        });
        let Some(m) = self.mission.value().map(gc_screen::data).cloned() else {
            match self.mission.error() {
                Some(e) => {
                    ui.label(RichText::new(err_text(e)).color(theme::hostile()));
                }
                None => util::muted(ui, "Loading contract…"),
            }
            return;
        };
        self.engine.flash.show(ui);
        self.engine.confirm_ui(ui, cx);
        let me = util::me(cx);
        let applications = list(self.applications.value()).to_vec();
        let claims: Vec<Value> = list(self.claims.value())
            .iter()
            .filter(|c| s(c, "missionId") == self.mission_id)
            .cloned()
            .collect();
        let groups = list(self.groups.value()).to_vec();
        let ctx = Ctx {
            me: me.as_deref(),
            applications: &applications,
            claims: &claims,
            groups: &groups,
            offline: cx.gates.offline,
            busy: self.engine.busy.is_busy() || self.engine.confirm.is_some(),
        };
        let mut intents = Vec::new();
        ScrollArea::vertical()
            .id_salt("contract-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                intents.extend(self.engine.mission_ui(ui, &m, &ctx, false));
                ui.add_space(6.0);
                ui.add_enabled_ui(!ctx.busy, |ui| {
                    if secondary_button(ui, "Copy share link").clicked() {
                        intents.push(Intent::Post {
                            op: MOp::Share,
                            path: format!("/missions/{}/share", enc(&self.mission_id)),
                            body: json!({ "relay": true }),
                        });
                    }
                });
                if let Some(desc) = opt(&m, "description") {
                    ui.add_space(6.0);
                    ui.label(desc);
                }
                ui.add_space(8.0);
                panel(ui, "Activity", |ui| {
                    event_log(ui, list(self.events.value()));
                });
            });
        self.engine.apply(cx, intents);
    }
}

/// Opens `/missions/<id>`.
pub struct ContractPageFactory;

impl PageFactory for ContractPageFactory {
    fn prefix(&self) -> &str {
        "/missions/"
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix("/missions/")?;
        let id = decode(rest.split(['/', '?', '#']).next().unwrap_or(""));
        if id.is_empty() {
            return None;
        }
        Some(Box::new(ContractPage::new(&id)))
    }
}
