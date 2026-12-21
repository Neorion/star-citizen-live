//! The encrypted identity file.
//!
//! The format is the Electron app's own (`functions/identity.js`
//! `encryptIdentity`, version 1): the secret JSON `{mnemonic, xprv}` sealed
//! with AES-256-GCM under a key from scrypt (N = 16384, r = 8, p = 1, 32
//! bytes), every binary field hex, public fields (`pubkey`, `account`,
//! `network`, wallet xpubs) in the clear. That is app code, not Fabric code, and both parts are standard
//! (scrypt is RFC 7914, AES-GCM is NIST SP 800-38D), so the Rust app writes
//! exactly the same file. An Electron `identity.json` or `.enc.json` backup
//! therefore imports as is, and a backup made here opens in Electron.
//!
//! Version 2 (PBKDF2-SHA256, 210 000 rounds) is the Android app's format; it
//! is read for imports but never written.
//!
//! Fabric Passport v2: the secret `xprv` is the master key; `account` and
//! `network` pick the identity under it (absent in older files: account 0,
//! the sidecar's default network, which gives the same pubkey as before).
//! Older files also carry an `xpub`; it is kept when read but no longer
//! written or used. Upstream Electron now stores a `FabricAccountVault`
//! (sealed by `@fabric/core`), which this file does not read: such a file is
//! refused with a clear message, and the user restores from the seed.
//!
//! Nothing here derives keys from the seed: the public fields come from the
//! sidecar (Fabric code) and are stored as given.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// File name inside the identity folder (same as Electron's).
pub const FILE_NAME: &str = "identity.json";
/// Shortest password the app accepts (same as Electron's).
pub const MIN_PASSWORD: usize = 8;
/// `type` field of an exported backup file.
pub const BACKUP_TYPE: &str = "gooncitizen-identity-backup";

const SCRYPT_LOG_N: u8 = 14; // N = 16384
const SCRYPT_R: u32 = 8;
const SCRYPT_P: u32 = 1;
const KEY_LEN: usize = 32;
/// Refuse files that would make the KDF take minutes or gigabytes.
const MAX_SCRYPT_LOG_N: u8 = 20;
const MAX_PBKDF2_ROUNDS: u32 = 5_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kdf {
    pub algorithm: String,
    pub salt: String,
    #[serde(rename = "N", default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// The stored file. Public fields are readable without the password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blob {
    pub version: u32,
    pub kdf: Kdf,
    pub cipher: String,
    pub iv: String,
    pub tag: String,
    pub ciphertext: String,
    pub pubkey: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xpub: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "createdAt", default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// Passport v2 account index under the master key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<u32>,
    /// Wallet xpubs from a master-seed vault (public), so the wallet can be
    /// watched while locked. Unlocked, the sidecar uses its own keys.
    #[serde(
        rename = "walletXpubs",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub wallet: Option<WalletXpubs>,
    /// Account and network pairs this identity was used with (public), so
    /// the user finds the way back after a switch. Absent until the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<AccountRef>,
}

/// One identity under the master key: public facts only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRef {
    #[serde(default)]
    pub account: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    pub pubkey: String,
    #[serde(
        rename = "walletXpubs",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub wallet: Option<WalletXpubs>,
}

/// Public wallet keys of one account (`m/84'` SegWit and `m/44'` standard).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletXpubs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segwit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard: Option<String>,
}

/// Public facts about a key, stored in the clear next to the sealed secret.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Public {
    pub pubkey: String,
    pub account: Option<u32>,
    pub network: Option<String>,
    pub wallet: Option<WalletXpubs>,
}

/// The decrypted secret. Wiped on drop; never printed.
pub struct Secret {
    pub xprv: Zeroizing<String>,
    pub mnemonic: Option<Zeroizing<String>>,
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

#[derive(Serialize)]
struct SecretOut<'a> {
    mnemonic: Option<&'a str>,
    xprv: &'a str,
}

#[derive(Deserialize)]
struct SecretIn {
    #[serde(default)]
    mnemonic: Option<Zeroizing<String>>,
    xprv: Zeroizing<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// The password does not open the file (or the file was altered).
    WrongPassword,
    PasswordTooShort,
    /// Not an identity file, or a field is malformed.
    NotAnIdentity(String),
    /// A KDF or cipher this app does not read.
    Unsupported(String),
    Exists,
    Io(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::WrongPassword => {
                f.write_str("Could not decrypt the identity (wrong password or corrupted file).")
            }
            KeyError::PasswordTooShort => {
                write!(f, "Password must be at least {MIN_PASSWORD} characters.")
            }
            KeyError::NotAnIdentity(m) => write!(f, "Not a GoonCitizen identity file ({m})."),
            KeyError::Unsupported(m) => write!(f, "Unsupported identity file: {m}."),
            KeyError::Exists => {
                f.write_str("An identity already exists. Forget it first, or choose replace.")
            }
            KeyError::Io(m) => write!(f, "Could not read or write the identity file: {m}"),
        }
    }
}

impl std::error::Error for KeyError {}

fn unhex(field: &str, s: &str) -> Result<Vec<u8>, KeyError> {
    hex::decode(s).map_err(|_| KeyError::NotAnIdentity(format!("{field} is not hex")))
}

fn random<const N: usize>() -> Result<[u8; N], KeyError> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| KeyError::Io(format!("no OS randomness: {e}")))?;
    Ok(b)
}

fn derive_key(kdf: &Kdf, password: &str) -> Result<Zeroizing<[u8; KEY_LEN]>, KeyError> {
    let salt = unhex("kdf.salt", &kdf.salt)?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    match kdf.algorithm.as_str() {
        "scrypt" => {
            let n = kdf.n.unwrap_or(1 << SCRYPT_LOG_N);
            if n < 2 || !n.is_power_of_two() {
                return Err(KeyError::Unsupported(
                    "scrypt N must be a power of two".into(),
                ));
            }
            let log_n = n.trailing_zeros() as u8;
            if log_n > MAX_SCRYPT_LOG_N {
                return Err(KeyError::Unsupported("scrypt N too large".into()));
            }
            let (r, p) = (kdf.r.unwrap_or(SCRYPT_R), kdf.p.unwrap_or(SCRYPT_P));
            if r == 0 || p == 0 || u64::from(r) * u64::from(p) > 64 {
                return Err(KeyError::Unsupported("scrypt r or p out of range".into()));
            }
            let params = scrypt::Params::new(log_n, r, p, KEY_LEN)
                .map_err(|_| KeyError::Unsupported("scrypt parameters".into()))?;
            scrypt::scrypt(password.as_bytes(), &salt, &params, &mut key[..])
                .map_err(|_| KeyError::Unsupported("scrypt output length".into()))?;
        }
        "pbkdf2" => {
            let rounds = kdf.iterations.unwrap_or(0);
            if rounds == 0 || rounds > MAX_PBKDF2_ROUNDS {
                return Err(KeyError::Unsupported("PBKDF2 iteration count".into()));
            }
            if kdf.hash.as_deref().unwrap_or("SHA-256") != "SHA-256" {
                return Err(KeyError::Unsupported("PBKDF2 hash".into()));
            }
            pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), &salt, rounds, &mut key[..]);
        }
        other => return Err(KeyError::Unsupported(format!("KDF {other}"))),
    }
    Ok(key)
}

/// Seal `secret` with `password` (version 1: scrypt + AES-256-GCM). Slow on
/// purpose (about 16 MiB and a few hundred ms): call it off the UI thread.
pub fn seal(
    secret: &Secret,
    public: &Public,
    password: &str,
    created_at: String,
) -> Result<Blob, KeyError> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(KeyError::PasswordTooShort);
    }
    let salt: [u8; 16] = random()?;
    let iv: [u8; 12] = random()?;
    let kdf = Kdf {
        algorithm: "scrypt".into(),
        salt: hex::encode(salt),
        n: Some(1 << SCRYPT_LOG_N),
        r: Some(SCRYPT_R),
        p: Some(SCRYPT_P),
        iterations: None,
        hash: None,
    };
    let key = derive_key(&kdf, password)?;
    let mut plain = Zeroizing::new(Vec::with_capacity(256));
    serde_json::to_writer(
        &mut *plain,
        &SecretOut {
            mnemonic: secret.mnemonic.as_deref().map(String::as_str),
            xprv: secret.xprv.as_str(),
        },
    )
    .map_err(|e| KeyError::Io(e.to_string()))?;
    let cipher =
        Aes256Gcm::new_from_slice(&key[..]).map_err(|_| KeyError::Io("cipher key".into()))?;
    let mut sealed = cipher
        .encrypt(
            Nonce::from_slice(&iv),
            Payload {
                msg: &plain,
                aad: &[],
            },
        )
        .map_err(|_| KeyError::Io("encryption failed".into()))?;
    // aes-gcm appends the 16-byte tag; the file keeps it apart.
    let tag = sealed.split_off(sealed.len() - 16);
    Ok(Blob {
        version: 1,
        kdf,
        cipher: "aes-256-gcm".into(),
        iv: hex::encode(iv),
        tag: hex::encode(tag),
        ciphertext: hex::encode(sealed),
        pubkey: public.pubkey.clone(),
        xpub: None,
        id: Some(public.pubkey.clone()),
        created_at: Some(created_at),
        network: public.network.clone(),
        account: public.account,
        wallet: public.wallet.clone(),
        accounts: Vec::new(),
    })
}

/// Open a blob (version 1 or 2). Slow: call it off the UI thread.
pub fn open(blob: &Blob, password: &str) -> Result<Secret, KeyError> {
    if blob.cipher != "aes-256-gcm" {
        return Err(KeyError::Unsupported(format!("cipher {}", blob.cipher)));
    }
    let iv = unhex("iv", &blob.iv)?;
    if iv.len() != 12 {
        return Err(KeyError::NotAnIdentity("iv must be 12 bytes".into()));
    }
    let tag = unhex("tag", &blob.tag)?;
    if tag.len() != 16 {
        return Err(KeyError::NotAnIdentity("tag must be 16 bytes".into()));
    }
    let mut packed = unhex("ciphertext", &blob.ciphertext)?;
    packed.extend_from_slice(&tag);
    let key = derive_key(&blob.kdf, password)?;
    let cipher = Aes256Gcm::new_from_slice(&key[..]).map_err(|_| KeyError::WrongPassword)?;
    let plain = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(&iv),
                Payload {
                    msg: &packed,
                    aad: &[],
                },
            )
            .map_err(|_| KeyError::WrongPassword)?,
    );
    let s: SecretIn = serde_json::from_slice(&plain).map_err(|_| KeyError::WrongPassword)?;
    if s.xprv.trim().is_empty() {
        return Err(KeyError::NotAnIdentity("no key inside".into()));
    }
    Ok(Secret {
        xprv: s.xprv,
        mnemonic: s.mnemonic.filter(|m| !m.trim().is_empty()),
    })
}

/// Parse an identity file or an exported backup (the `type` field is ignored).
pub fn parse(bytes: &[u8]) -> Result<Blob, KeyError> {
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) {
        if v["type"] == "FabricAccountVault" {
            return Err(KeyError::Unsupported(
                "it is a newer GoonCitizen account vault; restore from your seed phrase instead"
                    .into(),
            ));
        }
    }
    let b: Blob =
        serde_json::from_slice(bytes).map_err(|e| KeyError::NotAnIdentity(e.to_string()))?;
    if b.ciphertext.is_empty() || b.pubkey.is_empty() {
        return Err(KeyError::NotAnIdentity(
            "missing ciphertext or pubkey".into(),
        ));
    }
    Ok(b)
}

/// A backup file's JSON: the blob plus `type`.
pub fn backup_json(blob: &Blob) -> Result<Vec<u8>, KeyError> {
    let mut v = serde_json::to_value(blob).map_err(|e| KeyError::Io(e.to_string()))?;
    if let Some(o) = v.as_object_mut() {
        o.insert("type".into(), BACKUP_TYPE.into());
    }
    let mut out = serde_json::to_vec_pretty(&v).map_err(|e| KeyError::Io(e.to_string()))?;
    out.push(b'\n');
    Ok(out)
}

/// Backup file name, as Electron names it.
pub fn backup_file_name(blob: &Blob) -> String {
    let pk: String = blob.pubkey.chars().take(8).collect();
    format!("gooncitizen-identity-{pk}.enc.json")
}

/// The encrypted identity in one folder.
#[derive(Debug, Clone)]
pub struct KeyFile {
    dir: PathBuf,
}

impl KeyFile {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        KeyFile { dir: dir.into() }
    }
    pub fn path(&self) -> PathBuf {
        self.dir.join(FILE_NAME)
    }
    pub fn exists(&self) -> bool {
        self.path().is_file()
    }
    /// The stored blob; `Ok(None)` when there is none.
    pub fn load(&self) -> Result<Option<Blob>, KeyError> {
        match std::fs::read(self.path()) {
            Ok(b) => parse(&b).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(KeyError::Io(e.to_string())),
        }
    }
    /// Write the blob (owner-only on Unix), replacing any file atomically.
    pub fn save(&self, blob: &Blob) -> Result<(), KeyError> {
        let io = |e: std::io::Error| KeyError::Io(e.to_string());
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        let mut body = serde_json::to_vec_pretty(blob).map_err(|e| KeyError::Io(e.to_string()))?;
        body.push(b'\n');
        let tmp = self.dir.join(format!("{FILE_NAME}.tmp"));
        write_private(&tmp, &body).map_err(io)?;
        std::fs::rename(&tmp, self.path()).map_err(io)
    }
    /// Delete the stored identity. True when a file was removed.
    pub fn remove(&self) -> Result<bool, KeyError> {
        match std::fs::remove_file(self.path()) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(KeyError::Io(e.to_string())),
        }
    }
}

fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(body)?;
    f.sync_all()
}

/// Read an identity file from anywhere (Electron's folder, a backup), read
/// only, and check the password opens it.
pub fn read_external(path: &Path, password: &str) -> Result<(Blob, Secret), KeyError> {
    let meta = std::fs::metadata(path).map_err(|e| KeyError::Io(e.to_string()))?;
    if meta.len() > 1 << 20 {
        return Err(KeyError::NotAnIdentity("file is too large".into()));
    }
    let bytes = std::fs::read(path).map_err(|e| KeyError::Io(e.to_string()))?;
    let blob = parse(&bytes)?;
    let secret = open(&blob, password)?;
    Ok((blob, secret))
}

/// Where the Electron app keeps `identity.json` (`app.getPath('userData')`).
/// Electron names that folder after the app: `GoonCitizen` in a packaged
/// build (inferred from `build.productName`), `@rsi/star-citizen` from a
/// source checkout (`package.json` name). Only folders holding the file are
/// returned. Read only: the Rust app never writes there.
pub fn electron_identity_files() -> Vec<PathBuf> {
    electron_user_data_dirs()
        .into_iter()
        .map(|d| d.join(FILE_NAME))
        .filter(|p| p.is_file())
        .collect()
}

/// The Electron app's `userData` folders, newest name first (`appData`
/// plus its product name). Nothing is read here.
pub fn electron_user_data_dirs() -> Vec<PathBuf> {
    let Some(base) = app_data_base() else {
        return Vec::new();
    };
    vec![
        base.join("GoonCitizen"),
        base.join("@rsi").join("star-citizen"),
    ]
}

/// Electron's `appData`: `%APPDATA%`, `~/Library/Application Support`, or
/// `$XDG_CONFIG_HOME` / `~/.config`.
fn app_data_base() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    }
}

/// Default identity folder of the Rust app when the shell does not pass one:
/// `$GC_DATA_DIR/identity`, else `<appData>/GoonCitizen-rs/identity`. Never
/// the Electron folder.
pub fn default_identity_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("GC_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(d).join("identity");
    }
    app_data_base()
        .unwrap_or_else(std::env::temp_dir)
        .join("GoonCitizen-rs")
        .join("identity")
}

/// ISO 8601 UTC timestamp for `createdAt`, without a date crate.
pub fn now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

    fn expected() -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(format!("{FIX}/expected.json")).unwrap()).unwrap()
    }

    #[test]
    fn scrypt_matches_rfc7914_vector() {
        // RFC 7914 section 12, third vector (first 32 bytes of the 64).
        let p = scrypt::Params::new(14, 8, 1, 32).unwrap();
        let mut out = [0u8; 32];
        scrypt::scrypt(b"pleaseletmein", b"SodiumChloride", &p, &mut out).unwrap();
        assert_eq!(
            hex::encode(out),
            "7023bdcb3afd7348461c06cd81fd38ebfda8fbba904f8e3ea9b543f6545da1f2"
        );
    }

    #[test]
    fn opens_the_electron_file_made_by_the_js_code() {
        let e = expected();
        let pw = e["password"].as_str().unwrap();
        let blob = parse(&std::fs::read(format!("{FIX}/electron-identity.json")).unwrap()).unwrap();
        assert_eq!(blob.pubkey, e["pubkey"].as_str().unwrap());
        let s = open(&blob, pw).unwrap();
        assert_eq!(s.xprv.as_str(), e["xprv"].as_str().unwrap());
        assert_eq!(
            s.mnemonic.as_deref().map(String::as_str),
            e["mnemonic"].as_str()
        );
        assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
    }

    #[test]
    fn opens_backup_and_android_v2_files() {
        let e = expected();
        let pw = e["password"].as_str().unwrap();
        for f in ["electron-backup.enc.json", "android-identity-v2.json"] {
            let blob = parse(&std::fs::read(format!("{FIX}/{f}")).unwrap()).unwrap();
            assert_eq!(
                open(&blob, pw).unwrap().xprv.as_str(),
                e["xprv"].as_str().unwrap(),
                "{f}"
            );
        }
    }

    #[test]
    fn wrong_password_fails_cleanly() {
        let blob = parse(&std::fs::read(format!("{FIX}/electron-identity.json")).unwrap()).unwrap();
        assert_eq!(
            open(&blob, "not-the-password").unwrap_err(),
            KeyError::WrongPassword
        );
        let mut bad = blob.clone();
        bad.tag = "00".repeat(16);
        assert_eq!(
            open(&bad, expected()["password"].as_str().unwrap()).unwrap_err(),
            KeyError::WrongPassword
        );
        let mut huge = blob;
        huge.kdf.n = Some(1 << 30);
        assert!(matches!(open(&huge, "x"), Err(KeyError::Unsupported(_))));
    }

    #[test]
    fn seal_round_trips_and_writes_the_electron_shape() {
        let e = expected();
        let secret = Secret {
            xprv: Zeroizing::new(e["xprv"].as_str().unwrap().into()),
            mnemonic: Some(Zeroizing::new(e["mnemonic"].as_str().unwrap().into())),
        };
        let short = Public {
            pubkey: "02ab".into(),
            ..Public::default()
        };
        assert_eq!(
            seal(&secret, &short, "short", now_iso()).unwrap_err(),
            KeyError::PasswordTooShort
        );
        let public = Public {
            pubkey: e["pubkey"].as_str().unwrap().into(),
            account: Some(0),
            network: Some("regtest".into()),
            wallet: Some(WalletXpubs {
                segwit: Some("xpub-segwit-test".into()),
                standard: None,
            }),
        };
        let blob = seal(&secret, &public, "test-password-only", now_iso()).unwrap();
        let v = serde_json::to_value(&blob).unwrap();
        assert_eq!(v["account"], 0);
        assert_eq!(v["network"], "regtest");
        assert_eq!(v["walletXpubs"]["segwit"], "xpub-segwit-test");
        assert!(v.get("xpub").is_none());
        assert_eq!(v["kdf"]["N"], 16384);
        assert_eq!(v["kdf"]["algorithm"], "scrypt");
        assert_eq!(v["cipher"], "aes-256-gcm");
        assert!(v.get("xprv").is_none() && v.get("mnemonic").is_none());
        assert!(!String::from_utf8_lossy(&serde_json::to_vec(&blob).unwrap()).contains("abandon"));

        let dir = tempfile::tempdir().unwrap();
        let kf = KeyFile::new(dir.path().join("identity"));
        assert!(kf.load().unwrap().is_none());
        kf.save(&blob).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(kf.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let back = kf.load().unwrap().unwrap();
        assert_eq!(back, blob);
        let s = open(&back, "test-password-only").unwrap();
        assert_eq!(s.xprv.as_str(), e["xprv"].as_str().unwrap());
        assert_eq!(
            open(&back, "wrong-password").unwrap_err(),
            KeyError::WrongPassword
        );
        let bk = backup_json(&back).unwrap();
        let reparsed = parse(&bk).unwrap();
        assert_eq!(reparsed, back);
        assert!(backup_file_name(&back).starts_with("gooncitizen-identity-02df008d"));
        assert!(kf.remove().unwrap());
        assert!(!kf.remove().unwrap());
    }

    #[test]
    fn old_files_without_account_still_load_and_vaults_are_refused() {
        let blob = parse(&std::fs::read(format!("{FIX}/electron-identity.json")).unwrap()).unwrap();
        assert_eq!(blob.account, None);
        assert_eq!(blob.wallet, None);
        // The old public xpub is kept as read.
        assert_eq!(blob.xpub.as_deref(), expected()["xpub"].as_str());
        let vault = br#"{"type":"FabricAccountVault","v":2,"seal":{},"current":{},"accounts":{}}"#;
        assert!(matches!(parse(vault), Err(KeyError::Unsupported(m)) if m.contains("seed phrase")));
    }

    #[test]
    fn iso_dates() {
        let s = now_iso();
        assert_eq!(s.len(), 24);
        assert!(s.ends_with('Z') && s.starts_with("20"));
    }
}
