//! Finding Node and the app tree, and spawning the sidecar process.

use crate::config::{SidecarConfig, ENV_APP_DIR, ENV_NODE};
use crate::error::{BridgeError, Result};
use crate::secret::SidecarToken;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

/// Script the sidecar runs, relative to the app directory.
pub const ENTRY_SCRIPT: &str = "scripts/node.js";

const OUTPUT_LINES_KEPT: usize = 40;

/// The Node binary: config, then `GC_SIDECAR_NODE`, then `PATH`.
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
    find_on_path(node_file_name(), std::env::var_os("PATH")).ok_or(BridgeError::NodeNotFound)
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

/// The JS app tree: config, then `GC_SIDECAR_APP_DIR`, then the nearest
/// ancestor of the executable or working directory holding `scripts/node.js`.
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
    let starts = [
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf)),
        std::env::current_dir().ok(),
    ];
    starts
        .into_iter()
        .flatten()
        .find_map(|start| {
            start
                .ancestors()
                .find(|d| is_app_dir(d))
                .map(Path::to_path_buf)
        })
        .ok_or(BridgeError::AppDirNotFound)
}

fn is_app_dir(dir: &Path) -> bool {
    dir.join(ENTRY_SCRIPT).is_file()
}

/// A loopback port that was free a moment ago.
pub fn pick_free_port() -> Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| BridgeError::Http(format!("no free port: {e}")))?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| BridgeError::Http(format!("no free port: {e}")))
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
}

/// Build the sidecar command line and environment.
pub fn command(
    config: &SidecarConfig,
    node: &Path,
    app_dir: &Path,
    port: u16,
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
        .env("PORT", port.to_string())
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
    if let Some(out) = child.stdout.take() {
        drain(out, output.clone());
    }
    if let Some(err) = child.stderr.take() {
        drain(err, output.clone());
    }
    let stdin = child.stdin.take();
    Ok(Spawned {
        child,
        stdin,
        output,
    })
}

fn drain(pipe: impl Read + Send + 'static, tail: OutputTail) {
    let spawned = thread::Builder::new()
        .name("gc-bridge-output".into())
        .spawn(move || {
            for line in BufReader::new(pipe).lines() {
                match line {
                    Ok(l) => tail.push(l),
                    Err(_) => break,
                }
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
    fn free_port_is_nonzero() {
        assert_ne!(pick_free_port().unwrap(), 0);
    }
}
