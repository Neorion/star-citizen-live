//! The identity on disk, shared by every screen of this crate.
//!
//! Holds only public parts in memory (pubkey, account, network, wallet
//! xpubs). Every operation that
//! touches the password or the key runs on a background [`Task`] and hands
//! back zeroizing buffers. The unlocked key itself lives in the shell (via
//! [`gc_screen::Action::Unlock`]), never here.

use crate::common::Task;
use crate::keyfile::{self, AccountRef, Blob, KeyError, KeyFile, Public, Secret, WalletXpubs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

/// Public facts about the stored identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub pubkey: String,
    /// Passport v2 account index; `None` in older files (account 0).
    pub account: Option<u32>,
    pub network: Option<String>,
    /// Wallet xpubs kept from a master-seed vault, if any.
    pub wallet: Option<WalletXpubs>,
    pub created_at: Option<String>,
    /// Every account this identity was used with; empty before a switch.
    pub accounts: Vec<AccountRef>,
}

impl From<&Blob> for Summary {
    fn from(b: &Blob) -> Self {
        Summary {
            pubkey: b.pubkey.clone(),
            account: b.account,
            network: b.network.clone(),
            wallet: b.wallet.clone(),
            created_at: b.created_at.clone(),
            accounts: b.accounts.clone(),
        }
    }
}

/// Where the keys live. Built once by `register_with`.
pub struct Keys {
    file: KeyFile,
    electron: Vec<PathBuf>,
    summary: Mutex<Option<Summary>>,
    /// Set by "Unlock…" elsewhere to bring the gate back.
    want_gate: AtomicBool,
    /// Account and network of a switch sent to the shell and not yet
    /// confirmed. The file follows only once the unlock succeeded.
    switching: Mutex<Option<(u32, String)>>,
}

/// The account a file is on: older files name none (account 0).
fn current(b: &Blob) -> AccountRef {
    AccountRef {
        account: b.account.unwrap_or(0),
        network: b.network.clone(),
        pubkey: b.pubkey.clone(),
        wallet: b.wallet.clone(),
    }
}

/// Networks an identity can be on (JS identity menu).
pub const NETWORKS: [&str; 4] = ["mainnet", "testnet", "signet", "regtest"];
/// The sidecar's network when a file names none.
pub const DEFAULT_NETWORK: &str = "regtest";
/// Largest hardened account index.
pub const ACCOUNT_MAX: u32 = 0x7fff_ffff;

pub fn same_account(a: &AccountRef, account: u32, network: &str) -> bool {
    a.account == account && a.network.as_deref().unwrap_or(DEFAULT_NETWORK) == network
}

/// Point the public fields at another account. The sealed secret is the
/// master key and stays untouched. Wallet xpubs belong to one account, so
/// they come from the list or are dropped.
fn point_at(b: &mut Blob, account: u32, network: String, pubkey: &str) {
    let old = current(b);
    if !b.accounts.iter().any(|a| {
        same_account(
            a,
            old.account,
            old.network.as_deref().unwrap_or(DEFAULT_NETWORK),
        )
    }) {
        b.accounts.push(old);
    }
    b.account = Some(account);
    b.wallet = b
        .accounts
        .iter()
        .find(|a| same_account(a, account, &network))
        .and_then(|a| a.wallet.clone());
    b.network = Some(network.clone());
    b.pubkey = pubkey.to_string();
    b.id = Some(pubkey.to_string());
    b.xpub = None;
    if !b
        .accounts
        .iter()
        .any(|a| same_account(a, account, &network))
    {
        b.accounts.push(current(b));
    }
}

/// The key for `Action::Unlock`, with the Passport v2 account and network
/// the key file names (`None` in older files: the sidecar's defaults).
pub struct UnlockedKey {
    pub xprv: Zeroizing<String>,
    pub account: Option<u32>,
    pub network: Option<String>,
}

impl UnlockedKey {
    fn new(xprv: Zeroizing<String>, blob: &Blob) -> Self {
        UnlockedKey {
            xprv,
            account: blob.account,
            network: blob.network.clone(),
        }
    }

    /// The shell action that unlocks with this key.
    pub fn into_action(self) -> gc_screen::Action {
        gc_screen::Action::Unlock {
            xprv: self.xprv,
            account: self.account,
            network: self.network,
            nickname: None,
        }
    }
}

/// What a finished key operation hands back.
pub type Unlocked = Result<UnlockedKey, KeyError>;

impl Keys {
    pub fn new(dir: PathBuf, electron: Vec<PathBuf>) -> Arc<Self> {
        let file = KeyFile::new(dir);
        let summary = file.load().ok().flatten().as_ref().map(Summary::from);
        Arc::new(Keys {
            file,
            electron,
            summary: Mutex::new(summary),
            want_gate: AtomicBool::new(false),
            switching: Mutex::new(None),
        })
    }

    pub fn summary(&self) -> Option<Summary> {
        self.summary.lock().ok().and_then(|g| g.clone())
    }
    pub fn exists(&self) -> bool {
        self.summary().is_some()
    }
    pub fn path(&self) -> PathBuf {
        self.file.path()
    }
    /// Electron identity files found at start (read only).
    pub fn electron_files(&self) -> &[PathBuf] {
        &self.electron
    }

    pub fn request_gate(&self) {
        self.want_gate.store(true, Ordering::Relaxed);
    }
    pub fn gate_requested(&self) -> bool {
        self.want_gate.load(Ordering::Relaxed)
    }
    pub fn clear_gate_request(&self) {
        self.want_gate.store(false, Ordering::Relaxed);
    }

    fn set_summary(&self, s: Option<Summary>) {
        if let Ok(mut g) = self.summary.lock() {
            *g = s;
        }
    }

    fn set_switching(&self, s: Option<(u32, String)>) {
        if let Ok(mut g) = self.switching.lock() {
            *g = s;
        }
    }

    /// Decrypt the stored key for another account and network. The file is
    /// not changed: call [`Keys::expect_switch`] when the key goes to the
    /// shell, and [`Keys::confirm_switch`] once the shell reports it in use.
    pub fn unlock_as(
        self: &Arc<Self>,
        ctx: &egui::Context,
        password: Zeroizing<String>,
        account: u32,
        network: String,
    ) -> Task<Unlocked> {
        let me = Arc::clone(self);
        Task::spawn(ctx, move || {
            let blob = me
                .file
                .load()?
                .ok_or(KeyError::Io("no identity stored".into()))?;
            Ok(UnlockedKey {
                xprv: keyfile::open(&blob, &password)?.xprv,
                account: Some(account),
                network: Some(network),
            })
        })
    }

    pub fn expect_switch(&self, account: u32, network: String) {
        self.set_switching(Some((account, network)));
    }

    /// The signed-in identity changed: `pubkey` is in use, or none. Writes
    /// a waiting switch to the key file. `Ok(true)` when it did.
    pub fn confirm_switch(&self, pubkey: Option<&str>) -> Result<bool, KeyError> {
        let waiting = self.switching.lock().ok().and_then(|mut g| g.take());
        let (Some((account, network)), Some(pubkey)) = (waiting, pubkey) else {
            return Ok(false);
        };
        let Some(mut blob) = self.file.load()? else {
            return Ok(false);
        };
        point_at(&mut blob, account, network, pubkey);
        self.file.save(&blob)?;
        self.set_summary(Some(Summary::from(&blob)));
        Ok(true)
    }

    /// Decrypt the stored key with `password`.
    pub fn unlock(
        self: &Arc<Self>,
        ctx: &egui::Context,
        password: Zeroizing<String>,
    ) -> Task<Unlocked> {
        self.set_switching(None);
        let me = Arc::clone(self);
        Task::spawn(ctx, move || {
            let blob = me
                .file
                .load()?
                .ok_or(KeyError::Io("no identity stored".into()))?;
            let xprv = keyfile::open(&blob, &password)?.xprv;
            Ok(UnlockedKey::new(xprv, &blob))
        })
    }

    /// Encrypt a new key (from the sidecar) and store it.
    pub fn store_new(
        self: &Arc<Self>,
        ctx: &egui::Context,
        secret: Secret,
        public: NewPublic,
        password: Zeroizing<String>,
        replace: bool,
    ) -> Task<Unlocked> {
        self.set_switching(None);
        let me = Arc::clone(self);
        Task::spawn(ctx, move || {
            if !replace && me.file.exists() {
                return Err(KeyError::Exists);
            }
            let blob = keyfile::seal(&secret, &public, &password, keyfile::now_iso())?;
            me.file.save(&blob)?;
            me.set_summary(Some(Summary::from(&blob)));
            Ok(UnlockedKey::new(secret.xprv, &blob))
        })
    }

    /// Import an identity file or backup from `path` (read only), keep a copy
    /// of the encrypted blob in our folder, and return the key.
    pub fn import(
        self: &Arc<Self>,
        ctx: &egui::Context,
        path: PathBuf,
        password: Zeroizing<String>,
        replace: bool,
    ) -> Task<Unlocked> {
        self.set_switching(None);
        let me = Arc::clone(self);
        Task::spawn(ctx, move || {
            if !replace && me.file.exists() {
                return Err(KeyError::Exists);
            }
            let (blob, secret) = keyfile::read_external(&path, &password)?;
            me.file.save(&blob)?;
            me.set_summary(Some(Summary::from(&blob)));
            Ok(UnlockedKey::new(secret.xprv, &blob))
        })
    }

    /// Re-check the password and return the recovery phrase and key.
    pub fn reveal(
        self: &Arc<Self>,
        ctx: &egui::Context,
        password: Zeroizing<String>,
    ) -> Task<Result<Secret, KeyError>> {
        let me = Arc::clone(self);
        Task::spawn(ctx, move || {
            let blob = me
                .file
                .load()?
                .ok_or(KeyError::Io("no identity stored".into()))?;
            keyfile::open(&blob, &password).map_err(|_| KeyError::WrongPassword)
        })
    }

    /// Re-check the password and write the encrypted backup into `dir`.
    pub fn export(
        self: &Arc<Self>,
        ctx: &egui::Context,
        password: Zeroizing<String>,
        dir: PathBuf,
    ) -> Task<Result<PathBuf, KeyError>> {
        let me = Arc::clone(self);
        Task::spawn(ctx, move || {
            let blob = me
                .file
                .load()?
                .ok_or(KeyError::Io("no identity stored".into()))?;
            keyfile::open(&blob, &password).map_err(|_| KeyError::WrongPassword)?;
            let path = dir.join(keyfile::backup_file_name(&blob));
            let body = keyfile::backup_json(&blob)?;
            std::fs::write(&path, body).map_err(|e| KeyError::Io(e.to_string()))?;
            Ok(path)
        })
    }

    /// Delete the stored identity.
    pub fn forget(self: &Arc<Self>, ctx: &egui::Context) -> Task<Result<bool, KeyError>> {
        self.set_switching(None);
        let me = Arc::clone(self);
        Task::spawn(ctx, move || {
            let removed = me.file.remove()?;
            me.set_summary(None);
            Ok(removed)
        })
    }
}

/// Public parts of a key made by the sidecar.
pub type NewPublic = Public;

/// Pull key material out of a sidecar `IdentityKeys` answer
/// (`{mnemonic, xprv, pubkey, id, account, network}`; Passport v2 has no
/// xpub).
pub fn secret_from(v: &serde_json::Value) -> Option<(Secret, NewPublic)> {
    let s = |k: &str| v.get(k).and_then(serde_json::Value::as_str);
    let xprv = s("xprv").filter(|x| !x.is_empty())?;
    let pubkey = s("pubkey").filter(|x| !x.is_empty())?;
    Some((
        Secret {
            xprv: Zeroizing::new(xprv.to_string()),
            mnemonic: s("mnemonic")
                .filter(|m| !m.is_empty())
                .map(|m| Zeroizing::new(m.to_string())),
        },
        NewPublic {
            pubkey: pubkey.to_string(),
            account: v
                .get("account")
                .and_then(serde_json::Value::as_u64)
                .and_then(|a| u32::try_from(a).ok()),
            network: s("network").filter(|n| !n.is_empty()).map(str::to_string),
            wallet: None,
        },
    ))
}

/// Wallet xpubs from a `MasterSeedVault` preview (`wallet.segwit.xpub`,
/// `wallet.standard.xpub`).
pub fn wallet_from_vault(vault: &serde_json::Value) -> Option<WalletXpubs> {
    let x = |k: &str| {
        vault["wallet"][k]["xpub"]
            .as_str()
            .filter(|x| !x.is_empty())
            .map(str::to_string)
    };
    let w = WalletXpubs {
        segwit: x("segwit"),
        standard: x("standard"),
    };
    (w.segwit.is_some() || w.standard.is_some()).then_some(w)
}
