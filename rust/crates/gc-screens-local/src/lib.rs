//! Game-log screens: Home and analysis, live feed, my logs, library.
//!
//! Built in Wave 2b. Contract: the `gc-screen` crate. Spec:
//! `rust/docs/port-specs/screens.md` (rows marked L).
//!
//! - [`HomeScreen`] (tab `home`): Analyze filters, KPIs, Missions, Quantum,
//!   Pilots, Deaths & kills, When you fly; Advanced mode adds Activity Tree,
//!   Parser rules and Raw log.
//! - [`FeedScreen`] (Network sub-view `network/feed`): the live feed.
//! - [`MyLogsPage`] (page `/logs`): corpus, folder browser, import, re-scan.
//! - [`LibraryScreen`] (tab `library`, feature `library`): snapshots.
//! - [`StabilityScreen`] (tab `stability`): crashes and disconnects per
//!   game build and ship usage, from gc-stability's store; registered by
//!   the app with [`register_stability`].
//!
//! Every `LocalApi` call runs on a worker thread; screens refresh on bus
//! messages (debounced, only while shown), never on a timer.

mod bg;
pub mod charts;
pub mod feed;
pub mod home;
pub mod library;
pub mod logs;
pub mod model;
pub mod rules;
pub mod stability;
mod widgets;

pub use charts::activity_heatmap;
pub use feed::FeedScreen;
pub use home::HomeScreen;
pub use library::LibraryScreen;
pub use logs::{LogsPages, MyLogsPage};
pub use stability::{StabilityScreen, STABILITY_TAB_ORDER};

use gc_screen::Registry;

/// Adds this crate's tabs, Network sub-view and pages.
pub fn register(r: &mut Registry) {
    r.tab(0, HomeScreen::new());
    r.tab(90, LibraryScreen::new());
    r.network(0, FeedScreen::new());
    r.page(LogsPages);
}

/// Adds the Stability tab over the `stability` observer's store.
pub fn register_stability(r: &mut Registry, store: gc_stability::StabilityHandle) {
    r.tab(STABILITY_TAB_ORDER, StabilityScreen::new(store));
}
