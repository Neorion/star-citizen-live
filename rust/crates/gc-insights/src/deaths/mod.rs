//! Death reports (ports the fork's `feat/death-report`, tip 9eb59e9).

pub mod detector;
pub mod observer;
pub mod report;
pub mod signals;
pub mod store;

pub use detector::{DeathDetector, DeathEvent, DetectorOpts, EventKind};
pub use observer::{DeathsObserver, DeathsShared, ScanStats, SharedDeaths};
pub use report::Report;
pub use store::DeathStore;
