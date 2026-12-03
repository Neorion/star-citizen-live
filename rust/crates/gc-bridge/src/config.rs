//! How to start the sidecar.

use std::path::PathBuf;
use std::time::Duration;

/// Environment variable naming the Node binary, used when the config has none.
pub const ENV_NODE: &str = "GC_SIDECAR_NODE";
/// Environment variable naming the JS app directory, used when the config has none.
pub const ENV_APP_DIR: &str = "GC_SIDECAR_APP_DIR";

/// Everything [`crate::Sidecar::start`] needs. Build with
/// [`SidecarConfig::new`] and change the fields you care about.
#[derive(Debug, Clone)]
pub struct SidecarConfig {
    /// Node binary. `None`: `GC_SIDECAR_NODE`, then the bundled
    /// `node/node.exe` next to the executable, then `node` on `PATH`.
    pub node: Option<PathBuf>,
    /// JS app tree (holds `scripts/node.js` and `node_modules`). `None`:
    /// `GC_SIDECAR_APP_DIR`, then the nearest ancestor of the executable or
    /// the working directory that holds `scripts/node.js`, itself or in its
    /// `app` folder (the installed layout).
    pub app_dir: Option<PathBuf>,
    /// Data directory passed as `SC_SETTINGS_DIR` (the sidecar nests
    /// `gooncitizen/` under it). Keep it apart from the Electron app's.
    pub data_dir: PathBuf,
    /// Loopback HTTP port. `None` (the default): `PORT=0`, so the sidecar
    /// binds an ephemeral port, a new one at each restart. Either way the
    /// bridge talks only to the port the sidecar reports on its stdout.
    pub port: Option<u16>,
    /// Fabric peer TCP port (`FABRIC_PORT`). `None`: the sidecar default (7777).
    pub fabric_port: Option<u16>,
    /// Fabric peer bind address (`FABRIC_INTERFACE`). `None`: the sidecar
    /// default (all interfaces). `127.0.0.1` makes the peer outbound-only.
    pub fabric_interface: Option<String>,
    /// Run the Fabric peer at all (`SC_FABRIC=0` when false).
    pub fabric_enabled: bool,
    /// Extra arguments for Node before the script (e.g. `--max-old-space-size=512`).
    pub node_args: Vec<String>,
    /// Extra environment for the sidecar (e.g. `SC_BITCOIN=1`, `SC_DOCUMENTS=1`).
    pub extra_env: Vec<(String, String)>,
    /// Start at below-normal priority (nice 10 on Unix,
    /// `BELOW_NORMAL_PRIORITY_CLASS` on Windows).
    pub low_priority: bool,
    /// How long a launch may take to report healthy.
    pub start_timeout: Duration,
    /// How long [`crate::Sidecar::stop`] waits after the shutdown request before killing.
    pub stop_timeout: Duration,
    /// How often a running sidecar is health-checked.
    pub health_interval: Duration,
    /// Consecutive failed health checks before the sidecar is restarted.
    pub health_failures_before_restart: u32,
    /// First restart delay; doubles per failed launch up to the max.
    pub restart_backoff_min: Duration,
    /// Longest restart delay.
    pub restart_backoff_max: Duration,
    /// A run at least this long resets the restart delay.
    pub stable_after: Duration,
    /// Give up after this many restarts in a row without a stable run (`None`: never).
    pub max_restarts: Option<u32>,
    /// Least time between two ingest sends (lines are batched meanwhile).
    pub ingest_interval: Duration,
    /// Lines kept while the sidecar is down; the oldest are dropped beyond this.
    pub ingest_queue_cap: usize,
}

impl SidecarConfig {
    /// Defaults for a desktop app: free port, Fabric on, low priority.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        SidecarConfig {
            node: None,
            app_dir: None,
            data_dir: data_dir.into(),
            port: None,
            fabric_port: None,
            fabric_interface: None,
            fabric_enabled: true,
            node_args: Vec::new(),
            extra_env: Vec::new(),
            low_priority: true,
            start_timeout: Duration::from_secs(60),
            stop_timeout: Duration::from_secs(8),
            health_interval: Duration::from_secs(5),
            health_failures_before_restart: 3,
            restart_backoff_min: Duration::from_millis(500),
            restart_backoff_max: Duration::from_secs(30),
            stable_after: Duration::from_secs(60),
            max_restarts: None,
            ingest_interval: Duration::from_millis(250),
            ingest_queue_cap: 20_000,
        }
    }
}
