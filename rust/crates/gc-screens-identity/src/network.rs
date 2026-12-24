//! Network ▸ Peers (port of `Peers.js`) with the list of network hubs.
//!
//! The hub list (`GET P/network/observe`) makes the sidecar ask the public
//! hubs over the web, so it is only fetched while this page is on screen.
//!
//! Peer edits follow the relay's actual routes: `POST /peers` adds,
//! `POST /peers/:id {enabled|label|shareLogs}` patches (the relay takes POST
//! there, not PUT), `DELETE /peers/:id` removes; the global switches are
//! `PUT /settings/:name {value}`.

use crate::common::{
    self, arr, enc, err_text, field, ghost, muted, p, primary, put_setting, s, secondary, warn,
    Writes,
};
use crate::messages::plain;
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Gates, Poller, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel, pill};
use serde_json::{json, Value};
use std::time::Duration;

const PEERS_EVERY: Duration = Duration::from_secs(5);
const HUBS_EVERY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq)]
enum W {
    Peers,
    Add,
    Setting,
}

pub struct PeersView {
    peers: Poller,
    settings: Poller,
    hubs: Poller,
    writes: Writes<W>,
    error: Option<String>,
    new_addr: String,
    new_label: String,
    new_share: bool,
    advertise: Option<String>,
    /// Waiting for the second click before sharing logs with every peer.
    confirm_share_all: bool,
}

impl Default for PeersView {
    fn default() -> Self {
        Self::new()
    }
}

impl PeersView {
    pub fn new() -> Self {
        PeersView {
            peers: Poller::new("/peers", PEERS_EVERY),
            settings: Poller::new("/settings", PEERS_EVERY),
            hubs: Poller::new(p("/network/observe"), HUBS_EVERY),
            writes: Writes::default(),
            error: None,
            new_addr: String::new(),
            new_label: String::new(),
            new_share: false,
            advertise: None,
            confirm_share_all: false,
        }
    }

    /// A write is waiting for its answer.
    pub fn is_busy(&self) -> bool {
        self.writes.busy()
    }

    fn patch(&mut self, cx: &mut Cx<'_>, id: &str, body: Value) {
        let pd = cx.remote.post(&format!("/peers/{}", enc(id)), &body);
        self.writes.push(pd, W::Peers);
    }

    fn hub_list(&self, ui: &mut Ui) {
        panel(ui, "Network hubs", |ui| {
            muted(
                ui,
                "Public servers that connect players. While this page is open the app asks each one for its status over the web.",
            );
            if let Some(e) = self.hubs.error() {
                common::error(ui, &format!("Hub status is not available: {}", err_text(e)));
                return;
            }
            let Some(d) = self.hubs.value().map(gc_screen::data) else {
                muted(ui, "Asking the hubs…");
                return;
            };
            let rows = arr(&d["hubs"]);
            if rows.is_empty() {
                muted(ui, "No hub status yet.");
                return;
            }
            // Names and errors come from the hubs: plain text only.
            let text = |v: &Value, k: &str| plain(s(v, k), 120).replace('\n', " ");
            for h in rows {
                ui.horizontal_wrapped(|ui| {
                    let origin = text(h, "origin");
                    let host = origin.split("://").last().unwrap_or("").to_string();
                    ui.label(RichText::new(host).strong());
                    if h["ok"] == true {
                        pill(ui, "reachable", theme::success());
                    } else {
                        pill(ui, "unreachable", theme::hostile());
                        muted(ui, &text(h, "error"));
                    }
                    if let Some(n) = h["p2pConnections"].as_u64() {
                        muted(
                            ui,
                            &match h["p2pMaxPeers"].as_u64() {
                                Some(max) => format!("{n} of {max} peers"),
                                None => format!("{n} peers"),
                            },
                        );
                    }
                    if let Some(n) = h["webrtcRegistered"].as_u64() {
                        muted(ui, &format!("{n} browser peers"));
                    }
                    let alias = text(h, "hubAlias");
                    if !alias.is_empty() {
                        muted(ui, &alias);
                    }
                });
            }
        });
    }

    fn setting(&mut self, cx: &mut Cx<'_>, name: &str, v: Value) {
        let pd = put_setting(cx.remote, name, v);
        self.writes.push(pd, W::Setting);
    }
}

impl Screen for PeersView {
    fn id(&self) -> &str {
        "network/peers"
    }
    fn title(&self) -> &str {
        "Peers"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, g: &Gates) -> bool {
        !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.peers.tick(ui.ctx(), cx.remote, cx.now);
        self.settings.tick(ui.ctx(), cx.remote, cx.now);
        self.hubs.tick(ui.ctx(), cx.remote, cx.now);
        for (tag, r) in self.writes.drain() {
            match r {
                Ok(_) => {
                    self.error = None;
                    if tag == W::Setting {
                        cx.actions.push(Action::SettingsChanged);
                        self.settings.refresh();
                    }
                    if tag == W::Add {
                        self.new_addr.clear();
                        self.new_label.clear();
                        self.new_share = false;
                    }
                    self.peers.refresh();
                }
                Err(e) => self.error = Some(err_text(&e)),
            }
        }
        let rt = self
            .settings
            .value()
            .map(|v| v["runtime"].clone())
            .unwrap_or(Value::Null);
        let peers: Vec<Value> = self
            .peers
            .value()
            .map(|v| arr(gc_screen::data(v)).to_vec())
            .unwrap_or_default();
        let busy = self.writes.busy();
        egui::ScrollArea::vertical().show(ui, |ui| {
            panel(ui, "This node", |ui| {
                ui.horizontal(|ui| {
                    let ready = rt["fabricReady"] == true;
                    pill(ui, if ready { "Fabric ready" } else { "Fabric idle" }, if ready { theme::success() } else { theme::neutral() });
                    muted(ui, &format!("{} connected", rt["fabricConnected"].as_u64().unwrap_or(0)));
                    if let Some(port) = rt["fabricListenPort"].as_u64() {
                        muted(ui, &format!("port {port}"));
                    }
                });
                let sp = s(&rt, "selfPeering").to_string();
                if !sp.is_empty() {
                    ui.horizontal(|ui| {
                        common::mono(ui, &common::short_key(&sp));
                        if ghost(ui, "Copy peering string", true) {
                            ui.ctx().copy_text(sp.clone());
                        }
                    });
                }
                let adv = self.advertise.get_or_insert_with(|| s(&rt, "fabricAdvertiseHost").to_string());
                field(ui, "Public host to advertise (blank = none)", adv, false);
                let adv = adv.trim().to_string();
                ui.horizontal(|ui| {
                    if secondary(ui, "Save host", !busy) {
                        self.setting(cx, "fabricAdvertiseHost", if adv.is_empty() { Value::Null } else { adv.into() });
                    }
                    if ghost(ui, "Announce", !busy) {
                        let pd = cx.remote.post("/peers/announce", &json!({}));
                        self.writes.push(pd, W::Peers);
                    }
                    if ghost(ui, "Restore seed peers", !busy) {
                        let pd = cx.remote.post("/peers/restore-seeds", &json!({}));
                        self.writes.push(pd, W::Peers);
                    }
                });
                let mut bp = rt["broadcastPeering"] == true;
                if ui.add_enabled(!busy, egui::Checkbox::new(&mut bp, "Broadcast a peering offer on the mesh")).changed() {
                    self.setting(cx, "broadcastPeering", Value::Bool(bp));
                }
                let mut share_all = rt["shareLogsGlobal"] == true;
                if ui.add_enabled(!busy, egui::Checkbox::new(&mut share_all, "Share logs with every connected peer")).changed() {
                    if share_all {
                        self.confirm_share_all = true;
                    } else {
                        self.setting(cx, "shareLogsGlobal", Value::Bool(false));
                    }
                }
                if self.confirm_share_all {
                    warn(
                        ui,
                        "Share parsed Game.log activity with every connected Fabric peer? Prefer per-peer \"Share logs\" below.",
                    );
                    ui.horizontal(|ui| {
                        if primary(ui, "Share with all peers", !busy) {
                            self.confirm_share_all = false;
                            self.setting(cx, "shareLogsGlobal", Value::Bool(true));
                        }
                        if ghost(ui, "Cancel", true) {
                            self.confirm_share_all = false;
                        }
                    });
                }
            });
            ui.add_space(8.0);
            panel(ui, "Peers", |ui| {
                if let Some(e) = self.peers.error() {
                    common::error(ui, &format!("Peer management is available on the local relay only: {}", err_text(e)));
                }
                if peers.is_empty() && self.peers.value().is_some() {
                    muted(ui, "No peers yet.");
                }
                for pr in &peers {
                    let id = s(pr, "id").to_string();
                    ui.horizontal_wrapped(|ui| {
                        let name = if s(pr, "label").is_empty() { s(pr, "address") } else { s(pr, "label") };
                        ui.label(RichText::new(name).strong());
                        common::mono(ui, s(pr, "address"));
                        let (state, color) = match s(pr, "status") {
                            "connected" => ("connected", theme::success()),
                            "disabled" => ("disabled", theme::muted()),
                            _ if pr["connected"] == true => ("connected", theme::success()),
                            _ if pr["enabled"] == false => ("disabled", theme::muted()),
                            _ => ("offline", theme::neutral()),
                        };
                        pill(ui, state, color);
                        if pr["primary"] == true {
                            pill(ui, "hub", theme::friendly())
                                .on_hover_text("One of the network's own hubs");
                        }
                        if pr["discovered"] == true {
                            pill(ui, "discovered", theme::muted())
                                .on_hover_text("Found through the network, not added by you");
                        }
                        if !s(pr, "lastError").is_empty() {
                            pill(ui, "error", theme::hostile()).on_hover_text(s(pr, "lastError"));
                        } else if !s(pr, "lastSeen").is_empty() {
                            pill(ui, "seen", theme::success()).on_hover_text(s(pr, "lastSeen"));
                        }
                        let mut en = pr["enabled"] != false;
                        if ui.add_enabled(!busy, egui::Checkbox::new(&mut en, format!("Enabled {name}"))).changed() {
                            self.patch(cx, &id, json!({ "enabled": en }));
                        }
                        let mut sh = pr["shareLogs"] == true;
                        if ui.add_enabled(!busy, egui::Checkbox::new(&mut sh, format!("Share logs {name}"))).changed() {
                            self.patch(cx, &id, json!({ "shareLogs": sh }));
                        }
                        let pk = s(pr, "pubkey");
                        if !pk.is_empty() && ghost(ui, &format!("Profile {name}"), true) {
                            cx.actions
                                .push(Action::Navigate(gc_screens_fleets::profile_route(pk)));
                        }
                        if ghost(ui, &format!("Remove {name}"), !busy) {
                            let pd = cx.remote.delete(&format!("/peers/{}", enc(&id)));
                            self.writes.push(pd, W::Peers);
                        }
                    });
                }
                ui.separator();
                ui.label(RichText::new("Add a peer").strong());
                field(ui, "Peer address (host:port or pubkey@host:port)", &mut self.new_addr, false);
                field(ui, "Label (optional)", &mut self.new_label, false);
                ui.checkbox(&mut self.new_share, "Share my logs with this peer");
                if primary(ui, "Add peer", !self.new_addr.trim().is_empty() && !busy) {
                    let label = self.new_label.trim();
                    let body = json!({
                        "address": self.new_addr.trim(),
                        "label": if label.is_empty() { Value::Null } else { label.into() },
                        "shareLogs": self.new_share,
                    });
                    let pd = cx.remote.post("/peers", &body);
                    self.writes.push(pd, W::Add);
                }
            });
            if let Some(e) = &self.error {
                common::error(ui, e);
            }
            ui.add_space(8.0);
            self.hub_list(ui);
        });
    }
}
