//! The GoonCitizen desktop app shell.
//!
//! - [`shell::Shell`] draws the window: tabs from the screens registry, the
//!   Network tab, detail pages, header chrome, gates, toasts and settings.
//!   It is pure UI and runs headless in tests.
//! - [`runtime::Runtime`] owns gc-core, gc-server, the gc-bridge sidecar
//!   and snapshots, and feeds the shell through [`shell::AppEvent`]s.
//! - [`overlay_view`] hosts the gc-overlay window as a deferred viewport.
//! - [`settings`] holds the data folder, `app-settings.json` and `prefs.json`.
//!
//! Spec: `rust/docs/port-specs/screens.md` section 1.

pub mod overlay_view;
pub mod runtime;
pub mod settings;
pub mod shell;

pub use shell::{AppEvent, HostCmd, Shell, ShellParts, SidecarPhase};

use gc_core::Observers;
use gc_screen::Registry;

/// The registry with every screens crate's tabs, settings, chrome and pages.
/// The encrypted identity lives under `data_dir/identity`.
pub fn registry(data_dir: &std::path::Path) -> Registry {
    assemble(data_dir).0
}

/// The registry plus the line observers (deaths, shards, ledger) that the
/// screens crates read from. The observers go into gc-core's config before
/// it starts, so they see every stored line.
pub fn assemble(data_dir: &std::path::Path) -> (Registry, Observers) {
    let mut r = Registry::default();
    let mut obs = Observers::default();
    gc_screens_local::register(&mut r);
    gc_screens_identity::register_with(
        &mut r,
        gc_screens_identity::IdentityConfig::with_data_dir(data_dir),
    );
    gc_screens_social::register(&mut r);
    gc_screens_places::install(data_dir, &mut obs, &mut r);
    gc_insights::install(data_dir, &mut obs, &mut r);
    gc_ledger::install(data_dir, &mut obs, &mut r);
    gc_screens_fleets::install(data_dir, &mut obs, &mut r);
    gc_screens_files::install(data_dir, &mut obs, &mut r);
    (r, obs)
}

/// The eframe app: one shell, drawn into the root viewport.
pub struct App {
    pub shell: Shell,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.shell.ui(ui);
    }

    /// Transparent, so the overlay viewport can be see-through; the main
    /// window's panels paint over it.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}
