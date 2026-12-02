//! Game.log line parser: a port of `functions/parser.js`.
//!
//! Scaffold only. Built in Wave 1 against `rust/docs/port-specs/parse.md`.
//! The gate is `tests/golden.rs`: every fixture line must parse to exactly
//! the JSON in `rust/golden/expected/*.parse.jsonl`.

use gc_model::ParsedLine;

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/parse.md";

/// Parse one log line. Wave 1 replaces this body.
pub fn parse_line(_line: &str) -> Option<ParsedLine> {
    None
}
