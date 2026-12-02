//! Errors from starting, talking to and stopping the sidecar.

use std::fmt;
use std::io;

/// Everything gc-bridge can fail with.
#[derive(Debug)]
pub enum BridgeError {
    /// No Node binary was found (config, `GC_SIDECAR_NODE`, or `PATH`).
    NodeNotFound,
    /// No JS app tree (a directory holding `scripts/node.js`) was found.
    AppDirNotFound,
    /// The process could not be spawned.
    Spawn(io::Error),
    /// The sidecar exited before it became healthy. Carries the last output lines.
    ExitedEarly { code: Option<i32>, output: String },
    /// The sidecar did not become healthy within the start timeout.
    StartTimeout { output: String },
    /// Loopback HTTP failed (connect, read, write, malformed reply).
    Http(String),
    /// The sidecar answered with a non-success status.
    Status { status: u16, message: String },
    /// The reply was not the JSON we expected.
    Json(serde_json::Error),
    /// Stop was requested while the operation waited.
    Stopped,
    /// The OS random source failed while making the token.
    Random(String),
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BridgeError::NodeNotFound => {
                write!(f, "Node.js not found (set GC_SIDECAR_NODE or the config)")
            }
            BridgeError::AppDirNotFound => write!(
                f,
                "sidecar app directory not found (set GC_SIDECAR_APP_DIR or the config)"
            ),
            BridgeError::Spawn(e) => write!(f, "could not start the sidecar: {e}"),
            BridgeError::ExitedEarly { code, output } => match code {
                Some(c) => write!(f, "sidecar exited with code {c} while starting: {output}"),
                None => write!(f, "sidecar was killed while starting: {output}"),
            },
            BridgeError::StartTimeout { output } => {
                write!(f, "sidecar did not become healthy in time: {output}")
            }
            BridgeError::Http(m) => write!(f, "sidecar HTTP: {m}"),
            BridgeError::Status { status, message } => {
                write!(f, "sidecar answered {status}: {message}")
            }
            BridgeError::Json(e) => write!(f, "sidecar reply: {e}"),
            BridgeError::Stopped => write!(f, "sidecar is stopping"),
            BridgeError::Random(m) => write!(f, "random source: {m}"),
        }
    }
}

impl std::error::Error for BridgeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BridgeError::Spawn(e) => Some(e),
            BridgeError::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for BridgeError {
    fn from(e: serde_json::Error) -> Self {
        BridgeError::Json(e)
    }
}

/// Short alias used across the crate.
pub type Result<T> = std::result::Result<T, BridgeError>;
