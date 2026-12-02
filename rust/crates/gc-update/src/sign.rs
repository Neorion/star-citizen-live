//! The release signature: Ed25519 over a short text that binds the version
//! and the MSI's SHA-256. Shared by the app (verify) and `sign-release`.

use crate::{Refusal, PLACEHOLDER_PUBLIC_KEY};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::Version;
use zeroize::Zeroizing;

/// First line of every signed message; changes only with the format.
pub const SIGNATURE_DOMAIN: &str = "GoonCitizen-rs release signature v1";

/// The bytes that are signed for `version` and an MSI whose SHA-256 is
/// `sha256`:
///
/// ```text
/// GoonCitizen-rs release signature v1
/// version 0.2.0
/// sha256 <64 lower-case hex digits>
/// ```
///
/// (each line ends with `\n`). Binding the version means a signed older
/// MSI cannot be re-labelled as a newer release.
pub fn signed_message(version: &Version, sha256: &[u8; 32]) -> Vec<u8> {
    format!(
        "{SIGNATURE_DOMAIN}\nversion {version}\nsha256 {}\n",
        hex::encode(sha256)
    )
    .into_bytes()
}

/// True for the all-zero placeholder key.
pub fn is_placeholder(public_key: &[u8; 32]) -> bool {
    *public_key == PLACEHOLDER_PUBLIC_KEY
}

/// Check `signature` for `version` and `sha256` against `public_key`.
/// Always refuses the placeholder key. Uses strict verification (rejects
/// weak keys and non-canonical signatures).
pub fn verify_digest(
    public_key: &[u8; 32],
    version: &Version,
    sha256: &[u8; 32],
    signature: &[u8; 64],
) -> Result<(), Refusal> {
    if is_placeholder(public_key) {
        return Err(Refusal::NoSigningKey);
    }
    let key = VerifyingKey::from_bytes(public_key).map_err(|_| Refusal::NoSigningKey)?;
    if key.is_weak() {
        return Err(Refusal::NoSigningKey);
    }
    let sig = Signature::from_bytes(signature);
    key.verify_strict(&signed_message(version, sha256), &sig)
        .map_err(|_| Refusal::BadSignature)
}

/// Sign `version` and `sha256` with a 32-byte Ed25519 seed (the private key).
pub fn sign_digest(seed: &[u8; 32], version: &Version, sha256: &[u8; 32]) -> [u8; 64] {
    let key = SigningKey::from_bytes(seed);
    key.sign(&signed_message(version, sha256)).to_bytes()
}

/// The public key for a 32-byte seed.
pub fn public_key_of(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

/// A fresh random seed from the operating system.
pub fn generate_signing_key() -> std::io::Result<Zeroizing<[u8; 32]>> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut seed[..]).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(seed)
}

/// Parse a key file's text: 64 hex digits (surrounding whitespace ignored).
pub fn parse_key_hex(text: &str) -> Option<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(text.trim(), &mut out[..]).ok()?;
    Some(out)
}

/// Parse a `.sig` file: 128 hex digits (surrounding whitespace ignored).
pub fn parse_signature(text: &[u8]) -> Option<[u8; 64]> {
    let text = std::str::from_utf8(text).ok()?;
    let mut out = [0u8; 64];
    hex::decode_to_slice(text.trim(), &mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: [u8; 32] = [7; 32];

    #[test]
    fn round_trip_and_tamper() {
        let v = Version::new(0, 2, 0);
        let digest = [9u8; 32];
        let pk = public_key_of(&SEED);
        let sig = sign_digest(&SEED, &v, &digest);
        assert_eq!(verify_digest(&pk, &v, &digest, &sig), Ok(()));
        let mut other = digest;
        other[0] ^= 1;
        assert_eq!(
            verify_digest(&pk, &v, &other, &sig),
            Err(Refusal::BadSignature)
        );
        assert_eq!(
            verify_digest(&pk, &Version::new(0, 3, 0), &digest, &sig),
            Err(Refusal::BadSignature),
            "the version is bound"
        );
    }

    #[test]
    fn placeholder_always_fails() {
        let v = Version::new(9, 9, 9);
        assert_eq!(
            verify_digest(&PLACEHOLDER_PUBLIC_KEY, &v, &[0; 32], &[0; 64]),
            Err(Refusal::NoSigningKey)
        );
    }

    #[test]
    fn message_shape() {
        let m = signed_message(&Version::new(1, 2, 3), &[0xab; 32]);
        let text = String::from_utf8(m).unwrap();
        assert!(text.starts_with("GoonCitizen-rs release signature v1\nversion 1.2.3\nsha256 abab"));
        assert!(text.ends_with("ab\n"));
    }

    #[test]
    fn parses_hex_files() {
        let k = parse_key_hex(&format!("{}\n", hex::encode(SEED))).unwrap();
        assert_eq!(*k, SEED);
        assert!(parse_key_hex("zz").is_none());
        let sig = [3u8; 64];
        assert_eq!(
            parse_signature(format!(" {}\r\n", hex::encode(sig)).as_bytes()),
            Some(sig)
        );
        assert!(parse_signature(b"00").is_none());
    }
}
