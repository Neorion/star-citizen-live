//! The GoonCitizen desktop app shell.
//!
//! - [`shell::Shell`] draws the window: tabs from the screens registry, the
//!   Network tab, detail pages, header chrome, gates, toasts and settings.
//!   It is pure UI and runs headless in tests.
//! - [`runtime::Runtime`] owns gc-core, gc-server, the gc-bridge sidecar
//!   and snapshots, and feeds the shell through [`shell::AppEvent`]s.
//! - [`overlay_view`] hosts the gc-overlay window as a deferred viewport.
//! - [`settings`] holds the data folder, `app-settings.json` and `prefs.json`.
//! - [`perf`] is the headless measurement mode (`gc-app --perf-report`).
//! - [`cockpit`] is the Cockpit tab and [`cockpit_alerts`] the alert cards and
//!   sounds, both fed by the game's own telemetry (display only).
//!
//! Spec: `rust/docs/port-specs/screens.md` section 1.

pub mod alerts;
pub mod autolock;
pub mod cockpit;
pub mod cockpit_actions;
pub mod cockpit_alerts;
pub mod figure3d;
pub mod links;
pub mod moment_links;
pub mod overlay_view;
pub mod perf;
pub mod runtime;
pub mod safety_net;
pub mod self_check;
pub mod server_feeds;
pub mod settings;
pub mod shell;
pub mod telemetry_view;
pub mod tray;
pub mod voice;

pub use server_feeds::ServerFeeds;
pub use shell::{AppEvent, HostCmd, Shell, ShellParts, SidecarPhase};
pub use tray::TrayCmd;

use gc_core::Observers;
use gc_screen::Registry;

/// The registry with every screens crate's tabs, settings, chrome and pages.
/// The encrypted identity lives under `data_dir/identity`.
pub fn registry(data_dir: &std::path::Path) -> Registry {
    assemble(data_dir).0
}

/// The registry plus the line observers (deaths, shards, ledger, stability, cargo) that the
/// screens crates read from, and the feature state gc-server's owner routes
/// read. The observers go into gc-core's config before it starts, so they
/// see every stored line; the feeds go into [`runtime::RuntimeConfig`].
pub fn assemble(data_dir: &std::path::Path) -> (Registry, Observers, ServerFeeds) {
    let (r, obs, feeds, _) = assemble_with_stores(data_dir);
    (r, obs, feeds)
}

/// The stores on this PC that the game's own reports also feed (see
/// `moment_links`). None of them is served or shared.
#[derive(Clone)]
pub struct LocalStores {
    pub ships: gc_travel::ships::ShipsHandle,
    pub cargo: gc_cargo::CargoHandle,
    pub stability: gc_stability::StabilityHandle,
    /// The disconnect safety net's records.
    pub safety: gc_safety::SafetyHandle,
    /// What you wear and carry, from the game log.
    pub gear: gc_insights::gear::GearHandle,
}

/// [`assemble`], with the local stores.
pub fn assemble_with_stores(
    data_dir: &std::path::Path,
) -> (Registry, Observers, ServerFeeds, LocalStores) {
    let mut r = Registry::default();
    let mut obs = Observers::default();
    // "Where you are": one observer (added by the places crate), shown on
    // Home (no sidecar needed) and on the Map tab.
    let here = gc_travel::here::HereHandle::default();
    gc_screens_local::register_with_here(&mut r, here.clone());
    let here_for_safety = here.clone();
    gc_screens_identity::register_with(
        &mut r,
        gc_screens_identity::IdentityConfig::with_data_dir(data_dir),
    );
    gc_screens_social::register(&mut r);
    gc_screens_places::install_with_here(data_dir, &mut obs, &mut r, here);
    let insights = gc_insights::install(data_dir, &mut obs, &mut r);
    let ledger = gc_ledger::install(data_dir, &mut obs, &mut r);
    let stability = gc_stability::install(data_dir, &data_dir.join(runtime::ENGINE_DIR), &mut obs);
    gc_screens_local::register_stability(&mut r, stability.clone());
    gc_screens_fleets::install(data_dir, &mut obs, &mut r);
    gc_screens_files::install(data_dir, &mut obs, &mut r);
    // Travel first: the Cargo tab's route strip shows its learned times.
    let travel = gc_travel::install(data_dir, &mut obs, &mut r);
    let cargo = gc_cargo::install(data_dir, &mut obs, &mut r, Some(travel));
    let ships = gc_travel::ships::ShipsHandle::open(&data_dir.join(gc_travel::FOLDER));
    obs.add(ships.observer());
    // Last, so the Cargo board, ship places and "where you are" already
    // hold the batch when a disconnect line in it is seen.
    let safety = gc_safety::SafetyHandle::open(data_dir);
    obs.add(safety.observer(safety_net::capture(
        cargo.clone(),
        ships.clone(),
        here_for_safety,
    )));
    r.tab(
        gc_safety::SAFETY_TAB_ORDER,
        gc_safety::SafetyScreen::new(safety.clone()),
    );
    r.chrome(
        gc_screen::Slot::Banner,
        gc_safety::SafetyBanner::new(safety.clone()),
    );
    let feeds = ServerFeeds {
        deaths: insights.deaths,
        shards: insights.shards,
        ledger,
        rescan_wait: server_feeds::RESCAN_WAIT,
    };
    let stores = LocalStores {
        ships,
        cargo,
        stability,
        safety,
        gear: insights.gear,
    };
    (r, obs, feeds, stores)
}

/// The command that starts this program again with the arguments it was
/// started with (Settings > Game log > "Restart now").
pub fn restart_command() -> std::io::Result<std::process::Command> {
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1).filter(|a| {
        // A link was already opened.
        a.to_str().and_then(links::valid).is_none()
    }));
    Ok(cmd)
}

/// The eframe app: one shell, drawn into the root viewport, and the tray
/// icon where there is one.
pub struct App {
    pub shell: Shell,
    pub tray: Option<tray::Tray>,
}

impl eframe::App for App {
    /// Runs before each frame, and alone while the window is hidden to the
    /// tray (eframe then runs no ui pass): tray commands, the close button.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.shell.logic(ctx);
        if let Some(t) = &self.tray {
            t.set_overlay(self.shell.overlay_enabled());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.shell.ui(ui);
    }

    /// Transparent, so the overlay viewport can be see-through; the main
    /// window's panels paint over it.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn restart_runs_this_program_with_its_own_arguments() {
        let cmd = super::restart_command().unwrap();
        assert_eq!(
            std::path::Path::new(cmd.get_program()),
            std::env::current_exe().unwrap()
        );
        let args: Vec<_> = cmd.get_args().map(|a| a.to_os_string()).collect();
        let ours: Vec<_> = std::env::args_os().skip(1).collect();
        assert_eq!(args, ours);
    }
}
