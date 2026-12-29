//! Death reports and shard capture from Game.log (ports the fork's
//! `feat/death-report` and `feat/shard-capture`).
//!
//! - [`deaths`]: a [`gc_core::LineObserver`] named `deaths` that rebuilds
//!   each death of your own pilot as a report (cause, timeline, position,
//!   gear left on the body), stored in `data_dir/insights/death-reports.jsonl`.
//! - [`gear`]: an observer named `gear` that keeps what you wear and carry
//!   now, stored in `data_dir/insights/gear.json`. The Cockpit shows it.
//! - [`shards`]: an observer named `shards` that records shard joins,
//!   replication-endpoint handoffs and own-actor authority losses, off by
//!   default, stored in `data_dir/insights/shard-capture.jsonl`.
//! - Two tabs (class Local): Deaths (between Missions and Map, as in the
//!   JS dashboard) and Shards (shown in Advanced mode or while capture is
//!   on; the JS had no screen for it).
//!
//! - [`http`]: the JSON shapes gc-server's `/deathreports` and `/shard`
//!   routes answer with (the app connects them at start).
//!
//! Everything here is local only: nothing is published or sent anywhere.

pub mod deaths;
pub mod gear;
pub mod http;
mod journal;
mod notify;
pub mod quiet;
pub mod shards;
pub mod time;
pub mod ui;

use gc_core::Observers;
use gc_screen::Registry;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub use ui::deaths::DeathsScreen;
pub use ui::quiet::QuietServersScreen;
pub use ui::shards::ShardsScreen;

/// This crate's folder under the app's data folder.
pub const FOLDER: &str = "insights";
/// Tab order: after Missions (10), before Map (20), like the JS `TABS`.
pub const DEATHS_TAB_ORDER: i32 = 14;
/// Tab order: last, after Library (90).
pub const SHARDS_TAB_ORDER: i32 = 95;
/// Tab order: after Library (90), just before Shards.
pub const QUIET_TAB_ORDER: i32 = 94;

/// The shared state behind both features, for tests and the app.
pub struct Installed {
    pub deaths: deaths::SharedDeaths,
    pub shards: shards::SharedShards,
    /// What you wear and carry (the Cockpit's On Foot page).
    pub gear: gear::GearHandle,
}

/// Open both stores under `data_dir/insights` and build the shared state.
pub fn open(data_dir: &Path) -> Installed {
    let dir = data_dir.join(FOLDER);
    let store = deaths::DeathStore::open(&dir);
    let fresh = !store.on_disk();
    let deaths = Arc::new(Mutex::new(deaths::DeathsShared {
        store,
        fresh,
        ..Default::default()
    }));
    let shards = Arc::new(Mutex::new(shards::ShardsShared::load(&dir)));
    Installed {
        deaths,
        shards,
        gear: gear::GearHandle::open(&dir),
    }
}

/// Adds the `deaths`, `shards` and `gear` line observers, their two tabs and the
/// Quiet servers tab, and
/// returns the shared state (the app hands it to gc-server's routes).
pub fn install(data_dir: &Path, observers: &mut Observers, r: &mut Registry) -> Installed {
    let i = open(data_dir);
    observers.add(deaths::DeathsObserver::new(Arc::clone(&i.deaths)));
    observers.add(shards::ShardsObserver::new(Arc::clone(&i.shards)));
    observers.add(i.gear.observer());
    r.tab(DEATHS_TAB_ORDER, DeathsScreen::new(Arc::clone(&i.deaths)));
    r.tab(SHARDS_TAB_ORDER, ShardsScreen::new(Arc::clone(&i.shards)));
    r.tab(QUIET_TAB_ORDER, QuietServersScreen::new());
    i
}
