//! Identity chip, data-sync pill and the Account pages (port of
//! `Identity.js`, `Account.js` and `DataSyncStatus.js`; the Linked signers
//! section is [`crate::signers`]). Fabric Passport v2 removed `fabric://login`
//! links (`FabricLoginModal.js`) and device cross-signing
//! (`LinkedDevices.js`); websites now reach this identity through linked
//! signers.

use crate::common::{
    self, enc, err_text, field, ghost, muted, notice, p, primary, put_setting, s, secondary, warn,
    Task, Writes,
};
use crate::keyfile::{KeyError, Secret};
use crate::keys::{same_account, Keys, Summary, Unlocked, ACCOUNT_MAX, DEFAULT_NETWORK, NETWORKS};
use crate::presence::PresencePanel;
use crate::signers::LinkedSigners;
use egui::{RichText, Ui};
use gc_screen::{
    Action, Cx, Gates, PageFactory, PickKind, Poller, Screen, ScreenClass, ShellEvent,
};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel, pill, tab_bar};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

const PRESENCE_EVERY: Duration = Duration::from_secs(15);
const SYNC_EVERY: Duration = Duration::from_secs(15);
const SETTINGS_EVERY: Duration = Duration::from_secs(60);
const PICK_EXPORT: u64 = 0x1d_0101;
const PICK_IMPORT: u64 = 0x1d_0102;

fn fabric_ok(g: &Gates) -> bool {
    g.allows(ScreenClass::Fabric)
}

// ---------------------------------------------------------------------------
// Header chip

/// Header chip: nickname or short key, presence, lock state, menu.
pub struct IdentityChip {
    keys: Arc<Keys>,
    presence: Poller,
    open: bool,
    /// The shell reported a lock or unlock since the last frame.
    changed: bool,
}

impl IdentityChip {
    pub fn new(keys: Arc<Keys>) -> Self {
        IdentityChip {
            keys,
            presence: Poller::new(p("/presence"), PRESENCE_EVERY),
            open: false,
            changed: false,
        }
    }
}

impl Screen for IdentityChip {
    fn id(&self) -> &str {
        "identity/chip"
    }
    fn title(&self) -> &str {
        "Identity"
    }
    fn on_shell(&mut self, ev: &ShellEvent) {
        self.changed |= matches!(ev, ShellEvent::IdentityChanged);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if std::mem::take(&mut self.changed) {
            // Always on screen, so an account switch is saved even when the
            // Keys page was left meanwhile.
            let pk = cx.gates.identity.as_ref().map(|i| i.pubkey.as_str());
            if let Err(e) = self.keys.confirm_switch(pk) {
                cx.actions.push(gc_screen::Toast::error(format!(
                    "The account is in use now, but could not be saved for the next start: {e}"
                )));
            }
        }
        let signed = cx.gates.identity.clone();
        if signed.is_some() && fabric_ok(cx.gates) {
            self.presence.tick(ui.ctx(), cx.remote, cx.now);
        }
        let pres = self
            .presence
            .value()
            .map(gc_screen::data)
            .cloned()
            .unwrap_or(Value::Null);
        let (text, color) = match &signed {
            Some(id) => (
                id.nickname
                    .clone()
                    .unwrap_or_else(|| common::short_key(&id.pubkey)),
                if pres["online"] == true {
                    theme::success()
                } else {
                    theme::friendly()
                },
            ),
            None if self.keys.exists() => ("Locked".to_string(), theme::warning()),
            None => ("No identity".to_string(), theme::neutral()),
        };
        let r = pill(ui, &text, color).interact(egui::Sense::click());
        let r = r.on_hover_text("Identity");
        if r.clicked() {
            self.open = !self.open;
        }
        if self.open {
            let area = egui::Area::new(egui::Id::unique("gc-identity-chip-menu"))
                .order(egui::Order::Foreground)
                .fixed_pos(r.rect.left_bottom() + egui::vec2(0.0, 4.0));
            area.show(ui.ctx(), |ui| {
                gc_ui_kit::widgets::panel_frame()
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        ui.set_min_width(220.0);
                        if let Some(id) = &signed {
                            common::mono(ui, &common::short_key(&id.pubkey));
                            let ship = pres["presence"]["ship"]
                                .as_object()
                                .map(|o| o.get("name").or(o.get("slug")));
                            if let Some(Some(Value::String(ship))) = ship {
                                muted(ui, &format!("Ship: {ship}"));
                            }
                            let loc = &pres["presence"]["location"];
                            let loc = loc
                                .as_str()
                                .map(str::to_string)
                                .or_else(|| loc["name"].as_str().map(str::to_string));
                            if let Some(l) = loc {
                                muted(ui, &format!("Location: {l}"));
                            }
                        }
                        for (label, route) in [
                            ("Keys", "/account/keys"),
                            ("Linked signers", "/account/signers"),
                            ("Security", "/account/security"),
                            ("Privacy", "/account/privacy"),
                        ] {
                            if ghost(ui, label, true) {
                                cx.actions.push(Action::Navigate(route.into()));
                                self.open = false;
                            }
                        }
                        if signed.is_some() {
                            if secondary(ui, "Lock", true) {
                                cx.actions.push(Action::Lock);
                                self.open = false;
                            }
                        } else if primary(
                            ui,
                            if self.keys.exists() {
                                "Unlock…"
                            } else {
                                "Set up identity…"
                            },
                            true,
                        ) {
                            self.keys.request_gate();
                            self.open = false;
                        }
                    });
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Data sync pill

/// `P/identity/cluster/sync` summary in the header, with "Sync now".
pub struct SyncPill {
    poll: Poller,
    open: bool,
    writes: Writes<()>,
    error: Option<String>,
}

impl SyncPill {
    pub fn new() -> Self {
        SyncPill {
            poll: Poller::new(p("/identity/cluster/sync"), SYNC_EVERY),
            open: false,
            writes: Writes::default(),
            error: None,
        }
    }
}

impl Default for SyncPill {
    fn default() -> Self {
        Self::new()
    }
}

/// One-line facts from a cluster-sync snapshot.
pub fn sync_facts(snap: &Value) -> (String, Vec<String>) {
    let members = common::arr(&snap["members"]).len().max(1);
    let mesh = &snap["mesh"];
    let connected = snap["fabricConnected"]
        .as_u64()
        .or_else(|| mesh["fabricConnected"].as_u64())
        .or_else(|| snap["local"]["fabricConnected"].as_u64())
        .unwrap_or(0);
    let mut lines = vec![format!(
        "{members} app{} acting as this player",
        if members == 1 { "" } else { "s" }
    )];
    if connected > 0 {
        lines.push(format!(
            "{connected} Fabric peer{} connected",
            if connected == 1 { "" } else { "s" }
        ));
    }
    if let Some(inv) = snap["inventory"]["local"].as_object() {
        let bits: Vec<String> = ["notes", "logs", "missions", "chat", "files"]
            .iter()
            .filter_map(|k| {
                inv.get(*k)
                    .and_then(Value::as_u64)
                    .map(|n| format!("{n} {k}"))
            })
            .collect();
        if !bits.is_empty() {
            lines.push(format!("This app: {}", bits.join(" · ")));
        }
    }
    let label = if members > 1 {
        format!("Sync · {members} apps")
    } else {
        "Sync · this app".to_string()
    };
    (label, lines)
}

impl Screen for SyncPill {
    fn id(&self) -> &str {
        "identity/sync"
    }
    fn title(&self) -> &str {
        "Data sync"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, g: &Gates) -> bool {
        !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.poll.tick(ui.ctx(), cx.remote, cx.now);
        for (_, r) in self.writes.drain() {
            match r {
                Ok(_) => {
                    self.error = None;
                    self.poll.refresh();
                }
                Err(e) => self.error = Some(err_text(&e)),
            }
        }
        let snap = self
            .poll
            .value()
            .map(gc_screen::data)
            .cloned()
            .unwrap_or(Value::Null);
        let (label, lines) = sync_facts(&snap);
        let color = if self.poll.error().is_some() {
            theme::warning()
        } else {
            theme::friendly()
        };
        let r = pill(ui, &label, color).interact(egui::Sense::click());
        if r.clicked() {
            self.open = !self.open;
            self.poll.refresh();
        }
        if self.open {
            egui::Area::new(egui::Id::unique("gc-sync-pill"))
                .order(egui::Order::Foreground)
                .fixed_pos(r.rect.left_bottom() + egui::vec2(0.0, 4.0))
                .show(ui.ctx(), |ui| {
                    gc_ui_kit::widgets::panel_frame()
                        .inner_margin(10.0)
                        .show(ui, |ui| {
                            ui.set_min_width(240.0);
                            for l in &lines {
                                muted(ui, l);
                            }
                            if let Some(e) =
                                self.error.as_ref().or(self.poll.error().map(|_| &label))
                            {
                                if self.error.is_some() {
                                    common::error(ui, e);
                                } else {
                                    warn(ui, "Sync status unavailable.");
                                }
                            }
                            ui.horizontal(|ui| {
                                if primary(
                                    ui,
                                    if self.writes.busy() {
                                        "Syncing…"
                                    } else {
                                        "Sync now"
                                    },
                                    !self.writes.busy(),
                                ) {
                                    let pd = cx.remote.post(
                                        &p("/identity/cluster/sync"),
                                        &json!({ "publish": true }),
                                    );
                                    self.writes.push(pd, ());
                                }
                                if ghost(ui, "Linked signers", true) {
                                    cx.actions.push(Action::Navigate("/account/signers".into()));
                                    self.open = false;
                                }
                            });
                        });
                });
        }
    }
}

// ---------------------------------------------------------------------------
// Account pages

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Keys,
    Signers,
    Security,
    Privacy,
}

impl Section {
    pub fn from_route(route: &str) -> Option<Section> {
        match route.trim_end_matches('/').strip_prefix("/account/")? {
            "keys" => Some(Section::Keys),
            // `devices` was the pre-Passport-v2 name of this page.
            "signers" | "devices" => Some(Section::Signers),
            "security" => Some(Section::Security),
            "privacy" => Some(Section::Privacy),
            _ => None,
        }
    }
    fn route(self) -> &'static str {
        match self {
            Section::Keys => "/account/keys",
            Section::Signers => "/account/signers",
            Section::Security => "/account/security",
            Section::Privacy => "/account/privacy",
        }
    }
    fn lead(self) -> &'static str {
        match self {
            Section::Keys => {
                "This device's Fabric key, recovery backups, and associated Bitcoin funds."
            }
            Section::Signers => {
                "Passport, GoonCitizen on your phone or another computer, and Hubs you have linked. \
                 Each keeps its own key; you choose what each may do, and their signing requests \
                 arrive in your notifications."
            }
            Section::Security => {
                "Lock this identity and link or unlink signers. Lost the password? Forget the \
                 identity here, then restore from your seed."
            }
            Section::Privacy => "What peers can see: profile and presence.",
        }
    }
}

/// Opens `/account/keys|signers|security|privacy` (`devices` still opens
/// Linked signers).
pub struct AccountPages {
    keys: Arc<Keys>,
}

impl AccountPages {
    pub fn new(keys: Arc<Keys>) -> Self {
        AccountPages { keys }
    }
}

impl PageFactory for AccountPages {
    fn prefix(&self) -> &str {
        "/account/"
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        Section::from_route(route)
            .map(|s| Box::new(AccountPage::new(self.keys.clone(), s)) as Box<dyn Screen>)
    }
}

enum KeyJob {
    Reveal(Task<Result<Secret, KeyError>>),
    Export(Task<Result<PathBuf, KeyError>>),
    Import(Task<Unlocked>),
    Switch(Task<Unlocked>, u32, String),
    Forget(Task<Result<bool, KeyError>>),
}

#[derive(Debug, Clone, PartialEq)]
enum W {
    Nickname,
    Profile,
    Sync,
}

pub struct AccountPage {
    keys: Arc<Keys>,
    section: Section,
    id: String,
    error: Option<String>,
    note: Option<String>,
    // keys
    pw: Zeroizing<String>,
    switch_pw: Zeroizing<String>,
    /// Account number and network typed for a switch; `None`: the current.
    switch_to: Option<(String, String)>,
    revealed: Option<Secret>,
    show_words: bool,
    show_xprv: bool,
    job: Option<KeyJob>,
    import_path: Option<PathBuf>,
    import_replace: bool,
    export_dir: Option<PathBuf>,
    forget_text: String,
    // privacy
    settings: Poller,
    presence: PresencePanel,
    claim: Poller,
    verify: Option<gc_screen::Pending>,
    verified: Option<bool>,
    loaded_profile: bool,
    nickname: String,
    sc_handle: String,
    bio: String,
    // linked signers
    cluster: Poller,
    signers: LinkedSigners,
    writes: Writes<W>,
}

impl AccountPage {
    pub fn new(keys: Arc<Keys>, section: Section) -> Self {
        AccountPage {
            keys,
            section,
            id: section.route().to_string(),
            error: None,
            note: None,
            pw: Zeroizing::default(),
            switch_pw: Zeroizing::default(),
            switch_to: None,
            revealed: None,
            show_words: false,
            show_xprv: false,
            job: None,
            import_path: None,
            import_replace: false,
            export_dir: None,
            forget_text: String::new(),
            settings: Poller::new("/settings", SETTINGS_EVERY),
            presence: PresencePanel::new(),
            claim: Poller::new(p("/rsi/claim"), Duration::from_secs(600)),
            verify: None,
            verified: None,
            loaded_profile: false,
            nickname: String::new(),
            sc_handle: String::new(),
            bio: String::new(),
            cluster: Poller::new(p("/identity/cluster/sync"), SYNC_EVERY),
            signers: LinkedSigners::new(),
            writes: Writes::default(),
        }
    }

    pub fn section(&self) -> Section {
        self.section
    }

    /// A linked-signers write is waiting for its answer.
    pub fn signers_busy(&self) -> bool {
        self.signers.is_busy()
    }

    fn collect(&mut self, cx: &mut Cx<'_>) {
        for (tag, r) in self.writes.drain() {
            match (&tag, r) {
                (_, Err(e)) => self.error = Some(err_text(&e)),
                (W::Nickname | W::Profile, Ok(_)) => {
                    cx.actions.push(Action::SettingsChanged);
                    self.settings.refresh();
                    self.error = None;
                    if tag == W::Profile {
                        self.note = Some(
                            "Profile saved — published to the Fabric mesh when unlocked.".into(),
                        );
                    }
                }
                (W::Sync, Ok(_)) => {
                    self.cluster.refresh();
                    self.note = Some("Sync requested.".into());
                }
            }
        }
        if let Some(pd) = self.verify.as_mut() {
            if let Some(r) = pd.take() {
                self.verify = None;
                match r {
                    Ok(v) => {
                        let ok = gc_screen::data(&v)["verified"] == true;
                        self.verified = Some(ok);
                        self.note = Some(if ok {
                            format!("RSI handle {} verified.", self.sc_handle.trim())
                        } else {
                            "Your RSI bio does not contain your claim yet. Paste it into your public RSI biography and try again.".into()
                        });
                    }
                    Err(e) => {
                        self.verified = Some(false);
                        self.error = Some(err_text(&e));
                    }
                }
            }
        }
        if let Some(job) = self.job.take() {
            self.job = match job {
                KeyJob::Reveal(mut t) => match t.poll() {
                    None => Some(KeyJob::Reveal(t)),
                    Some(Ok(Ok(sec))) => {
                        self.revealed = Some(sec);
                        self.pw = Zeroizing::default();
                        None
                    }
                    Some(Ok(Err(e))) => {
                        self.error = Some(e.to_string());
                        None
                    }
                    Some(Err(())) => None,
                },
                KeyJob::Export(mut t) => match t.poll() {
                    None => Some(KeyJob::Export(t)),
                    Some(Ok(Ok(path))) => {
                        self.pw = Zeroizing::default();
                        self.note = Some(format!(
                            "Encrypted backup written to {}. Store it offline; the same password unseals it.",
                            path.display()
                        ));
                        None
                    }
                    Some(Ok(Err(e))) => {
                        self.error = Some(e.to_string());
                        None
                    }
                    Some(Err(())) => None,
                },
                KeyJob::Import(mut t) => match t.poll() {
                    None => Some(KeyJob::Import(t)),
                    Some(Ok(Ok(key))) => {
                        self.pw = Zeroizing::default();
                        cx.actions.push(key.into_action());
                        self.note = Some("Backup imported and unlocked.".into());
                        None
                    }
                    Some(Ok(Err(e))) => {
                        self.error = Some(e.to_string());
                        None
                    }
                    Some(Err(())) => None,
                },
                KeyJob::Switch(mut t, account, network) => match t.poll() {
                    None => Some(KeyJob::Switch(t, account, network)),
                    Some(Ok(Ok(key))) => {
                        self.switch_pw = Zeroizing::default();
                        self.error = None;
                        self.keys.expect_switch(account, network);
                        cx.actions.push(key.into_action());
                        None
                    }
                    Some(Ok(Err(e))) => {
                        self.error = Some(e.to_string());
                        None
                    }
                    Some(Err(())) => None,
                },
                KeyJob::Forget(mut t) => match t.poll() {
                    None => Some(KeyJob::Forget(t)),
                    Some(Ok(Ok(_))) => {
                        cx.actions.push(Action::Lock);
                        self.note = Some("Identity deleted from this machine.".into());
                        self.forget_text.clear();
                        None
                    }
                    Some(Ok(Err(e))) => {
                        self.error = Some(e.to_string());
                        None
                    }
                    Some(Err(())) => None,
                },
            };
        }
    }

    fn unlock_banner(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if cx.gates.signed_in() {
            return;
        }
        panel(ui, "Identity locked", |ui| {
            if self.keys.exists() {
                muted(ui, "Unlock to sign, sync and use Fabric features.");
                if primary(ui, "Unlock…", true) {
                    self.keys.request_gate();
                }
            } else {
                muted(ui, "There is no identity on this machine yet.");
                if primary(ui, "Set up identity…", true) {
                    self.keys.request_gate();
                }
            }
        });
        ui.add_space(8.0);
    }

    /// Use another account number or network of the same recovery phrase.
    fn show_switch(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, sum: &Summary) {
        let now = (
            sum.account.unwrap_or(0),
            sum.network.clone().unwrap_or(DEFAULT_NETWORK.into()),
        );
        panel(ui, "Account and network", |ui| {
            muted(
                ui,
                "One recovery phrase holds many identities, one per account number. Another account has its own key: others see a new person, and your groups, contacts and wallet stay with the old one.",
            );
            muted(
                ui,
                "Mainnet also has its own keys and real bitcoin. Testnet, signet and regtest share the same key.",
            );
            for a in &sum.accounts {
                let net = a.network.as_deref().unwrap_or(DEFAULT_NETWORK);
                ui.horizontal(|ui| {
                    let name = format!("Account {} · {net}", a.account);
                    if same_account(a, now.0, &now.1) {
                        muted(ui, &format!("{name} (current)"));
                    } else if ghost(ui, &format!("Choose {name}"), true) {
                        self.switch_to = Some((a.account.to_string(), net.to_string()));
                    }
                    muted(ui, &common::short_key(&a.pubkey));
                });
            }
            let (account, network) = self
                .switch_to
                .get_or_insert_with(|| (now.0.to_string(), now.1.clone()));
            field(ui, "Account number", account, false);
            ui.horizontal(|ui| {
                muted(ui, "Network");
                for n in NETWORKS {
                    if ui.radio(network == n, n).clicked() {
                        *network = n.into();
                    }
                }
            });
            let number = account
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|n| *n <= ACCOUNT_MAX);
            let target = number.map(|n| (n, network.clone()));
            if number.is_none() {
                warn(
                    ui,
                    &format!("The account number is a whole number from 0 to {ACCOUNT_MAX}."),
                );
            }
            if target.as_ref().is_none_or(|t| *t == now) {
                return;
            }
            warn(
                ui,
                "Your nickname, bio and RSI handle are published under the new key too, so others can tell both identities are yours. Change them first if you don't want that.",
            );
            if !cx.gates.sidecar_up {
                muted(
                    ui,
                    "Switching needs the Fabric sidecar, which is not running.",
                );
                return;
            }
            field(ui, "Password for the switch", &mut self.switch_pw, true);
            let ok = self.job.is_none() && !self.switch_pw.is_empty();
            if primary(ui, "Switch account", ok) {
                if let Some((n, net)) = target {
                    let t = self
                        .keys
                        .unlock_as(ui.ctx(), self.switch_pw.clone(), n, net.clone());
                    self.job = Some(KeyJob::Switch(t, n, net));
                }
            }
        });
    }

    fn show_keys(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let busy = self.job.is_some();
        if let Some(sum) = self.keys.summary() {
            panel(ui, "This device's key", |ui| {
                ui.horizontal(|ui| {
                    common::mono(ui, &sum.pubkey);
                    if ghost(ui, "Copy pubkey", true) {
                        ui.ctx().copy_text(sum.pubkey.clone());
                    }
                });
                muted(
                    ui,
                    &format!(
                        "Account {} · {}",
                        sum.account.unwrap_or(0),
                        sum.network.as_deref().unwrap_or("default network")
                    ),
                );
                if let Some(w) = &sum.wallet {
                    for (label, x) in [
                        ("SegWit wallet", &w.segwit),
                        ("Standard wallet", &w.standard),
                    ] {
                        if let Some(x) = x {
                            ui.horizontal(|ui| {
                                muted(ui, label);
                                common::mono(ui, &common::short_key(x));
                                if ghost(ui, &format!("Copy {label} xpub"), true) {
                                    ui.ctx().copy_text(x.clone());
                                }
                            });
                        }
                    }
                }
                if let Some(c) = &sum.created_at {
                    muted(ui, &format!("Created {c}"));
                }
                muted(ui, &format!("Stored at {}", self.keys.path().display()));
            });
            if cx.gates.feature("wallet") && !cx.gates.offline {
                ui.add_space(6.0);
                if secondary(ui, "Open wallet", true) {
                    cx.actions.push(Action::Navigate("wallet".into()));
                }
            }
            ui.add_space(8.0);
            self.show_switch(ui, cx, &sum);
            ui.add_space(8.0);
            panel(ui, "Recovery", |ui| {
                muted(ui, "Reveal the seed only after re-entering your password. Export an encrypted backup, or restore one here.");
                field(ui, "Password", &mut self.pw, true);
                ui.horizontal(|ui| {
                    let ok = !self.pw.is_empty() && !busy;
                    if secondary(ui, "Reveal recovery phrase", ok) {
                        self.job =
                            Some(KeyJob::Reveal(self.keys.reveal(ui.ctx(), self.pw.clone())));
                    }
                    if secondary(ui, "Export backup…", ok) {
                        cx.actions.push(Action::Pick {
                            id: PICK_EXPORT,
                            kind: PickKind::Folder,
                        });
                    }
                });
                if let Some(sec) = &self.revealed {
                    warn(ui, "Anyone who sees these can impersonate you.");
                    if let Some(m) = &sec.mnemonic {
                        common::mono(
                            ui,
                            if self.show_words {
                                m.as_str()
                            } else {
                                "•••• •••• •••• (hidden)"
                            },
                        );
                        if ghost(
                            ui,
                            if self.show_words {
                                "Hide phrase"
                            } else {
                                "Show phrase"
                            },
                            true,
                        ) {
                            self.show_words = !self.show_words;
                        }
                    } else {
                        muted(
                            ui,
                            "This identity was restored from a key, so it has no seed phrase.",
                        );
                    }
                    common::mono(
                        ui,
                        if self.show_xprv {
                            sec.xprv.as_str()
                        } else {
                            "xprv hidden"
                        },
                    );
                    ui.horizontal(|ui| {
                        if ghost(
                            ui,
                            if self.show_xprv {
                                "Hide xprv"
                            } else {
                                "Show xprv"
                            },
                            true,
                        ) {
                            self.show_xprv = !self.show_xprv;
                        }
                        if ghost(ui, "Done", true) {
                            self.revealed = None;
                            self.show_words = false;
                            self.show_xprv = false;
                        }
                    });
                }
                ui.separator();
                ui.label(RichText::new("Restore from a backup").strong());
                ui.horizontal(|ui| {
                    if secondary(ui, "Choose backup file…", !busy) {
                        cx.actions.push(Action::Pick {
                            id: PICK_IMPORT,
                            kind: PickKind::File,
                        });
                    }
                    if let Some(pth) = &self.import_path {
                        ui.label(
                            RichText::new(pth.display().to_string())
                                .monospace()
                                .size(11.0),
                        );
                    }
                });
                ui.checkbox(
                    &mut self.import_replace,
                    "Replace the identity on this machine",
                );
                let ok = self.import_path.is_some()
                    && !self.pw.is_empty()
                    && self.import_replace
                    && !busy;
                if primary(ui, "Import backup", ok) {
                    if let Some(path) = self.import_path.clone() {
                        self.job = Some(KeyJob::Import(self.keys.import(
                            ui.ctx(),
                            path,
                            self.pw.clone(),
                            true,
                        )));
                    }
                }
            });
        }
    }

    fn show_signers(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if !fabric_ok(cx.gates) {
            muted(
                ui,
                "Linked signers need the Fabric sidecar and an unlocked identity.",
            );
            return;
        }
        self.signers.show(ui, cx);
        ui.add_space(8.0);
        self.cluster.tick(ui.ctx(), cx.remote, cx.now);
        let snap = self
            .cluster
            .value()
            .map(gc_screen::data)
            .cloned()
            .unwrap_or(Value::Null);
        panel(ui, "Account sync", |ui| {
            muted(
                ui,
                "Apps that act as this player share notes, groups, tags and recent chat over Fabric.",
            );
            for l in sync_facts(&snap).1 {
                muted(ui, &l);
            }
            if primary(ui, "Sync account now", !self.writes.busy()) {
                let a = cx
                    .remote
                    .post(&p("/identity/cluster/sync"), &json!({ "mesh": true }));
                self.writes.push(a, W::Sync);
                let b = cx
                    .remote
                    .post(&p("/identity/cluster/sync"), &json!({ "publish": true }));
                self.writes.push(b, W::Sync);
            }
        });
    }

    fn show_security(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if cx.gates.signed_in() {
            panel(ui, "Lock", |ui| {
                muted(
                    ui,
                    "Locking clears the key from memory; unlock again with your password.",
                );
                if secondary(ui, "Lock now", true) {
                    cx.actions.push(Action::Lock);
                }
            });
            ui.add_space(8.0);
        }
        panel(ui, "Website sign-in", |ui| {
            muted(
                ui,
                "Websites sign you in with Fabric Passport. Link Passport under Linked signers; \
                 each sign-in still asks here first.",
            );
            if secondary(ui, "Open Linked signers", true) {
                cx.actions.push(Action::Navigate("/account/signers".into()));
            }
        });
        ui.add_space(8.0);
        if self.keys.exists() {
            panel(ui, "Danger zone", |ui| {
                warn(
                    ui,
                    "Forgetting deletes the encrypted key file from this app's folder. Restore later with your \
                     seed phrase or a backup. The Electron app's copy is not touched.",
                );
                field(
                    ui,
                    "Type \"forget\" to confirm",
                    &mut self.forget_text,
                    false,
                );
                if common::btn(
                    ui,
                    "Delete identity",
                    gc_ui_kit::widgets::ButtonKind::Primary,
                    self.forget_text == "forget" && self.job.is_none(),
                ) {
                    self.job = Some(KeyJob::Forget(self.keys.forget(ui.ctx())));
                }
            });
        }
    }

    fn show_privacy(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if !cx.gates.sidecar_up {
            muted(ui, "Profile and presence need the Fabric sidecar.");
            return;
        }
        if !self.loaded_profile {
            if let Some(v) = self.settings.value() {
                let st = &v["settings"];
                self.nickname = s(st, "nickname").to_string();
                self.sc_handle = s(&st["profile"], "scHandle").to_string();
                self.bio = s(&st["profile"], "bio").to_string();
                self.loaded_profile = true;
            }
        }
        if cx.gates.signed_in() {
            self.claim.tick(ui.ctx(), cx.remote, cx.now);
        }
        let busy = self.writes.busy();
        panel(ui, "Profile", |ui| {
            field(ui, "Nickname", &mut self.nickname, false);
            field(ui, "Star Citizen handle", &mut self.sc_handle, false);
            if let Some(c) = self
                .claim
                .value()
                .and_then(|v| gc_screen::data(v)["claim"].as_str())
            {
                ui.horizontal(|ui| {
                    muted(ui, "RSI claim:");
                    common::mono(ui, c);
                    if ghost(ui, "Copy claim", true) {
                        ui.ctx().copy_text(c.to_string());
                    }
                });
            }
            ui.horizontal(|ui| {
                if secondary(
                    ui,
                    "Verify RSI handle",
                    !self.sc_handle.trim().is_empty() && self.verify.is_none(),
                ) {
                    let h = enc(self.sc_handle.trim());
                    self.verify = Some(cx.remote.get(&p(&format!("/rsi/citizens/{h}/verify"))));
                }
                match self.verified {
                    Some(true) => {
                        pill(ui, "Verified", theme::success());
                    }
                    Some(false) => {
                        pill(ui, "Not verified", theme::warning());
                    }
                    None => {}
                }
            });
            common::area(ui, "Bio", &mut self.bio);
            if primary(ui, "Save profile", !busy) {
                let nick = self.nickname.trim();
                let pd = put_setting(
                    cx.remote,
                    "nickname",
                    if nick.is_empty() {
                        Value::Null
                    } else {
                        nick.into()
                    },
                );
                self.writes.push(pd, W::Nickname);
                let opt = |x: &str| {
                    if x.trim().is_empty() {
                        Value::Null
                    } else {
                        x.trim().into()
                    }
                };
                let pd = put_setting(
                    cx.remote,
                    "profile",
                    json!({ "bio": opt(&self.bio), "scHandle": opt(&self.sc_handle) }),
                );
                self.writes.push(pd, W::Profile);
            }
        });
        ui.add_space(8.0);
        self.presence.show(ui, cx);
    }
}

impl Screen for AccountPage {
    fn id(&self) -> &str {
        &self.id
    }
    fn title(&self) -> &str {
        match self.section {
            Section::Keys => "Keys",
            Section::Signers => "Linked signers",
            Section::Security => "Security",
            Section::Privacy => "Privacy",
        }
    }
    fn on_shell(&mut self, ev: &ShellEvent) {
        match ev {
            ShellEvent::FabricLink(l) => self.signers.prefill(l),
            ShellEvent::Picked { id, paths } if *id == PICK_IMPORT => {
                self.import_path = paths.first().map(PathBuf::from);
            }
            ShellEvent::Picked { id, paths } if *id == PICK_EXPORT => {
                // Handled on the next frame (needs the egui context).
                self.export_dir = paths.first().map(PathBuf::from);
            }
            ShellEvent::IdentityChanged => {
                self.revealed = None;
                self.claim.refresh();
            }
            _ => {}
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.collect(cx);
        if let Some(dir) = self.export_dir.take() {
            if self.job.is_none() && !self.pw.is_empty() {
                self.job = Some(KeyJob::Export(self.keys.export(
                    ui.ctx(),
                    self.pw.clone(),
                    dir,
                )));
            }
        }
        if cx.gates.sidecar_up {
            self.settings.tick(ui.ctx(), cx.remote, cx.now);
        }
        let mut sel = self.section;
        tab_bar(
            ui,
            &mut sel,
            &[
                (Section::Keys, "Keys"),
                (Section::Signers, "Linked signers"),
                (Section::Security, "Security"),
                (Section::Privacy, "Privacy"),
            ],
        );
        if sel != self.section {
            cx.actions.push(Action::Navigate(sel.route().into()));
        }
        muted(ui, self.section.lead());
        ui.add_space(6.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            self.unlock_banner(ui, cx);
            match self.section {
                Section::Keys => self.show_keys(ui, cx),
                Section::Signers => self.show_signers(ui, cx),
                Section::Security => self.show_security(ui, cx),
                Section::Privacy => self.show_privacy(ui, cx),
            }
            if let Some(e) = &self.error {
                common::error(ui, e);
            }
            if let Some(n) = &self.note {
                notice(ui, n);
            }
        });
    }
}
