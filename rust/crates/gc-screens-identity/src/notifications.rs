//! Notifications: the header bell, the `/notifications` page and the
//! mission broadcast banner (port of `Notifications.js` and
//! `MissionBroadcastBanner.js`).
//!
//! The JS polled every 4–5 s; here the bell and the banner poll every 10 s,
//! and only while they are drawn. The page polls every 10 s while open.

use crate::common::{self, arr, enc, err_text, ghost, muted, p, primary, s, Writes};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Gates, PageFactory, Poller, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel, pill, tab_bar};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(10);
pub const ROUTE: &str = "/notifications";

fn inbox_path(pending: bool) -> String {
    p(&format!(
        "/inbox?scope=notifications{}",
        if pending { "&pending=1" } else { "" }
    ))
}

/// Unread count: the relay's `pending` number, else actionable rows.
pub(crate) fn pending_count(v: &Value) -> u64 {
    if let Some(n) = v.get("pending").and_then(Value::as_u64) {
        return n;
    }
    arr(gc_screen::data(v))
        .iter()
        .filter(|i| i["actionable"] == true)
        .count() as u64
}

/// Where "Open" goes for an inbox row (port of `notificationTarget`).
pub(crate) fn target(item: &Value) -> String {
    let refs = &item["refs"];
    let kind = s(item, "kind");
    let mission = s(refs, "missionId");
    let group = s(refs, "groupId");
    if kind == "DelegationRequest" {
        return "/account/signers".into();
    }
    if !mission.is_empty() && !kind.starts_with("Wallet") {
        return format!("/missions/{}", enc(mission));
    }
    if !group.is_empty() {
        return format!("/groups/{}", enc(group));
    }
    if kind.starts_with("Wallet") {
        return "wallet".into();
    }
    if kind.starts_with("Group")
        || matches!(
            kind,
            "FederationInvite" | "FederationInviteDecision" | "MultisigWalletInvite"
        )
    {
        return "groups".into();
    }
    "missions".into()
}

fn kind_label(kind: &str) -> &str {
    match kind {
        "MissionBroadcast" => "mission offer",
        "MissionApplication" => "mission apply",
        "MissionClaim" => "completion",
        "MissionClaimDecision" => "completion decision",
        "GroupApplication" => "join request",
        "GroupApplicationDecision" => "join decision",
        "GroupOffer" => "group share",
        "FederationInvite" => "group invite",
        "FederationInviteDecision" => "invite response",
        "MultisigWalletInvite" => "multisig invite",
        "GroupChangeProposal" => "proposal",
        "WalletEscrow" => "escrow",
        "WalletPayout" => "payout",
        "WalletWithdrawal" => "withdrawal",
        "DelegationRequest" => "signing request",
        "" => "notice",
        k => k,
    }
}

fn who(v: &Value) -> String {
    let h = s(v, "handle");
    if h.is_empty() {
        common::short_key(s(v, "source"))
    } else {
        h.to_string()
    }
}

fn reward(m: &Value) -> String {
    m["reward"]
        .as_i64()
        .or_else(|| m["reward"].as_str().and_then(|x| x.parse().ok()))
        .filter(|n| *n > 0)
        .map(|n| format!(" · {}", common::sats(n)))
        .unwrap_or_default()
}

// ---------------------------------------------------------------- bell

/// Header bell with the unread count; click opens `/notifications`.
pub struct Bell {
    inbox: Poller,
}

impl Default for Bell {
    fn default() -> Self {
        Self::new()
    }
}

impl Bell {
    pub fn new() -> Self {
        Bell {
            inbox: Poller::new(inbox_path(true), EVERY),
        }
    }
}

impl Screen for Bell {
    fn id(&self) -> &str {
        "notifications/bell"
    }
    fn title(&self) -> &str {
        "Notifications"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, g: &Gates) -> bool {
        !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.inbox.tick(ui.ctx(), cx.remote, cx.now);
        let n = self.inbox.value().map(pending_count).unwrap_or(0);
        let label = if n > 0 {
            format!("Notifications ({n})")
        } else {
            "Notifications".to_string()
        };
        if ghost(ui, &label, true) {
            cx.actions.push(Action::Navigate(ROUTE.into()));
        }
    }
    fn on_shell(&mut self, ev: &gc_screen::ShellEvent) {
        if matches!(ev, gc_screen::ShellEvent::IdentityChanged) {
            self.inbox.refresh();
        }
    }
}

// ---------------------------------------------------------------- banner

/// Pending mission broadcasts under the header, with Join / Ignore.
pub struct BroadcastBanner {
    pending: Poller,
    writes: Writes<String>,
    error: Option<String>,
    /// Broadcast ids already announced (or present at start).
    seen: BTreeSet<String>,
    bootstrapped: bool,
}

impl Default for BroadcastBanner {
    fn default() -> Self {
        Self::new()
    }
}

impl BroadcastBanner {
    pub fn new() -> Self {
        BroadcastBanner {
            pending: Poller::new(p("/missionbroadcasts?pending=1"), EVERY),
            writes: Writes::default(),
            error: None,
            seen: BTreeSet::new(),
            bootstrapped: false,
        }
    }

    /// Desktop notifications for broadcasts that arrived since start.
    fn announce(&mut self, v: &Value, actions: &mut Vec<Action>) {
        let rows = arr(gc_screen::data(v));
        let notify = v.get("notify") != Some(&Value::Bool(false));
        for b in rows {
            let id = s(b, "id").to_string();
            if id.is_empty() || !self.seen.insert(id) {
                continue;
            }
            if self.bootstrapped && notify {
                let m = &b["mission"];
                let title = if s(m, "title").is_empty() {
                    "Untitled"
                } else {
                    s(m, "title")
                };
                actions.push(Action::Notify {
                    title: "Mission broadcast".into(),
                    body: format!("{}: {title}{}", who(b), reward(m)),
                });
            }
        }
        if self.seen.len() > 200 {
            let keep: BTreeSet<String> = rows.iter().map(|b| s(b, "id").to_string()).collect();
            self.seen = keep;
        }
        self.bootstrapped = true;
    }
}

impl Screen for BroadcastBanner {
    fn id(&self) -> &str {
        "notifications/broadcasts"
    }
    fn title(&self) -> &str {
        "Mission offers"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, g: &Gates) -> bool {
        !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.pending.tick(ui.ctx(), cx.remote, cx.now) {
            if let Some(v) = self.pending.value().cloned() {
                self.announce(&v, cx.actions);
            }
        }
        for (_, r) in self.writes.drain() {
            match r {
                Ok(_) => self.error = None,
                Err(e) => self.error = Some(err_text(&e)),
            }
            self.pending.refresh();
        }
        let rows: Vec<Value> = self
            .pending
            .value()
            .map(|v| arr(gc_screen::data(v)).iter().take(3).cloned().collect())
            .unwrap_or_default();
        if rows.is_empty() && self.error.is_none() {
            return;
        }
        let busy = self.writes.busy();
        if let Some(e) = &self.error {
            common::error(ui, e);
        }
        for b in &rows {
            let id = s(b, "id").to_string();
            let m = &b["mission"];
            panel(ui, "Mission offer", |ui| {
                ui.horizontal_wrapped(|ui| {
                    let title = if s(m, "title").is_empty() {
                        "Untitled"
                    } else {
                        s(m, "title")
                    };
                    ui.label(RichText::new(title).strong().color(theme::INK_STRONG));
                    muted(ui, &format!("{}{}", who(b), reward(m)));
                });
                let d = s(m, "description");
                if !d.is_empty() {
                    muted(ui, &d.chars().take(140).collect::<String>());
                }
                ui.horizontal(|ui| {
                    if primary(ui, "Join mission", !busy) {
                        let pd = cx.remote.post(
                            &p(&format!("/missionbroadcasts/{}/accept", enc(&id))),
                            &json!({}),
                        );
                        self.writes.push(pd, id.clone());
                    }
                    if ghost(ui, "Ignore", !busy) {
                        let pd = cx.remote.post(
                            &p(&format!("/missionbroadcasts/{}/ignore", enc(&id))),
                            &json!({}),
                        );
                        self.writes.push(pd, id.clone());
                    }
                    if ghost(ui, "View", true) {
                        let mid = s(m, "id");
                        cx.actions.push(Action::Navigate(if mid.is_empty() {
                            "missions".into()
                        } else {
                            format!("/missions/{}", enc(mid))
                        }));
                    }
                });
            });
        }
    }
}

// ---------------------------------------------------------------- page

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    Pending,
    All,
    Resolved,
}

/// Opens the notifications page.
pub struct NotificationPages;

impl PageFactory for NotificationPages {
    fn prefix(&self) -> &str {
        ROUTE
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix(ROUTE)?;
        (rest.is_empty() || rest.starts_with('?') || rest == "/")
            .then(|| Box::new(NotificationsPage::new()) as Box<dyn Screen>)
    }
}

/// What a button on a row does; answers refresh the list.
#[derive(Debug, Clone, PartialEq)]
enum Then {
    Refresh,
    Open(String),
}

pub struct NotificationsPage {
    inbox: Poller,
    filter: Filter,
    writes: Writes<Then>,
    error: Option<String>,
}

impl Default for NotificationsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationsPage {
    pub fn new() -> Self {
        NotificationsPage {
            inbox: Poller::new(inbox_path(false), EVERY),
            filter: Filter::Pending,
            writes: Writes::default(),
            error: None,
        }
    }

    /// A write is waiting for its answer.
    pub fn is_busy(&self) -> bool {
        self.writes.busy()
    }

    fn post(&mut self, cx: &mut Cx<'_>, path: String, body: Value, then: Then) {
        let pd = cx.remote.post(&p(&path), &body);
        self.writes.push(pd, then);
    }

    fn actions(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, item: &Value, busy: bool) {
        let kind = s(item, "kind");
        let pending = s(item, "status") == "pending";
        let refs = &item["refs"];
        let id = s(item, "id").to_string();
        let open = target(item);
        let group = s(refs, "groupId").to_string();
        ui.horizontal_wrapped(|ui| {
            match kind {
                "MissionBroadcast" if pending => {
                    let bid = if s(refs, "broadcastId").is_empty() {
                        id.clone()
                    } else {
                        s(refs, "broadcastId").to_string()
                    };
                    if primary(ui, "Join mission", !busy) {
                        self.post(
                            cx,
                            format!("/missionbroadcasts/{}/accept", enc(&bid)),
                            json!({}),
                            Then::Refresh,
                        );
                    }
                    if ghost(ui, "Ignore", !busy) {
                        self.post(
                            cx,
                            format!("/missionbroadcasts/{}/ignore", enc(&bid)),
                            json!({}),
                            Then::Refresh,
                        );
                    }
                }
                "GroupOffer" if pending => {
                    let private =
                        s(refs, "visibility") == "private" || s(item, "visibility") == "private";
                    if !private && primary(ui, "Apply to join", !busy && !group.is_empty()) {
                        self.post(
                            cx,
                            format!("/groups/{}/applications", enc(&group)),
                            json!({ "message": "Applied from Notifications" }),
                            Then::Open(open.clone()),
                        );
                    }
                    if ghost(ui, "Ignore", !busy) {
                        self.post(
                            cx,
                            format!("/inbox/{}/dismiss", enc(&id)),
                            json!({}),
                            Then::Refresh,
                        );
                    }
                }
                "GroupApplication" if pending => {
                    let me = cx
                        .gates
                        .identity
                        .as_ref()
                        .map(|i| i.pubkey.as_str())
                        .unwrap_or("");
                    if !me.is_empty() && s(item, "source") == me {
                        muted(ui, "Waiting for the creator to accept.");
                    } else {
                        let app = s(refs, "applicationId").to_string();
                        for (label, decision) in [("Accept", "accept"), ("Reject", "reject")] {
                            let enabled = !busy && !app.is_empty();
                            let go = if decision == "accept" {
                                primary(ui, label, enabled)
                            } else {
                                ghost(ui, label, enabled)
                            };
                            if go {
                                self.post(
                                    cx,
                                    format!("/group-applications/{}/decision", enc(&app)),
                                    json!({ "decision": decision }),
                                    Then::Refresh,
                                );
                            }
                        }
                    }
                }
                "DelegationRequest" if pending => {
                    // A linked signer asks this identity to sign (Passport
                    // v2 delegation); nothing is signed without a click.
                    let hash = s(refs, "request").to_string();
                    let enabled = !busy && !hash.is_empty();
                    for (label, action) in [("Sign", "sign"), ("Decline", "decline")] {
                        let go = if action == "sign" {
                            primary(ui, label, enabled)
                        } else {
                            ghost(ui, label, enabled)
                        };
                        if go {
                            self.post(
                                cx,
                                format!("/delegation/requests/{}/{action}", enc(&hash)),
                                json!({}),
                                Then::Refresh,
                            );
                        }
                    }
                }
                "FederationInvite" | "MultisigWalletInvite" if pending => {
                    let invite = s(refs, "inviteId").to_string();
                    let gid = [s(refs, "groupId"), s(refs, "contractId")]
                        .into_iter()
                        .find(|x| !x.is_empty())
                        .unwrap_or("invite")
                        .to_string();
                    let yes = if kind == "MultisigWalletInvite" {
                        "Join wallet"
                    } else {
                        "Accept"
                    };
                    let enabled = !busy && !invite.is_empty();
                    let base = format!("/groups/{}/invites/{}", enc(&gid), enc(&invite));
                    if primary(ui, yes, enabled) {
                        self.post(
                            cx,
                            format!("{base}/accept"),
                            json!({}),
                            Then::Open(format!("/groups/{}", enc(&gid))),
                        );
                    }
                    if ghost(ui, "Decline", enabled) {
                        self.post(cx, format!("{base}/reject"), json!({}), Then::Refresh);
                    }
                }
                _ => {
                    if pending && ghost(ui, "Dismiss", !busy) {
                        self.post(
                            cx,
                            format!("/inbox/{}/dismiss", enc(&id)),
                            json!({}),
                            Then::Refresh,
                        );
                    }
                }
            }
            if ghost(ui, "Open", true) {
                cx.actions.push(Action::Navigate(open.clone()));
            }
        });
    }
}

impl Screen for NotificationsPage {
    fn id(&self) -> &str {
        ROUTE
    }
    fn title(&self) -> &str {
        "Notifications"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, g: &Gates) -> bool {
        !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.inbox.tick(ui.ctx(), cx.remote, cx.now);
        for (then, r) in self.writes.drain() {
            match r {
                Ok(_) => {
                    self.error = None;
                    if let Then::Open(to) = then {
                        cx.actions.push(Action::Navigate(to));
                    }
                }
                Err(e) => {
                    let msg = err_text(&e);
                    // Already a member, or a group that takes no requests: just open it.
                    let lower = msg.to_lowercase();
                    match then {
                        Then::Open(to)
                            if lower.contains("already a member")
                                || lower.contains("only public groups")
                                || e.status == 403 =>
                        {
                            cx.actions.push(Action::Navigate(to));
                        }
                        _ => self.error = Some(msg),
                    }
                }
            }
            self.inbox.refresh();
        }
        let all: Vec<Value> = self
            .inbox
            .value()
            .map(|v| arr(gc_screen::data(v)).to_vec())
            .unwrap_or_default();
        let n = self.inbox.value().map(pending_count).unwrap_or(0);
        ui.horizontal(|ui| {
            ui.heading("Notifications");
            if n > 0 {
                pill(ui, &format!("{n} pending"), theme::ACCENT);
            }
        });
        tab_bar(
            ui,
            &mut self.filter,
            &[
                (Filter::Pending, "Pending"),
                (Filter::All, "All"),
                (Filter::Resolved, "Resolved"),
            ],
        );
        if let Some(e) = &self.error {
            common::error(ui, e);
        }
        if let Some(e) = self.inbox.error() {
            common::error(ui, &err_text(e));
        }
        let rows: Vec<&Value> = all
            .iter()
            .filter(|i| {
                let pending = s(i, "status") == "pending";
                match self.filter {
                    Filter::Pending => pending,
                    Filter::Resolved => !pending,
                    Filter::All => true,
                }
            })
            .collect();
        if rows.is_empty() {
            if self.inbox.loading() {
                muted(ui, "Loading…");
            } else {
                muted(ui, "Nothing here.");
            }
            return;
        }
        let busy = self.writes.busy();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for item in rows {
                ui.group(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        pill(ui, kind_label(s(item, "kind")), theme::NEUTRAL);
                        let title = if s(item, "title").is_empty() {
                            "(untitled)"
                        } else {
                            s(item, "title")
                        };
                        ui.label(RichText::new(title).strong().color(theme::INK_STRONG));
                        if s(item, "status") != "pending" && !s(item, "status").is_empty() {
                            muted(ui, s(item, "status"));
                        }
                    });
                    let body = s(item, "body");
                    if !body.is_empty() {
                        ui.label(body);
                    }
                    muted(
                        ui,
                        &format!(
                            "{} · {}",
                            who(item),
                            s(item, "ts").chars().take(16).collect::<String>()
                        ),
                    );
                    self.actions(ui, cx, item, busy);
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_and_counts() {
        assert_eq!(
            target(&json!({"kind":"MissionClaim","refs":{"missionId":"m 1"}})),
            "/missions/m%201"
        );
        assert_eq!(
            target(&json!({"kind":"WalletPayout","refs":{"missionId":"m"}})),
            "wallet"
        );
        assert_eq!(
            target(&json!({"kind":"GroupOffer","refs":{"groupId":"g"}})),
            "/groups/g"
        );
        assert_eq!(
            target(&json!({"kind":"FederationInvite","refs":{}})),
            "groups"
        );
        assert_eq!(target(&json!({})), "missions");
        assert_eq!(pending_count(&json!({"pending": 4, "data": []})), 4);
        assert_eq!(
            pending_count(&json!({"data": [{"actionable": true}, {"actionable": false}]})),
            1
        );
        assert!(NotificationPages.open("/notifications").is_some());
        assert!(NotificationPages.open("/notificationsx").is_none());
    }
}
