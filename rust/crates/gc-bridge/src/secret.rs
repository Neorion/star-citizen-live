//! Secrets that cross the loopback boundary: the per-launch token and the
//! identity key. Neither is ever printed (`Debug` is redacted) and both are
//! zeroized when dropped.

use crate::error::{BridgeError, Result};
use std::fmt;
use zeroize::Zeroizing;

/// The per-launch token the sidecar requires in `X-Sidecar-Token`.
#[derive(Clone, PartialEq, Eq)]
pub struct SidecarToken(Zeroizing<String>);

impl SidecarToken {
    /// 32 random bytes from the OS, hex encoded (64 characters).
    pub fn generate() -> Result<Self> {
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::fill(bytes.as_mut()).map_err(|e| BridgeError::Random(e.to_string()))?;
        let mut hex = String::with_capacity(64);
        for b in bytes.iter() {
            hex.push(char::from_digit(u32::from(b >> 4), 16).unwrap_or('0'));
            hex.push(char::from_digit(u32::from(b & 0x0f), 16).unwrap_or('0'));
        }
        Ok(SidecarToken(Zeroizing::new(hex)))
    }

    /// Wrap a token made elsewhere (tests, or a caller that keeps its own).
    pub fn from_string(token: String) -> Self {
        SidecarToken(Zeroizing::new(token))
    }

    /// The token text, for the header and for gc-server's proxy.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SidecarToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SidecarToken(<redacted>)")
    }
}

/// The Fabric identity's master extended private key (`xprv`), handed to
/// the sidecar's `POST …/identity/session`, with the Passport v2 account
/// index and network when the key file names them (absent: account 0 and
/// the sidecar's default network). Zeroized on drop; never logged.
#[derive(Clone)]
pub struct IdentityKey {
    xprv: Zeroizing<String>,
    account: Option<u32>,
    network: Option<String>,
}

impl IdentityKey {
    /// Take ownership of the key text. The caller's `String` moves in, so
    /// no unzeroized copy is left behind by this call.
    pub fn new(xprv: String) -> Self {
        IdentityKey {
            xprv: Zeroizing::new(xprv),
            account: None,
            network: None,
        }
    }

    /// Unlock this account of the master (Passport v2 `account`).
    pub fn with_account(mut self, account: Option<u32>) -> Self {
        self.account = account;
        self
    }

    /// Unlock on this network (Passport v2 `network`); empty means default.
    pub fn with_network(mut self, network: Option<String>) -> Self {
        self.network = network.filter(|n| !n.trim().is_empty());
        self
    }

    pub fn account(&self) -> Option<u32> {
        self.account
    }

    pub fn network(&self) -> Option<&str> {
        self.network.as_deref()
    }

    pub(crate) fn expose(&self) -> &str {
        &self.xprv
    }
}

impl fmt::Debug for IdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityKey")
            .field("xprv", &"<redacted>")
            .field("account", &self.account)
            .field("network", &self.network)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_64_hex_and_unique() {
        let a = SidecarToken::generate().unwrap();
        let b = SidecarToken::generate().unwrap();
        assert_eq!(a.as_str().len(), 64);
        assert!(a.as_str().chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn debug_never_shows_secrets() {
        let t = SidecarToken::from_string("abc123secret".into());
        let k = IdentityKey::new("xprv-secret".into());
        assert!(!format!("{t:?}").contains("secret"));
        assert!(!format!("{k:?}").contains("secret"));
        let k = k.with_account(Some(2)).with_network(Some("testnet".into()));
        let d = format!("{k:?}");
        assert!(!d.contains("secret") && d.contains("testnet"));
        assert_eq!(k.account(), Some(2));
        assert_eq!(
            IdentityKey::new("x".into())
                .with_network(Some(" ".into()))
                .network(),
            None
        );
    }
}
