//! Finding Node and the app tree, and spawning the sidecar process.

use crate::client::ReportedPort;
use crate::config::{SidecarConfig, ENV_APP_DIR, ENV_NODE};
use crate::error::{BridgeError, Result};
use crate::secret::SidecarToken;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

/// Script the sidecar runs, relative to the app directory.
pub const ENTRY_SCRIPT: &str = "scripts/node.js";

/// Installed layout: folder next to the executable holding the bundled Node
/// runtime (`node/node.exe` on Windows).
pub const BUNDLED_NODE_DIR: &str = "node";
/// Installed layout: folder next to the executable holding the JS app tree
/// (`app/scripts/node.js`, `app/node_modules`, `app/assets`).
pub const BUNDLED_APP_DIR: &str = "app";

const OUTPUT_LINES_KEPT: usize = 40;

/// The Node binary: config, then `GC_SIDECAR_NODE`, then the bundled
/// runtime next to the executable (`node/node.exe`), then `PATH`.
pub fn locate_node(config: &SidecarConfig) -> Result<PathBuf> {
    if let Some(p) = &config.node {
        return if p.is_file() {
            Ok(p.clone())
        } else {
            Err(BridgeError::NodeNotFound)
        };
    }
    if let Some(p) = std::env::var_os(ENV_NODE).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(p);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(BridgeError::NodeNotFound)
        };
    }
    if let Some(p) = exe_dir().and_then(|d| bundled_node(&d)) {
        return Ok(p);
    }
    find_on_path(node_file_name(), std::env::var_os("PATH")).ok_or(BridgeError::NodeNotFound)
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// The bundled Node runtime in `exe_dir/node`, when it is there.
pub fn bundled_node(exe_dir: &Path) -> Option<PathBuf> {
    let p = exe_dir.join(BUNDLED_NODE_DIR).join(node_file_name());
    p.is_file().then_some(p)
}

fn node_file_name() -> &'static str {
    if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }
}

fn find_on_path(name: &str, path: Option<OsString>) -> Option<PathBuf> {
    std::env::split_paths(&path?)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// The JS app tree: config, then `GC_SIDECAR_APP_DIR`, then, in an installed
/// build, only `<exe dir>/app`; in a development build the nearest ancestor
/// of the executable or working directory holding `scripts/node.js` itself
/// or in its `app` folder.
pub fn locate_app_dir(config: &SidecarConfig) -> Result<PathBuf> {
    let explicit = config.app_dir.clone().or_else(|| {
        std::env::var_os(ENV_APP_DIR)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    if let Some(dir) = explicit {
        return if is_app_dir(&dir) {
            Ok(dir)
        } else {
            Err(BridgeError::AppDirNotFound)
        };
    }
    find_app_dir(exe_dir().as_deref(), std::env::current_dir().ok())
        .ok_or(BridgeError::AppDirNotFound)
}

/// An installed build (the bundled Node runtime sits next to the exe, as the
/// MSI lays it out) accepts only its own [`BUNDLED_APP_DIR`] folder, so a
/// missing install folder never makes it run a `scripts/node.js` planted in
/// a parent folder or the working folder (review finding 16). A development
/// build keeps the search from the exe's folder, then the working folder.
fn find_app_dir(exe_dir: Option<&Path>, cwd: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(exe) = exe_dir.filter(|d| bundled_node(d).is_some()) {
        let app = exe.join(BUNDLED_APP_DIR);
        return is_app_dir(&app).then_some(app);
    }
    find_app_dir_from(exe_dir.map(Path::to_path_buf).into_iter().chain(cwd))
}

/// The nearest ancestor of each start (in order) that is an app tree or
/// holds one in its [`BUNDLED_APP_DIR`] folder.
fn find_app_dir_from(starts: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    starts.into_iter().find_map(|start| {
        start.ancestors().find_map(|d| {
            let bundled = d.join(BUNDLED_APP_DIR);
            if is_app_dir(d) {
                Some(d.to_path_buf())
            } else if is_app_dir(&bundled) {
                Some(bundled)
            } else {
                None
            }
        })
    })
}

fn is_app_dir(dir: &Path) -> bool {
    dir.join(ENTRY_SCRIPT).is_file()
}

/// What the sidecar prints once its HTTP server is bound
/// (`LiveRelay._listenHttp`; sidecar mode always binds 127.0.0.1).
const LISTENING_PREFIX: &str = "[STAR-CITIZEN] listening on http://127.0.0.1:";

/// The port in the sidecar's own `listening on` line, if `line` is one.
pub(crate) fn listening_port(line: &str) -> Option<u16> {
    let rest = line.strip_prefix(LISTENING_PREFIX)?;
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    if !rest[end..].starts_with('/') {
        return None;
    }
    rest[..end].parse::<u16>().ok().filter(|p| *p != 0)
}

/// The last lines the sidecar printed (stdout and stderr), for error detail.
#[derive(Clone, Default)]
pub struct OutputTail(Arc<Mutex<VecDeque<String>>>);

impl OutputTail {
    fn push(&self, line: String) {
        let mut q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if q.len() == OUTPUT_LINES_KEPT {
            q.pop_front();
        }
        q.push_back(line);
    }

    /// The kept lines joined by newlines.
    pub fn text(&self) -> String {
        let q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        q.iter().cloned().collect::<Vec<_>>().join("\n")
    }

    /// The last kept line.
    pub fn last(&self) -> Option<String> {
        let q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        q.back().cloned()
    }
}

/// A spawned sidecar process.
pub struct Spawned {
    pub child: Child,
    /// Held open so the sidecar can notice our exit (stdin EOF).
    pub stdin: Option<ChildStdin>,
    pub output: OutputTail,
    /// The port this process reported on its own stdout (none until then,
    /// none again once its stdout ends). Requests go only there.
    pub port: ReportedPort,
}

/// Build the sidecar command line and environment. `port` is
/// `config.port`; without one the sidecar binds an ephemeral port (`PORT=0`)
/// and reports it (see [`listening_port`]).
pub fn command(
    config: &SidecarConfig,
    node: &Path,
    app_dir: &Path,
    port: Option<u16>,
    token: &SidecarToken,
) -> Command {
    let mut cmd = Command::new(node);
    cmd.args(&config.node_args)
        .arg(app_dir.join(ENTRY_SCRIPT))
        .current_dir(app_dir)
        // Identity comes only over loopback; never inherit one.
        .env_remove("FABRIC_XPRV")
        .env_remove("FABRIC_SEED")
        .env_remove("FABRIC_MNEMONIC")
        .env_remove("FABRIC_PASSWORD");
    for (k, v) in &config.extra_env {
        cmd.env(k, v);
    }
    cmd.env("SC_MODE", "sidecar")
        .env("SC_SIDECAR_TOKEN", token.as_str())
        .env("SC_SIDECAR_WATCH_STDIN", "1")
        .env("PORT", port.unwrap_or(0).to_string())
        .env("SC_SETTINGS_DIR", &config.data_dir);
    if let Some(p) = config.fabric_port {
        cmd.env("FABRIC_PORT", p.to_string());
    }
    if let Some(i) = &config.fabric_interface {
        cmd.env("FABRIC_INTERFACE", i);
    }
    if !config.fabric_enabled {
        cmd.env("SC_FABRIC", "0");
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    platform::configure(&mut cmd, config.low_priority);
    cmd
}

/// Spawn and start draining the output pipes.
pub fn spawn(mut cmd: Command) -> Result<Spawned> {
    let mut child = cmd.spawn().map_err(BridgeError::Spawn)?;
    let output = OutputTail::default();
    let port = ReportedPort::default();
    if let Some(out) = child.stdout.take() {
        drain(out, output.clone(), Some(port.clone()));
    }
    if let Some(err) = child.stderr.take() {
        drain(err, output.clone(), None);
    }
    let stdin = child.stdin.take();
    Ok(Spawned {
        child,
        stdin,
        output,
        port,
    })
}

/// Keep the last lines of `pipe`. For stdout (`port` given), the first
/// `listening on` line sets the process's port: only the child writes to
/// this pipe, so the port cannot come from another program. Later such
/// lines are ignored, and the port is cleared when the pipe ends (the
/// process exited), so nothing is sent to a port it no longer holds.
fn drain(pipe: impl Read + Send + 'static, tail: OutputTail, port: Option<ReportedPort>) {
    let spawned = thread::Builder::new()
        .name("gc-bridge-output".into())
        .spawn(move || {
            let mut reported = false;
            for line in BufReader::new(pipe).lines() {
                match line {
                    Ok(l) => {
                        if let (Some(cell), false) = (&port, reported) {
                            if let Some(p) = listening_port(&l) {
                                cell.set(p);
                                reported = true;
                            }
                        }
                        tail.push(l);
                    }
                    Err(_) => break,
                }
            }
            if let Some(cell) = &port {
                cell.clear();
            }
        });
    // If the thread cannot start, the pipe is dropped and the child sees
    // EPIPE on write; Node ignores that for stdout logging.
    drop(spawned);
}

/// Ask the process to stop without HTTP (SIGTERM on Unix; nothing on Windows).
pub fn terminate(child: &Child) {
    platform::terminate(child);
}

#[cfg(unix)]
mod platform {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    pub fn configure(cmd: &mut Command, low_priority: bool) {
        if low_priority {
            // SAFETY: runs in the forked child before exec; `nice` is a
            // plain syscall wrapper and async-signal-safe. Raising niceness
            // here (not after spawn) covers every thread Node later starts.
            unsafe {
                cmd.pre_exec(|| {
                    let _ = libc::nice(10);
                    Ok(())
                });
            }
        }
    }

    pub fn terminate(child: &Child) {
        if let Ok(pid) = libc::pid_t::try_from(child.id()) {
            // SAFETY: sends a signal to our own child's pid; no memory involved.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

    pub fn configure(cmd: &mut Command, low_priority: bool) {
        let mut flags = CREATE_NO_WINDOW;
        if low_priority {
            flags |= BELOW_NORMAL_PRIORITY_CLASS;
        }
        cmd.creation_flags(flags);
    }

    pub fn terminate(_child: &Child) {
        // No SIGTERM on Windows; the shutdown route is the graceful path.
    }
}

#[cfg(not(any(unix, windows)))]
mod platform {
    use std::process::{Child, Command};

    pub fn configure(_cmd: &mut Command, _low_priority: bool) {}

    pub fn terminate(_child: &Child) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_paths_must_exist() {
        let mut c = SidecarConfig::new("unused");
        c.node = Some(PathBuf::from("/definitely/not/here/node"));
        assert!(matches!(locate_node(&c), Err(BridgeError::NodeNotFound)));
        c.app_dir = Some(PathBuf::from("/definitely/not/here"));
        assert!(matches!(
            locate_app_dir(&c),
            Err(BridgeError::AppDirNotFound)
        ));
    }

    #[test]
    fn finds_app_dir_from_the_workspace() {
        // The crate lives inside the JS repo (rust/crates/gc-bridge).
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut c = SidecarConfig::new("unused");
        c.app_dir = manifest
            .ancestors()
            .find(|d| is_app_dir(d))
            .map(Path::to_path_buf);
        assert!(locate_app_dir(&c).is_ok());
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"").unwrap();
    }

    #[test]
    fn finds_the_installed_layout_next_to_the_exe() {
        // <install>/gc-app(.exe), <install>/node/node(.exe), <install>/app/scripts/node.js
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("GoonCitizen-rs");
        assert_eq!(bundled_node(&install), None);
        assert_eq!(find_app_dir_from([install.clone()]), None);

        touch(&install.join(BUNDLED_NODE_DIR).join(node_file_name()));
        touch(&install.join(BUNDLED_APP_DIR).join(ENTRY_SCRIPT));
        assert_eq!(
            bundled_node(&install),
            Some(install.join("node").join(node_file_name()))
        );
        assert_eq!(
            find_app_dir_from([install.clone()]),
            Some(install.join("app"))
        );
    }

    #[test]
    fn an_app_tree_itself_wins_over_its_app_folder() {
        // Development checkout: the repo root holds scripts/node.js and the
        // exe sits below it; an unrelated `app` folder must not take over.
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        touch(&repo.join(ENTRY_SCRIPT));
        touch(&repo.join(BUNDLED_APP_DIR).join("readme.txt"));
        let exe_dir = repo.join("rust").join("target").join("release");
        std::fs::create_dir_all(&exe_dir).unwrap();
        assert_eq!(find_app_dir_from([exe_dir]), Some(repo.clone()));

        // Two starts: the first that finds anything wins.
        let nowhere = tmp.path().join("nowhere");
        std::fs::create_dir_all(&nowhere).unwrap();
        let elsewhere = tmp.path().join("other");
        touch(&elsewhere.join(BUNDLED_APP_DIR).join(ENTRY_SCRIPT));
        // `nowhere` has no tree on its own path (its ancestors are tmp and
        // up, which hold none), so the second start decides.
        assert_eq!(
            find_app_dir_from([nowhere, elsewhere.clone()]),
            Some(elsewhere.join("app"))
        );
    }

    #[test]
    fn an_installed_build_accepts_only_its_own_app_folder() {
        // Review finding 16: with `<install>\app` missing, the search used to
        // climb to the drive root (or try the working folder) and run any
        // `scripts/node.js` it found there. An installed build (the bundled
        // Node runtime next to the exe) now accepts only `<install>/app`.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        touch(&root.join(BUNDLED_APP_DIR).join(ENTRY_SCRIPT)); // planted
        let cwd = root.join("somewhere");
        touch(&cwd.join(ENTRY_SCRIPT)); // planted in the working folder
        let install = root.join("Programs").join("GoonCitizen-rs");
        touch(&install.join(BUNDLED_NODE_DIR).join(node_file_name()));
        assert_eq!(find_app_dir(Some(&install), Some(cwd.clone())), None);

        touch(&install.join(BUNDLED_APP_DIR).join(ENTRY_SCRIPT));
        assert_eq!(
            find_app_dir(Some(&install), Some(cwd.clone())),
            Some(install.join("app"))
        );

        // A development build (no bundled Node) keeps the climbing search.
        let dev = root
            .join("checkout")
            .join("rust")
            .join("target")
            .join("debug");
        std::fs::create_dir_all(&dev).unwrap();
        assert_eq!(
            find_app_dir(Some(&dev), Some(cwd.clone())),
            Some(root.join("app"))
        );
        assert_eq!(find_app_dir(None, Some(cwd.clone())), Some(cwd));
    }

    #[test]
    fn output_tail_keeps_the_last_lines() {
        let t = OutputTail::default();
        for i in 0..100 {
            t.push(format!("line {i}"));
        }
        assert_eq!(t.last().as_deref(), Some("line 99"));
        assert_eq!(t.text().lines().count(), OUTPUT_LINES_KEPT);
    }

    #[test]
    fn reads_the_port_only_from_the_sidecars_own_line() {
        let line = "[STAR-CITIZEN] listening on http://127.0.0.1:49152/services/star-citizen (bind 127.0.0.1)";
        assert_eq!(listening_port(line), Some(49152));
        for not in [
            "",
            "listening on http://127.0.0.1:49152/services/star-citizen",
            "[STAR-CITIZEN] listening on http://localhost:49152/services/star-citizen",
            "[STAR-CITIZEN] listening on http://127.0.0.1:0/services/star-citizen",
            "[STAR-CITIZEN] listening on http://127.0.0.1:99999/services/star-citizen",
            "[STAR-CITIZEN] listening on http://127.0.0.1:49152",
            "[STAR-CITIZEN] listening on http://127.0.0.1:49152.5/x",
            "[STAR-CITIZEN] fabric peer listening on 7777 (id abc)",
            "x [STAR-CITIZEN] listening on http://127.0.0.1:49152/services/star-citizen",
        ] {
            assert_eq!(listening_port(not), None, "{not}");
        }
    }
}
