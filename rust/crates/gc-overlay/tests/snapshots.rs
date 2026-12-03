//! Pictures of the overlay views for `rust/docs/screenshots`. Need a wgpu
//! adapter, so they only build with `--features snapshots`. Write them with
//! `UPDATE_SNAPSHOTS=1 cargo test -p gc-overlay --features snapshots`.
//! Placeholder names only.
#![cfg(feature = "snapshots")]

use egui::vec2;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use gc_overlay::{show_view, GroupOverlay, OverlayModel, OverlayView};
use gc_ui_kit::theme;
use serde_json::json;
use std::path::PathBuf;

fn group() -> GroupOverlay {
    GroupOverlay::from_payload(&json!({"data": {
        "groupId": "g1",
        "name": "Demo Wing",
        "members": [
            {"pubkey": "02aa", "nickname": "TestPilot", "online": true,
             "ship": {"name": "Cutlass Black", "type": "Fighter"},
             "location": {"name": "Port Olisar"}, "destination": {"name": "Yela"}},
            {"pubkey": "02bb", "nickname": "TestPilotTwo", "online": true,
             "statusText": "In hangar"},
            {"pubkey": "02cc", "nickname": "Outlaw-Joe", "online": false},
            {"pubkey": "02dd", "nickname": "AVeryLongPlayerHandleThatGoesOnAndOn",
             "online": true, "ship": {"name": "Carrack", "type": "Expedition"},
             "location": {"name": "Area18"}}
        ],
        "voice": {"joined": false}
    }}))
}

fn shot(view: OverlayView, g: GroupOverlay) -> Harness<'static, (OverlayModel, GroupOverlay)> {
    let mut first = true;
    let mut h = Harness::builder()
        .with_size(vec2(300.0, 420.0))
        .build_ui_state(
            move |u, (m, g): &mut (OverlayModel, GroupOverlay)| {
                if first {
                    theme::apply_overlay(u.ctx());
                    first = false;
                    return;
                }
                // A dark stand-in for the game behind the see-through window.
                u.painter()
                    .rect_filled(u.max_rect(), 0.0, egui::Color32::from_rgb(28, 34, 44));
                show_view(u, m, g, view, false);
            },
            (OverlayModel::default(), g),
        );
    h.run_steps(4);
    h
}

#[test]
fn overlay_views() {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    let opts = SnapshotOptions::new().output_path(out);
    let mut results = SnapshotResults::new();
    for (view, g, name) in [
        (OverlayView::Group, group(), "14b-overlay-group"),
        (
            OverlayView::Group,
            GroupOverlay::from_payload(&json!({"groupId": null, "members": []})),
            "14c-overlay-no-group",
        ),
        (OverlayView::Both, group(), "14d-overlay-both"),
    ] {
        results.add(shot(view, g).try_snapshot_options(name, &opts));
    }
}
