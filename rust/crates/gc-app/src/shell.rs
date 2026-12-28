//! The app shell: tab strip, Network tab, detail pages, header chrome, gate
//! screens, toasts and the settings modal. Pure UI: every side effect goes
//! out as a [`HostCmd`] and every outside change comes in as an
//! [`AppEvent`], so the shell runs headless in tests with no services.
//!
//! The shell never repaints on its own: frames come from input, from
//! [`AppEvent`]s (the sender wakes the window) and from toast timers.

use crate::overlay_view::{overlay_id, GroupGate, SharedOverlay};
use crate::settings::AppSettings;
use crate::telemetry_view::TelemetryPanel;
use crate::tray::TrayCmd;
use crate::voice::view::{group_from_route, overlay_line, Outcome};
use crate::voice::VoiceUi;
use egui::{Align, Layout, RichText, Ui};
use gc_model::{BusMessage, Counts, LocalApi};
use gc_overlay::{OverlayAction, OverlayPlacement, OverlayView};
use gc_screen::{
    Action, Cx, Gates, Identity, PickKind, Prefs, Registry, Remote, Screen, ShellEvent, Slot,
    Toast, ToastKind,
};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{self, Toasts};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;
use zeroize::Zeroizing;

/// Id and title of the Network tab the shell owns.
pub const NETWORK_TAB: &str = "network";
/// Network tab sort order (screens.md section 1).
pub const NETWORK_ORDER: i32 = 80;

/// Where the Fabric sidecar stands, as the header shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidecarPhase {
    /// Not started (no Node, no app files, or switched off); the reason.
    Disabled(String),
    Starting,
    Running,
    /// Stopped or failed; the last detail.
    Down(String),
}

/// Something that happened outside the UI thread.
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    Bus(BusMessage),
    Sidecar(SidecarPhase),
    /// Result of the periodic health check (sent only when it changes).
    Health(bool),
    /// The sidecar's `/settings` payload (feature switches).
    SidecarSettings(Value),
    Unlocked {
        pubkey: String,
        nickname: Option<String>,
    },
    /// The key is kept and will be sent once the sidecar is up.
    UnlockPending,
    UnlockFailed(String),
    Locked,
    Picked {
        id: u64,
        paths: Vec<String>,
    },
    Toast(Toast),
    /// A pop-up was clicked: show the window at this route.
    Open(String),
    /// The player opened a `fabric:` link ([`crate::links`]).
    Link(String),
    /// The updater's state changed.
    Update(gc_update::Status),
    /// The update was verified again and the installer is armed: the
    /// shell closes the window and the app starts it on the way out.
    UpdateInstalling,
    /// What importing the Electron app's history did at this start (sent
    /// only when the player asked for it in Settings).
    ElectronImport(gc_core::ElectronImport),
}

/// A side effect the shell asks the host for. Nothing here blocks the UI.
pub enum HostCmd {
    Pick {
        id: u64,
        kind: PickKind,
    },
    Unlock {
        xprv: Zeroizing<String>,
        /// Passport v2 account under the master key (`None`: account 0).
        account: Option<u32>,
        /// Passport v2 network (`None`: the sidecar's default).
        network: Option<String>,
        nickname: Option<String>,
    },
    Lock,
    /// The player used the window while unlocked (at most every
    /// [`crate::autolock::ACTIVITY_PING`]): restart the auto-lock countdown.
    Activity,
    ReloadSidecarSettings,
    /// Offline Mode was switched: stop (or resume) the sidecar's networking.
    SetOffline(bool),
    Snapshot,
    Notify {
        title: String,
        body: String,
    },
    /// The player is (not) looking at the window: chat then stays quiet.
    Focused(bool),
    SavePrefs(BTreeMap<String, Value>),
    /// Save and apply (snapshot schedule, launch at sign-in).
    SaveSettings(Box<AppSettings>),
    CorpusImport {
        dirs: Vec<String>,
        files: Vec<String>,
    },
    CorpusRemove {
        dirs: Vec<String>,
        files: Vec<String>,
    },
    /// Delete every saved snapshot.
    DeleteSnapshots,
    /// Re-read the logs for one line observer (by name).
    Replay(String),
    /// Check the release feed now ("Check now").
    CheckForUpdates,
    /// The user clicked "Restart to install": verify the waiting update
    /// again and, if it passes, install it when the app exits.
    InstallUpdate,
    /// Sent by the runtime at shutdown (after everything the shell queued);
    /// the shell never sends it.
    Stop,
}

impl HostCmd {
    /// Short name for tests and logs (never the payload: it may hold a key).
    pub fn name(&self) -> &'static str {
        match self {
            HostCmd::Pick { .. } => "pick",
            HostCmd::Unlock { .. } => "unlock",
            HostCmd::Lock => "lock",
            HostCmd::Activity => "activity",
            HostCmd::ReloadSidecarSettings => "reload-settings",
            HostCmd::SetOffline(_) => "set-offline",
            HostCmd::Snapshot => "snapshot",
            HostCmd::Notify { .. } => "notify",
            HostCmd::Focused(_) => "focused",
            HostCmd::SavePrefs(_) => "save-prefs",
            HostCmd::SaveSettings(_) => "save-settings",
            HostCmd::CorpusImport { .. } => "corpus-import",
            HostCmd::CorpusRemove { .. } => "corpus-remove",
            HostCmd::DeleteSnapshots => "delete-snapshots",
            HostCmd::Replay(_) => "replay",
            HostCmd::CheckForUpdates => "check-updates",
            HostCmd::InstallUpdate => "install-update",
            HostCmd::Stop => "stop",
        }
    }
}

/// Everything the shell is built from.
pub struct ShellParts {
    pub registry: Registry,
    pub local: Arc<dyn LocalApi>,
    pub remote: Remote,
    pub prefs: Prefs,
    pub settings: AppSettings,
    pub data_dir: PathBuf,
    pub events: Receiver<AppEvent>,
    pub host: Sender<HostCmd>,
    pub sidecar: SidecarPhase,
    /// `None` = no overlay window (tests).
    pub overlay: Option<SharedOverlay>,
}

/// Pick ids at or above this belong to the shell's own settings pickers.
const SHELL_PICK_BASE: u64 = 1 << 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShellPick {
    LogPath,
    CorpusDirs,
    CorpusFiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabKey {
    Reg(usize),
    Network,
}

/// Local settings sections (ids), shown before the registry's.
const LOCAL_SECTIONS: &[(&str, &str)] = &[
    ("app/general", "General"),
    ("app/appearance", "Appearance"),
    ("app/log", "Game log"),
    ("app/snapshots", "Snapshots"),
    ("app/overlay", "Overlay"),
    ("app/updates", "Updates"),
    ("app/data", "Data folder"),
];

/// The Voice settings section (shown while voice is attached and the
/// sidecar is up).
pub const VOICE_SECTION: &str = "app/voice";
/// Width of the active voice panel on the right while in voice.
const VOICE_PANEL_WIDTH: f32 = 260.0;

/// The identity crate's "Identity & presence" settings section; the shell
/// adds the auto-lock choice under it.
const IDENTITY_SETTINGS: &str = "settings/identity";

/// Said in Settings > Game log (and once as a toast) while a changed path
/// waits for a restart.
pub const LOG_PATH_RESTART: &str = "Saved. The app reads the new game log after a restart.";

/// Toast shown once per version when an update is downloaded and verified.
pub const UPDATE_READY_TOAST: &str = "Update ready, restart to install";

struct Screens {
    tabs: Vec<(i32, Box<dyn Screen>)>,
    settings: Vec<(i32, Box<dyn Screen>)>,
    chrome: Vec<(Slot, Box<dyn Screen>)>,
    pages: Vec<Box<dyn gc_screen::PageFactory>>,
    network: Vec<(i32, Box<dyn Screen>)>,
    /// Open detail pages, newest last.
    stack: Vec<(String, Box<dyn Screen>)>,
    /// The tab (and its pages) a gate hid from under the player; they
    /// return to it when it shows again, unless they navigate meanwhile.
    parked: Option<Parked>,
}

struct Parked {
    tab: String,
    stack: Vec<(String, Box<dyn Screen>)>,
}

impl Screens {
    fn each_mut(&mut self, mut f: impl FnMut(&mut dyn Screen)) {
        for (_, s) in &mut self.tabs {
            f(s.as_mut());
        }
        for (_, s) in &mut self.settings {
            f(s.as_mut());
        }
        for (_, s) in &mut self.chrome {
            f(s.as_mut());
        }
        for (_, s) in &mut self.network {
            f(s.as_mut());
        }
        for (_, s) in &mut self.stack {
            f(s.as_mut());
        }
        if let Some(p) = &mut self.parked {
            for (_, s) in &mut p.stack {
                f(s.as_mut());
            }
        }
    }
}

/// What a [`Cx`] borrows, kept apart from the screens so both can be
/// borrowed at once.
struct CxState {
    local: Arc<dyn LocalApi>,
    remote: Remote,
    gates: Gates,
    prefs: Prefs,
    actions: Vec<Action>,
    /// [`Cx::active_tab`]: set by the shell before each frame's screens draw.
    active_tab: String,
}

impl CxState {
    fn cx(&mut self, now: Instant) -> Cx<'_> {
        Cx {
            local: &self.local,
            remote: &self.remote,
            gates: &self.gates,
            prefs: &mut self.prefs,
            actions: &mut self.actions,
            now,
            active_tab: &self.active_tab,
        }
    }
}

fn shows(s: &dyn Screen, g: &Gates) -> bool {
    g.allows(s.class()) && s.visible(g)
}

pub struct Shell {
    screens: Screens,
    /// The banner strip drew something last frame (it keeps a frame then).
    banner_drawn: bool,
    st: CxState,
    events: Receiver<AppEvent>,
    host: Sender<HostCmd>,
    settings: AppSettings,
    data_dir: PathBuf,
    /// The Electron app's `userData` folders, looked in only after the
    /// player's yes (review finding 12).
    electron_user_data: Vec<PathBuf>,
    /// Settings > Data folder shows the import's explanation and its yes.
    electron_confirm: bool,
    themed: bool,
    /// When Bridge was switched on, for its start-up sequence; `None` once it has played.
    boot_at: Option<Instant>,

    counts: Counts,
    log_path: Option<String>,
    log_open: bool,
    archive: Option<(u32, u32)>,
    sidecar: SidecarPhase,
    healthy: bool,
    sidecar_settings: Value,
    identity: Option<Identity>,
    unlock_pending: bool,
    live_seen: u64,
    last_live_kind: Option<String>,

    selected: String,
    network_sub: Option<String>,
    settings_open: bool,
    settings_section: String,
    toasts: Toasts,
    next_pick: u64,
    picks: HashMap<u64, ShellPick>,
    log_path_edit: String,

    overlay: Option<SharedOverlay>,
    overlay_interactive: bool,

    update_status: gc_update::Status,
    /// Version of a verified update waiting for the user's click.
    update_ready: Option<String>,
    /// The user clicked "Restart to install" and the host has not answered.
    update_install_pending: bool,
    /// The host armed the installer; the window closes.
    update_installing: bool,
    update_close_sent: bool,
    update_feed_edit: String,

    /// Commands from the tray icon; `None` when there is no tray (Linux, or
    /// it failed to start), and closing the window then quits.
    tray: Option<Receiver<TrayCmd>>,
    /// Hidden to the tray: no screens draw until it shows again.
    hidden: bool,
    /// Bring the window up on the next pass (a pop-up or link was opened).
    raise: bool,
    /// What the host was last told.
    focused: bool,
    /// A `fabric:` link waiting for the player to say what it is.
    link: Option<String>,
    /// The window is closing for real (tray Quit, a quitting close, an
    /// update install): a close request is no longer turned into a hide.
    quitting: bool,
    /// The game log path the running engine was started with; a different
    /// saved path is used only after a restart.
    log_path_in_use: Option<String>,
    /// Set by "Restart now": the app starts itself again after it quits.
    restart: Arc<AtomicBool>,
    /// When input last restarted the auto-lock countdown (`None`: not
    /// since the last unlock or lock).
    activity_sent: Option<Instant>,

    /// Group voice, when the app runs it (`None` in most tests).
    voice: Option<VoiceUi>,
    /// The (sidecar up, identity) the voice state was last read for.
    voice_refreshed: Option<Option<String>>,
    /// Settings > Game telemetry (gc-telemetry), when attached.
    telemetry: Option<TelemetryPanel>,
    /// The Cockpit alert cards (display and sound only).
    alerts: crate::cockpit_alerts::AlertsUi,
}

impl Shell {
    pub fn new(p: ShellParts) -> Shell {
        let mut tabs = p.registry.tabs;
        tabs.sort_by_key(|(o, _)| *o);
        let mut settings_s = p.registry.settings;
        settings_s.sort_by_key(|(o, _)| *o);
        let mut network = p.registry.network;
        network.sort_by_key(|(o, _)| *o);
        let selected = tabs
            .first()
            .map(|(_, s)| s.id().to_string())
            .unwrap_or_default();
        let mut prefs = p.prefs;
        let snaps = AppSettings::snapshots_dir(&p.data_dir)
            .to_string_lossy()
            .to_string();
        prefs.set("snapshotsDir", Value::String(snaps));
        let log_path_edit = p.settings.log_path.clone().unwrap_or_default();
        let log_path_in_use = p.settings.log_path.clone();
        let update_feed_edit = p.settings.updates.feed_url.clone();
        let update_status = if p.settings.updates.enabled {
            gc_update::Status::Idle
        } else {
            gc_update::Status::Off
        };
        Shell {
            banner_drawn: false,
            screens: Screens {
                tabs,
                settings: settings_s,
                chrome: p.registry.chrome,
                pages: p.registry.pages,
                network,
                stack: Vec::new(),
                parked: None,
            },
            st: CxState {
                local: p.local,
                remote: p.remote,
                gates: Gates::default(),
                prefs,
                actions: Vec::new(),
                active_tab: String::new(),
            },
            events: p.events,
            host: p.host,
            settings: p.settings,
            data_dir: p.data_dir,
            electron_user_data: gc_screens_identity::keyfile::electron_user_data_dirs(),
            electron_confirm: false,
            themed: false,
            boot_at: None,
            counts: Counts::default(),
            log_path: None,
            log_open: false,
            archive: None,
            sidecar: p.sidecar,
            healthy: false,
            sidecar_settings: Value::Null,
            identity: None,
            unlock_pending: false,
            live_seen: 0,
            last_live_kind: None,
            selected,
            network_sub: None,
            settings_open: false,
            settings_section: LOCAL_SECTIONS[0].0.to_string(),
            toasts: Toasts::default(),
            next_pick: SHELL_PICK_BASE,
            picks: HashMap::new(),
            log_path_edit,
            overlay: p.overlay,
            overlay_interactive: false,
            update_status,
            update_ready: None,
            update_install_pending: false,
            update_installing: false,
            update_close_sent: false,
            update_feed_edit,
            tray: None,
            hidden: false,
            raise: false,
            focused: false,
            link: None,
            quitting: false,
            log_path_in_use,
            restart: Arc::new(AtomicBool::new(false)),
            activity_sent: None,
            voice: None,
            voice_refreshed: None,
            telemetry: None,
            alerts: Default::default(),
        }
    }

    // ----- cockpit alerts -----

    /// Take the alerts that started from the telemetry reader: play one
    /// sound and send any desktop notifications the player turned on. The
    /// cards themselves draw in [`Self::ui`]. Display and sound only.
    fn take_alerts(&mut self, now: Instant) {
        let Some(t) = &self.telemetry else {
            return;
        };
        let out = self.alerts.take(
            &t.hub(),
            &self.settings.telemetry.alerts,
            self.settings.notifications,
            now,
        );
        if let Some(tone) = out.sound {
            gc_audio::chime::play(tone, self.settings.telemetry.alerts.volume);
        }
        for (title, body) in out.notify {
            let _ = self.host.send(HostCmd::Notify { title, body });
        }
    }

    // ----- tray and window lifetime -----

    /// A tray icon exists: its commands arrive on `rx`, and closing the
    /// window hides it (unless "Closing the window quits the app" is on).
    pub fn attach_tray(&mut self, rx: Receiver<TrayCmd>) {
        self.tray = Some(rx);
    }
    /// Group voice: Join and Leave on group pages, the active panel while
    /// in voice, and the Voice settings section.
    pub fn attach_voice(&mut self, mut voice: VoiceUi) {
        voice.set_saved_volumes(self.settings.voice.peer_volumes.clone());
        self.voice = Some(voice);
    }
    pub fn voice(&self) -> Option<&VoiceUi> {
        self.voice.as_ref()
    }
    /// The game's own telemetry: the Settings > Game telemetry section.
    pub fn attach_telemetry(&mut self, panel: TelemetryPanel) {
        panel.set_log_path(self.log_path.as_deref());
        self.telemetry = Some(panel);
    }
    pub fn has_tray(&self) -> bool {
        self.tray.is_some()
    }
    /// Hidden to the tray.
    pub fn window_hidden(&self) -> bool {
        self.hidden
    }
    /// The window is closing for real.
    pub fn quitting(&self) -> bool {
        self.quitting
    }
    /// Share the flag "Restart now" sets, so the program can start itself
    /// again once its services have stopped.
    pub fn attach_restart(&mut self, flag: Arc<AtomicBool>) {
        self.restart = flag;
    }
    /// The player asked for a restart (Settings > Game log).
    pub fn restart_requested(&self) -> bool {
        self.restart.load(Ordering::Acquire)
    }
    /// A saved game log path differs from the one in use, so it waits for
    /// a restart.
    pub fn log_path_needs_restart(&self) -> bool {
        self.settings.log_path != self.log_path_in_use
    }

    /// Quit and start again (a changed game log path needs it).
    fn restart_app(&mut self, ctx: &egui::Context) {
        self.restart.store(true, Ordering::Release);
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }
    /// The in-game overlay setting (the tray's check item follows it).
    pub fn overlay_enabled(&self) -> bool {
        self.settings.overlay.enabled
    }

    /// eframe's `App::logic`: runs before each frame and, while the window
    /// is hidden, alone whenever something wakes it. Handles the tray's
    /// commands and the close button, and keeps taking events while hidden
    /// so they do not pile up.
    pub fn logic(&mut self, ctx: &egui::Context) {
        let cmds: Vec<TrayCmd> = self
            .tray
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        for c in cmds {
            self.tray_cmd(ctx, c);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.tray.is_some() && !self.settings.quit_on_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_window(ctx);
            } else {
                self.quitting = true;
            }
        }
        if self.hidden {
            self.drain_events();
        }
        if std::mem::take(&mut self.raise) {
            self.show_window(ctx);
        }
        let focused = !self.hidden && ctx.input(|i| i.viewport().focused == Some(true));
        if focused != self.focused {
            self.focused = focused;
            let _ = self.host.send(HostCmd::Focused(focused));
        }
        if self.quitting && self.overlay_interactive {
            // Quitting in edit mode keeps where the overlay was moved.
            self.set_overlay_interactive(ctx, false);
        }
        if self.quitting {
            // Leave the voice room before the services stop.
            if let Some(v) = self.voice.as_mut() {
                v.quit();
            }
        }
    }

    fn tray_cmd(&mut self, ctx: &egui::Context, cmd: TrayCmd) {
        match cmd {
            TrayCmd::Show => self.show_window(ctx),
            TrayCmd::Toggle => {
                let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
                if self.hidden || minimized {
                    self.show_window(ctx);
                } else {
                    self.hide_window(ctx);
                }
            }
            TrayCmd::ToggleOverlay => {
                self.settings.overlay.enabled = !self.settings.overlay.enabled;
                if !self.settings.overlay.enabled && self.overlay_interactive {
                    self.set_overlay_interactive(ctx, false);
                }
                self.save_settings();
                ctx.request_repaint();
            }
            TrayCmd::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx.request_repaint();
            }
        }
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        self.hidden = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        self.hidden = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        if ctx.input(|i| i.viewport().minimized == Some(true)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// A frame while hidden (eframe still runs the ui on Windows when woken,
    /// and while the overlay shows): no screens, toasts or pollers, so
    /// nothing asks for more frames; only events, the overlay and saving.
    fn hidden_frame(&mut self, ctx: &egui::Context) {
        self.drain_events();
        self.take_alerts(Instant::now());
        if let Some(v) = self.voice.as_mut() {
            v.sync();
        }
        self.st.gates = self.compute_gates();
        self.handle_overlay(ctx);
        self.process_actions(ctx);
        self.close_for_update(ctx);
        if self.st.prefs.take_dirty() {
            let _ = self
                .host
                .send(HostCmd::SavePrefs(self.st.prefs.map().clone()));
        }
    }

    /// The host armed the update installer: close the window for real.
    fn close_for_update(&mut self, ctx: &egui::Context) {
        if self.update_installing && !self.update_close_sent {
            // The app starts the installer after its services stop.
            self.update_close_sent = true;
            self.quitting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    // ----- read-only views (tests, header) -----

    pub fn counts(&self) -> &Counts {
        &self.counts
    }
    pub fn prefs(&self) -> &Prefs {
        &self.st.prefs
    }
    /// Change prefs from outside a frame (tests); saved on the next frame.
    pub fn prefs_mut(&mut self) -> &mut Prefs {
        &mut self.st.prefs
    }
    pub fn gates(&self) -> &Gates {
        &self.st.gates
    }
    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }
    pub fn live_seen(&self) -> u64 {
        self.live_seen
    }
    pub fn last_live_kind(&self) -> Option<&str> {
        self.last_live_kind.as_deref()
    }
    pub fn log_status(&self) -> (Option<&str>, bool) {
        (self.log_path.as_deref(), self.log_open)
    }
    pub fn sidecar_phase(&self) -> &SidecarPhase {
        &self.sidecar
    }
    pub fn settings_open(&self) -> bool {
        self.settings_open
    }
    /// Open the settings modal at a section (e.g. `app/updates`).
    /// Where to look for the Electron app's history (its `userData`
    /// folders); the platform's by default.
    pub fn set_electron_user_data(&mut self, dirs: Vec<PathBuf>) {
        self.electron_user_data = dirs;
    }

    pub fn open_settings(&mut self, section: &str) {
        self.settings_open = true;
        self.settings_section = section.to_string();
    }
    pub fn update_status(&self) -> &gc_update::Status {
        &self.update_status
    }
    /// Version of a verified update waiting for the user, if any.
    pub fn update_ready(&self) -> Option<&str> {
        self.update_ready.as_deref()
    }
    /// The installer is armed and the window is closing.
    pub fn update_installing(&self) -> bool {
        self.update_installing
    }
    /// Selected tab id.
    pub fn selected(&self) -> &str {
        &self.selected
    }
    /// Route of the open detail page, if any.
    /// What [`Cx::active_tab`] holds this frame: the selected tab, or
    /// nothing while a detail page is stacked over it.
    pub fn active_tab(&self) -> String {
        if self.screens.stack.is_empty() {
            self.selected.clone()
        } else {
            String::new()
        }
    }

    pub fn page(&self) -> Option<&str> {
        self.screens.stack.last().map(|(r, _)| r.as_str())
    }
    /// Ids of the tabs the strip shows now, in order.
    pub fn visible_tabs(&self) -> Vec<String> {
        self.visible_tab_keys()
            .into_iter()
            .map(|(k, _)| self.key_id(k).to_string())
            .collect()
    }
    /// Ids of the Network sub-views shown now.
    pub fn visible_network(&self) -> Vec<String> {
        let g = &self.st.gates;
        self.screens
            .network
            .iter()
            .filter(|(_, s)| shows(s.as_ref(), g))
            .map(|(_, s)| s.id().to_string())
            .collect()
    }

    // ----- gates -----

    /// Recompute the gates from prefs, sidecar state, identity and the
    /// sidecar's feature switches.
    fn compute_gates(&self) -> Gates {
        let up = matches!(self.sidecar, SidecarPhase::Running) && self.healthy;
        let s = gc_screen::data(&self.sidecar_settings);
        let rt = s.get("runtime");
        let mut features = BTreeMap::new();
        // constants.js: wallet true, documents true, library false.
        let mut wallet = true;
        let mut documents = true;
        if up {
            let btc = rt
                .and_then(|r| r.get("bitcoin"))
                .and_then(|b| b.get("enable"));
            wallet &= btc != Some(&Value::Bool(false));
            let docs = rt
                .and_then(|r| r.get("documents"))
                .and_then(|b| b.get("enable"));
            documents &= docs == Some(&Value::Bool(true));
        }
        features.insert("wallet".to_string(), wallet);
        features.insert("documents".to_string(), documents);
        features.insert("library".to_string(), false);
        Gates {
            offline: self.st.prefs.bool("offlineMode"),
            advanced: self.st.prefs.bool("advancedMode"),
            sidecar_up: up,
            identity: self.identity.clone(),
            features,
        }
    }

    fn network_visible(&self) -> bool {
        let g = &self.st.gates;
        self.screens
            .network
            .iter()
            .any(|(_, s)| shows(s.as_ref(), g))
    }

    fn visible_tab_keys(&self) -> Vec<(TabKey, i32)> {
        let g = &self.st.gates;
        let mut v: Vec<(TabKey, i32)> = self
            .screens
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, (_, s))| shows(s.as_ref(), g))
            .map(|(i, (o, _))| (TabKey::Reg(i), *o))
            .collect();
        if self.network_visible() {
            let at = v
                .iter()
                .position(|(_, o)| *o > NETWORK_ORDER)
                .unwrap_or(v.len());
            v.insert(at, (TabKey::Network, NETWORK_ORDER));
        }
        v
    }

    fn key_id(&self, k: TabKey) -> &str {
        match k {
            TabKey::Reg(i) => self.screens.tabs[i].1.id(),
            TabKey::Network => NETWORK_TAB,
        }
    }

    fn key_title(&self, k: TabKey) -> &str {
        match k {
            TabKey::Reg(i) => self.screens.tabs[i].1.title(),
            TabKey::Network => "Network",
        }
    }

    // ----- events -----

    fn drain_events(&mut self) {
        while let Ok(ev) = self.events.try_recv() {
            self.handle_event(ev);
        }
    }

    fn broadcast_shell(&mut self, ev: &ShellEvent) {
        self.screens.each_mut(|s| s.on_shell(ev));
    }

    fn handle_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::Bus(msg) => {
                match &msg {
                    BusMessage::LiveEvent(p) => {
                        self.live_seen += 1;
                        self.last_live_kind = Some(p.kind.clone());
                    }
                    BusMessage::HistoryUpdated(c) => self.counts = c.clone(),
                    BusMessage::LogStatus { path, open } => {
                        self.log_path = path.clone();
                        if let Some(t) = &self.telemetry {
                            t.set_log_path(path.as_deref());
                        }
                        self.log_open = *open;
                    }
                    BusMessage::ArchiveProgress { done, total } => {
                        self.archive = (done < total).then_some((*done, *total));
                    }
                    BusMessage::SidecarStatus { running, detail } => {
                        if *running {
                            self.sidecar = SidecarPhase::Running;
                        } else {
                            self.healthy = false;
                            self.sidecar = SidecarPhase::Down(detail.clone().unwrap_or_default());
                        }
                    }
                }
                self.screens.each_mut(|s| s.on_bus(&msg));
            }
            AppEvent::Sidecar(phase) => {
                if phase != SidecarPhase::Running {
                    self.healthy = false;
                }
                self.sidecar = phase;
            }
            AppEvent::Health(ok) => {
                let was = self.healthy;
                self.healthy = ok;
                if ok {
                    self.sidecar = SidecarPhase::Running;
                    if !was {
                        let _ = self.host.send(HostCmd::ReloadSidecarSettings);
                    }
                }
            }
            AppEvent::SidecarSettings(v) => {
                self.sidecar_settings = v;
                self.broadcast_shell(&ShellEvent::SettingsChanged);
            }
            AppEvent::Unlocked { pubkey, nickname } => {
                self.unlock_pending = false;
                self.activity_sent = None;
                self.identity = Some(Identity { pubkey, nickname });
                self.toasts.success("Identity unlocked");
                self.broadcast_shell(&ShellEvent::IdentityChanged);
            }
            AppEvent::UnlockPending => {
                self.unlock_pending = true;
                self.toasts
                    .info("Identity will unlock when the Fabric sidecar is up");
            }
            AppEvent::UnlockFailed(e) => {
                self.unlock_pending = false;
                self.toasts.error(format!("Unlock failed: {e}"));
            }
            AppEvent::Locked => {
                self.unlock_pending = false;
                self.activity_sent = None;
                if self.identity.take().is_some() {
                    self.broadcast_shell(&ShellEvent::IdentityChanged);
                }
            }
            AppEvent::Picked { id, paths } => {
                if let Some(which) = self.picks.remove(&id) {
                    self.apply_shell_pick(which, paths);
                } else {
                    self.broadcast_shell(&ShellEvent::Picked { id, paths });
                }
            }
            AppEvent::Toast(t) => self.push_toast(t),
            AppEvent::Open(route) => {
                self.raise = true;
                self.settings_open = false;
                match route.strip_prefix(crate::alerts::CHAT) {
                    Some(channel) => {
                        self.st.prefs.set(
                            gc_screens_social::chat_open::PREF_CHAT_OPEN,
                            serde_json::json!({ "channel": channel }),
                        );
                        self.navigate("chat");
                    }
                    None => self.navigate(&route),
                }
            }
            AppEvent::Link(l) => {
                self.raise = true;
                self.link = Some(l);
            }
            AppEvent::Update(st) => {
                if let gc_update::Status::Ready { version } = &st {
                    if self.update_ready.as_deref() != Some(version.as_str()) {
                        self.update_ready = Some(version.clone());
                        self.toasts.success(UPDATE_READY_TOAST);
                    }
                }
                if matches!(
                    st,
                    gc_update::Status::Failed(_) | gc_update::Status::Refused(_)
                ) {
                    self.update_install_pending = false;
                }
                self.update_status = st;
            }
            AppEvent::UpdateInstalling => {
                self.update_install_pending = false;
                self.update_installing = true;
            }
            AppEvent::ElectronImport(r) => self.electron_imported(r),
        }
    }

    /// The next start ran the import the player asked for: clear the
    /// request, remember a done import, tell the player.
    fn electron_imported(&mut self, r: gc_core::ElectronImport) {
        use gc_core::ElectronImport as E;
        self.settings.electron_import = None;
        match r {
            E::Imported { rows } => {
                self.settings.electron_imported = true;
                self.toasts.success(format!(
                    "Imported the Electron app's history ({rows} records)."
                ));
            }
            E::AlreadyDone => {
                self.settings.electron_imported = true;
                self.toasts
                    .info("The Electron app's history was already imported.");
            }
            E::NotFound => self
                .toasts
                .error("The Electron app's history was not found. Nothing changed."),
            E::Failed(e) => self.toasts.error(format!(
                "Importing the Electron app's history failed: {e}. Nothing changed."
            )),
        }
        self.save_settings();
    }

    /// Settings > Data folder: import the Electron app's history. Nothing
    /// is looked at there before the player's yes.
    fn electron_import_settings(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        widgets::section_label(ui, "Electron app history");
        if self.settings.electron_imported {
            ui.label("Imported from the Electron app.");
            return;
        }
        if self.settings.electron_import.is_some() {
            ui.label("The Electron app's history will be imported at the next start.");
            if ui.button("Cancel import").clicked() {
                self.settings.electron_import = None;
                self.save_settings();
            }
            return;
        }
        if !self.electron_confirm {
            ui.label("Bring over the history the Electron app saved.");
            if ui.button("Import the Electron app's history").clicked() {
                self.electron_confirm = true;
            }
            return;
        }
        ui.label(
            "This replaces the history this app built from your logs with the \
             Electron app's history, once, at the next start. The Electron app's \
             files are only read.",
        );
        ui.horizontal(|ui| {
            if ui.button("Import at next start").clicked() {
                self.electron_confirm = false;
                match crate::settings::electron_history_in(&self.electron_user_data) {
                    Some(dir) => {
                        self.settings.electron_import = Some(dir.to_string_lossy().into_owned());
                        self.save_settings();
                        self.toasts
                            .info("The Electron app's history will be imported at the next start.");
                    }
                    None => self
                        .toasts
                        .error("No history from the Electron app was found on this computer."),
                }
            }
            if ui.button("Cancel").clicked() {
                self.electron_confirm = false;
            }
        });
    }

    fn push_toast(&mut self, t: Toast) {
        match t.kind {
            ToastKind::Info => self.toasts.info(t.text),
            ToastKind::Success => self.toasts.success(t.text),
            ToastKind::Error => self.toasts.error(t.text),
        }
    }

    // ----- actions -----

    fn navigate(&mut self, route: &str) {
        // The player chose where to go: forget a tab a gate hid.
        self.screens.parked = None;
        let route = route.trim().trim_start_matches('#');
        // `settings/app/<name>` opens the settings window at the shell's own
        // section (the Cockpit tab's "Open Game telemetry settings");
        // screens' sections keep their whole id (`settings/identity`).
        if route.starts_with("settings/") {
            let section = route
                .strip_prefix("settings/")
                .filter(|s| s.starts_with("app/"));
            self.open_settings(section.unwrap_or(route));
            return;
        }
        if route.starts_with('/') {
            let opened = self
                .screens
                .pages
                .iter()
                .find(|f| route.starts_with(f.prefix()))
                .and_then(|f| f.open(route));
            match opened {
                Some(page) => self.screens.stack.push((route.to_string(), page)),
                None => self.toasts.error(format!("Unknown page {route}")),
            }
            return;
        }
        let (head, sub) = match route.split_once('/') {
            Some((h, s)) => (h, Some(s)),
            None => (route, None),
        };
        if head == NETWORK_TAB {
            self.screens.stack.clear();
            self.selected = NETWORK_TAB.to_string();
            if let Some(sub) = sub {
                self.network_sub = self.find_network(sub);
            }
            return;
        }
        if self.screens.tabs.iter().any(|(_, s)| s.id() == route) {
            self.screens.stack.clear();
            self.selected = route.to_string();
            return;
        }
        // Legacy aliases (`#feed`, `#peers`, ...) open the Network sub-view.
        if let Some(id) = self.find_network(route) {
            self.screens.stack.clear();
            self.selected = NETWORK_TAB.to_string();
            self.network_sub = Some(id);
            return;
        }
        self.toasts.error(format!("Unknown page {route}"));
    }

    fn find_network(&self, sub: &str) -> Option<String> {
        self.screens
            .network
            .iter()
            .map(|(_, s)| s.id())
            .find(|id| *id == sub || id.rsplit('/').next() == Some(sub))
            .map(str::to_string)
    }

    fn process_actions(&mut self, ctx: &egui::Context) {
        let actions = std::mem::take(&mut self.st.actions);
        for a in actions {
            match a {
                Action::Navigate(r) => self.navigate(&r),
                Action::Back => {
                    self.screens.stack.pop();
                }
                Action::Toast(t) => self.push_toast(t),
                Action::Unlock {
                    xprv,
                    account,
                    network,
                    nickname,
                } => {
                    let _ = self.host.send(HostCmd::Unlock {
                        xprv,
                        account,
                        network,
                        nickname,
                    });
                }
                Action::Lock => {
                    let _ = self.host.send(HostCmd::Lock);
                }
                Action::SettingsChanged => {
                    let _ = self.host.send(HostCmd::ReloadSidecarSettings);
                }
                Action::Pick { id, kind } => {
                    let _ = self.host.send(HostCmd::Pick { id, kind });
                }
                Action::Snapshot => {
                    let _ = self.host.send(HostCmd::Snapshot);
                }
                Action::OpenUrl(url) => {
                    if is_safe_https(&url) {
                        ctx.open_url(egui::OpenUrl::new_tab(url));
                    } else {
                        self.toasts.error("Only https links can be opened");
                    }
                }
                Action::Notify { title, body } => {
                    if self.settings.notifications {
                        let _ = self.host.send(HostCmd::Notify { title, body });
                    }
                }
                Action::OverlayInteractive(on) => self.set_overlay_interactive(ctx, on),
                Action::DeleteSnapshots => {
                    let _ = self.host.send(HostCmd::DeleteSnapshots);
                }
                Action::Replay(name) => {
                    let _ = self.host.send(HostCmd::Replay(name));
                }
            }
        }
    }

    fn save_settings(&self) {
        let _ = self
            .host
            .send(HostCmd::SaveSettings(Box::new(self.settings.clone())));
    }

    fn shell_pick(&mut self, which: ShellPick, kind: PickKind) {
        let id = self.next_pick;
        self.next_pick += 1;
        self.picks.insert(id, which);
        let _ = self.host.send(HostCmd::Pick { id, kind });
    }

    fn apply_shell_pick(&mut self, which: ShellPick, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        match which {
            ShellPick::LogPath => {
                self.log_path_edit = paths[0].clone();
                self.settings.log_path = Some(paths[0].clone());
                self.save_settings();
                if self.log_path_needs_restart() {
                    self.toasts.info(LOG_PATH_RESTART);
                }
            }
            ShellPick::CorpusDirs | ShellPick::CorpusFiles => {
                let list = if which == ShellPick::CorpusDirs {
                    &mut self.settings.corpus_dirs
                } else {
                    &mut self.settings.corpus_files
                };
                let new: Vec<String> = paths.into_iter().filter(|p| !list.contains(p)).collect();
                if new.is_empty() {
                    return;
                }
                list.extend(new.iter().cloned());
                let (dirs, files) = if which == ShellPick::CorpusDirs {
                    (new, Vec::new())
                } else {
                    (Vec::new(), new)
                };
                let _ = self.host.send(HostCmd::CorpusImport { dirs, files });
                self.save_settings();
            }
        }
    }

    /// Turn the overlay's edit mode on or off. Leaving edit mode, by any
    /// route (the overlay's Done or Close, Settings, the tray, quitting),
    /// saves where the overlay was moved to, so the next launch puts it
    /// back there.
    fn set_overlay_interactive(&mut self, ctx: &egui::Context, on: bool) {
        let leaving = self.overlay_interactive && !on;
        self.overlay_interactive = on;
        let Some(o) = &self.overlay else {
            return;
        };
        let moved_to = {
            let mut g = o.lock();
            g.interactive = on;
            g.outer_pos
        };
        ctx.send_viewport_cmd_to(overlay_id(), gc_overlay::passthrough_command(on));
        ctx.request_repaint_of(overlay_id());
        if leaving {
            if let Some(p) = moved_to.filter(|p| p.iter().all(|n| n.is_finite())) {
                if self.settings.overlay.placement.pos != Some(p) {
                    self.settings.overlay.placement.pos = Some(p);
                    self.save_settings();
                }
            }
        }
    }

    /// Whether the overlay's group view can fetch the primary group, from
    /// the same gates as the Groups tab (`ScreenClass::Fabric`).
    fn group_gate(&self) -> GroupGate {
        let g = &self.st.gates;
        if !g.sidecar_up {
            match self.sidecar {
                SidecarPhase::Starting | SidecarPhase::Running => GroupGate::SidecarStarting,
                SidecarPhase::Disabled(_) | SidecarPhase::Down(_) => GroupGate::SidecarOff,
            }
        } else if g.offline {
            GroupGate::OfflineMode
        } else if !g.signed_in() {
            GroupGate::NoIdentity
        } else {
            GroupGate::Ready
        }
    }

    fn handle_overlay(&mut self, ctx: &egui::Context) {
        let Some(o) = self.overlay.clone() else {
            return;
        };
        let gate = self.group_gate();
        let acts = {
            let mut g = o.lock();
            g.visible = self.settings.overlay.enabled;
            g.opacity = self.settings.overlay.opacity;
            let mut redraw = g.view != self.settings.overlay.view;
            g.view = self.settings.overlay.view;
            redraw |= g.set_group_gate(gate);
            let live = self
                .voice
                .as_ref()
                .and_then(|v| overlay_line(&v.state().session));
            if g.voice != live {
                g.voice = live;
                redraw = true;
            }
            // The overlay is a deferred viewport: it redraws only when asked.
            if redraw && g.visible {
                ctx.request_repaint_of(overlay_id());
            }
            std::mem::take(&mut g.actions)
        };
        for a in acts {
            match a {
                OverlayAction::Done => self.set_overlay_interactive(ctx, false),
                OverlayAction::Close => {
                    self.set_overlay_interactive(ctx, false);
                    self.settings.overlay.enabled = false;
                    self.save_settings();
                }
            }
        }
        if self.settings.overlay.enabled {
            o.show(ctx, &self.settings.overlay.placement);
        }
    }

    // ----- drawing -----

    /// Draw one frame into the root `Ui`.
    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.themed {
            // Fonts take effect on the next frame; draw nothing until then.
            theme::set_look(self.settings.appearance.look());
            theme::apply(&ctx);
            self.themed = true;
            ctx.request_repaint();
            return;
        }
        if self.hidden {
            self.hidden_frame(&ctx);
            return;
        }
        let now = Instant::now();
        // Profile animation runs only while the window is in front (unless the player turned
        // that off), so the app costs the game nothing while they play.
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        theme::set_motion(focused || !self.settings.appearance.pause_when_unfocused);
        let screen = ctx.content_rect();
        let time = ctx.input(|i| i.time);
        widgets::fx::backdrop(ui.painter(), screen, time);
        self.drain_events();
        self.note_activity(&ctx, now);
        self.st.gates = self.compute_gates();
        self.fix_selection();
        self.voice_frame(&ctx, now);
        self.take_alerts(now);

        let gate_idx = {
            let g = &self.st.gates;
            self.screens
                .chrome
                .iter()
                .position(|(slot, s)| *slot == Slot::Gate && shows(s.as_ref(), g) && s.blocking(g))
        };
        if let Some(i) = gate_idx {
            self.st.active_tab.clear();
            let (screens, st) = (&mut self.screens, &mut self.st);
            egui::CentralPanel::default().show(ui, |ui| {
                let mut cx = st.cx(now);
                screens.chrome[i].1.show(ui, &mut cx);
            });
        } else {
            self.header(ui, now);
            self.banner(ui, now);
            self.tab_strip(ui);
            self.st.active_tab = self.active_tab();
            // The dock is a bottom panel laid out before the content, so the
            // content ends above it and the button never covers rows.
            self.dock(ui, now);
            self.voice_panel(ui);
            self.content(ui, now);
            self.settings_modal(&ctx, now);
            self.link_modal(&ctx);
        }
        if let Some(t) = &self.telemetry {
            self.alerts.draw(&ctx, &t.hub(), now);
        }
        self.toasts.show(&ctx);
        self.profile_effects(&ctx, screen, time);
        self.handle_overlay(&ctx);
        self.process_actions(&ctx);
        self.close_for_update(&ctx);
        if self.st.prefs.take_dirty() {
            let _ = self
                .host
                .send(HostCmd::SavePrefs(self.st.prefs.map().clone()));
        }
    }

    /// Scan lines, the light sweep and Bridge's start-up, over everything else; then asks for
    /// the next frame only while something moves.
    fn profile_effects(&mut self, ctx: &egui::Context, screen: egui::Rect, time: f64) {
        let fg = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("gc-profile-effects"),
        ));
        widgets::fx::screen_effects(&fg, screen, time);
        if let Some(t0) = self.boot_at {
            if widgets::fx::boot(&fg, screen, t0.elapsed().as_secs_f32()) {
                ctx.request_repaint();
            } else {
                self.boot_at = None;
            }
        }
        if let Some(every) = widgets::fx::repaint_interval() {
            ctx.request_repaint_after(every);
        }
    }

    /// Settings > Appearance: the profile picker and its switches. Changes apply at once.
    fn appearance_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        use gc_ui_kit::theme::{Profile, BRIDGE_ACCENTS};
        widgets::section_label(ui, "Appearance");
        ui.label(
            "Pick a look. The data and layout stay the same; only the skin and motion change.",
        );
        let before = self.settings.appearance.clone();
        let current = self.settings.appearance.profile();
        for profile in Profile::ALL {
            ui.add_space(4.0);
            let picked = profile == current;
            if ui.radio(picked, profile.label()).clicked() && !picked {
                self.settings.appearance.profile = profile.id().to_owned();
            }
            ui.label(RichText::new(profile.blurb()).small().color(theme::dim()));
        }
        if self.settings.appearance.profile() == Profile::Bridge {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Bridge accent");
                for (name, color) in BRIDGE_ACCENTS {
                    let on = self.settings.appearance.bridge_accent == name;
                    let text = RichText::new(format!("\u{25cf} {name}")).color(color);
                    if ui.selectable_label(on, text).clicked() {
                        self.settings.appearance.bridge_accent = name.to_owned();
                    }
                }
            });
        }
        ui.add_space(8.0);
        ui.checkbox(&mut self.settings.appearance.reduce_motion, "Reduce motion");
        ui.label(
            RichText::new("Nothing moves, and alert lamps stay lit instead of blinking.")
                .small()
                .color(theme::dim()),
        );
        ui.checkbox(
            &mut self.settings.appearance.pause_when_unfocused,
            "Pause animation when GoonCitizen isn't the active window",
        );
        ui.label(
            RichText::new("On by default, so the app costs the game nothing while you play.")
                .small()
                .color(theme::dim()),
        );
        ui.checkbox(
            &mut self.settings.appearance.overlay_effects,
            "Use the profile's colours in the in-game overlay",
        );
        ui.label(
            RichText::new("Off by default: the overlay keeps its plain, light-on-game look.")
                .small()
                .color(theme::dim()),
        );
        if self.settings.appearance != before {
            let switched_on = self.settings.appearance.profile() != before.profile();
            let look = self.settings.appearance.look();
            theme::set_look_and_apply(ctx, look);
            if switched_on && look.effects.boot {
                self.boot_at = Some(Instant::now());
            }
            self.save_settings();
            ctx.request_repaint();
        }
    }

    /// Ask what an opened `fabric:` link is; the chosen page gets it as if
    /// it had been pasted there.
    fn link_modal(&mut self, ctx: &egui::Context) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let ready = self.gates().allows(gc_screen::ScreenClass::Fabric);
        let mut to = None;
        egui::Modal::new(egui::Id::unique("gc-fabric-link")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Fabric link");
            ui.label("You opened a fabric: link. What is it?");
            ui.label(
                RichText::new("Nothing is sent or joined until you confirm on the next page.")
                    .small()
                    .color(theme::dim()),
            );
            let short: String = link.chars().take(48).collect();
            ui.label(RichText::new(format!("{short}…")).monospace().small());
            if !ready {
                ui.label(
                    RichText::new("Unlock your identity and turn Offline Mode off to use it.")
                        .color(theme::warning()),
                );
            }
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(ready, |ui| {
                    if ui.button("Group or contract share").clicked() {
                        to = Some("groups");
                    }
                    if ui.button("Linked signer invitation").clicked() {
                        to = Some("/account/signers");
                    }
                });
                if ui.button("Discard").clicked() {
                    to = Some("");
                }
            });
        });
        let Some(route) = to else { return };
        self.link = None;
        if !route.is_empty() {
            self.settings_open = false;
            self.navigate(route);
            self.broadcast_shell(&ShellEvent::FabricLink(link));
        }
    }

    /// Tell the host the player is using the app, so the identity stays
    /// unlocked: keys, text, clicks, scrolling or touch while unlocked, at
    /// most every [`crate::autolock::ACTIVITY_PING`]. Hovering is not use.
    fn note_activity(&mut self, ctx: &egui::Context, now: Instant) {
        if self.identity.is_none() && !self.unlock_pending {
            return;
        }
        if self
            .activity_sent
            .is_some_and(|t| now.duration_since(t) < crate::autolock::ACTIVITY_PING)
        {
            return;
        }
        if ctx.input(|i| i.events.iter().any(is_user_input)) {
            self.activity_sent = Some(now);
            let _ = self.host.send(HostCmd::Activity);
        }
    }

    /// Keep the selected tab visible. A tab a gate hides (a sidecar outage,
    /// a lock) is parked with its pages, and the player returns to it when
    /// it shows again, unless they navigated somewhere meanwhile.
    fn fix_selection(&mut self) {
        let keys = self.visible_tab_keys();
        let shown = |id: &str| keys.iter().any(|(k, _)| self.key_id(*k) == id);
        if let Some(tab) = self.screens.parked.as_ref().map(|p| p.tab.clone()) {
            if shown(&tab) {
                let p = self.screens.parked.take().expect("parked");
                self.selected = p.tab;
                self.screens.stack = p.stack;
                return;
            }
        }
        if shown(&self.selected) {
            return;
        }
        if let Some((k, _)) = keys.first() {
            let first = self.key_id(*k).to_string();
            let tab = std::mem::replace(&mut self.selected, first);
            let stack = std::mem::take(&mut self.screens.stack);
            // Keep the first tab hidden: that is where the player was.
            if self.screens.parked.is_none() {
                self.screens.parked = Some(Parked { tab, stack });
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, now: Instant) {
        let (screens, st) = (&mut self.screens, &mut self.st);
        let counts = &self.counts;
        let mut open_settings = false;
        let mut open_updates = false;
        egui::Panel::top("gc-header").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("GoonCitizen").heading());
                ui.add_space(8.0);
                for (n, label) in [
                    (counts.missions, "missions"),
                    (counts.deaths, "deaths"),
                    (counts.players, "players"),
                ] {
                    widgets::pill(ui, &format!("{n} {label}"), theme::neutral());
                }
                let (text, color) = match (&self.log_path, self.log_open) {
                    (Some(_), true) => ("Log: live".to_string(), theme::success()),
                    (Some(_), false) => ("Log: waiting".to_string(), theme::warning()),
                    (None, _) => ("Log: not found".to_string(), theme::warning()),
                };
                let r = widgets::pill(ui, &text, color);
                if let Some(p) = &self.log_path {
                    r.on_hover_text(p);
                }
                if let Some((d, t)) = self.archive {
                    widgets::pill(ui, &format!("Archive {d}/{t}"), theme::neutral());
                }
                let (text, color, tip) = match &self.sidecar {
                    SidecarPhase::Running if self.healthy => {
                        ("Fabric: on", theme::success(), String::new())
                    }
                    SidecarPhase::Running => {
                        ("Fabric: not answering", theme::warning(), String::new())
                    }
                    SidecarPhase::Starting => ("Fabric: starting", theme::warning(), String::new()),
                    SidecarPhase::Disabled(why) => ("Fabric: off", theme::neutral(), why.clone()),
                    SidecarPhase::Down(why) => ("Fabric: down", theme::hostile(), why.clone()),
                };
                let r = widgets::pill(ui, text, color);
                if !tip.is_empty() {
                    r.on_hover_text(tip);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::ghost_button(ui, "Settings").clicked() {
                        open_settings = true;
                    }
                    if self.update_ready.is_some()
                        && widgets::secondary_button(ui, "Update ready").clicked()
                    {
                        open_updates = true;
                    }
                    let g = st.gates.clone();
                    for (slot, s) in screens.chrome.iter_mut() {
                        if *slot == Slot::HeaderRight && shows(s.as_ref(), &g) {
                            let mut cx = st.cx(now);
                            s.show(ui, &mut cx);
                        }
                    }
                });
            });
        });
        if open_settings {
            self.settings_open = true;
        }
        if open_updates {
            self.open_settings("app/updates");
        }
    }

    fn banner(&mut self, ui: &mut Ui, now: Instant) {
        let g = self.st.gates.clone();
        if !self
            .screens
            .chrome
            .iter()
            .any(|(slot, s)| *slot == Slot::Banner && shows(s.as_ref(), &g))
        {
            return;
        }
        let (screens, st) = (&mut self.screens, &mut self.st);
        // With nothing to show (no broadcasts) the strip collapses to zero
        // height instead of leaving an empty framed band under the header.
        let had = self.banner_drawn;
        let mut panel = egui::Panel::top("gc-banner");
        if !had {
            panel = panel
                .frame(egui::Frame::NONE)
                .min_size(0.0)
                .show_separator_line(false);
        }
        let drawn = panel
            .show(ui, |ui| {
                let top = ui.cursor().top();
                for (slot, s) in screens.chrome.iter_mut() {
                    if *slot == Slot::Banner && shows(s.as_ref(), &g) {
                        let mut cx = st.cx(now);
                        s.show(ui, &mut cx);
                    }
                }
                ui.cursor().top() > top + 0.5
            })
            .inner;
        if drawn != had {
            self.banner_drawn = drawn;
            ui.ctx().request_repaint();
        }
    }

    fn tab_strip(&mut self, ui: &mut Ui) {
        let keys = self.visible_tab_keys();
        let labels: Vec<(TabKey, String)> = keys
            .iter()
            .map(|(k, _)| (*k, self.key_title(*k).to_string()))
            .collect();
        let mut current = keys
            .iter()
            .map(|(k, _)| *k)
            .find(|k| self.key_id(*k) == self.selected);
        let mut changed = false;
        egui::Panel::top("gc-tabs").show(ui, |ui| {
            if let Some(cur) = current.as_mut() {
                let items: Vec<(TabKey, &str)> =
                    labels.iter().map(|(k, l)| (*k, l.as_str())).collect();
                changed = widgets::tab_bar(ui, cur, &items);
            } else {
                ui.label(RichText::new("No screens yet").color(theme::dim()));
            }
        });
        if let (true, Some(k)) = (changed, current) {
            self.selected = self.key_id(k).to_string();
            self.screens.stack.clear();
            self.screens.parked = None;
        }
    }

    fn content(&mut self, ui: &mut Ui, now: Instant) {
        let on_group_page = self
            .screens
            .stack
            .last()
            .is_some_and(|(r, _)| group_from_route(r).is_some());
        let voice = self
            .voice
            .as_ref()
            .filter(|_| on_group_page && self.st.gates.allows(gc_screen::ScreenClass::Fabric));
        let voice_view = voice.map(|v| v.view());
        let mut voice_action = None;
        let (screens, st) = (&mut self.screens, &mut self.st);
        let selected = self.selected.clone();
        // Back from the keyboard: Alt+Left, or Escape when no text box,
        // popup or the settings window wants it.
        let mut back = !screens.stack.is_empty()
            && !self.settings_open
            && ui
                .ctx()
                .input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowLeft));
        if !back && !screens.stack.is_empty() && !self.settings_open {
            let ctx = ui.ctx();
            let free = ctx.memory(|m| m.focused().is_none()) && !ctx.any_popup_open();
            back = free
                && ui
                    .ctx()
                    .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        let mut network_sub = self.network_sub.clone();
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some((route, page)) = screens.stack.last_mut() {
                let visible = shows(page.as_ref(), &st.gates);
                // One Back per page: the page's own when it draws one.
                if !(visible && page.draws_back()) {
                    if widgets::ghost_button(ui, "Back")
                        .on_hover_text("Back (Esc or Alt+Left)")
                        .clicked()
                    {
                        back = true;
                    }
                    ui.add_space(4.0);
                }
                if visible {
                    // Electron shows Join voice in the group's header.
                    if let (Some(view), Some(v), Some(key)) =
                        (&voice_view, voice, group_from_route(route))
                    {
                        // By the group's id, even on a page opened by slug.
                        let group = v.button_group_for(&key, page.record_id().as_deref());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Group voice").color(theme::dim()));
                            voice_action = gc_screens_voice::join_button(ui, view, &group);
                        });
                        ui.add_space(4.0);
                    }
                    let mut cx = st.cx(now);
                    page.show(ui, &mut cx);
                } else {
                    unavailable(ui, page.class());
                }
                return;
            }
            let network_shown = screens
                .network
                .iter()
                .any(|(_, s)| shows(s.as_ref(), &st.gates));
            if selected == NETWORK_TAB && network_shown {
                network_tab(ui, screens, st, &mut network_sub, now);
                return;
            }
            if let Some((_, s)) = screens.tabs.iter_mut().find(|(_, s)| s.id() == selected) {
                let mut cx = st.cx(now);
                s.show(ui, &mut cx);
            } else {
                widgets::empty_state(
                    ui,
                    "Nothing here yet",
                    "Screens appear here once they are installed.",
                    None,
                );
            }
        });
        self.network_sub = network_sub;
        if back {
            self.screens.stack.pop();
        }
        if let Some(a) = voice_action {
            self.voice_apply(a);
        }
    }

    // ----- group voice -----

    fn voice_frame(&mut self, ctx: &egui::Context, now: Instant) {
        let open = self.settings_open && self.settings_section == VOICE_SECTION;
        let up = self.st.gates.sidecar_up;
        let who = self.identity.as_ref().map(|i| i.pubkey.clone());
        let Some(v) = self.voice.as_mut() else {
            return;
        };
        v.frame(ctx, now, open);
        // Per-member volumes are kept on this machine (not the sidecar).
        if let Some(volumes) = v.take_saved_volumes_change() {
            self.settings.voice.peer_volumes = volumes;
            self.save_settings();
        }
        let Some(v) = self.voice.as_mut() else {
            return;
        };
        if !open {
            // Listed again on the next open (devices come and go).
            v.forget_devices();
        }
        // Read the saved settings (and a room the sidecar still has us
        // in) when the sidecar comes up and on each unlock.
        if up {
            if self.voice_refreshed.as_ref() != Some(&who) {
                v.refresh();
                self.voice_refreshed = Some(who);
            }
        } else {
            self.voice_refreshed = None;
        }
    }

    fn voice_apply(&mut self, a: gc_screens_voice::model::VoiceAction) {
        let (pubkey, handle) = match &self.identity {
            Some(i) => (Some(i.pubkey.clone()), i.nickname.clone()),
            None => (None, None),
        };
        let Some(v) = self.voice.as_mut() else {
            return;
        };
        if let Outcome::Navigate(route) = v.apply(a, pubkey, handle) {
            self.navigate(&route);
        }
    }

    /// The active voice panel on the right while in voice (or joining).
    fn voice_panel(&mut self, ui: &mut Ui) {
        let Some(v) = self.voice.as_ref() else {
            return;
        };
        let s = &v.state().session;
        if !(s.joined || (s.phase != gc_voice::session::Phase::Idle && s.group_id.is_some())) {
            return;
        }
        let view = v.view();
        let mut action = None;
        egui::Panel::right("gc-voice")
            .resizable(false)
            .exact_size(VOICE_PANEL_WIDTH)
            .show(ui, |ui| {
                action = gc_screens_voice::active_panel(ui, &view);
            });
        if let Some(a) = action {
            self.voice_apply(a);
        }
    }

    fn voice_settings(&mut self, ui: &mut Ui) {
        let Some(v) = self.voice.as_ref() else {
            return;
        };
        widgets::section_label(ui, "Voice");
        let view = v.view();
        if let Some(e) = &view.error {
            ui.label(RichText::new(e).color(theme::warning()));
        }
        if let Some(a) = gc_screens_voice::settings_panel(ui, &view) {
            self.voice_apply(a);
        }
    }

    fn dock(&mut self, ui: &mut Ui, now: Instant) {
        let g = self.st.gates.clone();
        if !self
            .screens
            .chrome
            .iter()
            .any(|(slot, s)| *slot == Slot::Dock && shows(s.as_ref(), &g))
        {
            return;
        }
        let (screens, st) = (&mut self.screens, &mut self.st);
        egui::Panel::bottom("gc-dock")
            .resizable(false)
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.add_space(4.0);
                // Right-aligned and at most 420 pt wide, like the old corner
                // widget, but in its own strip under the content. Top-down:
                // a right-to-left row here was bottom-aligned to the whole
                // window and pushed the button off its lower edge.
                let w = (ui.available_width() - 8.0).clamp(0.0, 420.0);
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            ui.add_space(8.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(w, 0.0),
                                egui::Layout::top_down(egui::Align::Max),
                                |ui| {
                                    for (slot, s) in screens.chrome.iter_mut() {
                                        if *slot == Slot::Dock && shows(s.as_ref(), &g) {
                                            let mut cx = st.cx(now);
                                            s.show(ui, &mut cx);
                                        }
                                    }
                                },
                            );
                        });
                    });
                });
                ui.add_space(4.0);
            });
    }

    fn settings_modal(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.settings_open {
            return;
        }
        let g = self.st.gates.clone();
        let mut sections: Vec<(String, String)> = LOCAL_SECTIONS
            .iter()
            .map(|(id, t)| (id.to_string(), t.to_string()))
            .collect();
        sections.extend(
            self.screens
                .settings
                .iter()
                .filter(|(_, s)| shows(s.as_ref(), &g))
                .map(|(_, s)| (s.id().to_string(), s.title().to_string())),
        );
        if self.voice.is_some() && g.sidecar_up {
            sections.insert(
                LOCAL_SECTIONS.len(),
                (VOICE_SECTION.to_string(), "Voice".to_string()),
            );
        }
        if self.telemetry.is_some() {
            sections.insert(
                LOCAL_SECTIONS.len(),
                (
                    crate::telemetry_view::SECTION.to_string(),
                    crate::telemetry_view::TITLE.to_string(),
                ),
            );
        }
        if !sections.iter().any(|(id, _)| *id == self.settings_section) {
            self.settings_section = sections[0].0.clone();
        }
        let mut close = false;
        let size = ctx.content_rect().size();
        let resp = egui::Modal::new(egui::Id::unique("gc-settings")).show(ctx, |ui| {
            ui.set_width((size.x - 80.0).clamp(320.0, 860.0));
            ui.set_max_height((size.y - 80.0).max(240.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").heading());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::ghost_button(ui, "Close").clicked() {
                        close = true;
                    }
                });
            });
            ui.separator();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(160.0);
                    for (id, title) in &sections {
                        let sel = *id == self.settings_section;
                        if ui.selectable_label(sel, title.as_str()).clicked() {
                            self.settings_section = id.clone();
                        }
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("gc-settings-body")
                        .show(ui, |ui| self.settings_body(ui, ctx, now));
                });
            });
        });
        if close || resp.should_close() {
            self.settings_open = false;
        }
    }

    fn settings_body(&mut self, ui: &mut Ui, ctx: &egui::Context, now: Instant) {
        let section = self.settings_section.clone();
        match section.as_str() {
            "app/general" => self.general_settings(ui),
            "app/log" => self.log_settings(ui),
            "app/snapshots" => self.snapshot_settings(ui),
            "app/overlay" => self.overlay_settings(ui, ctx),
            "app/appearance" => self.appearance_settings(ui, ctx),
            "app/updates" => self.update_settings(ui),
            VOICE_SECTION => self.voice_settings(ui),
            crate::telemetry_view::SECTION => {
                if let Some(t) = self.telemetry.as_mut() {
                    if t.show(ui, &mut self.settings.telemetry) {
                        self.save_settings();
                    }
                }
            }
            "app/data" => {
                widgets::section_label(ui, "Data folder");
                ui.label("Settings, history and snapshots live here, apart from the Electron app.");
                ui.add(egui::Label::new(
                    RichText::new(self.data_dir.to_string_lossy()).monospace(),
                ));
                self.electron_import_settings(ui);
            }
            id => {
                let (screens, st) = (&mut self.screens, &mut self.st);
                if let Some((_, s)) = screens.settings.iter_mut().find(|(_, s)| s.id() == id) {
                    let mut cx = st.cx(now);
                    s.show(ui, &mut cx);
                }
                if id == IDENTITY_SETTINGS {
                    self.auto_lock_settings(ui);
                }
            }
        }
    }

    fn general_settings(&mut self, ui: &mut Ui) {
        widgets::section_label(ui, "General");
        let mut changed = false;
        changed |= ui
            .checkbox(&mut self.settings.notifications, "Desktop notifications")
            .changed();
        let mut adv = self.st.prefs.bool("advancedMode");
        if ui.checkbox(&mut adv, "Advanced mode").changed() {
            self.st.prefs.set("advancedMode", Value::Bool(adv));
        }
        ui.label(
            RichText::new("Shows files, the activity tree, parser rules and raw lines.")
                .small()
                .color(theme::dim()),
        );
        if let Some(hint) = files_hint(self.gates()) {
            ui.label(RichText::new(hint).small().color(theme::warning()));
        }
        let mut off = self.st.prefs.bool("offlineMode");
        if ui.checkbox(&mut off, "Offline Mode").changed() {
            self.st.prefs.set("offlineMode", Value::Bool(off));
            if off {
                // The call runs here, not in the sidecar.
                self.voice_apply(gc_screens_voice::model::VoiceAction::Leave);
            }
            let _ = self.host.send(HostCmd::SetOffline(off));
        }
        ui.label(
            RichText::new(
                "Stops the peer network, chat, voice, Discord and all sharing. Update checks and \
                 game data downloads keep working.",
            )
            .small()
            .color(theme::dim()),
        );
        changed |= ui
            .checkbox(&mut self.settings.start_with_windows, "Start with Windows")
            .changed();
        ui.label(
            RichText::new("Off by default: starting at sign-in slows the PC's boot.")
                .small()
                .color(theme::dim()),
        );
        if cfg!(windows) {
            changed |= ui
                .checkbox(
                    &mut self.settings.fabric_links,
                    "Open fabric: links with this app",
                )
                .changed();
            ui.label(
                RichText::new(
                    "Invites clicked in a browser or in Discord open here. The original \
                     GoonCitizen app takes these links back each time it starts.",
                )
                .small()
                .color(theme::dim()),
            );
        }
        if self.tray.is_some() {
            changed |= ui
                .checkbox(
                    &mut self.settings.quit_on_close,
                    "Closing the window quits the app",
                )
                .changed();
            ui.label(
                RichText::new(
                    "Off: closing hides the window to the tray icon, and the log feed, \
                     overlay, presence and chat keep running. Quit from the tray menu.",
                )
                .small()
                .color(theme::dim()),
            );
        }
        if changed {
            self.save_settings();
        }
    }

    /// Under Identity & presence: Electron's "Auto-lock after idle" choice.
    fn auto_lock_settings(&mut self, ui: &mut Ui) {
        use crate::autolock::{label, OPTIONS};
        ui.add_space(8.0);
        let cur = self.settings.identity_auto_lock_minutes;
        let mut next = cur;
        egui::ComboBox::new("gc-auto-lock", "Auto-lock after idle")
            .selected_text(label(cur))
            .show_ui(ui, |ui| {
                for (m, text) in OPTIONS {
                    ui.selectable_value(&mut next, m, text);
                }
            });
        ui.label(
            RichText::new(
                "Locks the identity when the app has had no keyboard, click or scroll \
                 input for this long, then asks for the password again.",
            )
            .small()
            .color(theme::dim()),
        );
        if next != cur {
            self.settings.identity_auto_lock_minutes = next;
            self.save_settings();
        }
    }

    fn update_settings(&mut self, ui: &mut Ui) {
        use gc_update::Status;
        widgets::section_label(ui, "Updates");
        if ui
            .checkbox(
                &mut self.settings.updates.enabled,
                "Check for updates once a day",
            )
            .changed()
        {
            self.save_settings();
        }
        ui.label(
            RichText::new(
                "Off by default. Checks run in the background at low priority, never in the \
                 first minutes after launch or while the game is writing its log. A new \
                 version is downloaded and its signature checked; it installs only when you \
                 click Restart to install.",
            )
            .small()
            .color(theme::dim()),
        );
        ui.add_space(6.0);
        let feed_label = ui.label("Release feed");
        ui.horizontal(|ui| {
            let r = ui
                .text_edit_singleline(&mut self.update_feed_edit)
                .labelled_by(feed_label.id);
            if r.lost_focus() {
                let v = self.update_feed_edit.trim().to_string();
                if v == self.settings.updates.feed_url {
                    // unchanged
                } else if v.starts_with("https://") {
                    self.settings.updates.feed_url = v;
                    self.save_settings();
                } else {
                    self.toasts
                        .error("The release feed must be an https address");
                    self.update_feed_edit = self.settings.updates.feed_url.clone();
                }
            }
            if ui.small_button("Reset").clicked() {
                self.update_feed_edit = gc_update::DEFAULT_FEED_URL.to_string();
                if self.settings.updates.feed_url != gc_update::DEFAULT_FEED_URL {
                    self.settings.updates.feed_url = gc_update::DEFAULT_FEED_URL.to_string();
                    self.save_settings();
                }
            }
        });
        ui.add_space(6.0);
        let (text, color) = match &self.update_status {
            Status::Off => ("Automatic checks are off.".to_string(), theme::dim()),
            Status::Idle => ("Waiting for the next check.".to_string(), theme::dim()),
            Status::Checking => ("Checking...".to_string(), theme::dim()),
            Status::Downloading { version } => {
                (format!("Downloading version {version}..."), theme::dim())
            }
            Status::UpToDate { version } => (
                format!("Up to date (latest release {version})."),
                theme::success(),
            ),
            Status::Ready { version } => (
                format!("Version {version} is downloaded and verified."),
                theme::success(),
            ),
            Status::Failed(e) => (e.clone(), theme::warning()),
            Status::Refused(e) => (format!("Not installed: {e}."), theme::hostile()),
        };
        ui.label(RichText::new(text).color(color));
        let busy = matches!(
            self.update_status,
            Status::Checking | Status::Downloading { .. }
        );
        ui.horizontal(|ui| {
            if ui
                .add_enabled_ui(!busy, |ui| widgets::secondary_button(ui, "Check now"))
                .inner
                .clicked()
            {
                let _ = self.host.send(HostCmd::CheckForUpdates);
            }
            if let Some(v) = self.update_ready.clone() {
                let waiting = self.update_install_pending || self.update_installing;
                let clicked = ui
                    .add_enabled_ui(!waiting, |ui| {
                        widgets::primary_button(ui, "Restart to install")
                    })
                    .inner
                    .clicked();
                if clicked {
                    self.update_install_pending = true;
                    let _ = self.host.send(HostCmd::InstallUpdate);
                }
                ui.label(
                    RichText::new(format!("Installs version {v}, then closes the app."))
                        .small()
                        .color(theme::dim()),
                );
            }
        });
    }

    fn log_settings(&mut self, ui: &mut Ui) {
        widgets::section_label(ui, "Game log");
        let path_label = ui.label("Game.log path (empty: find it automatically)");
        ui.horizontal(|ui| {
            let r = ui
                .text_edit_singleline(&mut self.log_path_edit)
                .labelled_by(path_label.id);
            if r.lost_focus() {
                let v = self.log_path_edit.trim();
                let new = (!v.is_empty()).then(|| v.to_string());
                if new != self.settings.log_path {
                    self.settings.log_path = new;
                    self.save_settings();
                    if self.log_path_needs_restart() {
                        self.toasts.info(LOG_PATH_RESTART);
                    }
                }
            }
            if widgets::secondary_button(ui, "Choose file").clicked() {
                self.shell_pick(ShellPick::LogPath, PickKind::File);
            }
        });
        if self.log_path_needs_restart() {
            // The engine follows one log for its lifetime; switching it
            // live would touch history saving, so the change waits for a
            // restart, and says so until then.
            ui.horizontal(|ui| {
                ui.label(RichText::new(LOG_PATH_RESTART).color(theme::warning()));
                if widgets::primary_button(ui, "Restart now").clicked() {
                    let ctx = ui.ctx().clone();
                    self.restart_app(&ctx);
                }
            });
        }
        ui.add_space(8.0);
        widgets::section_label(ui, "Imported archives");
        let mut remove: Option<(bool, String)> = None;
        for d in &self.settings.corpus_dirs {
            ui.horizontal(|ui| {
                ui.label(RichText::new(d).monospace());
                if ui.small_button("Remove").clicked() {
                    remove = Some((true, d.clone()));
                }
            });
        }
        for f in &self.settings.corpus_files {
            ui.horizontal(|ui| {
                ui.label(RichText::new(f).monospace());
                if ui.small_button("Remove").clicked() {
                    remove = Some((false, f.clone()));
                }
            });
        }
        if let Some((is_dir, p)) = remove {
            let (dirs, files) = if is_dir {
                self.settings.corpus_dirs.retain(|x| *x != p);
                (vec![p], Vec::new())
            } else {
                self.settings.corpus_files.retain(|x| *x != p);
                (Vec::new(), vec![p])
            };
            let _ = self.host.send(HostCmd::CorpusRemove { dirs, files });
            self.save_settings();
        }
        ui.horizontal(|ui| {
            if widgets::secondary_button(ui, "Add folder").clicked() {
                self.shell_pick(ShellPick::CorpusDirs, PickKind::Folder);
            }
            if widgets::secondary_button(ui, "Add log files").clicked() {
                self.shell_pick(ShellPick::CorpusFiles, PickKind::LogFiles);
            }
        });
    }

    fn snapshot_settings(&mut self, ui: &mut Ui) {
        widgets::section_label(ui, "Snapshots");
        let s = &mut self.settings.snapshots;
        let mut changed = false;
        changed |= ui
            .checkbox(&mut s.enabled, "Take snapshots automatically")
            .changed();
        ui.horizontal(|ui| {
            let l = ui.label("Every");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut s.interval_secs)
                        .range(2..=3600)
                        .suffix(" s"),
                )
                .labelled_by(l.id)
                .changed();
        });
        changed |= ui
            .checkbox(&mut s.auto_purge, "Delete the oldest beyond the limit")
            .changed();
        ui.add_enabled_ui(s.auto_purge, |ui| {
            ui.horizontal(|ui| {
                let l = ui.label("Limit");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut s.max_mb)
                            .range(16..=65536)
                            .suffix(" MB"),
                    )
                    .labelled_by(l.id)
                    .changed();
            });
        });
        if widgets::secondary_button(ui, "Take one now").clicked() {
            let _ = self.host.send(HostCmd::Snapshot);
        }
        ui.label(
            RichText::new(
                AppSettings::snapshots_dir(&self.data_dir)
                    .to_string_lossy()
                    .to_string(),
            )
            .small()
            .monospace()
            .color(theme::dim()),
        );
        if changed {
            self.save_settings();
        }
    }

    fn overlay_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        widgets::section_label(ui, "Overlay");
        let mut changed = false;
        changed |= ui
            .checkbox(
                &mut self.settings.overlay.enabled,
                "Show the in-game overlay",
            )
            .changed();
        let mut edit = self.overlay_interactive;
        if ui
            .add_enabled(
                self.settings.overlay.enabled,
                egui::Checkbox::new(&mut edit, "Edit mode (move it)"),
            )
            .changed()
        {
            self.set_overlay_interactive(ctx, edit);
        }
        ui.horizontal(|ui| {
            ui.label("Shows");
            for v in OverlayView::ALL {
                changed |= ui
                    .radio_value(&mut self.settings.overlay.view, v, v.label())
                    .changed();
            }
        });
        ui.label(
            RichText::new(
                "Primary group lists your primary group's members with their ship and \
                 location; pick the group in the Groups tab.",
            )
            .small()
            .color(theme::dim()),
        );
        // The slider's own text names both the slider and its number box
        // for screen readers.
        changed |= ui
            .add(egui::Slider::new(&mut self.settings.overlay.opacity, 0.2..=1.0).text("Opacity"))
            .changed();
        if widgets::secondary_button(ui, "Reset position").clicked() {
            let monitor = ctx.input(|i| i.viewport().monitor_size);
            let p = match monitor {
                Some(m) => OverlayPlacement::top_right([0.0, 0.0], [m.x, m.y], 16.0),
                None => OverlayPlacement::default(),
            };
            if let Some(pos) = p.pos {
                ctx.send_viewport_cmd_to(
                    overlay_id(),
                    egui::ViewportCommand::OuterPosition(pos.into()),
                );
            }
            self.settings.overlay.placement = p;
            changed = true;
        }
        ui.label(
            RichText::new("Works over borderless windowed games, not exclusive fullscreen.")
                .small()
                .color(theme::dim()),
        );
        if changed {
            if !self.settings.overlay.enabled && self.overlay_interactive {
                self.set_overlay_interactive(ctx, false);
            }
            self.save_settings();
        }
    }
}

fn network_tab(
    ui: &mut Ui,
    screens: &mut Screens,
    st: &mut CxState,
    sub: &mut Option<String>,
    now: Instant,
) {
    let g = st.gates.clone();
    let visible: Vec<usize> = screens
        .network
        .iter()
        .enumerate()
        .filter(|(_, (_, s))| shows(s.as_ref(), &g))
        .map(|(i, _)| i)
        .collect();
    let Some(&first) = visible.first() else {
        widgets::empty_state(ui, "Network unavailable", "Nothing to show here now.", None);
        return;
    };
    let mut cur = visible
        .iter()
        .copied()
        .find(|i| sub.as_deref() == Some(screens.network[*i].1.id()))
        .unwrap_or(first);
    let labels: Vec<(usize, String)> = visible
        .iter()
        .map(|i| (*i, screens.network[*i].1.title().to_string()))
        .collect();
    let items: Vec<(usize, &str)> = labels.iter().map(|(i, l)| (*i, l.as_str())).collect();
    widgets::tab_bar(ui, &mut cur, &items);
    *sub = Some(screens.network[cur].1.id().to_string());
    ui.add_space(6.0);
    let mut cx = st.cx(now);
    screens.network[cur].1.show(ui, &mut cx);
}

fn unavailable(ui: &mut Ui, class: gc_screen::ScreenClass) {
    let body = match class {
        gc_screen::ScreenClass::Local => "This page is turned off right now.",
        gc_screen::ScreenClass::Sidecar => "This page needs the Fabric sidecar.",
        gc_screen::ScreenClass::Fabric => {
            "This page needs the Fabric sidecar and an unlocked identity (not in Offline Mode)."
        }
    };
    widgets::empty_state(ui, "Unavailable", body, None);
}

/// Input that means someone is using the app (not hovering, focus or
/// window changes).
fn is_user_input(e: &egui::Event) -> bool {
    use egui::Event as E;
    match e {
        E::Key { pressed, .. } | E::PointerButton { pressed, .. } => *pressed,
        E::Text(_)
        | E::Paste(_)
        | E::Copy
        | E::Cut
        | E::MouseWheel { .. }
        | E::Zoom(_)
        | E::Touch { .. } => true,
        _ => false,
    }
}

/// Only plain `https://` addresses with no spaces or control characters.
pub fn is_safe_https(url: &str) -> bool {
    url.len() > "https://".len()
        && url.starts_with("https://")
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_urls() {
        assert!(is_safe_https("https://robertsspaceindustries.com/"));
        assert!(!is_safe_https("http://example.com"));
        assert!(!is_safe_https("https://"));
        assert!(!is_safe_https("file:///etc/passwd"));
        assert!(!is_safe_https("https://a.example/ b"));
        assert!(!is_safe_https("javascript:alert(1)"));
    }
}

/// Why the Files tab is hidden while Advanced mode is on, or `None` when it
/// shows (or Advanced mode is off, where the tab is hidden on purpose).
/// Mirrors `documentsVisible()`: advanced, not offline, sidecar up and
/// `runtime.documents.enable === true`.
pub(crate) fn files_hint(g: &Gates) -> Option<&'static str> {
    if !g.advanced {
        return None;
    }
    if g.offline {
        return Some("Files is hidden while Offline Mode is on.");
    }
    if !g.sidecar_up {
        return Some("Files needs the local service (sidecar) running.");
    }
    if !g.feature("documents") {
        return Some(
            "Files needs Document Exchange on: start the app with SC_DOCUMENTS=1, \
             or set documents.enable in settings/local.js, then restart.",
        );
    }
    None
}

#[cfg(test)]
mod files_hint_tests {
    use super::*;

    fn gates(advanced: bool, offline: bool, up: bool, docs: bool) -> Gates {
        let mut g = Gates {
            advanced,
            offline,
            sidecar_up: up,
            ..Default::default()
        };
        g.features.insert("documents".into(), docs);
        g
    }

    #[test]
    fn says_why_files_is_hidden() {
        assert_eq!(files_hint(&gates(false, false, false, false)), None);
        assert_eq!(files_hint(&gates(true, false, true, true)), None);
        assert!(files_hint(&gates(true, true, true, true))
            .unwrap()
            .contains("Offline"));
        assert!(files_hint(&gates(true, false, false, true))
            .unwrap()
            .contains("sidecar"));
        assert!(files_hint(&gates(true, false, true, false))
            .unwrap()
            .contains("SC_DOCUMENTS=1"));
    }
}
