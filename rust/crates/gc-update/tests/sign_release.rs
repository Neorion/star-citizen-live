//! The `sign-release` tool, run as a program with a throwaway key in a
//! temp folder: keygen, sign, verify, and the app-side check agrees.

use std::path::Path;
use std::process::Command;

fn tool(args: &[&str], dir: &Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_sign-release"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn keygen_sign_verify() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(d.join("app.msi"), b"installer bytes").unwrap();

    let (ok, out) = tool(&["keygen", "throwaway.key"], d);
    assert!(ok, "{out}");
    let pubkey = out
        .lines()
        .find_map(|l| l.strip_prefix("Public key (hex): "))
        .unwrap()
        .to_string();
    assert!(out.contains("pub const RELEASE_PUBLIC_KEY: [u8; 32] = [0x"));
    let (ok, _) = tool(&["keygen", "throwaway.key"], d);
    assert!(!ok, "never overwrites a key");

    let (ok, out) = tool(
        &[
            "sign",
            "--key",
            "throwaway.key",
            "--msi",
            "app.msi",
            "--version",
            "v0.2.0",
        ],
        d,
    );
    assert!(ok, "{out}");
    assert!(d.join("app.msi.sig").is_file());

    let verify = |version: &str| {
        tool(
            &[
                "verify",
                "--pubkey",
                &pubkey,
                "--msi",
                "app.msi",
                "--version",
                version,
            ],
            d,
        )
    };
    assert!(verify("0.2.0").0);
    assert!(!verify("0.3.0").0, "version is bound");

    // The library (what the app runs) accepts the same files.
    let pk = gc_update::parse_key_hex(&pubkey).unwrap();
    let sig = gc_update::parse_signature(&std::fs::read(d.join("app.msi.sig")).unwrap()).unwrap();
    let digest: [u8; 32] = {
        use sha2::Digest;
        sha2::Sha256::digest(b"installer bytes").into()
    };
    let v = gc_update::parse_version("0.2.0").unwrap();
    assert_eq!(gc_update::verify_digest(&pk, &v, &digest, &sig), Ok(()));

    std::fs::write(d.join("app.msi"), b"tampered").unwrap();
    assert!(!verify("0.2.0").0);
    assert!(!tool(&["sign"], d).0, "usage error");
}
