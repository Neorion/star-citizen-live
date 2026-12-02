//! Shared contract for every GoonCitizen crate.
//!
//! These types mirror what the current JavaScript app produces, so the Rust
//! port can be checked line for line against the golden files in
//! `rust/golden/expected/`. See `rust/docs/port-specs/parse.md` and
//! `store.md` for where each field comes from in the JS.
//!
//! Rule: change a type here only together with a golden file and a
//! DECISIONS.md entry, because every other crate builds on it.

pub mod api;
pub mod bus;
pub mod cursor;
pub mod event;
pub mod history;
pub mod id;

pub use api::{ApiError, ApiResult, LocalApi};
pub use bus::BusMessage;
pub use cursor::{FileCursor, LogRole, RawLine};
pub use event::{kinds, ParsedLine};
pub use history::{Counts, History, HistoryDoc};
pub use id::id_for;
