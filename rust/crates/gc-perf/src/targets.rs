//! Pass/fail rules for a merged report (rust/PLAN.md "Performance targets").
//!
//! - live feed within 3 s of launch, on every launch (measured from the
//!   harness spawning the process when available, else from `main`);
//! - steady memory under 150 MB on every launch (largest resident set
//!   sampled after history caught up, idle and active phases);
//! - idle CPU under 1 % on every launch (share of all logical CPUs, the
//!   Task Manager convention `measure-electron.ps1` also uses);
//! - no archive file opened or read on any launch after the first.

use serde_json::{json, Value};

pub const LIVE_FEED_MS: f64 = 3000.0;
pub const STEADY_MB: f64 = 150.0;
pub const IDLE_CPU_PCT: f64 = 1.0;

/// The time to the live feed a launch report gives, preferring the
/// harness's outside measurement.
pub fn live_feed_ms(launch: &Value) -> Option<f64> {
    launch["external"]["live_feed_ms"]
        .as_f64()
        .or_else(|| launch["launch"]["live_feed_ms"].as_f64())
}

fn check(name: &str, launch: usize, value: Option<f64>, limit: f64, unit: &str) -> Value {
    let pass = value.is_some_and(|v| v < limit);
    json!({
        "target": name,
        "launch": launch,
        "value": value,
        "limit": limit,
        "unit": unit,
        "pass": pass,
    })
}

/// One row per target and launch, and whether all passed.
pub fn evaluate(launches: &[Value]) -> (Vec<Value>, bool) {
    let mut rows = Vec::new();
    for (i, l) in launches.iter().enumerate() {
        let n = i + 1;
        rows.push(check(
            "launch_to_live_feed",
            n,
            live_feed_ms(l),
            LIVE_FEED_MS,
            "ms",
        ));
        rows.push(check(
            "steady_memory",
            n,
            l["memory"]["steady_rss_mb"].as_f64(),
            STEADY_MB,
            "MB",
        ));
        rows.push(check(
            "idle_cpu",
            n,
            l["idle"]["cpu_pct"].as_f64(),
            IDLE_CPU_PCT,
            "%",
        ));
        if n > 1 {
            let opens = l["reads"]["archive_opens"].as_u64();
            let bytes = l["reads"]["archive_bytes"].as_u64();
            rows.push(json!({
                "target": "no_archive_reread",
                "launch": n,
                "value": { "archive_opens": opens, "archive_bytes": bytes },
                "limit": 0,
                "unit": "files and bytes",
                "pass": opens == Some(0) && bytes == Some(0),
            }));
        }
        if l["launch"]["history_caught_up_ms"].is_null() {
            rows.push(json!({
                "target": "history_caught_up",
                "launch": n,
                "value": null,
                "limit": "before the catch-up timeout",
                "unit": "ms",
                "pass": false,
            }));
        }
    }
    let pass = !rows.is_empty() && rows.iter().all(|r| r["pass"] == true);
    (rows, pass)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(live: f64, mb: f64, cpu: f64, opens: u64, bytes: u64) -> Value {
        json!({
            "launch": { "live_feed_ms": 10.0, "history_caught_up_ms": 50 },
            "external": { "live_feed_ms": live },
            "memory": { "steady_rss_mb": mb },
            "idle": { "cpu_pct": cpu },
            "reads": { "archive_opens": opens, "archive_bytes": bytes },
        })
    }

    #[test]
    fn all_pass() {
        let (rows, pass) = evaluate(&[
            launch(900.0, 80.0, 0.1, 40, 1 << 30),
            launch(300.0, 60.0, 0.05, 0, 0),
        ]);
        assert!(pass, "{rows:#?}");
        // 3 per launch plus the re-read check on launch 2.
        assert_eq!(rows.len(), 7);
    }

    #[test]
    fn each_target_can_fail() {
        let ok = launch(900.0, 80.0, 0.1, 0, 0);
        for bad in [
            launch(3000.0, 80.0, 0.1, 0, 0),
            launch(900.0, 150.0, 0.1, 0, 0),
            launch(900.0, 80.0, 1.0, 0, 0),
            launch(900.0, 80.0, 0.1, 1, 0),
            launch(900.0, 80.0, 0.1, 0, 4096),
        ] {
            let (_, pass) = evaluate(&[ok.clone(), bad]);
            assert!(!pass);
        }
        let mut no_history = ok.clone();
        no_history["launch"]["history_caught_up_ms"] = Value::Null;
        assert!(!evaluate(&[no_history]).1);
        assert!(!evaluate(&[]).1);
    }

    #[test]
    fn falls_back_to_the_inside_time() {
        let mut l = launch(0.0, 1.0, 0.0, 0, 0);
        l["external"] = Value::Null;
        assert_eq!(live_feed_ms(&l), Some(10.0));
    }
}
