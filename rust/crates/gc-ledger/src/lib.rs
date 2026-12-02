//! Spend and income ledger and the mining calculator (ports the fork's
//! feat/ledger and feature/mining-calculator).
//!
//! Built in Wave 2c. Contracts: `gc-screen` (screens) and
//! `gc_core::observe` (every parsed line, once).
//!
//! - **Ledger** ([`ledger`], [`store`], [`parse`], [`resolve`]): kiosk and
//!   terminal buys, commodity buys and sells, and refinery orders rebuilt
//!   from `Game.log`, as a gc-core line observer named `ledger`
//!   ([`store::OBSERVER`]). Stored in `data_dir/ledger/ledger.json`, local
//!   only. Every row is inferred from the log; place names carry an honest
//!   confidence (`exact`, `inferred`, `unresolved`).
//! - **Mining calculator** ([`mining`]): the community rock-crack model over
//!   the baked Star Citizen 4.10.1 reference data. Pure calculation.
//! - Screens: [`LedgerScreen`] (tab `ledger`) and [`MiningScreen`] (tab
//!   `mining`), both class Local.
//!
//! Differences from the JS (feat/ledger cc242ee):
//! - Lines come from gc-core (live tail, archive backfill and replays), so
//!   there is no own file walker, no per-file cursor and no ingest route;
//!   "Rescan" is `Action::Replay("ledger")`. Rows are idempotent by id, as
//!   in the JS, so a rescan adds only what is missing.
//! - Rows are re-resolved on load, so a grown seed names old rows too.
//! - A row closed as `Unknown` (its file ended or was cut between request
//!   and answer) takes the answer a later read (a Rescan) finds; the JS
//!   kept the first result.
//! - The player handle from the kiosk line is never kept, not even in
//!   memory.
//! - The wiki-catalog fallback for place names (`ledgerLocationNames.js`)
//!   is not ported; [`ledger::Ledger::set_location_fallback`] is the hook.
//! - `buildId` is always empty (the JS relay never set it either).
//!
//! See `README.md` in this crate for what is verified and what is inferred.

pub mod http;
pub mod ledger;
pub mod mining;
pub mod parse;
pub mod resolve;
pub mod store;
mod ui_ledger;
mod ui_mining;
mod widgets;

pub use store::{LedgerHandle, LedgerObserver, OBSERVER};
pub use ui_ledger::LedgerScreen;
pub use ui_mining::MiningScreen;

use gc_core::Observers;
use gc_screen::Registry;
use std::path::Path;

/// Tab order of the Ledger: after Missions (10), before Map (20), where the
/// JS `TABS` put it.
pub const LEDGER_TAB_ORDER: i32 = 16;
/// Tab order of the Mining calculator: after Fleets (50), the other
/// loadout tool.
pub const MINING_TAB_ORDER: i32 = 55;

/// Adds the `ledger` line observer and the Ledger and Mining tabs, and
/// returns the ledger (the app hands it to gc-server's routes). The ledger
/// keeps its file in `data_dir/ledger`.
pub fn install(data_dir: &Path, observers: &mut Observers, r: &mut Registry) -> LedgerHandle {
    let ledger = LedgerHandle::open(&data_dir.join("ledger"));
    observers.add(ledger.observer());
    r.tab(LEDGER_TAB_ORDER, LedgerScreen::new(ledger.clone()));
    r.tab(MINING_TAB_ORDER, MiningScreen::new());
    ledger
}
