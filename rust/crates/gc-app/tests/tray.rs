//! Hide to tray (port of Electron's `main.js` tray and close handler):
//! closing the window hides it while a tray icon exists, the tray brings it
//! back or quits, and a hidden window draws no screens and does not repaint
//! on its own. The tray icon itself is native (Windows and macOS); here the
//! shell gets its commands through the same channel the icon uses.

use egui::{vec2, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_app::settings::AppSettings;
use gc_app::{AppEvent, HostCmd, Shell, ShellParts, SidecarPhase, TrayCmd};
use gc_model::{BusMessage, Counts};
use gc_screen::testing::{FakeLocal, FakeTransport};
use gc_screen::{Cx, Prefs, Registry, Screen};
use std::sync::mpsc::{self, Receiver, Sender};

struct Home;

impl Screen for Home {
    fn id(&self) -> &str {
        "home"
    }
    fn title(&self) -> &str {
        "Home"
    }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Cx<'_>) {
        ui.label("screen:home");
    }
}

struct Env {
    h: Harness<'static, Shell>,
    events: Sender<AppEvent>,
    host: Receiver<HostCmd>,
    tray: Option<Sender<TrayCmd>>,
}

impl Env {
    fn new(with_tray: bool) -> Env {
        let mut r = Registry::default();
        r.tab(0, Home);
        let (ev_tx, ev_rx) = mpsc::channel();
        let (host_tx, host_rx) = mpsc::channel();
        let mut shell = Shell::new(ShellParts {
            registry: r,
            local: FakeLocal::new(),
            remote: FakeTransport::new().remote(),
            prefs: Prefs::default(),
            settings: AppSettings::default(),
            data_dir: std::env::temp_dir().join("gc-app-tray-test"),
            events: ev_rx,
            host: host_tx,
            sidecar: SidecarPhase::Disabled("test".into()),
            overlay: None,
        });
        let tray = with_tray.then(|| {
            let (tx, rx) = mpsc::channel();
            shell.attach_tray(rx);
            tx
        });
        // eframe calls `logic` before each `ui`, and alone while hidden.
        let mut h = Harness::builder()
            .with_size(vec2(1000.0, 700.0))
            .build_ui_state(
                |ui, s: &mut Shell| {
                    let ctx = ui.ctx().clone();
                    s.logic(&ctx);
                    s.ui(ui);
                },
                shell,
            );
        h.run();
        Env {
            h,
            events: ev_tx,
            host: host_rx,
            tray,
        }
    }
    fn shell(&self) -> &Shell {
        self.h.state()
    }
    /// The player clicks the window's close button; one frame runs.
    fn close_button(&mut self) -> Vec<ViewportCommand> {
        self.h
            .input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .events
            .push(ViewportEvent::Close);
        self.h.step();
        self.commands()
    }
    fn tray(&mut self, cmd: TrayCmd) -> Vec<ViewportCommand> {
        self.tray.as_ref().expect("tray").send(cmd).unwrap();
        self.h.step();
        self.commands()
    }
    fn commands(&self) -> Vec<ViewportCommand> {
        self.h
            .output()
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|o| o.commands.clone())
            .unwrap_or_default()
    }
    fn host_cmds(&self) -> Vec<&'static str> {
        self.host.try_iter().map(|c| c.name()).collect()
    }
}

#[test]
fn close_hides_to_tray_by_default() {
    let mut e = Env::new(true);
    assert!(!e.shell().settings().quit_on_close, "hide is the default");
    let cmds = e.close_button();
    assert!(cmds.contains(&ViewportCommand::CancelClose), "{cmds:?}");
    assert!(cmds.contains(&ViewportCommand::Visible(false)), "{cmds:?}");
    assert!(e.shell().window_hidden());
    assert!(!e.shell().quitting());
}

#[test]
fn hidden_window_draws_nothing_and_stays_idle() {
    let mut e = Env::new(true);
    e.close_button();
    assert!(e.shell().window_hidden());
    // No screens draw (no pollers, no timers), and nothing asks for frames.
    let steps = e.h.run();
    assert!(steps <= 2, "hidden shell ran {steps} frames");
    assert!(e.h.query_by_label("screen:home").is_none());
    // Events still arrive (the channel does not grow while hidden).
    e.events
        .send(AppEvent::Bus(BusMessage::HistoryUpdated(Counts {
            missions: 7,
            ..Default::default()
        })))
        .unwrap();
    let steps = e.h.run();
    assert!(steps <= 2, "hidden shell ran {steps} frames");
    assert_eq!(e.shell().counts().missions, 7);
}

#[test]
fn tray_click_and_show_bring_the_window_back() {
    let mut e = Env::new(true);
    e.close_button();
    let cmds = e.tray(TrayCmd::Show);
    assert!(cmds.contains(&ViewportCommand::Visible(true)), "{cmds:?}");
    assert!(cmds.contains(&ViewportCommand::Focus), "{cmds:?}");
    assert!(!e.shell().window_hidden());
    e.h.run();
    assert!(e.h.query_by_label("screen:home").is_some());

    // A single click toggles, as Electron's tray does.
    let cmds = e.tray(TrayCmd::Toggle);
    assert!(cmds.contains(&ViewportCommand::Visible(false)), "{cmds:?}");
    assert!(e.shell().window_hidden());
    let cmds = e.tray(TrayCmd::Toggle);
    assert!(cmds.contains(&ViewportCommand::Visible(true)), "{cmds:?}");
    assert!(!e.shell().window_hidden());
}

#[test]
fn tray_quit_closes_for_real() {
    let mut e = Env::new(true);
    e.close_button();
    let cmds = e.tray(TrayCmd::Quit);
    assert!(cmds.contains(&ViewportCommand::Close), "{cmds:?}");
    assert!(e.shell().quitting());
    // The close that follows is not turned into a hide.
    let cmds = e.close_button();
    assert!(!cmds.contains(&ViewportCommand::CancelClose), "{cmds:?}");
}

#[test]
fn tray_overlay_item_switches_the_overlay_setting() {
    let mut e = Env::new(true);
    assert!(!e.shell().overlay_enabled());
    e.tray(TrayCmd::ToggleOverlay);
    assert!(e.shell().overlay_enabled());
    assert!(e.shell().settings().overlay.enabled);
    assert!(e.host_cmds().contains(&"save-settings"));
    e.tray(TrayCmd::ToggleOverlay);
    assert!(!e.shell().overlay_enabled());
}

#[test]
fn close_quits_without_a_tray() {
    let mut e = Env::new(false);
    assert!(!e.shell().has_tray());
    let cmds = e.close_button();
    assert!(!cmds.contains(&ViewportCommand::CancelClose), "{cmds:?}");
    assert!(!e.shell().window_hidden());
    assert!(e.shell().quitting());
    // The setting is not offered when there is no tray.
    e.h.get_by_label("Settings").click();
    e.h.run();
    assert!(e
        .h
        .query_by_label("Closing the window quits the app")
        .is_none());
}

#[test]
fn close_quits_when_the_setting_says_so() {
    let mut e = Env::new(true);
    e.h.get_by_label("Settings").click();
    e.h.run();
    e.h.get_by_label("Closing the window quits the app").click();
    e.h.run();
    assert!(e.shell().settings().quit_on_close);
    assert!(e.host_cmds().contains(&"save-settings"));
    let cmds = e.close_button();
    assert!(!cmds.contains(&ViewportCommand::CancelClose), "{cmds:?}");
    assert!(e.shell().quitting());
}
