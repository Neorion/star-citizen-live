//! Fleets, the ship picker and peer profiles (through the sidecar).
//!
//! Built in Wave 2d. Contract: `gc-screen`. Spec:
//! `rust/docs/port-specs/screens.md` section 2 (rows Fleet, ShipPicker,
//! ProfilePage); routes in `server.md` rows 31, 36-42 and 63.
//!
//! - [`fleet::FleetScreen`], the Fleets tab (id `"fleet"`, order 50): custom
//!   rosters and Starjump / FleetViewer imports, edited against the ship
//!   catalog. Sharing to peers and groups is Fabric-backed and shows only
//!   with a signed-in identity outside Offline Mode
//!   ([`gc_screen::Gates::allows`] with [`gc_screen::ScreenClass::Fabric`]);
//!   so do the presence strip and the group list.
//! - [`ship_picker::ShipPicker`], a reusable catalog picker (for the
//!   identity presence chip): it reports the chosen ship, saving is the
//!   caller's job.
//! - [`profile::ProfilePage`] at `/profiles/<id>`. **Linking from another
//!   crate:** push `Action::Navigate(gc_screens_fleets::profile_route(id))`,
//!   i.e. `"/profiles/<encoded id>"`. The leading `/` is required: the
//!   shell opens pages only for routes that start with `/`, and treats
//!   anything else as a tab id.
//!
//! All three are [`gc_screen::ScreenClass::Sidecar`]: fleets live in the
//! sidecar's store (the JS keeps them there too; the Fleets tab stays
//! visible in Offline Mode, without sharing). With no sidecar they show an
//! empty state. Requests go out only while a screen is shown; the only
//! timers are the 30 s presence refresh on the Fleets tab (JS parity) and
//! the typing delay of the catalog search.
//!
//! The pure roster helpers the JS runs client-side are ported in
//! [`roster`] with the JS test cases.
//!
//! No line observers and no files of its own: `install` ignores
//! `data_dir`.

pub mod fleet;
pub mod model;
mod notes;
pub mod profile;
pub mod roster;
pub mod ship_picker;
mod util;

#[cfg(test)]
mod tests;

use gc_core::Observers;
use gc_screen::Registry;
use std::path::Path;

pub use fleet::FleetScreen;
pub use model::CatalogShip;
pub use notes::{bare_key, groups_with};
pub use profile::{profile_route, ProfilePage, ProfilePageFactory, PROFILE_PREFIX};
pub use ship_picker::{ShipEvent, ShipPicker, ShipPickerProps, ShipRef, SHIP_NONE_SLUG};

/// Tab id and order (DECISIONS.md Wave 2c tab order: Fleets 50).
pub const FLEET_TAB: (&str, i32) = (fleet::FLEET_TAB_ID, 50);

/// Adds the Fleets tab and the profile page.
pub fn install(_data_dir: &Path, _observers: &mut Observers, r: &mut Registry) {
    register(r);
}

/// Same as [`install`] without the core arguments (tests, other shells).
pub fn register(r: &mut Registry) {
    r.tab(FLEET_TAB.1, FleetScreen::new());
    r.page(ProfilePageFactory);
}
