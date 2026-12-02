//! Opt-in self-update for the GoonCitizen desktop app.
//!
//! - **Off by default.** Nothing runs until the user ticks "Check for
//!   updates" in Settings (or presses "Check now").
//! - **Feed.** A GitHub-style "latest release" JSON document, by default
//!   the fork's GitHub Releases ([`DEFAULT_FEED_URL`]); the URL is a setting.
//! - **Schedule.** [`Updater`] runs one background thread at low priority.
//!   The first automatic check waits [`INITIAL_DELAY`] after launch (the
//!   live feed comes first), then checks at most once a day
//!   ([`CHECK_INTERVAL`], remembered across launches in `state.json`), and
//!   defers while the host says the game is busy. "Check now" runs at once.
//! - **Verification.** A release must carry exactly one `.msi` asset and a
//!   detached signature `<msi>.sig`: an Ed25519 signature (hex) over
//!   [`signed_message`], which binds the version and the MSI's SHA-256. The
//!   public key is compiled in ([`RELEASE_PUBLIC_KEY`]); while it is the
//!   placeholder every update is refused (fail closed). Downgrades,
//!   non-https URLs, hosts other than the feed's (GitHub: `github.com`) and
//!   redirects anywhere but the same host or GitHub's asset CDN hosts are
//!   refused, and downloads are capped ([`Policy`]).
//! - **Apply.** A verified MSI waits in the data folder (`updates/`). The
//!   app shows "Update ready, restart to install"; only the user's click
//!   leads to [`launch_installer`] (`msiexec /i <msi> /qb`), after which the
//!   app exits. Nothing is ever installed silently.
//!
//! The `sign-release` binary in this crate makes keys and signatures; see
//! `rust/tools/sign-release`.

mod feed;
mod fetch;
mod install;
mod net;
mod priority;
mod sign;
mod updater;

#[cfg(test)]
mod tests;

pub use feed::{parse_version, Asset, Release};
pub use fetch::{check, restore_ready, verify_ready, Check, Outcome, ReadyUpdate};
pub use install::{install_command, launch_installer};
pub use net::Policy;
pub use semver::Version;
pub use sign::{
    generate_signing_key, is_placeholder, parse_key_hex, parse_signature, public_key_of,
    sign_digest, signed_message, verify_digest, SIGNATURE_DOMAIN,
};
pub use updater::{BusyFn, Status, StatusFn, Updater, UpdaterConfig};

use std::fmt;
use std::time::Duration;

/// Default release feed: the fork's latest GitHub release.
pub const DEFAULT_FEED_URL: &str =
    "https://api.github.com/repos/Neorion/star-citizen-live/releases/latest";

/// Placeholder release key: all zeros. Verification against it always
/// fails (checked explicitly, before any Ed25519 math).
pub const PLACEHOLDER_PUBLIC_KEY: [u8; 32] = [0; 32];

/// The Ed25519 public key release signatures are checked against.
///
/// TODO(release key): Neo decides who holds the private key (see
/// `rust/DECISIONS.md`, open item on the release signing key). Make one
/// with `sign-release keygen <file>` on the machine that will sign, keep
/// the private file off the repo, and paste the printed public key here.
/// Until then this is [`PLACEHOLDER_PUBLIC_KEY`] and every update is refused.
pub const RELEASE_PUBLIC_KEY: [u8; 32] = PLACEHOLDER_PUBLIC_KEY;

/// How long after launch the first automatic check may run.
pub const INITIAL_DELAY: Duration = Duration::from_secs(5 * 60);
/// Least time between two automatic checks.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// When the game is busy at check time, look again after this long.
pub const BUSY_RETRY: Duration = Duration::from_secs(15 * 60);

/// Sub-folder of the app data folder that holds downloads and `state.json`.
pub const UPDATES_DIR: &str = "updates";

/// Why a release was refused. A refusal is a security decision, not a
/// network hiccup: the release is not installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// This build has no release key yet ([`RELEASE_PUBLIC_KEY`] is the placeholder).
    NoSigningKey,
    /// The signature does not match the downloaded MSI and version.
    BadSignature,
    /// The feed offers a version older than this build.
    Downgrade { offered: String, current: String },
    /// A URL (feed, asset or redirect) is not https.
    NotHttps(String),
    /// A URL or redirect points at a host that is not allowed.
    WrongHost(String),
    /// A download is larger than its cap (declared or actual).
    TooLarge { what: &'static str, limit: u64 },
    /// More redirects than allowed.
    TooManyRedirects,
    /// The release document is unusable (no MSI, no signature, bad version...).
    BadRelease(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::NoSigningKey => {
                write!(f, "this build has no release signing key yet")
            }
            Refusal::BadSignature => write!(f, "the signature does not match"),
            Refusal::Downgrade { offered, current } => {
                write!(
                    f,
                    "the feed offers {offered}, older than this build ({current})"
                )
            }
            Refusal::NotHttps(u) => write!(f, "not an https address: {u}"),
            Refusal::WrongHost(h) => write!(f, "host not allowed: {h}"),
            Refusal::TooLarge { what, limit } => {
                write!(f, "{what} is larger than {} MiB", limit / (1024 * 1024))
            }
            Refusal::TooManyRedirects => write!(f, "too many redirects"),
            Refusal::BadRelease(why) => write!(f, "unusable release: {why}"),
        }
    }
}

/// Everything that can stop a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// Refused for a security reason; see [`Refusal`].
    Refused(Refusal),
    /// Network, server or disk trouble; the next check may succeed.
    Failed(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpdateError::Refused(r) => write!(f, "update refused: {r}"),
            UpdateError::Failed(m) => write!(f, "update check failed: {m}"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<Refusal> for UpdateError {
    fn from(r: Refusal) -> Self {
        UpdateError::Refused(r)
    }
}

pub(crate) fn failed(what: &str, e: impl fmt::Display) -> UpdateError {
    UpdateError::Failed(format!("{what}: {e}"))
}
