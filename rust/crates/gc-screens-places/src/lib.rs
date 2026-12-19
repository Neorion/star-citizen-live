//! Map, locations and location picker screens (through the sidecar's catalog routes).
//!
//! Built in Wave 2c. Contracts: `gc-screen` (screens) and
//! `gc_core::observe` (every parsed line, once). Spec:
//! `rust/docs/port-specs/screens.md` section 2.1 (Map tab, LocationPage,
//! LocationPicker); routes in `server.md` rows 3 and 32-35.
//!
//! - [`map_page::MapScreen`], the Map tab: a 2D map browser (galaxy, star
//!   system, body surface) drawn with the egui painter, catalog search and
//!   the node's recent location reports.
//! - [`location_page::LocationPage`] at `/locations/<slug>` (the JS route)
//!   and the alias `/location/<slug>`.
//! - [`picker::LocationPicker`], a reusable catalog picker for other crates.
//!
//! Every screen is [`gc_screen::ScreenClass::Sidecar`]: data comes through
//! [`gc_screen::Remote`] only while shown, one request per view change, no
//! timers (the JS map components fetch on mount and on navigation only).
//! With no sidecar the screens show an empty state instead of loading.
//!
//! Map tiles and the manifest: see [`assets`]. Deferred: the lazy Three.js
//! `UniverseExplorer` ("3D" mode) and the member markers (the Map tab does
//! not pass members in the JS either).
//!
//! Location reports are kept by the sidecar
//! (`functions/locationReports.js`), not by this crate. "Where you are"
//! ([`here`], gc-travel's `here`, re-exported) is kept from the live
//! Game.log in memory by one line observer (inferred, never saved or
//! sent); the Map tab and the Home tab share it.

pub mod assets;
mod draw;
pub use gc_travel::here;
pub mod location_page;
pub mod map_page;
pub mod model;
pub mod picker;
pub mod universe;
mod util;

#[cfg(test)]
mod tests;

use gc_core::Observers;
use gc_screen::Registry;
use std::path::Path;
use std::sync::Arc;

pub use assets::MapAssets;
pub use picker::{LocationPicker, PickerEvent, PickerProps, Place, PLACE_NONE_SLUG};

/// Tab id and order (screens.md section 1: Map comes after Missions).
pub const MAP_TAB: (&str, i32) = ("map", 20);
/// Page route prefixes: the JS route and a singular alias.
pub const LOCATION_PREFIXES: [&str; 2] = ["/locations/", "/location/"];

/// Adds this crate's screens. `data_dir` is unused: this crate keeps no
/// files of its own (reports live in the sidecar's store).
pub fn install(data_dir: &Path, observers: &mut Observers, r: &mut Registry) {
    install_with_here(data_dir, observers, r, here::HereHandle::default());
}

/// Like [`install`], over a "where you are" handle the caller also gives
/// the Home tab. Adds the handle's one observer.
pub fn install_with_here(
    _data_dir: &Path,
    observers: &mut Observers,
    r: &mut Registry,
    here: here::HereHandle,
) {
    observers.add(here.observer());
    register_full(r, MapAssets::discover(), here);
}

/// Like [`install`] with a chosen map assets folder (tests, or a shell that
/// knows where the JS app lives).
pub fn register_with(r: &mut Registry, assets: Arc<MapAssets>) {
    register_full(r, assets, here::HereHandle::default());
}

fn register_full(r: &mut Registry, assets: Arc<MapAssets>, here: here::HereHandle) {
    r.tab(
        MAP_TAB.1,
        map_page::MapScreen::new(Arc::clone(&assets)).with_here(here),
    );
    for prefix in LOCATION_PREFIXES {
        r.page(location_page::LocationPageFactory {
            prefix,
            assets: Arc::clone(&assets),
        });
    }
}
