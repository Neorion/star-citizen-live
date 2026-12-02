//! `gc-app --version` and `gc-app --self-check`: no window, a few lines of
//! text, exit code 0 when everything needed is in place.
//!
//! The self-check is what the installer job in CI runs on the installed app,
//! and what a user can run to see why the Fabric screens are missing:
//!
//! 1. the app version and where the executable is;
//! 2. Node (`gc_bridge::locate_node`: config, `GC_SIDECAR_NODE`, the bundled
//!    `node/` folder, `PATH`) and its `--version`;
//! 3. the JS app tree (`gc_bridge::locate_app_dir`) with the four `@fabric`
//!    packages in its `node_modules`, the web `assets` folder and the map
//!    manifest;
//! 4. the sidecar itself: started with Fabric off in a temporary data
//!    folder, asked for its health, stopped. Nothing is written to the
//!    user's data folder.
//!
//! On Windows the release exe has no console, so print through a redirect:
//! `gc-app.exe --self-check > check.txt`.

use gc_bridge::{Sidecar, SidecarConfig};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The `@fabric` packages the sidecar loads, as pinned in `package.json`.
pub const FABRIC_PACKAGES: [&str; 4] = ["core", "http", "hub", "discord"];

/// What `main` should do instead of opening the window, from the arguments
/// (without the program name).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliCommand {
    Version,
    SelfCheck,
}

/// `--version` / `-V` or `--self-check`; anything else opens the window.
pub fn command_from_args<I, S>(args: I) -> Option<CliCommand>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    for a in args {
        match a.as_ref() {
            "--version" | "-V" => return Some(CliCommand::Version),
            "--self-check" => return Some(CliCommand::SelfCheck),
            _ => {}
        }
    }
    None
}

/// The version line, `gc-app <version>`.
pub fn version_line() -> String {
    format!("gc-app {}", env!("CARGO_PKG_VERSION"))
}

/// Options for [`run`]; [`Options::default`] is what `--self-check` does.
#[derive(Debug, Clone)]
pub struct Options {
    /// Sidecar settings; `node` and `app_dir` stay `None` to use the normal
    /// lookup. `data_dir` is replaced by a temporary folder.
    pub sidecar: SidecarConfig,
    /// Start and stop the sidecar (step 4).
    pub start_sidecar: bool,
}

impl Default for Options {
    fn default() -> Self {
        let mut sidecar = SidecarConfig::new(std::env::temp_dir());
        sidecar.fabric_enabled = false;
        sidecar.max_restarts = Some(0);
        sidecar.start_timeout = Duration::from_secs(90);
        Options {
            sidecar,
            start_sidecar: true,
        }
    }
}

/// Run the checks, writing one `name: result` line each. True when all pass.
pub fn run(out: &mut dyn Write, opts: &Options) -> bool {
    let mut ok = true;
    let mut line = |out: &mut dyn Write, pass: bool, text: String| {
        ok &= pass;
        let _ = writeln!(out, "{} {text}", if pass { "ok  " } else { "FAIL" });
    };
    let _ = writeln!(out, "{}", version_line());
    if let Ok(exe) = std::env::current_exe() {
        let _ = writeln!(out, "     exe: {}", exe.display());
    }

    let node = gc_bridge::locate_node(&opts.sidecar);
    match &node {
        Ok(p) => {
            let v = node_version(p);
            line(
                out,
                v.is_some(),
                format!(
                    "node: {} ({})",
                    p.display(),
                    v.as_deref().unwrap_or("does not run")
                ),
            );
        }
        Err(e) => line(out, false, format!("node: {e}")),
    }

    let app = gc_bridge::locate_app_dir(&opts.sidecar);
    match &app {
        Ok(dir) => {
            line(out, true, format!("app: {}", dir.display()));
            for pkg in FABRIC_PACKAGES {
                let found = fabric_version(dir, pkg);
                line(
                    out,
                    found.is_some(),
                    format!(
                        "@fabric/{pkg}: {}",
                        found.as_deref().unwrap_or("missing from node_modules")
                    ),
                );
            }
            let assets = dir.join("assets");
            line(
                out,
                assets.join("index.html").is_file(),
                format!("assets: {}", assets.display()),
            );
            line(
                out,
                assets.join("map").join("manifest.json").is_file(),
                "map manifest: assets/map/manifest.json".into(),
            );
        }
        Err(e) => line(out, false, format!("app: {e}")),
    }

    if opts.start_sidecar {
        match (&node, &app) {
            (Ok(n), Ok(a)) => {
                let (pass, text) = sidecar_round_trip(&opts.sidecar, n, a);
                line(out, pass, format!("sidecar: {text}"));
            }
            _ => line(out, false, "sidecar: not started (see above)".into()),
        }
    }
    let _ = writeln!(
        out,
        "{}",
        if ok {
            "self-check passed"
        } else {
            "self-check FAILED"
        }
    );
    ok
}

/// `node --version`, or `None` when it does not run.
fn node_version(node: &Path) -> Option<String> {
    let mut cmd = Command::new(node);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_window(&mut cmd);
    let out = cmd.output().ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !v.is_empty()).then_some(v)
}

#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

/// The `version` in `node_modules/@fabric/<pkg>/package.json`.
fn fabric_version(app_dir: &Path, pkg: &str) -> Option<String> {
    let p = app_dir
        .join("node_modules")
        .join("@fabric")
        .join(pkg)
        .join("package.json");
    let text = std::fs::read_to_string(p).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(v.get("version")?.as_str()?.to_string())
}

/// Start the sidecar in a temporary data folder, read its health, stop it.
fn sidecar_round_trip(base: &SidecarConfig, node: &Path, app: &Path) -> (bool, String) {
    let data = match TempDir::new() {
        Ok(d) => d,
        Err(e) => return (false, format!("no temporary folder: {e}")),
    };
    let mut cfg = base.clone();
    cfg.node = Some(node.to_path_buf());
    cfg.app_dir = Some(app.to_path_buf());
    cfg.data_dir = data.0.clone();
    let sidecar = match Sidecar::start(cfg, |_| {}) {
        Ok(s) => s,
        Err(e) => return (false, format!("did not start: {e}")),
    };
    let health = sidecar.health();
    let stopped = sidecar.stop();
    match (health, stopped) {
        (Ok(h), Ok(())) if h.ok => (
            true,
            format!(
                "started, healthy ({}), stopped",
                h.status.as_deref().unwrap_or("no status")
            ),
        ),
        (Ok(h), _) if !h.ok => (false, "answered but not ready".into()),
        (Err(e), _) => (false, format!("health check failed: {e}")),
        (_, Err(e)) => (false, format!("healthy, but did not stop cleanly: {e}")),
        _ => (false, "unexpected state".into()),
    }
}

/// A folder under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<TempDir> {
        // `RandomState` is seeded per process from the OS; with the pid and
        // the clock that is unique enough for a folder name.
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        let name = format!("gc-self-check-{}-{:016x}", std::process::id(), h.finish());
        let p = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&p)?;
        Ok(TempDir(p))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_command_flags() {
        assert_eq!(command_from_args(["--version"]), Some(CliCommand::Version));
        assert_eq!(command_from_args(["-V"]), Some(CliCommand::Version));
        assert_eq!(
            command_from_args(["--hidden", "--self-check"]),
            Some(CliCommand::SelfCheck)
        );
        assert_eq!(command_from_args(Vec::<String>::new()), None);
        assert_eq!(command_from_args(["--hidden"]), None);
        assert_eq!(
            version_line(),
            format!("gc-app {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn missing_pieces_fail_and_are_named() {
        let tmp = tempfile::tempdir().unwrap();
        let mut opts = Options::default();
        opts.sidecar.node = Some(tmp.path().join("no-node"));
        opts.sidecar.app_dir = Some(tmp.path().join("no-app"));
        let mut out = Vec::new();
        assert!(!run(&mut out, &opts));
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with(&version_line()), "{text}");
        assert!(text.contains("FAIL node:"), "{text}");
        assert!(text.contains("FAIL app:"), "{text}");
        assert!(text.contains("FAIL sidecar: not started"), "{text}");
        assert!(text.trim_end().ends_with("self-check FAILED"), "{text}");
    }

    /// A fake installed layout passes the file checks; Node must be real
    /// (on `PATH`), so the test skips itself without one.
    #[test]
    fn a_complete_layout_passes_the_file_checks() {
        let Some(node) = gc_bridge::locate_node(&SidecarConfig::new("unused")).ok() else {
            eprintln!("skipped: no node on PATH");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("app");
        let write = |rel: &str, body: &str| {
            let p = app.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        write("scripts/node.js", "");
        write("assets/index.html", "");
        write("assets/map/manifest.json", "{}");
        for pkg in FABRIC_PACKAGES {
            write(
                &format!("node_modules/@fabric/{pkg}/package.json"),
                r#"{"version":"0.1.0"}"#,
            );
        }
        let mut opts = Options::default();
        opts.sidecar.node = Some(node);
        opts.sidecar.app_dir = Some(app);
        opts.start_sidecar = false;
        let mut out = Vec::new();
        let ok = run(&mut out, &opts);
        let text = String::from_utf8(out).unwrap();
        assert!(ok, "{text}");
        assert!(text.contains("ok   @fabric/hub: 0.1.0"), "{text}");
        assert!(text.trim_end().ends_with("self-check passed"), "{text}");
    }
}
