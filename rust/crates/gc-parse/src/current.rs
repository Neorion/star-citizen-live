//! Lines from current game builds that the JavaScript parser
//! (`functions/parser.js`) does not read.
//!
//! The rule table in `lib.rs` is a byte-for-byte port of the JS parser and
//! is checked against the golden files and by the upstream sync's
//! `golden_dump` comparison, so new readings are kept out of it (as
//! [`crate::stability`] is). They live here instead and run only on a line
//! the port left as `log:notice`. [`parse_line_current`] is what the app's
//! engine uses; [`crate::parse_line`] stays the faithful port.

use gc_model::ParsedLine;

/// [`crate::parse_line`], then the readings in this module for a line the
/// port did not recognise.
pub fn parse_line_current(line: &str) -> Option<ParsedLine> {
    let p = crate::parse_line(line)?;
    Some(read(&p).unwrap_or(p))
}

/// The reading for a `log:notice` line, or `None` (also for every line the
/// port already recognised). No readings yet.
pub fn read(p: &ParsedLine) -> Option<ParsedLine> {
    if p.kind != "log:notice" {
        return None;
    }
    None
}
