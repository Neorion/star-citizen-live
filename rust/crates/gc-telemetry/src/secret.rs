//! Where the telemetry passphrase is kept: the OS keychain.
//!
//! Windows Credential Manager, the macOS Keychain, or the Linux kernel
//! keyring (which forgets it at sign-out). Never a file, the settings JSON,
//! SQLite, a log line or a crash report.

use std::sync::Mutex;

use zeroize::Zeroizing;

/// The keychain entry's service name.
pub const SERVICE: &str = "GoonCitizen-rs";
/// The keychain entry's user name.
pub const ACCOUNT: &str = "game-telemetry";

/// A keychain failure, in words for Settings. It never holds the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretError(pub String);

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Load, save and forget the passphrase.
pub trait SecretStore: Send + Sync {
    /// `Ok(None)` when nothing is saved.
    fn load(&self) -> Result<Option<Zeroizing<String>>, SecretError>;
    fn save(&self, secret: &str) -> Result<(), SecretError>;
    /// Forgetting what isn't there is fine.
    fn forget(&self) -> Result<(), SecretError>;
}

/// The OS keychain.
#[derive(Debug, Default, Clone, Copy)]
pub struct Keychain;

impl Keychain {
    fn entry(&self) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(SERVICE, ACCOUNT).map_err(err)
    }
}

fn err(e: keyring::Error) -> SecretError {
    // keyring's messages name the platform failure, never the secret.
    SecretError(format!("The system keychain refused: {e}"))
}

impl SecretStore for Keychain {
    fn load(&self) -> Result<Option<Zeroizing<String>>, SecretError> {
        match self.entry()?.get_password() {
            Ok(s) => Ok(Some(Zeroizing::new(s))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(err(e)),
        }
    }
    fn save(&self, secret: &str) -> Result<(), SecretError> {
        self.entry()?.set_password(secret).map_err(err)
    }
    fn forget(&self) -> Result<(), SecretError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(err(e)),
        }
    }
}

/// An in-memory store, for tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<Option<Zeroizing<String>>>);

impl SecretStore for MemoryStore {
    fn load(&self) -> Result<Option<Zeroizing<String>>, SecretError> {
        Ok(self.0.lock().unwrap_or_else(|p| p.into_inner()).clone())
    }
    fn save(&self, secret: &str) -> Result<(), SecretError> {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(Zeroizing::new(secret.into()));
        Ok(())
    }
    fn forget(&self) -> Result<(), SecretError> {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trips() {
        let s = MemoryStore::default();
        assert_eq!(s.load().unwrap(), None);
        s.save("placeholder-pass").unwrap();
        assert_eq!(
            s.load().unwrap().as_deref().map(String::as_str),
            Some("placeholder-pass")
        );
        s.forget().unwrap();
        s.forget().unwrap();
        assert_eq!(s.load().unwrap(), None);
    }
}
