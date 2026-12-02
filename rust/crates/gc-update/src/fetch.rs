//! One update check: read the feed, pick the release's MSI and signature,
//! download, verify, and leave a verified MSI in the updates folder.

use crate::feed::{parse_version, Asset, Release};
use crate::net::{Net, Policy};
use crate::sign::{is_placeholder, parse_signature, verify_digest};
use crate::{failed, Refusal, UpdateError};
use semver::Version;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// File name prefix of downloaded installers in the updates folder.
const FILE_PREFIX: &str = "GoonCitizen-rs-";

/// What one check needs.
#[derive(Debug, Clone)]
pub struct Check {
    /// The release feed (GitHub "latest release" JSON).
    pub feed_url: String,
    /// This build's version.
    pub current: Version,
    /// Where verified downloads are kept (`<data>/updates`).
    pub dir: PathBuf,
    /// The Ed25519 public key; normally [`crate::RELEASE_PUBLIC_KEY`].
    pub public_key: [u8; 32],
    pub policy: Policy,
    /// Set to abandon a download at its next chunk (app shutdown).
    pub cancel: Option<Arc<AtomicBool>>,
}

/// A verified installer waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyUpdate {
    pub version: Version,
    /// `<dir>/GoonCitizen-rs-<version>.msi`
    pub msi: PathBuf,
    /// `<dir>/GoonCitizen-rs-<version>.msi.sig` (hex signature).
    pub sig: PathBuf,
    /// SHA-256 of the MSI as verified.
    pub sha256: [u8; 32],
}

impl ReadyUpdate {
    fn paths(dir: &Path, v: &Version) -> (PathBuf, PathBuf) {
        let msi = dir.join(format!("{FILE_PREFIX}{v}.msi"));
        let sig = dir.join(format!("{FILE_PREFIX}{v}.msi.sig"));
        (msi, sig)
    }
}

/// How a check ended when nothing was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The feed's latest release is this build.
    UpToDate { latest: Version },
    /// A newer release was downloaded and verified.
    Ready(ReadyUpdate),
}

fn user_agent(current: &Version) -> String {
    format!("GoonCitizen-rs/{current} (updater)")
}

/// An asset may live on the feed's own host, or on `github.com` when the
/// feed is GitHub's API.
fn asset_host_ok(feed_host: &str, asset_host: &str) -> bool {
    asset_host == feed_host || (feed_host == "api.github.com" && asset_host == "github.com")
}

fn check_asset(policy: &Policy, feed_host: &str, a: &Asset) -> Result<(), Refusal> {
    let (_, host) = policy.check_url(&a.browser_download_url)?;
    if asset_host_ok(feed_host, &host) {
        Ok(())
    } else {
        Err(Refusal::WrongHost(host))
    }
}

/// Run one check. `on_download` is called once, just before the MSI
/// download starts. Blocking: call it from a background thread.
pub fn check(c: &Check, on_download: &mut dyn FnMut(&Version)) -> Result<Outcome, UpdateError> {
    let (_, feed_host) = c.policy.check_url(&c.feed_url)?;
    let net = Net::new(c.policy.clone(), &user_agent(&c.current));
    let body = net.get_bytes(
        &c.feed_url,
        "application/vnd.github+json",
        "release feed",
        c.policy.max_feed_bytes,
    )?;
    let release = Release::from_json(&body)?;
    let latest = release.version()?;
    if latest == c.current {
        return Ok(Outcome::UpToDate { latest });
    }
    if latest < c.current {
        return Err(Refusal::Downgrade {
            offered: latest.to_string(),
            current: c.current.to_string(),
        }
        .into());
    }
    // Nothing can be verified with the placeholder: download nothing.
    if is_placeholder(&c.public_key) {
        return Err(Refusal::NoSigningKey.into());
    }
    let (msi, sig) = release.msi_and_signature()?;
    check_asset(&c.policy, &feed_host, msi)?;
    check_asset(&c.policy, &feed_host, sig)?;
    let cap = c.policy.max_msi_bytes;
    if msi.size > cap {
        return Err(Refusal::TooLarge {
            what: "MSI",
            limit: cap,
        }
        .into());
    }

    fs::create_dir_all(&c.dir).map_err(|e| failed("updates folder", e))?;
    let (msi_path, sig_path) = ReadyUpdate::paths(&c.dir, &latest);
    if let Some(r) = existing(&msi_path, &sig_path, &latest, &c.public_key) {
        return Ok(Outcome::Ready(r));
    }

    let sig_bytes = net.get_bytes(
        &sig.browser_download_url,
        "application/octet-stream",
        "signature",
        c.policy.max_sig_bytes,
    )?;
    let signature = parse_signature(&sig_bytes)
        .ok_or_else(|| Refusal::BadRelease("signature file is not 128 hex digits".into()))?;

    on_download(&latest);
    let part = c.dir.join(format!("{FILE_PREFIX}{latest}.msi.part"));
    let result = download_to(
        &net,
        &msi.browser_download_url,
        cap,
        &part,
        c.cancel.as_deref(),
    );
    let digest = match result {
        Ok(d) => d,
        Err(e) => {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
    };
    if let Err(r) = verify_digest(&c.public_key, &latest, &digest, &signature) {
        let _ = fs::remove_file(&part);
        return Err(r.into());
    }
    let placed = fs::write(&sig_path, format!("{}\n", hex::encode(signature)))
        .and_then(|_| fs::rename(&part, &msi_path));
    if let Err(e) = placed {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&sig_path);
        return Err(failed("saving the update", e));
    }
    remove_others(&c.dir, &[&msi_path, &sig_path]);
    Ok(Outcome::Ready(ReadyUpdate {
        version: latest,
        msi: msi_path,
        sig: sig_path,
        sha256: digest,
    }))
}

fn download_to(
    net: &Net,
    url: &str,
    cap: u64,
    part: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<[u8; 32], UpdateError> {
    let mut file = File::create(part).map_err(|e| failed("download file", e))?;
    let mut hasher = Sha256::new();
    net.get(url, "application/octet-stream", "MSI", cap, &mut |b| {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(std::io::Error::other("stopped"));
        }
        hasher.update(b);
        file.write_all(b)
    })?;
    file.sync_all().map_err(|e| failed("download file", e))?;
    Ok(hasher.finalize().into())
}

fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hasher.finalize().into());
        }
        hasher.update(&buf[..n]);
    }
}

/// A previously verified download for `v`, if it still verifies.
fn existing(msi: &Path, sig: &Path, v: &Version, key: &[u8; 32]) -> Option<ReadyUpdate> {
    if !msi.is_file() || !sig.is_file() {
        return None;
    }
    let sha256 = hash_file(msi).ok()?;
    let r = ReadyUpdate {
        version: v.clone(),
        msi: msi.to_path_buf(),
        sig: sig.to_path_buf(),
        sha256,
    };
    verify_ready(&r, key).ok().map(|_| r)
}

/// Re-check a ready update on disk: the MSI's bytes still hash to
/// `sha256`, and the signature file still verifies for its version.
/// Call this right before installing.
pub fn verify_ready(r: &ReadyUpdate, public_key: &[u8; 32]) -> Result<(), UpdateError> {
    let sig_bytes = fs::read(&r.sig).map_err(|e| failed("signature file", e))?;
    let signature = parse_signature(&sig_bytes).ok_or(Refusal::BadSignature)?;
    let digest = hash_file(&r.msi).map_err(|e| failed("installer file", e))?;
    if digest != r.sha256 {
        return Err(Refusal::BadSignature.into());
    }
    verify_digest(public_key, &r.version, &digest, &signature)?;
    Ok(())
}

/// At start: find a verified download newer than `current` left by an
/// earlier run. Older, unverifiable or partial files are deleted.
pub fn restore_ready(dir: &Path, current: &Version, public_key: &[u8; 32]) -> Option<ReadyUpdate> {
    let mut best: Option<ReadyUpdate> = None;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(v) = name
            .strip_prefix(FILE_PREFIX)
            .and_then(|s| s.strip_suffix(".msi"))
            .and_then(parse_version)
        else {
            continue;
        };
        if v <= *current || best.as_ref().is_some_and(|b| b.version >= v) {
            continue;
        }
        let (msi, sig) = ReadyUpdate::paths(dir, &v);
        if let Some(r) = existing(&msi, &sig, &v, public_key) {
            best = Some(r);
        }
    }
    match &best {
        Some(b) => remove_others(dir, &[&b.msi, &b.sig]),
        None => remove_others(dir, &[]),
    }
    best
}

/// Delete our own installer files in `dir` except `keep`.
fn remove_others(dir: &Path, keep: &[&Path]) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(FILE_PREFIX) && !keep.iter().any(|k| *k == path) {
            let _ = fs::remove_file(&path);
        }
    }
}
