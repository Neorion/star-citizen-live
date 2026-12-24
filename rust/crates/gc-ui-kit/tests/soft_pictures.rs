//! Pictures of the gallery in every profile, drawn on the CPU (no GPU needed). Writes PNGs to
//! `target/profile-pictures/`. Run with
//! `cargo test -p gc-ui-kit --features soft-render --test soft_pictures -- --ignored`.
#![cfg(feature = "soft-render")]

use egui::vec2;
use egui_kittest::Harness;
use gc_ui_kit::gallery::{self, GalleryState, Page};
use gc_ui_kit::soft_render::SoftRenderer;
use gc_ui_kit::theme::{self, Look, Profile, BRIDGE_ACCENTS};

#[test]
#[ignore = "writes pictures for a person to look at"]
fn gallery_in_every_profile() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/profile-pictures");
    std::fs::create_dir_all(&dir).unwrap();
    for profile in Profile::ALL {
        theme::set_look(Look::new(profile, BRIDGE_ACCENTS[0].1));
        let mut h = Harness::builder()
            .with_size(vec2(900.0, 1000.0))
            .renderer(SoftRenderer::new())
            .build_ui_state(
                |ui, s: &mut GalleryState| {
                    if !s.themed {
                        theme::apply(ui.ctx());
                        s.themed = true;
                        return;
                    }
                    let rect = ui.max_rect();
                    gc_ui_kit::widgets::fx::backdrop(ui.painter(), rect, 3.0);
                    gallery::show(ui, s);
                    let fg = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::unique("fx"),
                    ));
                    gc_ui_kit::widgets::fx::screen_effects(&fg, rect, 3.0);
                },
                GalleryState::new(30),
            );
        for (page, name) in [(Page::Overview, "overview"), (Page::Table, "table")] {
            h.state_mut().page = page;
            h.run_steps(3);
            let img = h.render().unwrap();
            img.save(dir.join(format!("{name}-{}.png", profile.id())))
                .unwrap();
        }
    }
}
