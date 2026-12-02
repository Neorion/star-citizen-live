//! Performance harness for the Rust GoonCitizen app.
//!
//! - [`corpus`]: writes a synthetic Star Citizen log archive (live
//!   `Game.log` plus `logbackups`) of a chosen size from the golden fixture
//!   line shapes, placeholder names and ids only, deterministic by seed.
//! - [`drive`]: launches `gc-app --perf-report` against such an archive
//!   (twice by default), appends game-like lines while the app measures its
//!   active phase, merges the per-launch reports and checks the targets.
//! - [`targets`]: the pass/fail rules (rust/PLAN.md "Performance targets").
//!
//! The binary `gc-perf` has the subcommands `gen` and `run`.

pub mod corpus;
pub mod drive;
pub mod lines;
pub mod targets;

/// Parse a size like `4GiB`, `1.5G`, `512MiB`, `800M`, `64k` or bytes.
/// Binary units either way (`G` = `GiB`).
pub fn parse_size(s: &str) -> Option<u64> {
    let t = s.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let n: f64 = num.parse().ok()?;
    let mult: u64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        _ => return None,
    };
    (n.is_finite() && n >= 0.0).then_some((n * mult as f64) as u64)
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes() {
        use super::parse_size;
        assert_eq!(parse_size("4GiB"), Some(4 << 30));
        assert_eq!(parse_size("1.5G"), Some(3 << 29));
        assert_eq!(parse_size("512mb"), Some(512 << 20));
        assert_eq!(parse_size("64k"), Some(65536));
        assert_eq!(parse_size("100"), Some(100));
        assert_eq!(parse_size("4 TB"), None);
        assert_eq!(parse_size("x"), None);
    }
}
