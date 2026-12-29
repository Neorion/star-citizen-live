//! The GoonCitizen desktop app: native window, live feed and history screens.
//!
//! Spec: `rust/docs/port-specs/screens.md`. No launch-at-login is set up
//! here; Settings offers it, off by default.
//!
//! `--version` and `--self-check` print and exit without opening a window
//! (see `gc_app::self_check`).
//!
//! `gc-app --perf-report <file.json>` runs the headless measurement mode
//! instead of opening a window (see `gc_app::perf`).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use gc_app::runtime::{Runtime, RuntimeConfig, Waker};
use gc_app::self_check::{self, CliCommand};
use gc_app::settings::{self, AppSettings};
use gc_app::{overlay_view, App, Shell, ShellParts};
use gc_screen::Prefs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// Longest the window close waits for services to stop.
const SHUTDOWN_BUDGET: Duration = Duration::from_millis(2600);

fn main() -> eframe::Result {
    let t0 = std::time::Instant::now();
    if let Some(cmd) = self_check::command_from_args(std::env::args().skip(1)) {
        let mut out = std::io::stdout().lock();
        let ok = match cmd {
            CliCommand::Version => {
                use std::io::Write;
                let _ = writeln!(out, "{}", self_check::version_line());
                true
            }
            CliCommand::SelfCheck => self_check::run(&mut out, &self_check::Options::default()),
        };
        drop(out);
        std::process::exit(if ok { 0 } else { 1 });
    }
    let args: Vec<String> = std::env::args().collect();
    match gc_app::perf::parse_args(&args) {
        Ok(None) => {}
        Ok(Some(opts)) => std::process::exit(gc_app::perf::run(t0, opts)),
        Err(e) => {
            eprintln!("gc-app: {e}");
            std::process::exit(2);
        }
    }
    let data_dir = settings::data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    // Kept until the end of `main`: "the app runs on this data folder".
    let _running = gc_app::links::claim(&data_dir);
    if let Some(link) = gc_app::links::from_args(&args) {
        // Read by the running app, or by this one once it is up.
        let left = gc_app::links::leave(&data_dir, &link);
        if left.is_ok() && matches!(_running, Ok(None)) {
            return Ok(());
        }
    }
    let app_settings = AppSettings::load(&data_dir);
    let prefs = Prefs::from_map(settings::load_prefs(&data_dir));
    let slot: Arc<Mutex<Option<Runtime>>> = Arc::new(Mutex::new(None));
    let slot_in = Arc::clone(&slot);
    // Set by Settings > Game log > "Restart now".
    let restart = Arc::new(AtomicBool::new(false));
    let restart_in = Arc::clone(&restart);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("GoonCitizen")
            .with_app_id("gooncitizen-rs")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };

    let result = eframe::run_native(
        "GoonCitizen",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let main_ctx = ctx.clone();
            let waker = Waker {
                main: Arc::new(move || main_ctx.request_repaint_of(egui::ViewportId::ROOT)),
                overlay: Arc::new(move || ctx.request_repaint_of(overlay_view::overlay_id())),
            };
            let (mut registry, observers, feeds, stores) = gc_app::assemble_with_stores(&data_dir);
            // One telemetry reader, shared by Settings, the Cockpit tab and
            // the alerts; empty until the player turns telemetry on.
            let telemetry_hub = gc_app::telemetry_view::TelemetryHub::default();
            registry.tab(
                gc_app::cockpit::ORDER,
                gc_app::cockpit::CockpitScreen::new(
                    telemetry_hub.clone(),
                    stores.ships.clone(),
                    stores.gear.clone(),
                ),
            );
            let mut cfg = RuntimeConfig::for_app(&data_dir, &app_settings);
            cfg.core.observers = observers;
            cfg.feeds = Some(feeds);
            let (rt, started) = Runtime::start(cfg, waker)?;
            *slot_in.lock().unwrap_or_else(|e| e.into_inner()) = Some(rt);
            let overlay_on = app_settings.overlay.enabled;
            // Group voice on its own thread; it wakes the window only when
            // what the voice widgets show changes.
            let voice_ctx = cc.egui_ctx.clone();
            let voice = gc_app::voice::app_voice(
                started.voice_remote,
                Arc::new(move || voice_ctx.request_repaint_of(egui::ViewportId::ROOT)),
            );
            let overlay = started.overlay.clone();
            let shell_telemetry = app_settings.telemetry.clone();
            let mut shell = Shell::new(ShellParts {
                registry,
                local: started.local,
                remote: started.remote,
                prefs,
                settings: app_settings,
                data_dir,
                events: started.events,
                host: started.host,
                sidecar: started.sidecar,
                overlay: Some(started.overlay),
            });
            shell.attach_voice(voice);
            // What the reader notices goes to the local stores and overlay.
            let wake_ctx = cc.egui_ctx.clone();
            telemetry_hub.set_sink(gc_app::moment_links::sink(
                stores,
                overlay,
                Arc::new(move || wake_ctx.request_repaint_of(overlay_view::overlay_id())),
            ));
            // The game's own telemetry (off by default; its thread starts
            // only when the player turns it on).
            let tele_ctx = cc.egui_ctx.clone();
            let telemetry = gc_app::telemetry_view::TelemetryPanel::new(
                &shell_telemetry,
                Box::new(gc_telemetry::secret::Keychain),
                Arc::new(move || tele_ctx.request_repaint_of(egui::ViewportId::ROOT)),
                telemetry_hub,
            );
            shell.attach_telemetry(telemetry);
            shell.attach_restart(restart_in);
            // Hide to tray where there is one; without it closing quits.
            let tray = if gc_app::tray::SUPPORTED {
                let (tx, rx) = mpsc::channel();
                match gc_app::tray::Tray::new(&cc.egui_ctx, tx, overlay_on) {
                    Ok(t) => {
                        shell.attach_tray(rx);
                        Some(t)
                    }
                    Err(e) => {
                        eprintln!("gc-app: no tray icon ({e}); closing the window quits");
                        None
                    }
                }
            } else {
                None
            };
            Ok(Box::new(App { shell, tray }))
        }),
    );

    let rt = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
    // Set only by the user's "Restart to install" click, after the MSI was
    // verified again.
    let install = rt.as_ref().and_then(|rt| rt.take_pending_install());
    if let Some(rt) = rt {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("gc-app-shutdown".into())
            .spawn(move || {
                rt.shutdown();
                let _ = tx.send(());
            });
        if rx.recv_timeout(SHUTDOWN_BUDGET).is_err() {
            eprintln!("gc-app: services still stopping; exiting anyway");
        }
    }
    if let Some(msi) = install {
        // The installer replaces this app's files; we exit right after.
        if let Err(e) = gc_update::launch_installer(&msi) {
            eprintln!("gc-app: {e}");
        }
    } else if restart.load(Ordering::Acquire) {
        // After the services stopped, so the new copy finds the database
        // and the ports free.
        match gc_app::restart_command().and_then(|mut c| c.spawn()) {
            Ok(_) => {}
            Err(e) => eprintln!("gc-app: restart failed: {e}"),
        }
    }
    result
}
