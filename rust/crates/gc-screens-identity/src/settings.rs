//! Settings sections owned by this crate (port of the matching parts of
//! `Settings.js`): Identity & presence, Privacy, Linked devices, Fabric
//! network and Share encoding.
//!
//! Each reads `GET /settings` while shown, writes `PUT /settings/:name
//! {value}`, then pushes `Action::SettingsChanged` so the shell reloads.

use crate::common::{
    self, arr, ghost, muted, primary, put_setting, s, secondary, settings_result, warn, Writes,
};
use crate::identity::sync_facts;
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Gates, Poller, Screen, ScreenClass, ShellEvent};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::pill;
use serde_json::Value;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(30);
const SYNC_EVERY: Duration = Duration::from_secs(15);

/// Which section this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Identity,
    Privacy,
    LinkedDevices,
    FabricNetwork,
    ShareEncoding,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Identity,
        Kind::Privacy,
        Kind::LinkedDevices,
        Kind::FabricNetwork,
        Kind::ShareEncoding,
    ];
    /// Sort order among all settings sections.
    pub fn order(self) -> i32 {
        match self {
            Kind::Identity => 20,
            Kind::Privacy => 30,
            Kind::LinkedDevices => 35,
            Kind::FabricNetwork => 60,
            Kind::ShareEncoding => 65,
        }
    }
    fn id(self) -> &'static str {
        match self {
            Kind::Identity => "settings/identity",
            Kind::Privacy => "settings/privacy",
            Kind::LinkedDevices => "settings/linked-devices",
            Kind::FabricNetwork => "settings/fabric",
            Kind::ShareEncoding => "settings/share-encoding",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Kind::Identity => "Identity & presence",
            Kind::Privacy => "Privacy",
            Kind::LinkedDevices => "Linked devices",
            Kind::FabricNetwork => "Fabric network",
            Kind::ShareEncoding => "Share encoding",
        }
    }
}

/// A switch that asks once more before it turns on.
struct Confirm {
    name: &'static str,
    value: Value,
    question: &'static str,
    yes: &'static str,
}

pub struct SettingsSection {
    kind: Kind,
    settings: Poller,
    sync: Option<Poller>,
    writes: Writes<()>,
    error: Option<String>,
    confirm: Option<Confirm>,
    advertise: Option<String>,
}

impl SettingsSection {
    pub fn new(kind: Kind) -> Self {
        SettingsSection {
            kind,
            settings: Poller::new("/settings", EVERY),
            sync: (kind == Kind::LinkedDevices)
                .then(|| Poller::new(common::p("/identity/cluster/sync"), SYNC_EVERY)),
            writes: Writes::default(),
            error: None,
            confirm: None,
            advertise: None,
        }
    }

    fn put(&mut self, cx: &mut Cx<'_>, name: &str, value: Value) {
        let pd = put_setting(cx.remote, name, value);
        self.writes.push(pd, ());
    }

    /// `settings[key]`, else `runtime[key]` (how Settings.js reads them).
    fn val(&self, key: &str) -> Value {
        let Some(v) = self.settings.value() else {
            return Value::Null;
        };
        match v["settings"].get(key) {
            Some(x) if !x.is_null() => x.clone(),
            _ => v["runtime"].get(key).cloned().unwrap_or(Value::Null),
        }
    }

    /// Settings loaded, writable on this relay and no write in flight.
    pub fn is_editable(&self) -> bool {
        self.editable()
    }

    fn editable(&self) -> bool {
        self.settings.value().is_some_and(|v| v["editable"] == true) && !self.writes.busy()
    }

    /// A checkbox bound to a boolean setting.
    fn toggle(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, name: &'static str, label: &str) {
        let mut on = self.val(name) == true;
        if ui
            .add_enabled(self.editable(), egui::Checkbox::new(&mut on, label))
            .changed()
        {
            self.put(cx, name, Value::Bool(on));
        }
    }

    /// A checkbox that confirms before turning on.
    fn guarded(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        name: &'static str,
        label: &str,
        question: &'static str,
        yes: &'static str,
    ) {
        let mut on = self.val(name) == true;
        if ui
            .add_enabled(self.editable(), egui::Checkbox::new(&mut on, label))
            .changed()
        {
            if on {
                self.confirm = Some(Confirm {
                    name,
                    value: Value::Bool(true),
                    question,
                    yes,
                });
            } else {
                self.put(cx, name, Value::Bool(false));
            }
        }
    }

    fn show_confirm(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(c) = &self.confirm else { return };
        let (q, yes) = (c.question, c.yes);
        warn(ui, q);
        ui.horizontal(|ui| {
            if primary(ui, yes, self.editable()) {
                if let Some(c) = self.confirm.take() {
                    self.put(cx, c.name, c.value);
                }
            }
            if ghost(ui, "Cancel", true) {
                self.confirm = None;
            }
        });
    }

    fn advertise_host(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.advertise.is_none() && self.settings.value().is_some() {
            self.advertise = Some(
                self.val("fabricAdvertiseHost")
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            );
        }
        let mut host = self.advertise.take().unwrap_or_default();
        common::field(
            ui,
            "Advertise host (public hostname, no port)",
            &mut host,
            false,
        );
        if secondary(ui, "Save advertise host", self.editable()) {
            let t = host.trim().to_string();
            self.put(
                cx,
                "fabricAdvertiseHost",
                if t.is_empty() {
                    Value::Null
                } else {
                    Value::String(t)
                },
            );
        }
        self.advertise = Some(host);
    }

    fn show_identity(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        muted(
            ui,
            "Nickname, Star Citizen handle, bio and online status live on your identity (the key chip in the header).",
        );
        match &cx.gates.identity {
            Some(id) => {
                ui.horizontal(|ui| {
                    pill(ui, "unlocked", theme::SUCCESS);
                    if let Some(n) = &id.nickname {
                        ui.label(RichText::new(n).strong());
                    }
                    common::mono(ui, &common::short_key(&id.pubkey));
                });
            }
            None => muted(ui, "No identity is unlocked."),
        }
        ui.horizontal(|ui| {
            if secondary(ui, "Open identity", true) {
                cx.actions.push(Action::Navigate("/account/keys".into()));
            }
            if ghost(ui, "Profile & presence", true) {
                cx.actions.push(Action::Navigate("/account/privacy".into()));
            }
        });
    }

    fn presence(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.toggle(
            ui,
            cx,
            "sharePresence",
            "Share online presence (status / ship) on the mesh",
        );
        let cur = self
            .val("presenceVisibility")
            .as_str()
            .unwrap_or("private")
            .to_string();
        let mut next = cur.clone();
        ui.add_enabled_ui(self.editable(), |ui| {
            egui::ComboBox::from_label("Presence audience")
                .selected_text(&next)
                .show_ui(ui, |ui| {
                    for v in ["private", "peers", "groups", "public"] {
                        ui.selectable_value(&mut next, v.to_string(), v);
                    }
                });
        });
        if next != cur {
            self.put(cx, "presenceVisibility", Value::String(next));
        }
    }

    fn show_privacy(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        muted(
            ui,
            "What can leave this machine. Chat, mission offers and your nickname publish on the mesh while your peer is connected; game logs stay private until you share them.",
        );
        ui.horizontal_wrapped(|ui| {
            let chip = |ui: &mut Ui, on: bool, yes: &str, no: &str| {
                pill(
                    ui,
                    if on { yes } else { no },
                    if on { theme::WARNING } else { theme::SUCCESS },
                );
            };
            chip(
                ui,
                self.val("sharePresence") == true,
                "presence shared",
                "presence private",
            );
            chip(
                ui,
                self.val("shareLogsGlobal") == true,
                "game logs → all peers",
                "game logs private",
            );
            chip(
                ui,
                self.val("broadcastPeering") == true,
                "peering announce on",
                "peering announce off",
            );
            let sealed = self.val("groupChatSeal") == true;
            pill(
                ui,
                if sealed {
                    "group chat sealed"
                } else {
                    "group chat cleartext at relays"
                },
                if sealed {
                    theme::SUCCESS
                } else {
                    theme::WARNING
                },
            );
        });
        self.guarded(
            ui,
            cx,
            "shareLogsGlobal",
            "Share game logs with every connected peer",
            "Share parsed Game.log activity with every connected Fabric peer? Per-peer sharing on Network ▸ Peers is the usual choice.",
            "Share with all peers",
        );
        if ghost(ui, "Open Peers (per-peer log share)", true) {
            cx.actions.push(Action::Navigate("network/peers".into()));
        }
        self.presence(ui, cx);
        self.toggle(
            ui,
            cx,
            "groupChatSeal",
            "Seal outbound group chat (recommended)",
        );
        self.toggle(
            ui,
            cx,
            "requireSealedGroupChat",
            "Require sealed group chat (drop cleartext inbound)",
        );
        muted(ui, "LAN access to the dashboard is under Relay.");
    }

    fn show_devices(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        muted(
            ui,
            "Devices that share this identity. Revoking publishes a signed revoke on Fabric; a lost device stays you until another device revokes it.",
        );
        if let Some(sync) = self.sync.as_ref().and_then(Poller::value) {
            let (head, facts) = sync_facts(gc_screen::data(sync));
            ui.label(RichText::new(head).strong());
            for f in facts {
                muted(ui, &f);
            }
        }
        let devices: Vec<Value> = arr(&self.val("linkedDevices")).to_vec();
        if devices.is_empty() {
            muted(ui, "No linked devices.");
        }
        for d in &devices {
            let id = [s(d, "peerFabricId"), s(d, "pubkey"), s(d, "id")]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or("");
            let label = [s(d, "label"), s(d, "name")]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or("device");
            ui.horizontal(|ui| {
                ui.label(label);
                common::mono(ui, &common::short_key(id));
            });
        }
        ui.horizontal(|ui| {
            if secondary(ui, "Manage linked devices", true) {
                cx.actions.push(Action::Navigate("/account/devices".into()));
            }
            if ghost(ui, "Add a device", true) {
                cx.actions
                    .push(Action::Navigate("/account/security".into()));
            }
        });
    }

    fn show_fabric(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        muted(
            ui,
            "Native Fabric peering (pubkey@host:port). Set a public advertise host so others can dial you; announce open slots only when you opt in.",
        );
        self.advertise_host(ui, cx);
        self.guarded(
            ui,
            cx,
            "broadcastPeering",
            "Announce open peer slots on the Fabric mesh",
            "Publish a peering offer on the mesh? Peers can learn you have open slots and, with an advertise host, a dialable address tied to your key.",
            "Announce slots",
        );
        self.guarded(
            ui,
            cx,
            "shareLogsGlobal",
            "Share logs to global (every connected peer)",
            "Share parsed Game.log activity with every connected Fabric peer? Per-peer sharing on Network ▸ Peers is the usual choice.",
            "Share with all peers",
        );
        ui.horizontal(|ui| {
            if ghost(ui, "Open Peers", true) {
                cx.actions.push(Action::Navigate("network/peers".into()));
            }
            if cx.gates.advanced && ghost(ui, "Open Fabric messages", true) {
                cx.actions.push(Action::Navigate("network/messages".into()));
            }
        });
    }

    fn show_encoding(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        muted(
            ui,
            "Groups ▸ Share copies an opaque Fabric message as \"fabric:\" plus the body. Hex is still recognised on import.",
        );
        let hex = self.val("fabricShareEncoding") == "hex";
        let mut pick = if hex { "hex" } else { "base64" };
        let before = pick;
        ui.add_enabled_ui(self.editable(), |ui| {
            ui.radio_value(&mut pick, "base64", "base64 body (default)");
            ui.radio_value(&mut pick, "hex", "hex body");
        });
        if pick != before {
            self.put(cx, "fabricShareEncoding", Value::String(pick.into()));
        }
    }
}

impl Screen for SettingsSection {
    fn id(&self) -> &str {
        self.kind.id()
    }
    fn title(&self) -> &str {
        self.kind.title()
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }
    fn visible(&self, g: &Gates) -> bool {
        self.kind == Kind::Identity || !g.offline
    }
    fn on_shell(&mut self, ev: &ShellEvent) {
        if matches!(
            ev,
            ShellEvent::SettingsChanged | ShellEvent::IdentityChanged
        ) {
            self.settings.refresh();
            self.advertise = None;
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.kind != Kind::Identity {
            self.settings.tick(cx.remote, cx.now);
        }
        if let Some(p) = self.sync.as_mut() {
            p.tick(cx.remote, cx.now);
        }
        for ((), r) in self.writes.drain() {
            settings_result(&r, cx.actions, &mut self.error);
            self.settings.refresh();
            self.advertise = None;
        }
        ui.heading(self.kind.title());
        if let Some(e) = &self.error {
            common::error(ui, e);
        }
        if self.kind != Kind::Identity {
            if let Some(e) = self.settings.error() {
                common::error(ui, &common::err_text(e));
            } else if self.settings.value().is_some_and(|v| v["editable"] != true) {
                muted(ui, "Settings are read-only on this relay.");
            }
        }
        match self.kind {
            Kind::Identity => self.show_identity(ui, cx),
            Kind::Privacy => self.show_privacy(ui, cx),
            Kind::LinkedDevices => self.show_devices(ui, cx),
            Kind::FabricNetwork => self.show_fabric(ui, cx),
            Kind::ShareEncoding => self.show_encoding(ui, cx),
        }
        self.show_confirm(ui, cx);
    }
}
