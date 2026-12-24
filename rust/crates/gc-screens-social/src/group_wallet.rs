//! The group's named-federation vault (JS `GroupBitcoinPanel.js` on
//! `feature/passport`): receive address, optional balance and UTXOs,
//! earlier vaults, and k-of-n withdrawals (request, sign, status).
//!
//! Requests (LiveRelay.js `P/groups/:id/withdrawals`, GroupWallets.js):
//! - `GET P/groups/:id/withdrawals` once the wallet has a `federationId`,
//!   then with the group page's 15 s poll and after every write;
//! - `POST P/groups/:id/withdrawals` `{ federationId?, destinationAddress,
//!   amountSats, feeSats }` from the Withdraw form (any signer of the vault);
//! - `POST P/groups/:id/withdrawals/:requestId/signatures` `{}` from Sign.
//!
//! Both posts answer `{ type: 'GroupWithdrawal', data: <withdrawal view> }`.
//! Balance and UTXO history show only when the wallet says
//! `bitcoinEnable: true` (settings.bitcoin.enable).

use crate::util::{self, arr, enc, err_text, list, num, opt, p, s, Busy, Flash};
use egui::{Grid, RichText, Ui};
use gc_screen::{Cx, Poller};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, pill, primary_button, secondary_button};
use serde_json::{json, Value};
use std::time::Duration;

/// Rows shown in the withdrawal and UTXO tables (JS `slice(0, 40)`).
const MAX_ROWS: usize = 40;

/// The withdrawal form while open.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WithdrawForm {
    /// `None` = the current vault; `Some` = an earlier one.
    pub federation_id: Option<String>,
    pub destination: String,
    pub amount: String,
    pub fee: String,
}

impl WithdrawForm {
    fn new(federation_id: Option<String>) -> Self {
        WithdrawForm {
            federation_id,
            destination: String::new(),
            amount: String::new(),
            fee: "1000".into(),
        }
    }

    /// JS: Request is enabled with an address and an amount above zero.
    pub fn ready(&self) -> bool {
        !self.destination.is_empty() && parse_sats(&self.amount).is_some_and(|n| n > 0)
    }

    /// The `POST …/withdrawals` body (JS `requestWithdrawal`; an empty
    /// `federationId` is left out, as `undefined` is in JSON).
    pub fn body(&self) -> Value {
        let mut b = json!({
            "destinationAddress": self.destination.trim(),
            "amountSats": parse_sats(&self.amount).unwrap_or(0),
            "feeSats": parse_sats(&self.fee).unwrap_or(0),
        });
        if let Some(f) = self.federation_id.as_deref().filter(|f| !f.is_empty()) {
            b["federationId"] = Value::String(f.to_string());
        }
        b
    }
}

fn parse_sats(t: &str) -> Option<u64> {
    let t = t.trim();
    t.parse::<u64>().ok().or_else(|| {
        t.parse::<f64>()
            .ok()
            .filter(|f| *f >= 0.0)
            .map(|f| f as u64)
    })
}

/// JS `shortTx`: 8 chars, an ellipsis, the last 6.
pub(crate) fn short_tx(t: &str) -> String {
    let c: Vec<char> = t.chars().collect();
    if c.len() <= 16 {
        return if t.is_empty() { "—".into() } else { t.into() };
    }
    let head: String = c[..8].iter().collect();
    let tail: String = c[c.len() - 6..].iter().collect();
    format!("{head}…{tail}")
}

/// JS `STATUS_LABEL`.
pub(crate) fn status_label(status: &str) -> &str {
    match status {
        "pending" => "waiting for signatures",
        "signed" => "signed — not broadcast",
        "broadcast" => "broadcast",
        "failed" => "broadcast failed",
        other => other,
    }
}

/// JS `SATS`: `—` when the field is missing or not a number.
fn sats_or_dash(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::Number(_)) => util::sats(num(v, key)),
        _ => "—".into(),
    }
}

/// JS `viewerSigns`: whether the viewer signs that vault (current or earlier).
pub(crate) fn viewer_signs(w: &Value, federation_id: &str) -> bool {
    let Some(vk) = opt(w, "viewerKey") else {
        return false;
    };
    if opt(w, "federationId") == Some(federation_id) {
        return w.get("viewerIsSigner").and_then(Value::as_bool) == Some(true);
    }
    arr(w, "previous")
        .iter()
        .find(|p| s(p, "federationId") == federation_id)
        .is_some_and(|p| {
            arr(p, "keys").iter().filter_map(Value::as_str).any(|k| {
                let n = k.chars().count();
                let tail: String = k.chars().skip(n.saturating_sub(64)).collect();
                tail == vk
            })
        })
}

/// Whether the viewer may sign this withdrawal now (JS `canSign`).
pub(crate) fn can_sign(wallet: &Value, wd: &Value) -> bool {
    let Some(vk) = opt(wallet, "viewerKey") else {
        return false;
    };
    s(wd, "status") == "pending"
        && viewer_signs(wallet, s(wd, "federationId"))
        && !arr(wd, "signers").iter().any(|k| k.as_str() == Some(vk))
}

/// Earlier vaults to list: all of them, except empty ones once balances
/// are known (JS `previous` filter).
fn previous_vaults(w: &Value, bitcoin_on: bool) -> Vec<Value> {
    arr(w, "previous")
        .iter()
        .filter(|p| {
            !bitcoin_on
                || match p.get("balanceSats") {
                    None | Some(Value::Null) => true,
                    Some(_) => num(p, "balanceSats") > 0,
                }
        })
        .cloned()
        .collect()
}

pub(crate) enum WalletOp {
    Request,
    Sign,
}

#[derive(Default)]
pub struct GroupWallet {
    /// `GET …/withdrawals`, started once the wallet has a federation id.
    withdrawals: Option<Poller>,
    pub(crate) form: Option<WithdrawForm>,
    busy: Busy<WalletOp>,
    pub(crate) flash: Flash,
}

impl GroupWallet {
    pub fn refresh(&mut self) {
        if let Some(p) = &mut self.withdrawals {
            p.refresh();
        }
    }

    fn post(&mut self, cx: &mut Cx<'_>, op: WalletOp, path: &str, body: Value) {
        if self.busy.is_busy() {
            return;
        }
        let pending = cx.remote.post(&p(path), &body);
        self.flash.clear();
        self.busy.start(op, pending);
    }

    /// Tick the withdrawal list and collect a finished write. Returns true
    /// when the wallet itself should be re-read (JS `onRefresh` after a post).
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        cx: &mut Cx<'_>,
        group_id: &str,
        wallet: Option<&Value>,
        every: Duration,
    ) -> bool {
        if self.withdrawals.is_none()
            && !group_id.is_empty()
            && wallet.and_then(|w| opt(w, "federationId")).is_some()
        {
            self.withdrawals = Some(Poller::new(
                p(&format!("/groups/{}/withdrawals", enc(group_id))),
                every,
            ));
        }
        if let Some(poller) = &mut self.withdrawals {
            poller.tick(ctx, cx.remote, cx.now);
        }
        let Some((op, res)) = self.busy.poll() else {
            return false;
        };
        match res {
            Err(e) => {
                self.flash.err(err_text(&e));
                false
            }
            Ok(v) => {
                let d = gc_screen::data(&v);
                let msg = if s(d, "status") == "broadcast" {
                    format!("Broadcast {}.", short_tx(s(d, "broadcastTxid")))
                } else {
                    match op {
                        WalletOp::Request => {
                            "Withdrawal requested — signed by you; waiting for the other signers."
                                .to_string()
                        }
                        WalletOp::Sign => "Signed.".to_string(),
                    }
                };
                self.form = None;
                self.flash.ok(msg);
                self.refresh();
                true
            }
        }
    }

    /// Draw the panel. `refresh` is set when the user asked for a re-read.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        w: &Value,
        group_id: &str,
        refresh: &mut bool,
    ) {
        panel(ui, "Wallet", |ui| {
            if let Some(e) = opt(w, "error") {
                ui.label(RichText::new(e).color(theme::hostile()));
                return;
            }
            let bitcoin_on = w.get("bitcoinEnable").and_then(Value::as_bool) == Some(true);
            let busy = self.busy.is_busy();
            let threshold = w
                .get("threshold")
                .filter(|t| !t.is_null())
                .map(|_| num(w, "threshold"));
            let keys = w.get("keys").and_then(Value::as_array).map(Vec::len);

            ui.horizontal_wrapped(|ui| {
                util::muted(ui, "mode");
                ui.label(RichText::new(opt(w, "mode").unwrap_or("—")).strong());
                if let (Some(t), Some(n)) = (threshold, keys) {
                    util::muted(ui, "signers");
                    pill(ui, &format!("{t}-of-{n}"), theme::accent_ink());
                }
                if let Some(f) = opt(w, "federationId") {
                    util::muted(ui, "federation");
                    ui.monospace(short_tx(f)).on_hover_text(f);
                }
                if bitcoin_on {
                    if let Some(src) = opt(w, "balanceSource") {
                        util::muted(ui, "scan");
                        ui.label(RichText::new(src).strong());
                    }
                }
            });
            if bitcoin_on {
                ui.label(
                    RichText::new(sats_or_dash(w, "balanceSats"))
                        .strong()
                        .size(18.0),
                );
                if let Some(e) = opt(w, "balanceError") {
                    ui.label(RichText::new(e).small().color(theme::hostile()));
                }
            }

            match opt(w, "address") {
                Some(a) => {
                    ui.monospace(a);
                    ui.horizontal(|ui| {
                        if secondary_button(ui, "Copy address").clicked() {
                            ui.ctx().copy_text(a.to_string());
                            self.flash.ok("Address copied.");
                        }
                        let signer = w.get("viewerIsSigner").and_then(Value::as_bool) == Some(true);
                        if signer && self.form.is_none() {
                            let k = threshold
                                .map(|t| t.to_string())
                                .unwrap_or_else(|| "k".into());
                            ui.add_enabled_ui(!busy, |ui| {
                                if primary_button(ui, "Withdraw…")
                                    .on_hover_text(format!(
                                        "Request a payment from the vault; {k} signers must sign"
                                    ))
                                    .clicked()
                                {
                                    self.form = Some(WithdrawForm::new(None));
                                    self.flash.clear();
                                }
                            });
                        }
                        ui.add_enabled_ui(!busy, |ui| {
                            if ghost_button(ui, "Refresh").clicked() {
                                self.refresh();
                                *refresh = true;
                            }
                        });
                    });
                }
                None => util::muted(
                    ui,
                    opt(w, "note").unwrap_or(
                        "No vault address yet — the group needs signer keys. This vault is the \
                         group's own k-of-n federation, not a Hub wallet.",
                    ),
                ),
            }

            self.form_ui(ui, cx, group_id);
            self.flash.show(ui);

            if bitcoin_on && opt(w, "address").is_some() {
                let history = match arr(w, "history") {
                    [] => arr(w, "utxos"),
                    h => h,
                };
                if history.is_empty() {
                    util::muted(
                        ui,
                        "No UTXOs yet — send to the vault address above. Coins stay in the \
                         group's federation vault, not in a Hub wallet.",
                    );
                } else {
                    Grid::new("gbp-utxos")
                        .striped(true)
                        .num_columns(3)
                        .show(ui, |ui| {
                            for h in ["UTXO / receive", "Amount", "Height"] {
                                ui.label(RichText::new(h).color(theme::muted()));
                            }
                            ui.end_row();
                            for row in history.iter().take(MAX_ROWS) {
                                let tx = s(row, "txid");
                                let vout = row
                                    .get("vout")
                                    .filter(|v| !v.is_null())
                                    .map(|_| format!(":{}", num(row, "vout")))
                                    .unwrap_or_default();
                                ui.monospace(format!("{}{vout}", short_tx(tx)))
                                    .on_hover_text(tx);
                                ui.label(sats_or_dash(row, "amountSats"));
                                ui.label(match row.get("height") {
                                    Some(Value::Number(n)) => n.to_string(),
                                    _ => "—".into(),
                                });
                                ui.end_row();
                            }
                        });
                }
            } else if !bitcoin_on {
                util::muted(
                    ui,
                    "Enable settings.bitcoin.enable to show on-chain balance and receive history.",
                );
            }

            self.withdrawals_ui(ui, cx, w, group_id);

            let previous = previous_vaults(w, bitcoin_on);
            if !previous.is_empty() {
                ui.add_space(4.0);
                util::muted(ui, "Earlier vaults (before a signer change)");
                for pv in &previous {
                    let fid = s(pv, "federationId").to_string();
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(s(pv, "address"));
                        ui.label(format!(
                            "{}-of-{}",
                            num(pv, "threshold"),
                            arr(pv, "keys").len()
                        ));
                        if bitcoin_on && pv.get("balanceSats").is_some_and(|b| !b.is_null()) {
                            ui.label(RichText::new(util::sats(num(pv, "balanceSats"))).strong());
                        }
                        if viewer_signs(w, &fid) && self.form.is_none() {
                            ui.add_enabled_ui(!busy, |ui| {
                                if ui
                                    .push_id(("prev-withdraw", &fid), |ui| {
                                        secondary_button(ui, "Withdraw…")
                                    })
                                    .inner
                                    .clicked()
                                {
                                    self.form = Some(WithdrawForm::new(Some(fid.clone())));
                                    self.flash.clear();
                                }
                            });
                        }
                    });
                }
            }
        });
    }

    fn form_ui(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, group_id: &str) {
        let busy = self.busy.is_busy();
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let mut request = false;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                util::muted(ui, "Pay to address");
                ui.add(
                    egui::TextEdit::singleline(&mut f.destination)
                        .hint_text("bcrt1…")
                        .desired_width(320.0),
                );
            });
            ui.vertical(|ui| {
                util::muted(ui, "Amount (sats)");
                ui.add(
                    egui::TextEdit::singleline(&mut f.amount)
                        .hint_text("10000")
                        .desired_width(110.0),
                );
            });
            ui.vertical(|ui| {
                util::muted(ui, "Fee (sats)");
                ui.add(
                    egui::TextEdit::singleline(&mut f.fee)
                        .hint_text("1000")
                        .desired_width(90.0),
                );
            });
            ui.add_enabled_ui(!busy && f.ready(), |ui| {
                if primary_button(ui, if busy { "Working…" } else { "Request" }).clicked() {
                    request = true;
                }
            });
            ui.add_enabled_ui(!busy, |ui| {
                if ghost_button(ui, "Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if cancel {
            self.form = None;
        } else if request {
            let body = f.body();
            self.post(
                cx,
                WalletOp::Request,
                &format!("/groups/{}/withdrawals", enc(group_id)),
                body,
            );
        }
    }

    fn withdrawals_ui(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, w: &Value, group_id: &str) {
        let rows = list(self.withdrawals.as_ref().and_then(Poller::value)).to_vec();
        if rows.is_empty() {
            return;
        }
        let busy = self.busy.is_busy();
        let mut sign: Option<String> = None;
        ui.add_space(4.0);
        util::muted(ui, "Withdrawals");
        Grid::new("gbp-withdrawals")
            .striped(true)
            .num_columns(4)
            .show(ui, |ui| {
                for h in ["Amount", "To", "Signatures", "Status"] {
                    ui.label(RichText::new(h).color(theme::muted()));
                }
                ui.end_row();
                for wd in rows.iter().take(MAX_ROWS) {
                    let id = s(wd, "id").to_string();
                    ui.label(sats_or_dash(wd, "amountSats"));
                    let to = s(wd, "destinationAddress");
                    ui.monospace(short_tx(to)).on_hover_text(to);
                    let threshold = match wd.get("threshold") {
                        Some(Value::Number(n)) => n.to_string(),
                        _ => "?".into(),
                    };
                    ui.label(format!("{} of {threshold}", arr(wd, "signers").len()));
                    ui.vertical(|ui| {
                        ui.label(status_label(s(wd, "status")));
                        let txid = ["broadcastTxid", "finalTxid", "reportedTxid"]
                            .iter()
                            .find_map(|k| opt(wd, k));
                        if let Some(t) = txid {
                            ui.monospace(short_tx(t)).on_hover_text(t);
                        }
                        if let Some(e) = opt(wd, "error") {
                            ui.label(RichText::new(e).small().color(theme::hostile()));
                        }
                        if can_sign(w, wd) {
                            ui.add_enabled_ui(!busy, |ui| {
                                if ui
                                    .push_id(("wd-sign", &id), |ui| primary_button(ui, "Sign"))
                                    .inner
                                    .clicked()
                                {
                                    sign = Some(id.clone());
                                }
                            });
                        }
                    });
                    ui.end_row();
                }
            });
        if let Some(id) = sign {
            self.post(
                cx,
                WalletOp::Sign,
                &format!(
                    "/groups/{}/withdrawals/{}/signatures",
                    enc(group_id),
                    enc(&id)
                ),
                json!({}),
            );
        }
    }
}
