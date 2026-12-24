//! Linked signers (port of `LinkedSigners.js`, Fabric Passport v2): the
//! apps and wallets this player has linked (Passport, GoonCitizen elsewhere,
//! a Hub). Each keeps its own key. Pairing goes through a Hub: one side shows
//! an invitation, the other takes it, and both confirm the same six-digit
//! code before either grants anything.
//!
//! Routes (LiveRelay `// ---- Linked signers`, `services/GoonDelegation.js`):
//! `GET P/delegation` -> `{type:'LinkedSigners', data:{pubkey, signers,
//! identityPeers, mailboxes, pairing, pending}}`, and the writes
//! `invitations {hub}`, `invitations/accept {invitation}`,
//! `pairing/confirm {scopes}`, `pairing/cancel`, `requests/:hash/sign|decline`,
//! `grants/:hash/revoke`, `signers/:pubkey/unlink`. The writes act as the
//! unlocked identity, so gc-server never forwards them from its web port;
//! this screen reaches the sidecar over the app's own `Remote`.
//!
//! The waiting invitation is also shown as a QR code (upstream
//! `functions/protocolQr.js`: level M, a one-module margin, 196 px).
//!
//! Not ported: the per-app account-sync rows (the Account page keeps its
//! sync summary).

use crate::common::{self, arr, enc, err_text, field, ghost, muted, p, primary, s, warn, Writes};
use egui::{RichText, Ui};
use gc_screen::{Cx, Poller};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel, pill};
use serde_json::{json, Value};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(4);

/// What a signer may do: id, label, hint (upstream `SCOPES`).
pub const SCOPES: [(&str, &str, &str); 3] = [
    (
        "identity",
        "Act as this player",
        "Share your account data both ways and treat the two keys as one player.",
    ),
    (
        "passport",
        "Sign in to websites",
        "Answer Passport sign-ins for you; each one still asks here first.",
    ),
    (
        "message",
        "Ask you to sign messages",
        "Send signing requests that show up in your notifications.",
    ),
];

fn scope_label(id: &str) -> &str {
    SCOPES
        .iter()
        .find(|(s, _, _)| *s == id)
        .map(|(_, l, _)| *l)
        .unwrap_or(id)
}

/// `https://relay.example:443/x` -> `relay.example:443`.
pub(crate) fn host_of(origin: &str) -> &str {
    let rest = origin.split_once("://").map(|(_, r)| r).unwrap_or(origin);
    rest.split('/').next().unwrap_or(rest)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Plain,
    Accept,
}

/// The invitation as a QR image, one pixel per module with a one-module
/// white margin (upstream `protocolQrDataUrl`: level M, `margin: 1`).
/// `None` for empty text or text too long for a QR code.
pub fn invitation_qr(text: &str) -> Option<egui::ColorImage> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M).ok()?;
    let n = code.width();
    let side = n + 2;
    let mut pixels = vec![egui::Color32::WHITE; side * side];
    for (i, c) in code.to_colors().into_iter().enumerate() {
        if c == qrcode::Color::Dark {
            pixels[(i / n + 1) * side + i % n + 1] = egui::Color32::BLACK;
        }
    }
    Some(egui::ColorImage::new([side, side], pixels))
}

/// Upstream shows the QR code 196 px wide.
const QR_SIDE: f32 = 196.0;

pub struct LinkedSigners {
    view: Poller,
    hub: String,
    invitation: String,
    /// The QR texture for the invitation it was made from (made once per
    /// invitation, not per frame).
    qr: Option<(String, egui::TextureHandle)>,
    scopes: Vec<&'static str>,
    writes: Writes<Act>,
    error: Option<String>,
}

impl Default for LinkedSigners {
    fn default() -> Self {
        Self::new()
    }
}

impl LinkedSigners {
    pub fn new() -> Self {
        LinkedSigners {
            view: Poller::new(p("/delegation"), EVERY),
            hub: String::new(),
            invitation: String::new(),
            qr: None,
            scopes: vec!["identity"],
            writes: Writes::default(),
            error: None,
        }
    }

    /// Fill in an invitation the player opened as a link; Accept stays theirs.
    pub fn prefill(&mut self, invitation: &str) {
        self.invitation = invitation.to_string();
    }

    /// A write is waiting for its answer.
    pub fn is_busy(&self) -> bool {
        self.writes.busy()
    }

    fn post(&mut self, cx: &mut Cx<'_>, path: String, body: Value, act: Act) {
        self.error = None;
        let pd = cx.remote.post(&p(&format!("/delegation{path}")), &body);
        self.writes.push(pd, act);
    }

    fn collect(&mut self) {
        for (act, r) in self.writes.drain() {
            match r {
                Ok(_) => {
                    if act == Act::Accept {
                        self.invitation.clear();
                    }
                }
                Err(e) => self.error = Some(err_text(&e)),
            }
            self.view.refresh();
        }
    }

    /// Draw the section. Polls only while shown.
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.collect();
        self.view.tick(ui.ctx(), cx.remote, cx.now);
        if let Some(e) = self.view.error() {
            panel(ui, "Linked signers", |ui| {
                warn(ui, &err_text(e));
            });
            return;
        }
        let Some(view) = self.view.value().map(gc_screen::data).cloned() else {
            muted(ui, "Loading…");
            return;
        };
        let hubs: Vec<String> = arr(&view["mailboxes"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if self.hub.is_empty() || !hubs.contains(&self.hub) {
            self.hub = hubs.first().cloned().unwrap_or_default();
        }
        let pairing = &view["pairing"];
        let status = s(pairing, "status");
        let open = matches!(status, "waiting" | "confirm" | "granting");
        if pairing.is_object() {
            self.show_pairing(ui, cx, pairing);
            ui.add_space(8.0);
        }
        if !open {
            self.show_add(ui, cx, &hubs);
            ui.add_space(8.0);
        }
        self.show_requests(ui, cx, arr(&view["pending"]));
        let signers = arr(&view["signers"]);
        if signers.is_empty() {
            muted(ui, "Nothing linked yet.");
        }
        for sg in signers {
            self.show_signer(ui, cx, sg);
            ui.add_space(6.0);
        }
        if let Some(e) = &self.error {
            common::error(ui, e);
        }
    }

    fn show_qr(&mut self, ui: &mut Ui, invitation: &str) {
        if self.qr.as_ref().is_none_or(|(t, _)| t != invitation) {
            self.qr = invitation_qr(invitation).map(|img| {
                let tex =
                    ui.ctx()
                        .load_texture("invitation-qr", img, egui::TextureOptions::NEAREST);
                (invitation.to_string(), tex)
            });
        }
        if let Some((_, tex)) = &self.qr {
            ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(QR_SIDE, QR_SIDE)))
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Image, true, "Invitation QR code")
                });
        }
    }

    fn show_pairing(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, pairing: &Value) {
        let busy = self.writes.busy();
        let peer = match s(pairing, "peerLabel") {
            "" => "the other app",
            l => l,
        };
        let via = host_of(s(pairing, "rendezvous")).to_string();
        let mut cancel = false;
        match s(pairing, "status") {
            "waiting" if s(pairing, "mode") != "invitation" => {
                panel(ui, "Waiting for the other side", |ui| {
                    muted(
                        ui,
                        &format!(
                            "Open Add a signer on the other app (Passport, another GoonCitizen, or Hub) \
                             and scan or paste this invitation. It goes through {via}."
                        ),
                    );
                    let inv = s(pairing, "invitation").to_string();
                    self.show_qr(ui, &inv);
                    common::mono(ui, &inv);
                    ui.horizontal(|ui| {
                        if ghost(ui, "Copy invitation", !inv.is_empty()) {
                            ui.ctx().copy_text(inv.clone());
                        }
                        cancel = ghost(ui, "Cancel", !busy);
                    });
                });
            }
            "waiting" => {
                panel(ui, "Connecting…", |ui| {
                    muted(
                        ui,
                        &format!(
                            "Waiting for the app that showed the invitation to answer through {via}."
                        ),
                    );
                    cancel = ghost(ui, "Cancel", !busy);
                });
            }
            "confirm" => {
                panel(ui, "Do both screens show this code?", |ui| {
                    ui.label(
                        RichText::new(s(pairing, "sas"))
                            .monospace()
                            .size(28.0)
                            .color(theme::ink_strong()),
                    );
                    muted(
                        ui,
                        &format!(
                            "Only continue if {peer} shows the same six digits. A different code \
                             means someone else is in the middle: cancel."
                        ),
                    );
                    muted(ui, &format!("What may {peer} do for you?"));
                    for (id, label, hint) in SCOPES {
                        let mut on = self.scopes.contains(&id);
                        if ui.checkbox(&mut on, label).changed() {
                            self.scopes = SCOPES
                                .iter()
                                .map(|(x, _, _)| *x)
                                .filter(|x| {
                                    if *x == id {
                                        on
                                    } else {
                                        self.scopes.contains(x)
                                    }
                                })
                                .collect();
                        }
                        muted(ui, hint);
                    }
                    ui.horizontal(|ui| {
                        if primary(ui, "The codes match", !busy && !self.scopes.is_empty()) {
                            let scopes = self.scopes.clone();
                            self.post(
                                cx,
                                "/pairing/confirm".into(),
                                json!({ "scopes": scopes }),
                                Act::Plain,
                            );
                        }
                        cancel = ghost(ui, "Cancel", !busy);
                    });
                });
            }
            "granting" => {
                panel(ui, "Linking…", |ui| {
                    ui.label(
                        RichText::new(s(pairing, "sas"))
                            .monospace()
                            .size(28.0)
                            .color(theme::ink_strong()),
                    );
                    muted(ui, &format!("Waiting for {peer} to confirm the code too."));
                    cancel = ghost(ui, "Cancel", !busy);
                });
            }
            "done" => {
                let e = s(pairing, "error");
                common::notice(
                    ui,
                    &if e.is_empty() {
                        "Linked.".to_string()
                    } else {
                        format!("Linked. {e}.")
                    },
                );
            }
            "cancelled" => muted(ui, "Cancelled."),
            "failed" => {
                let e = match s(pairing, "error") {
                    "" => "unknown error",
                    e => e,
                };
                common::error(ui, &format!("Linking failed: {e}."));
            }
            _ => {}
        }
        if cancel {
            self.post(cx, "/pairing/cancel".into(), json!({}), Act::Plain);
        }
    }

    fn show_add(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, hubs: &[String]) {
        let busy = self.writes.busy();
        panel(ui, "Add a signer", |ui| {
            muted(
                ui,
                "Show an invitation here and take it on the other app, or paste an invitation the other app shows.",
            );
            if hubs.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Hub");
                    for h in hubs {
                        if ui.selectable_label(self.hub == *h, host_of(h)).clicked() {
                            self.hub = h.clone();
                        }
                    }
                });
            }
            if primary(ui, "Show an invitation", !busy && !self.hub.is_empty()) {
                let hub = self.hub.clone();
                self.post(cx, "/invitations".into(), json!({ "hub": hub }), Act::Plain);
            }
            field(ui, "Invitation", &mut self.invitation, false);
            let inv = self.invitation.trim().to_string();
            if ghost(ui, "Use invitation", !busy && !inv.is_empty()) {
                self.post(
                    cx,
                    "/invitations/accept".into(),
                    json!({ "invitation": inv }),
                    Act::Accept,
                );
            }
        });
    }

    fn show_requests(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, pending: &[Value]) {
        if pending.is_empty() {
            return;
        }
        let busy = self.writes.busy();
        panel(ui, "Waiting for you", |ui| {
            for r in pending {
                let hash = s(r, "hash").to_string();
                ui.label(RichText::new(s(r, "title")).strong());
                let from = s(&r["from"], "label");
                let summary = s(r, "summary");
                let line = match (from.is_empty(), summary.is_empty()) {
                    (false, false) => format!("{from} · {summary}"),
                    (false, true) => from.to_string(),
                    _ => summary.to_string(),
                };
                if !line.is_empty() {
                    muted(ui, &line);
                }
                ui.horizontal(|ui| {
                    for (label, action) in [("Sign", "sign"), ("Decline", "decline")] {
                        let go = if action == "sign" {
                            primary(ui, label, !busy && !hash.is_empty())
                        } else {
                            ghost(ui, label, !busy && !hash.is_empty())
                        };
                        if go {
                            self.post(
                                cx,
                                format!("/requests/{}/{action}", enc(&hash)),
                                json!({}),
                                Act::Plain,
                            );
                        }
                    }
                });
            }
        });
    }

    fn show_signer(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, sg: &Value) {
        let busy = self.writes.busy();
        let pubkey = s(sg, "pubkey").to_string();
        let given = arr(&sg["given"]);
        let live = given.iter().any(|g| g["revoked"] != true);
        let name = match s(sg, "label") {
            "" => "Linked signer",
            l => l,
        };
        gc_ui_kit::widgets::panel_frame()
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).strong());
                    if sg["sameIdentity"] == true {
                        pill(ui, "Same player", theme::success());
                    }
                    if live && ghost(ui, &format!("Unlink {name}"), !busy) {
                        self.post(
                            cx,
                            format!("/signers/{}/unlink", enc(&pubkey)),
                            json!({}),
                            Act::Plain,
                        );
                    }
                });
                common::mono(ui, &common::short_key(&pubkey));
                if let Some(at) = sg["linkedAt"].as_str().filter(|x| !x.is_empty()) {
                    muted(ui, &format!("Linked {}", at.get(..10).unwrap_or(at)));
                }
                for g in given.iter().chain(arr(&sg["received"])) {
                    let scopes: Vec<&str> = arr(&g["scopes"])
                        .iter()
                        .filter_map(Value::as_str)
                        .map(scope_label)
                        .collect();
                    let what = if scopes.is_empty() {
                        "nothing".to_string()
                    } else {
                        scopes.join(", ")
                    };
                    let given_dir = s(g, "direction") == "given";
                    let text = format!(
                        "{}{what}",
                        if given_dir {
                            "You allow: "
                        } else {
                            "It allows you: "
                        }
                    );
                    let revoked = g["revoked"] == true;
                    ui.horizontal(|ui| {
                        if revoked {
                            ui.label(RichText::new(text).strikethrough().color(theme::muted()));
                        } else {
                            ui.label(text);
                        }
                        if given_dir && !revoked {
                            let hash = s(g, "hash").to_string();
                            if ghost(ui, "Revoke", !busy && !hash.is_empty()) {
                                self.post(
                                    cx,
                                    format!("/grants/{}/revoke", enc(&hash)),
                                    json!({}),
                                    Act::Plain,
                                );
                            }
                        }
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_scope_labels() {
        assert_eq!(host_of("https://relay.example.test"), "relay.example.test");
        assert_eq!(
            host_of("https://hub.example.test:8443/x"),
            "hub.example.test:8443"
        );
        assert_eq!(host_of("hub.example.test"), "hub.example.test");
        assert_eq!(scope_label("passport"), "Sign in to websites");
        assert_eq!(scope_label("other"), "other");
    }
}
