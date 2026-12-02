//! Run with `cargo run -p gc-ui-kit --example gallery`.

use gc_ui_kit::gallery::{self, GalleryState};

struct App {
    state: GalleryState,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| gallery::show(ui, &mut self.state));
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "GC UI Kit gallery",
        options,
        Box::new(|cc| {
            gc_ui_kit::theme::apply(&cc.egui_ctx);
            Ok(Box::new(App {
                state: GalleryState::default(),
            }))
        }),
    )
}
