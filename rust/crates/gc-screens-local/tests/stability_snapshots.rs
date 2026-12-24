//! Pictures of the Stability tab for `rust/docs/screenshots` (27, 27b).
//! Need a wgpu adapter, so they only build with `--features snapshots`.
//! Write them with
//! `UPDATE_SNAPSHOTS=1 cargo test -p gc-screens-local --features snapshots --test stability_snapshots`.
//! Placeholder data only (the golden stability fixture plus two made-up
//! sessions).
#![cfg(feature = "snapshots")]

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use gc_core::{LineObserver, ObservedBatch};
use gc_model::LogRole;
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Remote, Screen};
use gc_screens_local::StabilityScreen;
use gc_stability::StabilityHandle;
use std::path::PathBuf;

fn fixture() -> Vec<String> {
    let p =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/rust-fixtures/stability.log");
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// A session on another build: a voluntary quit after some flying.
fn other_build(day: &str) -> Vec<String> {
    vec![
        format!("<2026-10-{day}T09:00:00.000Z> Log started on Mon Oct {day} 09:00:00 2026"),
        format!("<2026-10-{day}T09:00:00.100Z> FileVersion: 4.7.175.8800001"),
        format!("<2026-10-{day}T09:30:00.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [900000000001] releasing control token for 'RSI_Aurora_MR_900000000012' [900000000012] [Team_CGP4][Vehicle]"),
        format!("<2026-10-{day}T10:45:00.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [900000000001] releasing control token for 'DRAK_Cutlass_Black_900000000010' [900000000010] [Team_CGP4][Vehicle]"),
        format!("<2026-10-{day}T11:05:00.000Z> [Notice] <Channel Process Disconnection> cause=30016 reason=\"Player requested disconnect\" hostType=\"Replicant\" uptime_secs=7500.0 [Team_Network][Network]"),
    ]
}

fn feed(h: &StabilityHandle, source: &str, lines: &[String]) {
    let parsed: Vec<_> = lines
        .iter()
        .map(|l| gc_parse::parse_line(l).unwrap())
        .collect();
    h.observer().on_lines(&ObservedBatch {
        source,
        role: LogRole::Live,
        live: false,
        lines: &parsed,
        replay: false,
        end_of_file: false,
    });
}

struct St {
    screen: StabilityScreen,
    env: TestEnv,
    themed: bool,
}

#[test]
fn stability_tab_pictures() {
    let d = tempfile::tempdir().unwrap();
    let st = StabilityHandle::open(d.path(), d.path());
    feed(&st, "/logs/logbackups/a.log", &fixture());
    feed(&st, "/logs/logbackups/b.log", &other_build("05"));
    feed(&st, "/logs/logbackups/c.log", &other_build("06"));
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    let opts = SnapshotOptions::new().output_path(out);
    let mut h = Harness::builder()
        .with_size(vec2(1100.0, 900.0))
        .with_step_dt(0.01)
        .build_ui_state(
            |ui, s: &mut St| {
                if !s.themed {
                    gc_ui_kit::theme::apply(ui.ctx());
                    s.themed = true;
                    return;
                }
                ui.painter()
                    .rect_filled(ui.ctx().content_rect(), 0.0, gc_ui_kit::theme::bg());
                let mut cx = s.env.cx();
                s.screen.show(ui, &mut cx);
            },
            St {
                screen: StabilityScreen::new(st.clone()),
                env: TestEnv::new(FakeLocal::new(), Remote::offline()),
                themed: false,
            },
        );
    h.run_steps(4);
    h.snapshot_options("27-stability-health", &opts);
    h.get_by_label("Ship usage").click();
    h.run_steps(2);
    // No pointer left over the tab in the picture.
    h.event(egui::Event::PointerGone);
    h.run_steps(4);
    h.snapshot_options("27b-stability-ships", &opts);
    for m in 0..45u32 {
        let fps = 18.0 + 10.0 * (f64::from(m) / 6.0).sin();
        st.add_health(&gc_stability::HealthSample {
            at: format!("2030-01-01T10:{m:02}:00.000Z"),
            shard: Some(
                if m < 20 {
                    "pub_test_one"
                } else {
                    "pub_test_two"
                }
                .into(),
            ),
            server_fps: Some(fps),
            server_fps_low: Some(fps - 4.0),
            hitches: Some(m % 5),
            ping_ms: Some(150.0 + f64::from(m)),
            loss_percent: Some(0.1),
            client_fps: Some(72.0),
        });
    }
    h.get_by_label("Server health").click();
    h.run_steps(2);
    h.event(egui::Event::PointerGone);
    h.run_steps(4);
    h.snapshot_options("27c-stability-server", &opts);
}
