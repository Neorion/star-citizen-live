//! Stability rules (`gc_parse::stability`): the `<Channel Process
//! Disconnection>` line with its cause and crash detail, and the build
//! header. Ported from the fork's `feature/stability-session-health`
//! (`app/parser.js`, commit 7b8aee0), without the player GEID.
//!
//! Fixtures: `golden/rust-fixtures/stability.log` (placeholders only:
//! TestPilot, ids 9000000000xx, documentation-range IPs). That folder is
//! not read by `tests/golden.rs`, because the JS parser has no such rule
//! and `golden/expected/` is generated from the JS only.

use gc_parse::stability::{
    build_header, crash_detail, disconnect_category, process_disconnection, BuildField, Category,
    CrashDetail,
};
use gc_parse::{parse_line, ship_name};
use std::path::PathBuf;

fn golden(dir: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../golden")
        .join(dir)
}

fn fixture_lines() -> Vec<String> {
    std::fs::read_to_string(golden("rust-fixtures").join("stability.log"))
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

#[test]
fn process_disconnection_lines_give_cause_reason_host_and_uptime() {
    let lines = fixture_lines();
    let got: Vec<_> = lines
        .iter()
        .filter_map(|l| process_disconnection(&parse_line(l).unwrap()))
        .collect();
    assert_eq!(got.len(), 5, "five process-disconnection lines");
    assert_eq!(got[0].cause, "30010");
    assert_eq!(got[0].reason, "Nub destroyed");
    assert_eq!(got[0].host_type, "GameClient");
    assert_eq!(got[0].uptime_secs, Some(300.0));
    assert_eq!(got[1].host_type, "Replicant");
    assert_eq!(got[2].cause, "30028");
    assert_eq!(got[3].cause, "30013");
    assert_eq!(got[3].uptime_secs, Some(2400.5));
    assert_eq!(got[4].cause, "99999");
    assert_eq!(got[4].uptime_secs, None, "uptime is optional");
}

#[test]
fn the_rule_keeps_no_player_id_or_name() {
    for l in fixture_lines() {
        if let Some(d) = process_disconnection(&parse_line(&l).unwrap()) {
            let dbg = format!("{d:?}");
            assert!(!dbg.contains("900000000001"), "no GEID kept: {dbg}");
            assert!(!dbg.contains("TestPilot"), "no nickname kept: {dbg}");
            assert!(!dbg.contains("192.0.2."), "no address kept: {dbg}");
        }
    }
}

#[test]
fn the_narrower_channel_disconnected_tag_is_not_this_rule() {
    let lines = fixture_lines();
    let narrow = parse_line(&lines[5]).unwrap();
    assert_eq!(narrow.tag.as_deref(), Some("Channel Disconnected"));
    assert_eq!(
        narrow.kind, "session:disconnect",
        "the JS rule still applies"
    );
    assert!(process_disconnection(&narrow).is_none());
}

#[test]
fn the_base_parser_is_unchanged_for_process_disconnection_lines() {
    // The JS parser has no rule for this tag, so the base parser must keep
    // answering `log:notice` (golden parity and the live feed).
    for l in fixture_lines() {
        let p = parse_line(&l).unwrap();
        if p.tag.as_deref() == Some("Channel Process Disconnection") {
            assert_eq!(p.kind, "log:notice");
        }
    }
}

#[test]
fn no_golden_fixture_line_matches_the_stability_rule() {
    // The JS golden fixtures hold only the narrower tag: no false hits.
    let mut seen = 0;
    for e in std::fs::read_dir(golden("fixtures")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "log") {
            continue;
        }
        for l in std::fs::read_to_string(&p).unwrap().lines() {
            if l.trim().is_empty() {
                continue;
            }
            seen += 1;
            assert!(
                process_disconnection(&parse_line(l).unwrap()).is_none(),
                "{}: {l}",
                p.display()
            );
        }
    }
    assert!(seen > 100, "read the golden fixtures ({seen} lines)");
}

#[test]
fn cause_codes_map_to_categories() {
    use Category::*;
    for (cause, want) in [
        ("30010", Teardown),
        ("30013", Crash),
        ("30016", Voluntary),
        ("30028", Idle),
        ("30000", Timeout),
        ("30009", Server),
        ("30015", Server),
        ("64004", Server),
        ("64008", Server),
        ("30020", Shutdown),
        ("99999", Other),
        ("", Other),
    ] {
        assert_eq!(disconnect_category(cause), want, "cause {cause}");
    }
    assert_eq!(Crash.as_str(), "crash");
    assert_eq!(Category::ALL.len(), 8);
    assert!(Teardown.routine() && Shutdown.routine());
    assert!(!Crash.routine() && !Idle.routine());
}

#[test]
fn crash_detail_reads_the_time_to_crash_and_the_signal() {
    let lines = fixture_lines();
    let d = process_disconnection(&parse_line(&lines[13]).unwrap()).unwrap();
    assert_eq!(
        crash_detail(&d.reason),
        Some(CrashDetail {
            uptime_secs: 149 * 60 + 50,
            signal: "SEGV_MAPERR: Address not mapped to object".into(),
        })
    );
    assert_eq!(crash_detail("Nub destroyed"), None);
    assert_eq!(crash_detail(""), None);
}

#[test]
fn build_header_lines_name_the_game_build() {
    let lines = fixture_lines();
    let got: Vec<_> = lines.iter().filter_map(|l| build_header(l)).collect();
    assert_eq!(
        got,
        [
            (BuildField::Branch, "sc-alpha-4.8.0".to_string()),
            (BuildField::Changelist, "9000001".to_string()),
            (BuildField::FileVersion, "4.8.184.9000001".to_string()),
        ]
    );
    // Only header fields: the CPU line is a session field but not a build.
    assert_eq!(build_header("Host CPU: Placeholder CPU"), None);
}

#[test]
fn ship_releases_name_the_ship() {
    let lines = fixture_lines();
    let ships: Vec<_> = lines
        .iter()
        .map(|l| parse_line(l).unwrap())
        .filter(|p| p.kind == "vehicle:control")
        .filter_map(|p| ship_name(p.str_field("vehicle")))
        .collect();
    assert_eq!(
        ships,
        ["Cutlass Black", "Cutlass Black", "Cutlass Black", "Arrow"]
    );
}
