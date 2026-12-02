//! `sign-release`: make the release signing key and sign an MSI for the
//! GoonCitizen-rs updater. See `rust/tools/sign-release` for the workflow.
//!
//! ```text
//! sign-release keygen <private-key-file>
//! sign-release sign   --key <private-key-file> --msi <file.msi> --version <x.y.z> [--out <file.msi.sig>]
//! sign-release verify --pubkey <64 hex> --msi <file.msi> --version <x.y.z> [--sig <file.msi.sig>]
//! ```
//!
//! The private key file is 64 hex digits (a 32-byte Ed25519 seed). Keep it
//! out of the repository and off shared drives. The signature file is 128
//! hex digits over `gc_update::signed_message` (version + SHA-256 of the
//! MSI); upload it next to the MSI as `<msi name>.sig`.

use gc_update::{
    parse_key_hex, parse_signature, parse_version, public_key_of, sign_digest, verify_digest,
};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  sign-release keygen <private-key-file>
  sign-release sign   --key <private-key-file> --msi <file.msi> --version <x.y.z> [--out <file.msi.sig>]
  sign-release verify --pubkey <64 hex digits> --msi <file.msi> --version <x.y.z> [--sig <file.msi.sig>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("keygen") => keygen(&args[1..]),
        Some("sign") => sign(&args[1..]),
        Some("verify") => verify(&args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sign-release: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `--name value` pairs.
fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn need(args: &[String], name: &str) -> Result<String, String> {
    flag(args, name).ok_or_else(|| format!("missing {name}\n{USAGE}"))
}

fn sha256_file(path: &Path) -> Result<[u8; 32], String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(h.finalize().into())
}

fn keygen(args: &[String]) -> Result<(), String> {
    let path = PathBuf::from(args.first().ok_or_else(|| USAGE.to_string())?);
    let seed = gc_update::generate_signing_key().map_err(|e| e.to_string())?;
    let text = zeroize::Zeroizing::new(format!("{}\n", hex::encode(&seed[..])));
    write_new_private(&path, text.as_bytes())?;
    let pk = public_key_of(&seed);
    println!(
        "Private key written to {} (keep it secret; never commit it).",
        path.display()
    );
    println!("Public key (hex): {}", hex::encode(pk));
    println!("Paste into rust/crates/gc-update/src/lib.rs:");
    let bytes: Vec<String> = pk.iter().map(|b| format!("0x{b:02x}")).collect();
    println!(
        "pub const RELEASE_PUBLIC_KEY: [u8; 32] = [{}];",
        bytes.join(", ")
    );
    Ok(())
}

/// Create `path` (never overwrite), readable by the owner only on Unix.
fn write_new_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(path)
        .map_err(|e| format!("{}: {e} (refusing to overwrite a key)", path.display()))?;
    f.write_all(bytes)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn sign(args: &[String]) -> Result<(), String> {
    let key_path = need(args, "--key")?;
    let msi = PathBuf::from(need(args, "--msi")?);
    let version = need(args, "--version")?;
    let version = parse_version(&version).ok_or_else(|| format!("bad version {version:?}"))?;
    let out = flag(args, "--out")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("{}.sig", msi.display())));
    let text = zeroize::Zeroizing::new(
        std::fs::read_to_string(&key_path).map_err(|e| format!("{key_path}: {e}"))?,
    );
    let seed = parse_key_hex(&text).ok_or("the key file is not 64 hex digits")?;
    let digest = sha256_file(&msi)?;
    let sig = sign_digest(&seed, &version, &digest);
    std::fs::write(&out, format!("{}\n", hex::encode(sig)))
        .map_err(|e| format!("{}: {e}", out.display()))?;
    println!("version {version}");
    println!("sha256  {}", hex::encode(digest));
    println!("signer  {}", hex::encode(public_key_of(&seed)));
    println!("wrote   {}", out.display());
    Ok(())
}

fn verify(args: &[String]) -> Result<(), String> {
    let pk_hex = need(args, "--pubkey")?;
    let msi = PathBuf::from(need(args, "--msi")?);
    let version = need(args, "--version")?;
    let version = parse_version(&version).ok_or_else(|| format!("bad version {version:?}"))?;
    let sig_path = flag(args, "--sig")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("{}.sig", msi.display())));
    let pk = parse_key_hex(&pk_hex).ok_or("--pubkey is not 64 hex digits")?;
    let sig_bytes = std::fs::read(&sig_path).map_err(|e| format!("{}: {e}", sig_path.display()))?;
    let sig = parse_signature(&sig_bytes).ok_or("the signature file is not 128 hex digits")?;
    let digest = sha256_file(&msi)?;
    verify_digest(&pk, &version, &digest, &sig).map_err(|r| r.to_string())?;
    println!("OK: {} is signed for version {version}", msi.display());
    Ok(())
}
