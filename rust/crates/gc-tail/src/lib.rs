//! Follows the live Game.log with file-system events, and finds archived logs without scanning every drive.
//!
//! Scaffold only. Built in Wave 1 against `rust/docs/port-specs/tail.md`.
//! Its gate is the golden or screenshot test named in `rust/PLAN.md`.

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/tail.md";
