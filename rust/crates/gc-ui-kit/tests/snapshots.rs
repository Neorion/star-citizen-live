//! Screenshot snapshot tests. Need a wgpu adapter, so they only build with `--features snapshots`.
//! Update images with `UPDATE_SNAPSHOTS=1 cargo test -p gc-ui-kit --features snapshots`.
#![cfg(feature = "snapshots")]

use egui::vec2;
use egui_kittest::{Harness, SnapshotResults};
use gc_ui_kit::gallery::{self, GalleryState, Page};
use gc_ui_kit::theme;

#[test]
fn gallery_pages() {
    let mut results = SnapshotResults::new();
    for (page, name) in [
        (Page::Overview, "gallery_overview"),
        (Page::Table, "gallery_table"),
        (Page::Log, "gallery_log"),
    ] {
        let mut state = GalleryState::new(60);
        state.page = page;
        let mut h = Harness::builder()
            .with_size(vec2(900.0, 640.0))
            .build_ui_state(
                |ui, s: &mut GalleryState| {
                    if !s.themed {
                        theme::apply(ui.ctx());
                        s.themed = true;
                        return;
                    }
                    gallery::show(ui, s)
                },
                state,
            );
        h.run_steps(4);
        results.add(h.try_snapshot(name));
    }
}
