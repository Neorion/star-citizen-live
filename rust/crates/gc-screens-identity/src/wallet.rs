//! Wallet tab (port of `Wallet.js` and `BitcoinWalletPanel.js`): the
//! Hub-backed personal Bitcoin wallet (balance, receive, send, history),
//! this node's mission escrows and the group (alliance) wallets. Each group
//! row holds the group's withdrawal panel
//! ([`gc_screens_social::group_wallet`], `GroupBitcoinPanel.js`), as
//! Electron's `Wallet.js` on `feature/passport` does.
//!
//! Passport v2: while unlocked the sidecar watches the account's own wallet
//! (`m/84'` SegWit and `m/44'` standard), so no xpub is sent. While locked,
//! the wallet xpubs kept from a master-seed vault are sent as the query, as
//! upstream does with its cached vault summary.
//!
//! Sending always goes through a confirm step that repeats the amount and
//! the address; nothing is posted before "Confirm send".

use crate::common::{
    self, arr, enc, err_text, field, ghost, muted, notice, p, primary, s, sats, secondary, Writes,
};
use crate::keyfile::WalletXpubs;
use crate::keys::Keys;
use egui::{RichText, Ui};
use gc_screen::{Cx, Gates, Pending, Poller, Screen, ScreenClass};
use gc_screens_social::group_detail::GROUP_EVERY;
use gc_screens_social::group_wallet::GroupWallet;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel, pill};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub enum SendStep {
    Closed,
    Form,
    /// Amount and address checked; waiting for "Confirm send".
    Confirm {
        to: String,
        amount_sats: i64,
        memo: String,
    },
    Sending,
}

pub struct WalletTab {
    keys: Arc<Keys>,
    /// Query naming the watched wallet: `Some("")` while unlocked (the
    /// sidecar's own keys), `xpub=…` from stored vault xpubs while locked,
    /// `None` when there is nothing to watch.
    query: Option<String>,
    status: Poller,
    summary: Poller,
    receive: Poller,
    txs: Poller,
    escrow: Poller,
    groups: Poller,
    group_wallets: BTreeMap<String, Result<Value, String>>,
    group_reqs: Vec<(String, Pending)>,
    /// One group withdrawal panel per group row (Electron `Wallet.js` draws
    /// `GroupBitcoinPanel` there, the same panel as the group page).
    group_panels: BTreeMap<String, GroupWallet>,
    receive_index: u32,
    pub send: SendStep,
    to: String,
    amount: String,
    memo: String,
    writes: Writes<()>,
    error: Option<String>,
    note: Option<String>,
}

/// Balance in sats from a wallet summary (`pickBalanceSats`).
pub fn balance_sats(summary: &Value) -> Option<i64> {
    let raw = if summary.get("wallet").is_some() {
        &summary["wallet"]
    } else if summary.get("data").is_some() {
        &summary["data"]
    } else {
        summary
    };
    let num = |v: &Value| {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|x| x.parse().ok()))
    };
    if let Some(n) = num(&raw["balanceSats"]).or_else(|| num(&raw["confirmedSats"])) {
        return Some(n as i64);
    }
    if let Some(b) = num(&raw["balance"]) {
        return Some((b * 1e8).round() as i64);
    }
    num(&raw["summary"]["trusted"]).map(|b| (b * 1e8).round() as i64)
}

/// A transaction's amount in sats. The Hub's `ourAmount` is in BTC, as in
/// `BitcoinWalletPanel.js`; `amountSats` is already sats.
pub fn tx_sats(t: &Value) -> Option<i64> {
    match t["ourAmount"].as_f64() {
        Some(btc) => Some((btc * 1e8).round() as i64),
        None => t["amountSats"].as_i64(),
    }
}

/// Transactions from a `transactions` answer (`pickTxList`).
pub fn tx_list(payload: &Value) -> Vec<Value> {
    for c in [&payload["transactions"], &payload["data"], payload] {
        if let Some(a) = c.as_array() {
            return a.clone();
        }
        if let Some(a) = c["transactions"].as_array() {
            return a.clone();
        }
    }
    Vec::new()
}

/// A plain message for a failed wallet request, plus the raw reason as a
/// detail when it adds anything. The sidecar answers `fetch failed`, a
/// connection error or a 502/503/504 when the Bitcoin service (Hub) is
/// down or unreachable.
pub(crate) fn wallet_error_message(e: &gc_model::ApiError) -> (String, Option<String>) {
    let raw = err_text(e);
    let lower = raw.to_ascii_lowercase();
    let unreachable = matches!(e.status, 0 | 502..=504)
        || [
            "fetch failed",
            "econnrefused",
            "enotfound",
            "etimedout",
            "timeout",
            "timed out",
            "socket hang up",
            "unreachable",
            "not running",
        ]
        .iter()
        .any(|k| lower.contains(k));
    let msg = if unreachable {
        "The Bitcoin wallet service (Hub) is offline or unreachable, so the balance \
         and history can't load right now. Your funds are not affected."
            .to_string()
    } else if matches!(e.status, 401 | 403) {
        "The wallet service refused the request. Unlock your identity, then retry.".to_string()
    } else {
        "The wallet could not load right now.".to_string()
    };
    let detail = (!raw.is_empty() && raw != msg).then_some(raw);
    (msg, detail)
}

/// Which wallet to watch (see [`WalletTab`]'s `query`).
pub(crate) fn wallet_query(signed_in: bool, stored: Option<&WalletXpubs>) -> Option<String> {
    if signed_in {
        return Some(String::new());
    }
    let w = stored?;
    let x = w.segwit.as_deref()?;
    let mut q = format!("xpub={}", enc(x));
    if let Some(st) = w.standard.as_deref() {
        q.push_str(&format!("&standardXpub={}", enc(st)));
    }
    Some(q)
}

impl WalletTab {
    pub fn new(keys: Arc<Keys>) -> Self {
        WalletTab {
            keys,
            query: None,
            status: Poller::new(p("/bitcoin/status"), EVERY),
            summary: Poller::new(p("/bitcoin/wallet"), EVERY),
            receive: Poller::new(p("/bitcoin/receive"), EVERY),
            txs: Poller::new(p("/bitcoin/transactions"), EVERY),
            escrow: Poller::new(p("/wallet"), EVERY),
            groups: Poller::new(p("/groups"), EVERY),
            group_wallets: BTreeMap::new(),
            group_reqs: Vec::new(),
            group_panels: BTreeMap::new(),
            receive_index: 0,
            send: SendStep::Closed,
            to: String::new(),
            amount: "10000".into(),
            memo: String::new(),
            writes: Writes::default(),
            error: None,
            note: None,
        }
    }

    fn set_paths(&mut self) {
        if let Some(q) = &self.query {
            let amp = if q.is_empty() {
                String::new()
            } else {
                format!("{q}&")
            };
            let only = if q.is_empty() {
                String::new()
            } else {
                format!("?{q}")
            };
            self.summary.set_path(p(&format!("/bitcoin/wallet{only}")));
            self.receive.set_path(p(&format!(
                "/bitcoin/receive?{amp}index={}",
                self.receive_index
            )));
            self.txs
                .set_path(p(&format!("/bitcoin/transactions?{amp}limit=25")));
        }
    }

    /// The xpub to name in a send: the one the wallet answer watches, else
    /// the stored SegWit xpub.
    fn send_xpub(&self) -> Option<String> {
        self.summary
            .value()
            .and_then(|v| v["watchXpub"].as_str())
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.keys
                    .summary()
                    .and_then(|s| s.wallet)
                    .and_then(|w| w.segwit)
            })
    }

    fn refresh_all(&mut self) {
        for poll in [
            &mut self.status,
            &mut self.summary,
            &mut self.receive,
            &mut self.txs,
            &mut self.escrow,
            &mut self.groups,
        ] {
            poll.refresh();
        }
    }

    fn show_bitcoin(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.query.is_none() {
            panel(ui, "Bitcoin wallet", |ui| {
                muted(
                    ui,
                    "Unlock your identity to load the personal wallet (balance, receive, history).",
                );
            });
            return;
        }
        let xpub = self.send_xpub();
        let st = self
            .status
            .value()
            .map(gc_screen::data)
            .cloned()
            .unwrap_or(Value::Null);
        let online = st["available"] == true || s(&st, "status") == "ONLINE";
        let network = s(&st, "network").to_string();
        let summary = self
            .summary
            .value()
            .map(gc_screen::data)
            .cloned()
            .unwrap_or(Value::Null);
        let receive = self
            .receive
            .value()
            .map(gc_screen::data)
            .cloned()
            .unwrap_or(Value::Null);
        let txs = self
            .txs
            .value()
            .map(|v| tx_list(gc_screen::data(v)))
            .unwrap_or_default();
        panel(ui, "Bitcoin wallet", |ui| {
            ui.horizontal(|ui| {
                pill(
                    ui,
                    if online { "Hub online" } else { "Hub offline" },
                    if online {
                        theme::success()
                    } else {
                        theme::warning()
                    },
                );
                if !network.is_empty() {
                    muted(ui, &format!("network {network}"));
                }
                if ghost(ui, "Refresh", true) {
                    self.refresh_all();
                }
            });
            // One plain message for the wallet service being unreachable,
            // whichever request failed, with a retry; the raw reason only
            // as a muted detail.
            let failed: Vec<&gc_model::ApiError> = [self.status.error(), self.summary.error()]
                .into_iter()
                .flatten()
                .collect();
            if let Some(e) = failed.first() {
                let (msg, detail) = wallet_error_message(e);
                ui.add_space(4.0);
                common::warning(ui, &msg);
                ui.horizontal(|ui| {
                    if secondary(ui, "Retry", true) {
                        self.refresh_all();
                    }
                    if let Some(d) = detail {
                        muted(ui, &format!("Details: {d}"));
                    }
                });
                ui.add_space(4.0);
            }
            ui.label(
                RichText::new(
                    balance_sats(&summary)
                        .map(sats)
                        .unwrap_or_else(|| "—".into()),
                )
                .size(22.0)
                .color(theme::ink_strong()),
            );
            ui.add_space(6.0);
            ui.label(RichText::new("Receive").strong());
            let addr = s(&receive, "address").to_string();
            ui.horizontal(|ui| {
                common::mono(ui, if addr.is_empty() { "—" } else { &addr });
                if ghost(ui, "Copy address", !addr.is_empty()) {
                    ui.ctx().copy_text(addr.clone());
                }
                if ghost(ui, "Next address", true) {
                    self.receive_index += 1;
                    self.set_paths();
                }
            });
            ui.add_space(6.0);
            self.show_send(ui, cx, xpub.as_deref());
            ui.add_space(6.0);
            ui.label(RichText::new("History").strong());
            if txs.is_empty() {
                muted(ui, "No transactions yet.");
            }
            for t in txs.iter().take(25) {
                ui.horizontal(|ui| {
                    common::mono(ui, &common::short_key(s(t, "txid")));
                    if let Some(a) = tx_sats(t) {
                        ui.label(sats(a));
                    }
                    if let Some(c) = t["confirmations"].as_u64() {
                        muted(ui, &format!("{c} conf"));
                    }
                });
            }
        });
    }

    fn show_send(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, xpub: Option<&str>) {
        match self.send.clone() {
            SendStep::Closed => {
                if secondary(ui, "Send", true) {
                    self.send = SendStep::Form;
                    self.error = None;
                    self.note = None;
                }
            }
            SendStep::Form => {
                ui.label(RichText::new("Send bitcoin").strong());
                field(ui, "Send to address", &mut self.to, false);
                field(ui, "Amount (sats)", &mut self.amount, false);
                field(ui, "Memo (optional)", &mut self.memo, false);
                let amount = self
                    .amount
                    .trim()
                    .replace([',', '_'], "")
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0);
                let to = self.to.trim().to_string();
                ui.horizontal(|ui| {
                    if primary(ui, "Review send", amount.is_some() && !to.is_empty()) {
                        if let Some(n) = amount {
                            self.send = SendStep::Confirm {
                                to,
                                amount_sats: n,
                                memo: self.memo.trim().to_string(),
                            };
                        }
                    }
                    if ghost(ui, "Cancel", true) {
                        self.send = SendStep::Closed;
                    }
                });
            }
            SendStep::Confirm {
                to,
                amount_sats,
                memo,
            } => {
                gc_ui_kit::widgets::panel_frame().inner_margin(10.0).show(ui, |ui| {
                    ui.label(RichText::new("Confirm this payment").strong().color(theme::warning()));
                    ui.label(RichText::new(sats(amount_sats)).size(18.0).color(theme::ink_strong()));
                    muted(ui, "to");
                    common::mono(ui, &to);
                    if !memo.is_empty() {
                        muted(ui, &format!("memo: {memo}"));
                    }
                    muted(ui, "Bitcoin payments cannot be undone. Check the address before you confirm.");
                    ui.horizontal(|ui| {
                        if primary(ui, "Confirm send", !self.writes.busy()) {
                            let body = json!({ "to": to, "amountSats": amount_sats, "memo": memo, "xpub": xpub });
                            let pd = cx.remote.post(&p("/bitcoin/send"), &body);
                            self.writes.push(pd, ());
                            self.send = SendStep::Sending;
                        }
                        if ghost(ui, "Back", true) {
                            self.send = SendStep::Form;
                        }
                    });
                });
            }
            SendStep::Sending => {
                muted(ui, "Sending…");
            }
        }
    }

    fn show_escrow(&mut self, ui: &mut Ui) {
        let w = self.escrow.value().map(gc_screen::data).cloned();
        panel(ui, "Escrow backend", |ui| match &w {
            Some(w) => {
                ui.horizontal(|ui| {
                    muted(ui, &format!("mode {}", s(w, "mode")));
                    muted(
                        ui,
                        &format!(
                            "network {}",
                            if s(w, "network").is_empty() {
                                "—"
                            } else {
                                s(w, "network")
                            }
                        ),
                    );
                    if let Some(f) = w["feeSats"].as_i64() {
                        muted(ui, &format!("fee {}", sats(f)));
                    }
                });
                let esc = arr(&w["escrows"]);
                if esc.is_empty() {
                    muted(
                        ui,
                        "No escrows yet — attach a Bitcoin reward when creating a mission.",
                    );
                }
                for e in esc {
                    ui.horizontal(|ui| {
                        ui.label(s(e, "title"));
                        pill(ui, s(&e["escrow"], "status"), theme::neutral());
                        if let Some(a) = e["escrow"]["amountSats"].as_i64() {
                            ui.label(sats(a));
                        }
                        let addr = s(&e["escrow"], "address");
                        if !addr.is_empty() {
                            common::mono(ui, addr);
                        }
                    });
                }
            }
            None if self.escrow.error().is_some() => muted(ui, "Wallet unavailable."),
            None => muted(ui, "Loading…"),
        });
    }

    /// Ask for one group's vault (`GET …/groups/:id/wallet`).
    fn request_group_wallet(&mut self, cx: &mut Cx<'_>, id: &str) {
        if self.group_reqs.iter().any(|(g, _)| g == id) {
            return;
        }
        let pd = cx.remote.get(&p(&format!("/groups/{}/wallet", enc(id))));
        self.group_reqs.push((id.to_string(), pd));
    }

    fn show_groups(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, bitcoin_on: bool) {
        let groups: Vec<Value> = self
            .groups
            .value()
            .map(|v| {
                arr(gc_screen::data(v))
                    .iter()
                    .filter(|g| g["members"].is_array())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut reread = Vec::new();
        panel(ui, "Group wallets", |ui| {
            muted(
                ui,
                "Each group's k-of-n federation vault; the Hub does not hold these coins.",
            );
            if groups.is_empty() {
                muted(ui, "No groups yet — create or join a group. Its federation vault is the group treasury, not a Hub wallet.");
            }
            for g in &groups {
                let id = s(g, "id");
                let signers = g["validators"]
                    .as_array()
                    .or(g["members"].as_array())
                    .map(Vec::len)
                    .unwrap_or(0);
                let gw = self.group_wallets.get(id);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(s(g, "name")).strong());
                    muted(
                        ui,
                        &format!("{}-of-{signers}", g["threshold"].as_u64().unwrap_or(1)),
                    );
                    if let Some(Ok(gw)) = gw {
                        if !s(gw, "mode").is_empty() {
                            pill(ui, s(gw, "mode"), theme::success());
                        }
                        if bitcoin_on {
                            if let Some(b) = gw["balanceSats"].as_i64() {
                                ui.label(sats(b));
                            }
                        }
                    }
                });
                match gw {
                    Some(Ok(w)) => {
                        let mut refresh = false;
                        self.group_panels.entry(id.to_string()).or_default().show(
                            ui,
                            cx,
                            w,
                            id,
                            &mut refresh,
                        );
                        if refresh {
                            reread.push(id.to_string());
                        }
                    }
                    Some(Err(e)) => common::error(ui, e),
                    None => muted(ui, "deriving…"),
                }
            }
        });
        for id in reread {
            self.request_group_wallet(cx, &id);
        }
    }
}

impl Screen for WalletTab {
    fn id(&self) -> &str {
        "wallet"
    }
    fn title(&self) -> &str {
        "Wallet"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, g: &Gates) -> bool {
        g.feature("wallet") && !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let query = wallet_query(
            cx.gates.signed_in(),
            self.keys.summary().and_then(|s| s.wallet).as_ref(),
        );
        if query != self.query {
            self.query = query;
            self.set_paths();
            self.refresh_all();
        }
        for (_, r) in self.writes.drain() {
            self.send = SendStep::Closed;
            match r {
                Ok(v) => {
                    let d = gc_screen::data(&v);
                    let txid = d["txid"].as_str().or(d["payment"]["txid"].as_str());
                    self.note = Some(match txid {
                        Some(t) => format!("Sent — {t}"),
                        None => "Send submitted.".into(),
                    });
                    self.error = None;
                    self.to.clear();
                    self.amount = "10000".into();
                    self.memo.clear();
                    self.summary.refresh();
                    self.txs.refresh();
                }
                Err(e) => {
                    let (msg, detail) = wallet_error_message(&e);
                    let why = match detail {
                        Some(d) if !msg.contains("unreachable") => d,
                        _ => msg,
                    };
                    self.error = Some(format!("Not sent. {why}"));
                }
            }
        }
        if self.query.is_some() {
            self.status.tick(ui.ctx(), cx.remote, cx.now);
            self.summary.tick(ui.ctx(), cx.remote, cx.now);
            self.receive.tick(ui.ctx(), cx.remote, cx.now);
            self.txs.tick(ui.ctx(), cx.remote, cx.now);
        }
        self.escrow.tick(ui.ctx(), cx.remote, cx.now);
        if self.groups.tick(ui.ctx(), cx.remote, cx.now) {
            if let Some(v) = self.groups.value() {
                let ids: Vec<String> = arr(gc_screen::data(v))
                    .iter()
                    .filter(|g| g["members"].is_array())
                    .map(|g| s(g, "id").to_string())
                    .collect();
                self.group_panels.retain(|id, _| ids.contains(id));
                self.group_wallets.retain(|id, _| ids.contains(id));
                for id in ids {
                    self.request_group_wallet(cx, &id);
                }
            }
        }
        let mut keep = Vec::new();
        for (id, mut pd) in self.group_reqs.drain(..) {
            match pd.take() {
                None => keep.push((id, pd)),
                Some(Ok(v)) => {
                    self.group_wallets
                        .insert(id, Ok(gc_screen::data(&v).clone()));
                }
                Some(Err(e)) => {
                    self.group_wallets
                        .insert(id, Err(wallet_error_message(&e).0));
                }
            }
        }
        self.group_reqs = keep;
        // Each group panel polls its withdrawals and re-reads its vault
        // after a request or a signature (JS `onRefresh`).
        let mut reread = Vec::new();
        for (id, w) in &self.group_wallets {
            let Ok(w) = w else { continue };
            let panel = self.group_panels.entry(id.clone()).or_default();
            if panel.tick(ui.ctx(), cx, id, Some(w), GROUP_EVERY) {
                reread.push(id.clone());
            }
        }
        for id in reread {
            self.request_group_wallet(cx, &id);
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            let bitcoin_off = self
                .escrow
                .value()
                .map(|v| gc_screen::data(v)["bitcoin"]["enable"] == false)
                .unwrap_or(false);
            if !bitcoin_off {
                self.show_bitcoin(ui, cx);
                ui.add_space(8.0);
            }
            self.show_escrow(ui);
            ui.add_space(8.0);
            self.show_groups(ui, cx, !bitcoin_off);
            if let Some(e) = &self.error {
                common::error(ui, e);
            }
            if let Some(n) = &self.note {
                notice(ui, n);
            }
        });
    }
}
