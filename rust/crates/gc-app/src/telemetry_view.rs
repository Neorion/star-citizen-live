//! Settings > Game telemetry: the switch, the passphrase, the status line,
//! a preview of what the game reports, and the SDK's licence notices.
//!
//! The reader thread starts only when the switch is first turned on, and the
//! keychain is read only then, so a player who never uses this pays nothing.
//!
//! The reader sits in a [`TelemetryHub`] that the Cockpit tab and the shell's
//! alerts share, so there is one connection to the game however many views
//! read it.

use egui::{RichText, Ui};
use gc_telemetry::secret::SecretStore;
use gc_telemetry::{
    ActionOutcome, Alert, AlertKind, AlertsOff, Event, MomentSink, Passphrase, Reader,
    ReaderConfig, Snapshot, Status, Waker,
};
use gc_ui_kit::theme;
use gc_ui_kit::widgets;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

use crate::settings::{ActionSettings, TelemetrySettings};

/// The section's id in the Settings list.
pub const SECTION: &str = "app/telemetry";
/// Its title.
pub const TITLE: &str = "Game telemetry";

/// What the Cockpit's action buttons need to know.
#[derive(Clone, Default)]
pub struct ActionSetup {
    pub settings: ActionSettings,
    /// The folder that holds `Game.log` and the player's saved bindings.
    pub game_dir: Option<PathBuf>,
}

/// The one telemetry reader, shared by Settings, the Cockpit tab and the
/// shell's alerts. Empty until the player turns telemetry on.
#[derive(Clone, Default)]
pub struct TelemetryHub {
    reader: Arc<Mutex<Option<Reader>>>,
    /// Where derived moments go; set before the reader starts.
    sink: Arc<Mutex<Option<MomentSink>>>,
    /// What the Cockpit's action buttons may do.
    actions: Arc<Mutex<ActionSetup>>,
    /// Made-up readings, see [`TelemetryHub::fixed`].
    fixed: Option<Arc<Fixed>>,
}

/// Made-up readings for pictures of the Cockpit.
pub struct Fixed {
    pub snapshot: Snapshot,
    pub active: Vec<AlertKind>,
    pub events: Vec<Event>,
}

impl TelemetryHub {
    /// A hub that shows `f` and reads nothing. For the picture tool and
    /// tests only (`gc-telemetry/tests/boundaries.rs` checks that).
    pub fn fixed(f: Fixed) -> TelemetryHub {
        TelemetryHub {
            fixed: Some(Arc::new(f)),
            ..Default::default()
        }
    }
    fn with<R>(&self, f: impl FnOnce(&Reader) -> R) -> Option<R> {
        self.reader
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(f)
    }
    fn is_running(&self) -> bool {
        self.with(|_| ()).is_some()
    }
    fn put(&self, r: Reader) {
        *self.reader.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
    }
    /// Where the reader's derived moments go (`moment_links`). Call it
    /// before the reader starts.
    pub fn set_sink(&self, sink: MomentSink) {
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    }
    fn sink(&self) -> MomentSink {
        self.sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| Arc::new(|_| {}))
    }
    pub fn status(&self) -> Status {
        if self.fixed.is_some() {
            return Status::Connected {
                frames_per_second: 30,
            };
        }
        self.with(Reader::status).unwrap_or(Status::Off)
    }
    pub fn snapshot(&self) -> Option<Snapshot> {
        if let Some(f) = &self.fixed {
            return Some(f.snapshot.clone());
        }
        self.with(Reader::snapshot).flatten()
    }
    /// Alerts that started since the last call (the shell takes them).
    pub fn take_alerts(&self) -> Vec<Alert> {
        self.with(Reader::take_alerts).unwrap_or_default()
    }
    /// Alerts that hold now, most urgent first.
    pub fn active_alerts(&self) -> Vec<AlertKind> {
        if let Some(f) = &self.fixed {
            return f.active.clone();
        }
        self.with(Reader::active_alerts).unwrap_or_default()
    }
    /// What just happened, newest first.
    pub fn events(&self) -> Vec<Event> {
        if let Some(f) = &self.fixed {
            return f.events.clone();
        }
        self.with(Reader::events).unwrap_or_default()
    }
    pub fn action_setup(&self) -> ActionSetup {
        self.actions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    /// Apply the action switches here and in the reader.
    pub fn set_actions(&self, settings: &ActionSettings) {
        self.actions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings = settings.clone();
        self.with(|r| r.set_actions_on(settings.enabled));
    }
    /// The actions the game offers now.
    pub fn offered_actions(&self) -> Arc<[String]> {
        self.with(Reader::offered_actions).unwrap_or_default()
    }
    /// One press, from a Cockpit button (`cockpit_actions.rs` only).
    pub fn press_action(&self, name: &str) -> Option<Receiver<ActionOutcome>> {
        self.with(|r| r.press_action(name))
    }
    pub fn set_alerts_off(&self, off: AlertsOff) {
        self.with(|r| r.set_alerts_off(off));
    }
}

pub struct TelemetryPanel {
    store: Box<dyn SecretStore>,
    waker: Waker,
    hub: TelemetryHub,
    /// The passphrase box. Zeroed when dropped; cleared after a save.
    edit: Zeroizing<String>,
    /// A passphrase is in the keychain (known once looked).
    saved: Option<bool>,
    /// The last save/forget/keychain outcome, and whether it is a problem.
    note: Option<(String, bool)>,
    port_edit: String,
    show_licence: bool,
    actions_ui: crate::cockpit_actions::ActionsSettingsUi,
}

impl TelemetryPanel {
    /// Starts the reader at once only if the switch is already on.
    pub fn new(
        settings: &TelemetrySettings,
        store: Box<dyn SecretStore>,
        waker: Waker,
        hub: TelemetryHub,
    ) -> Self {
        let mut p = TelemetryPanel {
            store,
            waker,
            hub,
            edit: Zeroizing::new(String::new()),
            saved: None,
            note: None,
            port_edit: settings.port.to_string(),
            show_licence: false,
            actions_ui: Default::default(),
        };
        p.hub.set_actions(&settings.actions);
        if settings.enabled {
            p.ensure_reader(settings);
        }
        p
    }

    fn config(settings: &TelemetrySettings) -> ReaderConfig {
        ReaderConfig {
            enabled: settings.enabled,
            port: settings.port,
        }
    }

    fn load_passphrase(&mut self) -> Option<Passphrase> {
        match self.store.load() {
            Ok(Some(s)) => {
                self.saved = Some(true);
                // Saved only after it parsed, so this holds.
                Passphrase::parse(&s).ok().flatten()
            }
            Ok(None) => {
                self.saved = Some(false);
                None
            }
            Err(e) => {
                self.note = Some((e.to_string(), true));
                None
            }
        }
    }

    fn ensure_reader(&mut self, settings: &TelemetrySettings) {
        if self.hub.is_running() {
            return;
        }
        let pass = self.load_passphrase();
        match Reader::start_with(
            Self::config(settings),
            pass,
            self.waker.clone(),
            self.hub.sink(),
        ) {
            Ok(r) => {
                r.set_alerts_off(settings.alerts.off_set());
                r.set_actions_on(settings.actions.enabled);
                self.hub.put(r);
            }
            Err(e) => self.note = Some((format!("The reader could not start: {e}"), true)),
        }
    }

    /// The game log in use; the player's saved bindings are beside it.
    pub fn set_log_path(&self, log: Option<&str>) {
        self.hub
            .actions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .game_dir = log
            .and_then(|l| Path::new(l).parent())
            .map(Path::to_path_buf);
    }

    pub fn status(&self) -> Status {
        self.hub.status()
    }

    pub fn snapshot(&self) -> Option<Snapshot> {
        self.hub.snapshot()
    }

    /// The shared reader handle (the shell drains alerts through it).
    pub fn hub(&self) -> TelemetryHub {
        self.hub.clone()
    }

    /// Draw the section. Returns true when `settings` changed (save them).
    pub fn show(&mut self, ui: &mut Ui, settings: &mut TelemetrySettings) -> bool {
        let mut changed = false;
        widgets::section_label(ui, TITLE);
        for (head, body) in gc_telemetry::EXPLANATION {
            ui.label(RichText::new(*head).strong());
            ui.label(RichText::new(*body).small().color(theme::dim()));
            ui.add_space(4.0);
        }
        let contact = gc_telemetry::CONTACT.map_or_else(
            || "Support and privacy contact: not named yet.".to_string(),
            |c| format!("Support and privacy contact: {c}"),
        );
        ui.label(RichText::new(contact).small().color(theme::dim()));
        ui.label(
            RichText::new(gc_telemetry::INDEPENDENCE)
                .small()
                .color(theme::dim()),
        );
        ui.add_space(8.0);

        if ui
            .checkbox(&mut settings.enabled, "Read the game's telemetry")
            .changed()
        {
            changed = true;
            if settings.enabled {
                self.ensure_reader(settings);
            }
            self.hub.with(|r| r.set_config(Self::config(settings)));
        }

        // Port.
        ui.horizontal(|ui| {
            let l = ui.label("Port");
            let r = ui
                .add(egui::TextEdit::singleline(&mut self.port_edit).desired_width(70.0))
                .labelled_by(l.id);
            if r.lost_focus() {
                match self.port_edit.trim().parse::<u16>() {
                    Ok(p) if p >= 1024 => {
                        if p != settings.port {
                            settings.port = p;
                            changed = true;
                            self.hub.with(|r| r.set_config(Self::config(settings)));
                        }
                    }
                    _ => {
                        self.note = Some(("The port must be 1024 to 65535.".into(), true));
                        self.port_edit = settings.port.to_string();
                    }
                }
            }
            if ui.small_button("Default").clicked() && settings.port != gc_telemetry::DEFAULT_PORT {
                settings.port = gc_telemetry::DEFAULT_PORT;
                self.port_edit = settings.port.to_string();
                changed = true;
                self.hub.with(|r| r.set_config(Self::config(settings)));
            }
        });
        ui.label(
            RichText::new("The game uses 2942 unless you changed grpc.client.server.port.")
                .small()
                .color(theme::dim()),
        );

        // Passphrase.
        ui.add_space(6.0);
        let saved_text = match self.saved {
            Some(true) => "A passphrase is saved in your system keychain.",
            Some(false) => "No passphrase saved.",
            None => "Turn this on to check the keychain for a saved passphrase.",
        };
        ui.label(RichText::new(saved_text).small().color(theme::dim()));
        ui.horizontal(|ui| {
            let l = ui.label("Passphrase");
            ui.add(
                egui::TextEdit::singleline(&mut *self.edit)
                    .password(true)
                    .desired_width(220.0),
            )
            .labelled_by(l.id);
            if ui.button("Save").clicked() {
                self.save(settings);
            }
            if self.saved == Some(true) && ui.button("Forget").clicked() {
                self.forget();
            }
        });
        ui.label(
            RichText::new(gc_telemetry::PASSPHRASE_HINT)
                .small()
                .color(theme::dim()),
        );
        if let Some((text, bad)) = &self.note {
            let color = if *bad { theme::warning() } else { theme::dim() };
            ui.label(RichText::new(text).small().color(color));
        }

        // Status.
        ui.add_space(6.0);
        let status = self.status();
        let color = match &status {
            Status::Connected { .. } => theme::success(),
            Status::Off | Status::Connecting => theme::neutral(),
            _ => theme::warning(),
        };
        ui.horizontal(|ui| {
            ui.label("Status:");
            ui.label(RichText::new(status.line()).color(color));
            if settings.enabled
                && !matches!(status, Status::Connected { .. })
                && ui.small_button("Try now").clicked()
            {
                self.hub.with(Reader::reconnect);
            }
        });
        if status.is_connected() {
            // The frame rate and preview refresh once a second while shown.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
            if let Some(s) = self.snapshot() {
                preview(ui, &s);
            }
        }

        changed |= crate::cockpit_alerts::settings_ui(ui, &mut settings.alerts, &self.hub);
        changed |= self.actions_ui.show(ui, &mut settings.actions, &self.hub);

        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "Uses CIG's Star Citizen SDK {} (for {}), under the Star Citizen Developer \
                 Terms and Licence.",
                gc_telemetry::SDK_RELEASE,
                gc_telemetry::SDK_GAME
            ))
            .small()
            .color(theme::dim()),
        );
        let label = if self.show_licence {
            "Hide the SDK licence and notice"
        } else {
            "Show the SDK licence and notice"
        };
        if widgets::ghost_button(ui, label).clicked() {
            self.show_licence = !self.show_licence;
        }
        if self.show_licence {
            ui.label(RichText::new(gc_telemetry::SDK_NOTICE).small().monospace());
            ui.separator();
            ui.label(RichText::new(gc_telemetry::SDK_LICENSE).small());
        }
        changed
    }

    fn save(&mut self, settings: &TelemetrySettings) {
        match Passphrase::parse(&self.edit) {
            Ok(None) => self.note = Some(("Paste the passphrase first.".into(), true)),
            Err(e) => self.note = Some((format!("Not saved: {e}."), true)),
            Ok(Some(p)) => match self.store.save(self.edit.trim()) {
                Ok(()) => {
                    self.edit.clear();
                    self.saved = Some(true);
                    self.note = Some(("Saved in your system keychain.".into(), false));
                    let running = self.hub.with(|r| r.set_passphrase(Some(p))).is_some();
                    if !running && settings.enabled {
                        self.ensure_reader(settings);
                    }
                }
                Err(e) => self.note = Some((format!("Not saved: {e}"), true)),
            },
        }
    }

    fn forget(&mut self) {
        match self.store.forget() {
            Ok(()) => {
                self.saved = Some(false);
                self.note = Some(("Forgotten.".into(), false));
                self.hub.with(|r| r.set_passphrase(None));
            }
            Err(e) => self.note = Some((format!("Not forgotten: {e}"), true)),
        }
    }
}

fn row(ui: &mut Ui, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).color(theme::dim()));
        ui.label(v);
    });
}

/// What the game reports now, so the player can see it works.
fn preview(ui: &mut Ui, s: &Snapshot) {
    ui.add_space(4.0);
    ui.label(RichText::new("What the game reports now").strong());
    row(ui, "Game", s.game_state);
    if let Some(p) = s.place_line() {
        row(ui, "Where", &p);
    }
    if let Some(j) = &s.jurisdiction {
        row(ui, "Jurisdiction", j);
    }
    if s.armistice {
        row(ui, "Armistice zone", "yes");
    }
    if let Some(v) = &s.vehicle {
        let name = if v.name.is_empty() {
            &v.class_name
        } else {
            &v.name
        };
        row(ui, "Ship", name);
    }
    if let Some(q) = &s.quantum {
        let mut t = q.state.to_string();
        if let Some(d) = &q.destination {
            t.push_str(&format!(" to {d}"));
        }
        if let Some(e) = q.eta_seconds {
            t.push_str(&format!(", {e:.0} s"));
        }
        row(ui, "Quantum", &t);
    }
    if let Some(c) = &s.contract {
        row(
            ui,
            "Tracked contract",
            &format!(
                "{} ({}/{})",
                c.title, c.objectives_completed, c.objectives_total
            ),
        );
    }
    match (&s.shard, s.server_fps, s.ping_ms) {
        (None, None, None) => {
            ui.label(
                RichText::new(
                    "Server frame rate, ping and shard show when Game Telemetry Debug Info is \
                     on in the game's options.",
                )
                .small()
                .color(theme::dim()),
            );
        }
        _ => {
            if let Some(sh) = &s.shard {
                row(ui, "Shard", sh);
            }
            if let Some(f) = s.server_fps {
                row(ui, "Server frame rate", &format!("{f:.0}"));
            }
            if let Some(p) = s.ping_ms {
                row(ui, "Ping", &format!("{p:.0} ms"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_telemetry::secret::MemoryStore;
    use std::sync::Arc;

    fn panel(enabled: bool) -> (TelemetryPanel, TelemetrySettings) {
        let settings = TelemetrySettings {
            enabled,
            ..Default::default()
        };
        let p = TelemetryPanel::new(
            &settings,
            Box::new(MemoryStore::default()),
            Arc::new(|| {}),
            TelemetryHub::default(),
        );
        (p, settings)
    }

    #[test]
    fn off_means_no_thread_and_no_keychain_read() {
        let (p, _) = panel(false);
        assert!(!p.hub.is_running());
        assert_eq!(p.saved, None);
        assert_eq!(p.status(), Status::Off);
    }

    #[test]
    fn saving_clears_the_box_and_keeps_the_passphrase_in_the_store() {
        let (mut p, s) = panel(false);
        p.edit.push_str("  placeholder-pass  ");
        p.save(&s);
        assert!(p.edit.is_empty());
        assert_eq!(p.saved, Some(true));
        assert_eq!(
            p.store.load().unwrap().as_deref().map(String::as_str),
            Some("placeholder-pass")
        );
        p.forget();
        assert_eq!(p.store.load().unwrap(), None);
    }

    #[test]
    fn a_bad_passphrase_is_not_saved() {
        let (mut p, s) = panel(false);
        p.edit.push_str("bad\u{7f}pass");
        p.save(&s);
        assert_eq!(p.store.load().unwrap(), None);
        assert!(p.note.as_ref().is_some_and(|(_, bad)| *bad));
    }

    #[test]
    fn the_section_draws() {
        use egui_kittest::kittest::Queryable;
        let (mut p, mut s) = panel(false);
        let mut h = egui_kittest::Harness::new_ui(move |ui| {
            theme::apply(ui.ctx());
            p.show(ui, &mut s);
        });
        h.run();
        h.get_by_label("Read the game's telemetry");
        h.get_by_label(gc_telemetry::INDEPENDENCE);
    }
}
