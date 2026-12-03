//! First-run identity gate (port of `Onboarding.js` and `MasterSeedWizard.js`).
//!
//! Full-window while no identity is unlocked: create, restore (seed or
//! xprv), import (the Electron app's `identity.json` or an encrypted backup),
//! unlock, and the optional master-seed wizard (Fabric Passport v2: one
//! seed and a derivation password make the master key; the vault preview is
//! public keys only, and installing derives again from the seed words and
//! password). Key generation and Fabric
//! derivation run in the sidecar (`POST P/identity/derive`); encryption and
//! the file live here, in the Rust app's own data folder. When the sidecar is
//! down, unlock and import still work and the user can go on local-only.

use crate::common::{self, area, field, ghost, muted, primary, secondary, warn, wipe, Task};
use crate::keyfile::{KeyError, MIN_PASSWORD};
use crate::keys::{secret_from, wallet_from_vault, Keys, Unlocked};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Gates, Pending, PickKind, Screen, ShellEvent};
use gc_ui_kit::{theme, widgets::panel_frame};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use zeroize::Zeroizing;

/// Prefs key: the user chose to continue without an identity.
pub const PREF_SKIP: &str = "identity.onboardingSkipped";
const PICK_ID: u64 = 0x1d_0001;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Choice,
    Create,
    Backup,
    Restore,
    Import,
    Unlock,
    Wizard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WizStep {
    Intro,
    Setup,
    Reveal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Show the seed once, then enter.
    Backup,
    Finish,
    VaultReveal,
    /// Derived again from the vault's words and password: store it.
    VaultInstall,
}

enum Busy {
    Idle,
    Derive(Pending, Then),
    Key(Task<Unlocked>, Then),
    Forget(Task<Result<bool, KeyError>>),
}

pub struct Onboarding {
    keys: Arc<Keys>,
    step: Option<Step>,
    pref_skip: Option<bool>,
    /// Unlocked, created or skipped this session.
    finished: bool,
    /// Keep the gate up after unlock (seed backup on screen).
    holding: bool,
    busy: Busy,
    error: Option<String>,
    pw: Zeroizing<String>,
    pw2: Zeroizing<String>,
    words: Zeroizing<String>,
    mnemonic: Option<Zeroizing<String>>,
    acked: bool,
    pubkey: Option<String>,
    import_path: Option<PathBuf>,
    confirm_forget: bool,
    forget_text: String,
    /// BIP39 passphrase for a restore from words (optional).
    restore_pass: Zeroizing<String>,
    // master-seed wizard
    wiz: WizStep,
    passphrase: Zeroizing<String>,
    passphrase2: Zeroizing<String>,
    vault: Option<Value>,
    show_seed: bool,
    acked_seed: bool,
    acked_pass: bool,
}

impl Onboarding {
    pub fn new(keys: Arc<Keys>) -> Self {
        Onboarding {
            keys,
            step: None,
            pref_skip: None,
            finished: false,
            holding: false,
            busy: Busy::Idle,
            error: None,
            pw: Zeroizing::default(),
            pw2: Zeroizing::default(),
            words: Zeroizing::default(),
            mnemonic: None,
            acked: false,
            pubkey: None,
            import_path: None,
            confirm_forget: false,
            forget_text: String::new(),
            restore_pass: Zeroizing::default(),
            wiz: WizStep::Intro,
            passphrase: Zeroizing::default(),
            passphrase2: Zeroizing::default(),
            vault: None,
            show_seed: true,
            acked_seed: false,
            acked_pass: false,
        }
    }

    pub fn step(&self) -> Option<Step> {
        self.step
    }

    /// The error shown on the current step, if any.
    pub fn error_text(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn go(&mut self, step: Step) {
        self.step = Some(step);
        self.error = None;
        self.confirm_forget = false;
        self.forget_text.clear();
    }

    fn clear_secrets(&mut self) {
        self.pw = Zeroizing::default();
        self.pw2 = Zeroizing::default();
        self.words = Zeroizing::default();
        self.restore_pass = Zeroizing::default();
        self.passphrase = Zeroizing::default();
        self.passphrase2 = Zeroizing::default();
        self.mnemonic = None;
        if let Some(mut v) = self.vault.take() {
            wipe(&mut v);
        }
        self.show_seed = true;
    }

    fn finish(&mut self) {
        self.clear_secrets();
        self.finished = true;
        self.holding = false;
        self.keys.clear_gate_request();
        self.step = None;
        self.busy = Busy::Idle;
        self.error = None;
    }

    fn passwords_ok(&self) -> bool {
        self.pw.chars().count() >= MIN_PASSWORD && *self.pw == *self.pw2
    }

    fn is_busy(&self) -> bool {
        !matches!(self.busy, Busy::Idle)
    }

    fn derive(&mut self, cx: &mut Cx<'_>, mut body: Value, then: Then) {
        self.error = None;
        let p = cx.remote.post(&common::p("/identity/derive"), &body);
        // The body may hold seed words or a derivation password.
        wipe(&mut body);
        self.busy = Busy::Derive(p, then);
    }

    /// Collect finished requests and key tasks.
    fn poll(&mut self, ctx: &egui::Context, cx: &mut Cx<'_>) {
        match std::mem::replace(&mut self.busy, Busy::Idle) {
            Busy::Idle => {}
            Busy::Derive(mut p, then) => match p.take() {
                None => self.busy = Busy::Derive(p, then),
                Some(Err(e)) => {
                    self.error = Some(if e.status == 503 {
                        "The Fabric sidecar is not running, so keys cannot be made right now."
                            .into()
                    } else {
                        common::err_text(&e)
                    })
                }
                Some(Ok(mut v)) => {
                    match then {
                        Then::VaultReveal => {
                            let data = gc_screen::data(&v).clone();
                            self.vault = Some(data);
                            self.show_seed = true;
                            self.acked_seed = false;
                            self.acked_pass = false;
                            self.wiz = WizStep::Reveal;
                        }
                        Then::VaultInstall => {
                            let vault = self.vault.as_ref();
                            let want = vault
                                .and_then(|x| x["identity"]["pubkey"].as_str())
                                .unwrap_or("");
                            match secret_from(gc_screen::data(&v)) {
                                None => self.error = Some("The sidecar returned no key.".into()),
                                Some((_, public)) if want.is_empty() || public.pubkey != want => {
                                    self.error = Some(
                                        "The derived key does not match the vault preview. Nothing was stored."
                                            .into(),
                                    );
                                }
                                Some((secret, mut public)) => {
                                    // The master key alone is stored: the seed
                                    // words without the derivation password
                                    // would not restore it, so they are not kept.
                                    let secret = crate::keyfile::Secret {
                                        xprv: secret.xprv,
                                        mnemonic: None,
                                    };
                                    public.wallet = vault.and_then(wallet_from_vault);
                                    self.pubkey = Some(public.pubkey.clone());
                                    let pw = self.pw.clone();
                                    self.busy = Busy::Key(
                                        self.keys.store_new(ctx, secret, public, pw, false),
                                        Then::Finish,
                                    );
                                }
                            }
                        }
                        Then::Backup | Then::Finish => match secret_from(gc_screen::data(&v)) {
                            None => self.error = Some("The sidecar returned no key.".into()),
                            Some((secret, public)) => {
                                if then == Then::Backup {
                                    self.mnemonic = secret.mnemonic.clone();
                                }
                                self.pubkey = Some(public.pubkey.clone());
                                let pw = self.pw.clone();
                                self.busy = Busy::Key(
                                    self.keys.store_new(ctx, secret, public, pw, false),
                                    then,
                                );
                            }
                        },
                    }
                    wipe(&mut v);
                }
            },
            Busy::Key(mut t, then) => match t.poll() {
                None => self.busy = Busy::Key(t, then),
                Some(Err(())) => self.error = Some("The key task stopped unexpectedly.".into()),
                Some(Ok(Err(e))) => {
                    self.error = Some(e.to_string());
                    if e == KeyError::Exists {
                        self.step = Some(Step::Unlock);
                    }
                }
                Some(Ok(Ok(xprv))) => {
                    cx.actions.push(Action::Unlock {
                        xprv,
                        nickname: None,
                    });
                    self.keys.clear_gate_request();
                    if then == Then::Backup {
                        self.pw = Zeroizing::default();
                        self.pw2 = Zeroizing::default();
                        self.acked = false;
                        self.holding = true;
                        self.step = Some(Step::Backup);
                    } else {
                        self.finish();
                    }
                }
            },
            Busy::Forget(mut t) => match t.poll() {
                None => self.busy = Busy::Forget(t),
                Some(Ok(Ok(_))) => {
                    cx.actions.push(Action::Lock);
                    self.clear_secrets();
                    self.pubkey = None;
                    self.go(Step::Choice);
                }
                Some(Ok(Err(e))) => self.error = Some(e.to_string()),
                Some(Err(())) => self.error = Some("The key task stopped unexpectedly.".into()),
            },
        }
    }

    fn password_fields(&mut self, ui: &mut Ui) {
        field(ui, "Password (min 8 characters)", &mut self.pw, true);
        field(ui, "Confirm password", &mut self.pw2, true);
        if !self.pw.is_empty() && !self.pw2.is_empty() && !self.passwords_ok() {
            common::error(
                ui,
                if self.pw.chars().count() < MIN_PASSWORD {
                    "Password must be at least 8 characters."
                } else {
                    "Passwords do not match."
                },
            );
        }
    }

    fn sidecar_note(ui: &mut Ui, gates: &Gates) {
        if !gates.sidecar_up {
            warn(
                ui,
                "The Fabric sidecar is not running, so a new identity cannot be made right now. \
                 You can unlock or import an existing one, or continue without an identity \
                 (game-log features work; Fabric features stay off).",
            );
        }
    }

    fn show_choice(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.heading("Welcome, Citizen");
        muted(
            ui,
            "GoonCitizen uses a cryptographic identity to sign what you share with your org. \
             It never leaves this machine; only signatures do.",
        );
        Self::sidecar_note(ui, cx.gates);
        let up = cx.gates.sidecar_up;
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if primary(ui, "Create new identity", up) {
                self.go(Step::Create);
            }
            if secondary(ui, "Restore seed or xprv", up) {
                self.go(Step::Restore);
            }
            if secondary(ui, "Import identity", true) {
                self.go(Step::Import);
            }
            if secondary(ui, "Master seed wizard", up) {
                self.wiz = WizStep::Intro;
                self.go(Step::Wizard);
            }
        });
        ui.add_space(12.0);
        if ghost(ui, "Continue without an identity", true) {
            cx.prefs.set(PREF_SKIP, Value::Bool(true));
            self.pref_skip = Some(true);
            self.finish();
        }
    }

    fn show_create(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.heading("Protect your identity");
        muted(ui, "Your key is encrypted on disk with this password. You will need it each time GoonCitizen starts.");
        Self::sidecar_note(ui, cx.gates);
        self.password_fields(ui);
        ui.horizontal(|ui| {
            let ok = self.passwords_ok() && !self.is_busy() && cx.gates.sidecar_up;
            if primary(
                ui,
                if self.is_busy() {
                    "Creating…"
                } else {
                    "Create identity"
                },
                ok,
            ) {
                self.derive(cx, json!({ "create": true }), Then::Backup);
            }
            if ghost(ui, "Back", !self.is_busy()) {
                self.go(Step::Choice);
            }
        });
    }

    fn show_backup(&mut self, ui: &mut Ui) {
        ui.heading("Back up your seed phrase");
        muted(ui, "These words are the only way to recover your identity. Write them down and store them safely.");
        warn(
            ui,
            "This phrase is shown only once. Anyone who has it can impersonate you: never share it, never paste it into chat.",
        );
        if let Some(m) = &self.mnemonic {
            egui::Grid::new("ob-words")
                .num_columns(3)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    for (i, w) in m.split_whitespace().enumerate() {
                        ui.label(RichText::new(format!("{:>2}. {w}", i + 1)).monospace());
                        if i % 3 == 2 {
                            ui.end_row();
                        }
                    }
                });
        }
        ui.checkbox(
            &mut self.acked,
            "I wrote down my seed phrase and understand it cannot be shown again.",
        );
        if let Some(pk) = &self.pubkey {
            muted(ui, &format!("Your public identity: {pk}"));
        }
        if primary(ui, "Done — enter GoonCitizen", self.acked) {
            self.finish();
        }
    }

    fn show_restore(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.heading("Restore identity");
        muted(ui, "Enter your 12/24-word seed phrase (or a master xprv), then choose a password for this machine.");
        Self::sidecar_note(ui, cx.gates);
        area(ui, "Seed phrase or xprv", &mut self.words);
        if !is_xprv(&self.words) {
            field(
                ui,
                "Derivation password (only if you set one with the seed)",
                &mut self.restore_pass,
                true,
            );
        }
        self.password_fields(ui);
        ui.horizontal(|ui| {
            let ok = self.passwords_ok()
                && !self.words.trim().is_empty()
                && !self.is_busy()
                && cx.gates.sidecar_up;
            if primary(
                ui,
                if self.is_busy() {
                    "Restoring…"
                } else {
                    "Restore"
                },
                ok,
            ) {
                let body = restore_body(&self.words, &self.restore_pass);
                self.derive(cx, body, Then::Finish);
            }
            if ghost(ui, "Back", !self.is_busy()) {
                self.go(Step::Choice);
            }
        });
    }

    fn show_import(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.heading("Import identity");
        muted(
            ui,
            "Use the identity from the GoonCitizen Electron app on this machine, or an encrypted backup \
             (.enc.json). The file is only read; a sealed copy is kept in this app's own folder.",
        );
        let found: Vec<PathBuf> = self.keys.electron_files().to_vec();
        for f in &found {
            let sel = self.import_path.as_ref() == Some(f);
            let text = format!("GoonCitizen app: {}", f.display());
            if ui.selectable_label(sel, text).clicked() {
                self.import_path = Some(f.clone());
            }
        }
        if found.is_empty() {
            muted(ui, "No Electron identity was found in the usual folder.");
        }
        ui.horizontal(|ui| {
            if secondary(ui, "Choose file…", !self.is_busy()) {
                cx.actions.push(Action::Pick {
                    id: PICK_ID,
                    kind: PickKind::File,
                });
            }
            if let Some(p) = &self.import_path {
                ui.label(
                    RichText::new(p.display().to_string())
                        .monospace()
                        .size(11.0),
                );
            }
        });
        field(ui, "Password of that identity", &mut self.pw, true);
        ui.horizontal(|ui| {
            let ok = self.import_path.is_some() && !self.pw.is_empty() && !self.is_busy();
            if primary(
                ui,
                if self.is_busy() {
                    "Importing…"
                } else {
                    "Import"
                },
                ok,
            ) {
                if let Some(path) = self.import_path.clone() {
                    let t = self.keys.import(ui.ctx(), path, self.pw.clone(), false);
                    self.busy = Busy::Key(t, Then::Finish);
                }
            }
            if ghost(ui, "Back", !self.is_busy()) {
                self.go(Step::Choice);
            }
        });
    }

    fn show_unlock(&mut self, ui: &mut Ui) {
        ui.heading("Unlock your identity");
        muted(
            ui,
            "Enter your password to unlock signing for this session.",
        );
        if let Some(s) = self.keys.summary() {
            common::mono(ui, &s.pubkey);
        }
        let r = field(ui, "Password", &mut self.pw, true);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            let ok = !self.pw.is_empty() && !self.is_busy();
            if primary(
                ui,
                if self.is_busy() {
                    "Unlocking…"
                } else {
                    "Unlock"
                },
                ok,
            ) || (enter && ok)
            {
                let t = self.keys.unlock(ui.ctx(), self.pw.clone());
                self.busy = Busy::Key(t, Then::Finish);
            }
            if ghost(ui, "Skip for now", !self.is_busy()) {
                self.finish();
            }
        });
        ui.add_space(14.0);
        ui.separator();
        if !self.confirm_forget {
            if ghost(ui, "Forget identity on this machine…", !self.is_busy()) {
                self.confirm_forget = true;
            }
        } else {
            warn(
                ui,
                "This deletes the encrypted key file from this app's folder. Restore later with your \
                 seed phrase or a backup file. The Electron app's copy is not touched.",
            );
            field(
                ui,
                "Type \"forget\" to confirm",
                &mut self.forget_text,
                false,
            );
            ui.horizontal(|ui| {
                if common::btn(
                    ui,
                    "Delete identity",
                    gc_ui_kit::widgets::ButtonKind::Primary,
                    self.forget_text == "forget" && !self.is_busy(),
                ) {
                    self.busy = Busy::Forget(self.keys.forget(ui.ctx()));
                }
                if ghost(ui, "Cancel", true) {
                    self.confirm_forget = false;
                    self.forget_text.clear();
                }
            });
        }
    }

    fn show_wizard(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.horizontal(|ui| {
            for (s, l) in [
                (WizStep::Intro, "1. Why"),
                (WizStep::Setup, "2. Passwords"),
                (WizStep::Reveal, "3. Seed"),
            ] {
                let c = if s == self.wiz {
                    theme::ACCENT_INK
                } else {
                    theme::MUTED
                };
                ui.label(RichText::new(l).color(c));
            }
        });
        match self.wiz {
            WizStep::Intro => {
                ui.heading("Master seed wizard");
                muted(
                    ui,
                    "Optional. Generate one seed and protect it with a derivation password. Together they \
                     make one master key. Your network identity, your Bitcoin wallet and your multisig key \
                     each come from it on their own path.",
                );
                warn(
                    ui,
                    "This machine keeps only the master key, locked with a second password. To use another \
                     device, enter the same seed and derivation password there, or give it its own seed and \
                     link the two under Linked signers.",
                );
                ui.horizontal(|ui| {
                    if primary(ui, "Continue", true) {
                        self.wiz = WizStep::Setup;
                    }
                    if ghost(ui, "Back", true) {
                        self.go(Step::Choice);
                    }
                });
            }
            WizStep::Setup => {
                ui.heading("Passwords");
                muted(
                    ui,
                    "The derivation password is part of the physical backup (BIP39 passphrase). The unlock \
                     password only encrypts this device's key on disk.",
                );
                Self::sidecar_note(ui, cx.gates);
                field(
                    ui,
                    "Derivation password (min 8 characters)",
                    &mut self.passphrase,
                    true,
                );
                field(
                    ui,
                    "Confirm derivation password",
                    &mut self.passphrase2,
                    true,
                );
                self.password_fields(ui);
                let pass_ok = self.passphrase.chars().count() >= MIN_PASSWORD
                    && *self.passphrase == *self.passphrase2;
                let same = !self.pw.is_empty() && *self.pw == *self.passphrase;
                if same {
                    common::error(
                        ui,
                        "Use a different unlock password from the derivation password.",
                    );
                }
                let pass_ok = pass_ok && !same;
                ui.horizontal(|ui| {
                    let ok =
                        pass_ok && self.passwords_ok() && !self.is_busy() && cx.gates.sidecar_up;
                    if primary(
                        ui,
                        if self.is_busy() {
                            "Deriving…"
                        } else {
                            "Generate seed and keys"
                        },
                        ok,
                    ) {
                        let body = json!({ "vault": { "passphrase": self.passphrase.as_str() } });
                        self.derive(cx, body, Then::VaultReveal);
                    }
                    if ghost(ui, "Back", !self.is_busy()) {
                        self.wiz = WizStep::Intro;
                    }
                });
            }
            WizStep::Reveal => self.show_vault(ui, cx),
        }
    }

    fn show_vault(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(vault) = self.vault.clone() else {
            self.wiz = WizStep::Setup;
            return;
        };
        let t = |v: &Value, k: &str| common::s(v, k).to_string();
        ui.heading("Write down the seed");
        muted(
            ui,
            "Keep the seed and the derivation password together, offline. With both, any device can rebuild every account.",
        );
        warn(
            ui,
            "This phrase is shown only once. Anyone with the seed and derivation password controls your identity and your funds.",
        );
        if self.show_seed {
            egui::Grid::new("ob-vault-words")
                .num_columns(3)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    for (i, w) in common::s(&vault, "mnemonic").split_whitespace().enumerate() {
                        ui.label(RichText::new(format!("{:>2}. {w}", i + 1)).monospace());
                        if i % 3 == 2 {
                            ui.end_row();
                        }
                    }
                });
        } else {
            muted(ui, "Seed phrase hidden.");
        }
        if ghost(
            ui,
            if self.show_seed {
                "Hide seed"
            } else {
                "Show seed"
            },
            true,
        ) {
            self.show_seed = !self.show_seed;
        }
        panel_frame().inner_margin(8.0).show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "Account {} on {}",
                    vault["account"].as_u64().unwrap_or(0),
                    t(&vault, "network")
                ))
                .strong(),
            );
            let id = &vault["identity"];
            muted(ui, &format!("Identity {}", t(id, "path")));
            common::mono(ui, common::s(id, "pubkey"));
            let w = &vault["wallet"];
            muted(
                ui,
                &format!(
                    "Wallet {} (SegWit) and {}",
                    t(&w["segwit"], "path"),
                    t(&w["standard"], "path")
                ),
            );
            for k in ["segwit", "standard"] {
                let x = common::s(&w[k], "xpub");
                if !x.is_empty() {
                    common::mono(ui, &common::short_key(x));
                }
            }
            let c = &vault["cosigner"];
            muted(ui, &format!("Multisig {}", t(c, "path")));
            let cpk = common::s(c, "pubkey");
            if !cpk.is_empty() {
                common::mono(ui, cpk);
            }
        });
        ui.checkbox(&mut self.acked_seed, "I wrote down the seed phrase.");
        ui.checkbox(
            &mut self.acked_pass,
            "I wrote down the derivation password with it.",
        );
        ui.horizontal(|ui| {
            let ok = self.acked_seed
                && self.acked_pass
                && self.passwords_ok()
                && !self.is_busy()
                && cx.gates.sidecar_up;
            if primary(
                ui,
                if self.is_busy() {
                    "Installing…"
                } else {
                    "Use this seed here"
                },
                ok,
            ) {
                let mut body = json!({
                    "mnemonic": common::s(&vault, "mnemonic"),
                    "passphrase": self.passphrase.as_str(),
                    "account": vault["account"].as_u64().unwrap_or(0),
                });
                if let Some(n) = vault["network"].as_str() {
                    body["network"] = n.into();
                }
                self.derive(cx, body, Then::VaultInstall);
            }
            if ghost(ui, "Start over", !self.is_busy()) {
                if let Some(mut v) = self.vault.take() {
                    wipe(&mut v);
                }
                self.wiz = WizStep::Setup;
            }
        });
    }
}

fn is_xprv(input: &str) -> bool {
    let t = input.trim_start();
    t.starts_with("xprv") || t.starts_with("tprv")
}

/// `{xprv}`, `{seed}` (hex) or `{mnemonic}`, as Electron's restore picks.
/// A derivation password (BIP39 passphrase) goes with words or a seed,
/// never with an xprv.
pub fn restore_body(input: &str, passphrase: &str) -> Value {
    let t = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let hex = t.strip_prefix("0x").unwrap_or(&t);
    let mut body = restore_kind(&t, hex);
    if body.get("xprv").is_none() && !passphrase.is_empty() {
        body["passphrase"] = passphrase.into();
    }
    body
}

fn restore_kind(t: &str, hex: &str) -> Value {
    if is_xprv(t) {
        json!({ "xprv": t })
    } else if !t.contains(' ')
        && hex.len().is_multiple_of(2)
        && (32..=128).contains(&hex.len())
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        json!({ "seed": hex.to_ascii_lowercase() })
    } else {
        json!({ "mnemonic": t })
    }
}

impl Screen for Onboarding {
    fn id(&self) -> &str {
        "identity/onboarding"
    }
    fn title(&self) -> &str {
        "Identity"
    }
    fn blocking(&self, gates: &Gates) -> bool {
        if self.holding {
            return true;
        }
        if gates.signed_in() {
            return false;
        }
        if self.keys.gate_requested() {
            return true;
        }
        if self.finished {
            return false;
        }
        if self.keys.exists() {
            return true;
        }
        !self.pref_skip.unwrap_or(false)
    }
    fn on_shell(&mut self, ev: &ShellEvent) {
        match ev {
            ShellEvent::IdentityChanged if !self.holding => {
                // Locked (by hand or auto-lock): ask again, as Electron does.
                self.finished = false;
                self.step = None;
            }
            ShellEvent::Picked { id, paths } if *id == PICK_ID => {
                if let Some(p) = paths.first() {
                    self.import_path = Some(PathBuf::from(p));
                }
            }
            _ => {}
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.pref_skip.is_none() {
            self.pref_skip = Some(cx.prefs.bool(PREF_SKIP));
        }
        self.poll(ui.ctx(), cx);
        if !self.blocking(cx.gates) {
            return;
        }
        let step = *self.step.get_or_insert(if self.keys.exists() {
            Step::Unlock
        } else {
            Step::Choice
        });
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.set_max_width(560.0);
                panel_frame().inner_margin(24.0).show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        match step {
                            Step::Choice => self.show_choice(ui, cx),
                            Step::Create => self.show_create(ui, cx),
                            Step::Backup => self.show_backup(ui),
                            Step::Restore => self.show_restore(ui, cx),
                            Step::Import => self.show_import(ui, cx),
                            Step::Unlock => self.show_unlock(ui),
                            Step::Wizard => self.show_wizard(ui, cx),
                        }
                        if let Some(e) = &self.error {
                            common::error(ui, e);
                        }
                    });
                });
            });
        });
    }
}
