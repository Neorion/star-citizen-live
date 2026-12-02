//! `gc-app --perf-report`: the headless measurement mode starts the real
//! services, never opens a window, and writes a report with numbers only.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

fn fixture(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../golden/fixtures")
        .join(name);
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn perf_mode_writes_a_report_without_a_window() {
    let dir = tempfile::tempdir().unwrap();
    let live_dir = dir.path().join("StarCitizen").join("LIVE");
    std::fs::create_dir_all(live_dir.join("logbackups")).unwrap();
    let live = live_dir.join("Game.log");
    std::fs::write(&live, fixture("sample-missions.log")).unwrap();
    std::fs::write(
        live_dir.join("logbackups").join("old.log"),
        fixture("sample-combat.log"),
    )
    .unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let settings = serde_json::json!({
        "logPath": live.to_string_lossy(),
        "sidecar": false,
        "serverPort": 0,
    });
    std::fs::write(data.join("app-settings.json"), settings.to_string()).unwrap();
    let report = dir.path().join("report.json");

    let run = || {
        let out = Command::new(env!("CARGO_BIN_EXE_gc-app"))
            .arg("--perf-report")
            .arg(&report)
            .args(["--perf-settle-secs", "0", "--perf-idle-secs", "0.5"])
            .args([
                "--perf-active-secs",
                "0.3",
                "--perf-catchup-timeout-secs",
                "60",
            ])
            .env("GC_DATA_DIR", &data)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(
            out.status.success(),
            "exit {:?}\n{stdout}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        for ev in [
            "live-feed-ready",
            "history-caught-up",
            "idle-start",
            "active-end",
            "report-written",
        ] {
            assert!(stdout.contains(&format!("PERF {ev} ")), "{ev}: {stdout}");
        }
        let text = std::fs::read_to_string(&report).unwrap();
        assert!(
            !text.contains(&*dir.path().to_string_lossy()),
            "no paths in the report"
        );
        serde_json::from_str::<Value>(&text).unwrap()
    };

    let first = run();
    assert_eq!(first["schema"], 1);
    assert!(first["launch"]["live_feed_ms"].as_u64().is_some());
    assert!(first["launch"]["history_caught_up_ms"].as_u64().is_some());
    assert_eq!(first["launch"]["history_files"], 1);
    assert_eq!(
        first["reads"]["archive_opens"], 1,
        "the backup is read once"
    );
    assert!(first["idle"]["secs"].as_f64().unwrap() >= 0.5);
    assert!(first["active"]["secs"].as_f64().unwrap() >= 0.3);
    assert_eq!(first["ui"]["headless"], true);
    assert!(
        first["ui"]["frames"].as_u64().unwrap() >= 1,
        "the shell drew"
    );
    assert_eq!(first["shutdown_clean"], true);
    if cfg!(any(target_os = "linux", windows)) {
        assert!(first["memory"]["peak_rss_mb"].as_f64().unwrap() > 0.0);
    }

    // The second launch finds the backup unchanged and does not read it.
    let second = run();
    assert_eq!(second["reads"]["archive_opens"], 0);
    assert_eq!(second["reads"]["archive_bytes"], 0);
    assert!(second["launch"]["live_feed_ms"].as_u64().is_some());
}

#[test]
fn bad_perf_options_exit_with_an_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_gc-app"))
        .args(["--perf-report", "r.json", "--perf-idle-secs", "soon"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--perf-idle-secs"));
}
