//! The Files tab (documents), file and collection pages, and the header
//! search box, through the sidecar.
//!
//! Built in Wave 2d. Contract: the `gc-screen` crate. Spec:
//! `rust/docs/port-specs/screens.md` section 2.2 (DocumentExchange,
//! FilePage, CollectionRecord, AppSearch); routes in `server.md` rows 73-75
//! and 96.
//!
//! - [`files_tab::FilesScreen`], the Files tab (`documents`, order 30):
//!   shown only with Advanced mode, the documents feature on and Offline
//!   Mode off (Dashboard.js:961-969).
//! - [`file_page::FilePage`] at `/files/<id>`.
//! - [`collection_page::CollectionPage`] at `/collections/<kind>/<id>`.
//! - [`search::AppSearch`] in the header ([`gc_screen::Slot::HeaderRight`]).
//!
//! Every screen is [`gc_screen::ScreenClass::Sidecar`] and shows an empty
//! state, sending nothing, while the identity is locked. Requests go through
//! [`gc_screen::Remote`] only from `show`, so hidden screens cost nothing.
//! Publishing, pinning, signer sync, budget-agent wants and peer inventory queries reach peers;
//! each happens only on a button the user presses, as in the JS.
//!
//! No line observers and no files of its own: the catalog lives in the
//! sidecar's store.

pub mod collection_page;
pub mod file_page;
pub mod files_tab;
pub mod model;
pub mod sealed;
pub mod search;
mod util;

#[cfg(test)]
mod tests;

use gc_core::Observers;
use gc_screen::{Registry, Slot};
use std::path::Path;

/// Tab id and order (DECISIONS Wave 2c notes: Files 30).
pub const FILES_TAB: (&str, i32) = (files_tab::FILES_TAB_ID, 30);

/// Adds this crate's screens. `data_dir` and `observers` are unused: the
/// document catalog is kept by the sidecar, not by this crate.
pub fn install(_data_dir: &Path, _observers: &mut Observers, r: &mut Registry) {
    register(r);
}

/// Adds the Files tab, the two pages and the header search box.
pub fn register(r: &mut Registry) {
    r.tab(FILES_TAB.1, files_tab::FilesScreen::new());
    r.page(file_page::FilePageFactory);
    r.page(collection_page::CollectionPageFactory);
    r.chrome(Slot::HeaderRight, search::AppSearch::new());
}
