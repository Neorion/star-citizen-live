//! The data folder, local settings (`app-settings.json`), persisted screen
//! prefs (`prefs.json`) and the background writer that saves them.
//!
//! Both files are tiny; they are read once at start on the main thread and
//! written only on the writer thread, coalesced, through a temp file and a
//! rename so a crash never leaves half a file.

use gc_overlay::{OverlayPlacement, OverlayView};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

/// Folder name under the platform app-data folder. Not `GoonCitizen`, so the
/// Electron app and this one can run side by side without sharing files.
pub const APP_DIR_NAME: &str = "GoonCitizen-rs";
/// Overrides the data folder (tests, portable installs).
pub const ENV_DATA_DIR: &str = "GC_DATA_DIR";
pub const SETTINGS_FILE: &str = "app-settings.json";
pub const PREFS_FILE: &str = "prefs.json";

/// The app's data folder: `GC_DATA_DIR`, else the platform app-data folder
/// (`%APPDATA%` on Windows, `~/.local/share` on Linux, `~/Library/Application
/// Support` on macOS) plus [`APP_DIR_NAME`].
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os(ENV_DATA_DIR).filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    dirs::data_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_DIR_NAME)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SnapshotSettings {
    pub enabled: bool,
    /// Seconds between automatic snapshots (at least 2).
    pub interval_secs: u64,
    /// Delete the oldest snapshots beyond `max_mb`.
    pub auto_purge: bool,
    pub max_mb: u64,
}

impl Default for SnapshotSettings {
    fn default() -> Self {
        SnapshotSettings {
            enabled: false,
            interval_secs: 30,
            auto_purge: true,
            max_mb: 512,
        }
    }
}

impl SnapshotSettings {
    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.interval_secs).max(gc_capture::MIN_INTERVAL)
    }
    /// Disk cap for the store; 0 = never purge.
    pub fn max_bytes(&self) -> u64 {
        if self.auto_purge {
            self.max_mb.max(1).saturating_mul(1024 * 1024)
        } else {
            0
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OverlaySettings {
    pub enabled: bool,
    /// Whole-overlay opacity, 0.2 to 1.0.
    pub opacity: f32,
    pub placement: OverlayPlacement,
    /// What it shows: the player's stats (default), the primary group, or
    /// both. Missing in older files, which keep the stats view.
    pub view: OverlayView,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        OverlaySettings {
            enabled: false,
            opacity: 1.0,
            placement: OverlayPlacement::default(),
            view: OverlayView::Stats,
        }
    }
}

/// The in-app updater (gc-update).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateSettings {
    /// Check the release feed in the background, at most once a day. Off
    /// by default; "Check now" works either way.
    pub enabled: bool,
    /// The release feed (GitHub "latest release" JSON; https only).
    pub feed_url: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings {
            enabled: false,
            feed_url: gc_update::DEFAULT_FEED_URL.to_string(),
        }
    }
}

/// Group voice bits only this machine keeps (the rest of the voice
/// settings live in the sidecar, as in Electron).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VoiceLocalSettings {
    /// Per-member playback volume, 0 to 2 (1 = as received), keyed by the
    /// member's x-only pubkey (64 lower-case hex). Members at 1 are left out.
    pub peer_volumes: BTreeMap<String, f32>,
}

/// The game's own telemetry (gc-telemetry). Off by default; the
/// passphrase is in the OS keychain, never here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TelemetrySettings {
    pub enabled: bool,
    /// The game's telemetry port on this PC (`127.0.0.1` only).
    pub port: u16,
    /// The Cockpit alerts (shown and sounded only; they never act).
    pub alerts: AlertSettings,
    /// The Cockpit's action buttons.
    pub actions: ActionSettings,
}

/// Buttons that act in the game, one press at a time. Both off by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ActionSettings {
    /// Show the buttons, and let them ask the game.
    pub enabled: bool,
    /// Press the player's key for an action the game doesn't offer.
    pub key_presses: bool,
    /// Keys the player set here, by action name, in the game's form
    /// (`lalt+n`). They win over the game's own file.
    pub keys: BTreeMap<String, String>,
}

impl Default for TelemetrySettings {
    fn default() -> Self {
        TelemetrySettings {
            enabled: false,
            port: gc_telemetry::DEFAULT_PORT,
            alerts: AlertSettings::default(),
            actions: ActionSettings::default(),
        }
    }
}

/// How the Cockpit alerts reach the player. Every alert is on until the
/// player turns it off; desktop notifications are off until turned on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AlertSettings {
    /// Play a short sound when an alert starts.
    pub sound: bool,
    /// Sound volume, 0 to 1.
    pub volume: f32,
    /// Also show a desktop notification (needs the app's notifications on).
    pub desktop: bool,
    /// Alerts the player turned off, by id (`incoming_missile`, ...).
    pub off: Vec<String>,
}

impl Default for AlertSettings {
    fn default() -> Self {
        AlertSettings {
            sound: true,
            volume: 0.8,
            desktop: false,
            off: Vec::new(),
        }
    }
}

impl AlertSettings {
    /// The switched-off alerts the reader skips. Unknown ids (from a newer
    /// version) are ignored.
    pub fn off_set(&self) -> gc_telemetry::AlertsOff {
        self.off
            .iter()
            .filter_map(|id| gc_telemetry::AlertKind::from_id(id))
            .collect()
    }
    pub fn is_on(&self, kind: gc_telemetry::AlertKind) -> bool {
        !self.off.iter().any(|id| id == kind.id())
    }
    pub fn set_on(&mut self, kind: gc_telemetry::AlertKind, on: bool) {
        self.off.retain(|id| id != kind.id());
        if !on {
            self.off.push(kind.id().to_string());
        }
    }
}

/// Settings > Appearance: which look the app wears.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppearanceSettings {
    /// A [`gc_ui_kit::theme::Profile`] id (`clean`, `flight-deck`, `hologram`, `bridge`).
    pub profile: String,
    /// Bridge's accent, by name from [`gc_ui_kit::theme::BRIDGE_ACCENTS`].
    pub bridge_accent: String,
    /// Nothing animates and alert lamps stay lit instead of blinking.
    pub reduce_motion: bool,
    /// The in-game overlay takes the profile's colours (off: the original overlay).
    pub overlay_effects: bool,
    /// Pause animation while GoonCitizen is not the window in front (on by default, so the
    /// app costs the game nothing while you play).
    pub pause_when_unfocused: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        AppearanceSettings {
            profile: gc_ui_kit::theme::Profile::Clean.id().to_owned(),
            bridge_accent: gc_ui_kit::theme::BRIDGE_ACCENTS[0].0.to_owned(),
            reduce_motion: false,
            overlay_effects: false,
            pause_when_unfocused: true,
        }
    }
}

impl AppearanceSettings {
    /// The profile picked (Clean when the id is unknown).
    pub fn profile(&self) -> gc_ui_kit::theme::Profile {
        gc_ui_kit::theme::Profile::from_id(&self.profile)
    }

    /// Bridge's accent colour (the first one when the name is unknown).
    pub fn accent(&self) -> egui::Color32 {
        let accents = gc_ui_kit::theme::BRIDGE_ACCENTS;
        accents
            .iter()
            .find(|(name, _)| *name == self.bridge_accent)
            .unwrap_or(&accents[0])
            .1
    }

    /// The look these settings describe (motion allowed; the shell pauses it when unfocused).
    pub fn look(&self) -> gc_ui_kit::theme::Look {
        let mut look = gc_ui_kit::theme::Look::new(self.profile(), self.accent());
        look.reduce_motion = self.reduce_motion;
        look.overlay_themed = self.overlay_effects;
        look
    }
}

/// `app-settings.json`: what only this machine needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    /// The live `Game.log`; `None` = find it.
    pub log_path: Option<String>,
    /// Imported archive folders and files (mirrors gc-core's lists).
    pub corpus_dirs: Vec<String>,
    pub corpus_files: Vec<String>,
    pub snapshots: SnapshotSettings,
    pub overlay: OverlaySettings,
    pub notifications: bool,
    /// Launch at Windows sign-in. Off by default on purpose (boot lag).
    pub start_with_windows: bool,
    /// Open `fabric:` links with this app ([`crate::links`]). Off by
    /// default: the Electron app claims them too.
    pub fabric_links: bool,
    /// Start the Fabric sidecar when Node and the app files are found.
    pub sidecar: bool,
    /// Local web server port (the Electron app uses 3041 too; we fall back).
    pub server_port: u16,
    pub updates: UpdateSettings,
    /// Closing the window quits the app instead of hiding it to the tray
    /// (Electron hides; off by default). Only offered where there is a tray.
    pub quit_on_close: bool,
    /// Lock the identity after this many minutes without activity; 0 =
    /// never (Electron's `identityAutoLockMinutes`, default 30).
    pub identity_auto_lock_minutes: u32,
    /// Group voice: per-member volumes.
    pub voice: VoiceLocalSettings,
    /// Settings > Game telemetry (off by default).
    pub telemetry: TelemetrySettings,
    /// Settings > Appearance (Clean by default).
    pub appearance: AppearanceSettings,
    /// The Electron app's history folder the player asked to import (review
    /// finding 12). The core imports it at the next start; the outcome
    /// clears it.
    pub electron_import: Option<String>,
    /// The Electron app's history was imported; it is not offered again.
    pub electron_imported: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            log_path: None,
            corpus_dirs: Vec::new(),
            corpus_files: Vec::new(),
            snapshots: SnapshotSettings::default(),
            overlay: OverlaySettings::default(),
            notifications: true,
            start_with_windows: false,
            fabric_links: false,
            sidecar: true,
            server_port: gc_server::DEFAULT_PORT,
            updates: UpdateSettings::default(),
            quit_on_close: false,
            identity_auto_lock_minutes: crate::autolock::DEFAULT_MINUTES,
            voice: VoiceLocalSettings::default(),
            telemetry: TelemetrySettings::default(),
            appearance: AppearanceSettings::default(),
            electron_import: None,
            electron_imported: false,
        }
    }
}

impl AppSettings {
    /// Read `app-settings.json`; defaults when missing or unreadable.
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(SETTINGS_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn snapshots_dir(dir: &Path) -> PathBuf {
        dir.join("snapshots")
    }
}

/// The Electron app's history folder (`<userData>/stores/gooncitizen`,
/// from its `main.js` and `functions/storePaths.js`) in the first of
/// `user_data` dirs that holds a `history.json`. Only checks that the file
/// is there; call it only after the player asked to import.
pub fn electron_history_in(user_data: &[PathBuf]) -> Option<PathBuf> {
    user_data
        .iter()
        .map(|d| d.join("stores").join("gooncitizen"))
        .find(|d| d.join("history.json").is_file())
}

/// Read `prefs.json` (a flat JSON object); empty when missing.
pub fn load_prefs(dir: &Path) -> BTreeMap<String, Value> {
    std::fs::read(dir.join(PREFS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Write `bytes` to `path` through a temp file and a rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

enum Job {
    Prefs(BTreeMap<String, Value>),
    Settings(Box<AppSettings>),
    Flush(Sender<()>),
}

/// Saves prefs and settings on its own thread, coalescing bursts (a slider
/// drag) into one write after [`Writer::DEBOUNCE`] of quiet.
pub struct Writer {
    tx: Sender<Job>,
    join: Option<JoinHandle<()>>,
}

impl Writer {
    pub const DEBOUNCE: Duration = Duration::from_millis(400);

    pub fn spawn(dir: PathBuf) -> Writer {
        let (tx, rx) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("gc-app-writer".into())
            .spawn(move || writer_loop(&dir, rx))
            .ok();
        Writer { tx, join }
    }

    pub fn save_prefs(&self, map: BTreeMap<String, Value>) {
        let _ = self.tx.send(Job::Prefs(map));
    }

    pub fn save_settings(&self, s: &AppSettings) {
        let _ = self.tx.send(Job::Settings(Box::new(s.clone())));
    }

    /// Write anything pending now and wait (at most `timeout`).
    pub fn flush(&self, timeout: Duration) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Job::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(timeout);
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.flush(Duration::from_secs(1));
        // Closing the channel ends the thread; do not wait on it.
        self.join.take();
    }
}

fn writer_loop(dir: &Path, rx: Receiver<Job>) {
    let mut prefs: Option<BTreeMap<String, Value>> = None;
    let mut settings: Option<Box<AppSettings>> = None;
    let write = |prefs: &mut Option<BTreeMap<String, Value>>,
                 settings: &mut Option<Box<AppSettings>>| {
        if let Some(p) = prefs.take() {
            if let Ok(b) = serde_json::to_vec_pretty(&p) {
                if let Err(e) = write_atomic(&dir.join(PREFS_FILE), &b) {
                    eprintln!("gc-app: saving prefs failed: {e}");
                }
            }
        }
        if let Some(s) = settings.take() {
            if let Ok(b) = serde_json::to_vec_pretty(&*s) {
                if let Err(e) = write_atomic(&dir.join(SETTINGS_FILE), &b) {
                    eprintln!("gc-app: saving settings failed: {e}");
                }
            }
        }
    };
    loop {
        let pending = prefs.is_some() || settings.is_some();
        let job = if pending {
            match rx.recv_timeout(Writer::DEBOUNCE) {
                Ok(j) => j,
                Err(RecvTimeoutError::Timeout) => {
                    write(&mut prefs, &mut settings);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    write(&mut prefs, &mut settings);
                    return;
                }
            }
        } else {
            match rx.recv() {
                Ok(j) => j,
                Err(_) => return,
            }
        };
        match job {
            Job::Prefs(p) => prefs = Some(p),
            Job::Settings(s) => settings = Some(s),
            Job::Flush(done) => {
                write(&mut prefs, &mut settings);
                let _ = done.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(AppSettings::load(dir.path()), AppSettings::default());
        assert!(!AppSettings::default().start_with_windows);
        assert!(!AppSettings::default().snapshots.enabled);
        assert!(!AppSettings::default().quit_on_close, "close hides to tray");
        assert!(
            !AppSettings::default().updates.enabled,
            "updates are opt-in"
        );
        assert_eq!(
            AppSettings::default().updates.feed_url,
            gc_update::DEFAULT_FEED_URL
        );
        let mut s = AppSettings::default();
        s.snapshots.enabled = true;
        s.corpus_dirs.push("archive".into());
        let w = Writer::spawn(dir.path().to_path_buf());
        w.save_settings(&s);
        let mut p = BTreeMap::new();
        p.insert("advancedMode".to_string(), Value::Bool(true));
        w.save_prefs(p.clone());
        w.flush(Duration::from_secs(5));
        assert_eq!(AppSettings::load(dir.path()), s);
        assert_eq!(load_prefs(dir.path()), p);
    }

    /// A saved overlay position survives a quit and a restart: it is
    /// written, read back, and placed as the overlay window's position.
    #[test]
    fn game_telemetry_is_off_by_default_and_old_files_still_load() {
        let s = AppSettings::default();
        assert!(!s.telemetry.enabled);
        assert_eq!(s.telemetry.port, gc_telemetry::DEFAULT_PORT);
        // A file from before the telemetry setting existed.
        let old: AppSettings = serde_json::from_str(r#"{"notifications":false}"#).unwrap();
        assert!(!old.telemetry.enabled);
        // The passphrase is never part of the settings file.
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"telemetry\":{\"enabled\":false,\"port\":2942,\"alerts\":{"));
        assert!(!json.to_lowercase().contains("passphrase"));
    }

    #[test]
    fn cockpit_alerts_are_on_with_sound_and_without_desktop_notifications() {
        let s = AppSettings::default();
        let a = &s.telemetry.alerts;
        assert!(a.sound && !a.desktop);
        assert!(gc_telemetry::AlertKind::ALL.iter().all(|k| a.is_on(*k)));
        // A file from the first telemetry release has no alerts part.
        let old: AppSettings =
            serde_json::from_str(r#"{"telemetry":{"enabled":true,"port":2943}}"#).unwrap();
        assert!(old.telemetry.enabled && old.telemetry.port == 2943);
        let a = &old.telemetry.actions;
        assert!(!a.enabled && !a.key_presses && a.keys.is_empty());
        assert_eq!(old.telemetry.alerts, AlertSettings::default());
        // Turning one off and on again; unknown ids are kept but skipped.
        let mut a = AlertSettings::default();
        a.off.push("from_a_newer_version".into());
        a.set_on(gc_telemetry::AlertKind::PullUp, false);
        a.set_on(gc_telemetry::AlertKind::PullUp, false);
        assert!(!a.is_on(gc_telemetry::AlertKind::PullUp));
        assert_eq!(a.off_set().len(), 1);
        a.set_on(gc_telemetry::AlertKind::PullUp, true);
        assert!(a.off_set().is_empty() && a.off.len() == 1);
    }

    #[test]
    fn a_moved_overlay_position_comes_back_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = AppSettings::default();
        s.overlay.placement.pos = Some([640.0, 120.0]);
        let w = Writer::spawn(dir.path().to_path_buf());
        w.save_settings(&s);
        drop(w);
        let back = AppSettings::load(dir.path());
        assert_eq!(back.overlay.placement.pos, Some([640.0, 120.0]));
        let b = gc_overlay::viewport_builder(&back.overlay.placement);
        assert_eq!(b.position, Some(egui::pos2(640.0, 120.0)));
    }

    #[test]
    fn snapshot_interval_and_cap() {
        let s = SnapshotSettings {
            interval_secs: 0,
            auto_purge: false,
            ..Default::default()
        };
        assert_eq!(s.interval(), gc_capture::MIN_INTERVAL);
        assert_eq!(s.max_bytes(), 0);
        let s = SnapshotSettings {
            max_mb: 2,
            ..Default::default()
        };
        assert_eq!(s.max_bytes(), 2 * 1024 * 1024);
    }

    #[test]
    fn overlay_view_round_trips_and_defaults_to_stats() {
        use gc_overlay::OverlayView;
        assert_eq!(AppSettings::default().overlay.view, OverlayView::Stats);
        let dir = tempfile::tempdir().unwrap();
        let mut s = AppSettings::default();
        s.overlay.view = OverlayView::Group;
        s.overlay.enabled = true;
        let w = Writer::spawn(dir.path().to_path_buf());
        w.save_settings(&s);
        w.flush(Duration::from_secs(5));
        let text = std::fs::read_to_string(dir.path().join(SETTINGS_FILE)).unwrap();
        assert!(text.contains(r#""view": "group""#), "{text}");
        assert_eq!(AppSettings::load(dir.path()), s);
        // A file from before the choice existed keeps today's view.
        std::fs::write(
            dir.path().join(SETTINGS_FILE),
            br#"{"overlay":{"enabled":true,"opacity":0.5}}"#,
        )
        .unwrap();
        let old = AppSettings::load(dir.path());
        assert_eq!(old.overlay.view, OverlayView::Stats);
        assert!(old.overlay.enabled);
        // An unknown view never costs the player their other settings.
        std::fs::write(
            dir.path().join(SETTINGS_FILE),
            br#"{"notifications":false,"overlay":{"enabled":true,"view":"map"}}"#,
        )
        .unwrap();
        let odd = AppSettings::load(dir.path());
        assert_eq!(odd.overlay.view, OverlayView::Stats);
        assert!(odd.overlay.enabled);
        assert!(!odd.notifications);
    }

    #[test]
    fn partial_settings_file_keeps_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(SETTINGS_FILE),
            br#"{"notifications":false}"#,
        )
        .unwrap();
        let s = AppSettings::load(dir.path());
        assert!(!s.notifications);
        assert!(s.sidecar);
    }

    #[test]
    fn peer_volumes_round_trip_and_old_files_load() {
        let mut s = AppSettings::default();
        s.voice.peer_volumes.insert("ab".repeat(32), 1.5);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["voice"]["peerVolumes"]["ab".repeat(32)], 1.5);
        let back: AppSettings = serde_json::from_value(v).unwrap();
        assert_eq!(back, s);
        // A file from before has no voice section: no volumes.
        let old: AppSettings = serde_json::from_str(r#"{"notifications": false}"#).unwrap();
        assert!(old.voice.peer_volumes.is_empty());
    }

    #[test]
    fn appearance_defaults_to_clean_and_round_trips() {
        use gc_ui_kit::theme::{Profile, BRIDGE_ACCENTS};
        // A file from before has no appearance section: Clean, motion on, pause when unfocused.
        let old: AppSettings = serde_json::from_str(r#"{"notifications": false}"#).unwrap();
        assert_eq!(old.appearance.profile(), Profile::Clean);
        assert!(old.appearance.pause_when_unfocused);
        assert!(!old.appearance.overlay_effects);
        let mut s = AppSettings::default();
        s.appearance.profile = Profile::Bridge.id().to_owned();
        s.appearance.bridge_accent = BRIDGE_ACCENTS[2].0.to_owned();
        s.appearance.reduce_motion = true;
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["appearance"]["profile"], "bridge");
        assert_eq!(v["appearance"]["reduceMotion"], true);
        let back: AppSettings = serde_json::from_value(v).unwrap();
        assert_eq!(back, s);
        let look = back.appearance.look();
        assert_eq!(look.profile, Profile::Bridge);
        assert_eq!(look.palette.accent, BRIDGE_ACCENTS[2].1);
        assert!(look.reduce_motion);
        // Unknown values fall back instead of failing.
        s.appearance.profile = "neon".into();
        s.appearance.bridge_accent = "Plaid".into();
        assert_eq!(s.appearance.profile(), Profile::Clean);
        assert_eq!(s.appearance.accent(), BRIDGE_ACCENTS[0].1);
    }
}
