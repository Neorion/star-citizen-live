//! Pictures of the Cockpit's On Foot page with its 3D figure, which the
//! picture tests can't draw. It uses a real window, placed off the screen and
//! never given the keyboard, and the graphics card.
//!
//! `cargo run -p gc-app --example foot_pictures -- <folder> [Game.log]`
//!
//! With a log, the outfit is read from it (its pictures then show your own
//! gear: don't commit them). Without one, made-up outfits are used.

use eframe::egui;
use egui::{pos2, vec2, Event, PointerButton, Pos2};
use gc_app::cockpit::CockpitScreen;
use gc_app::telemetry_view::TelemetryHub;
use gc_core::{LineObserver, ObservedBatch};
use gc_insights::gear::GearHandle;
use gc_screen::testing::{FakeLocal, FakeTransport, TestEnv};
use gc_screen::Screen;
use gc_ui_kit::theme::{self, Look, Profile, BRIDGE_ACCENTS};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// A picture: its name, outfit, look, and what the mouse does.
struct Shot {
    name: &'static str,
    gear: GearHandle,
    look: Profile,
    mouse: Mouse,
}

enum Mouse {
    Away,
    At(Pos2),
    /// Pressed, moved this far sideways, let go.
    Drag(f32),
}

struct Page {
    shots: Vec<Shot>,
    screen: Option<CockpitScreen>,
    env: TestEnv,
    frame: u32,
    out: PathBuf,
    taken: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
}

/// Frames drawn before the picture is taken.
const SETTLE: u32 = 14;

impl eframe::App for Page {
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        raw.events
            .retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone));
        let start = pos2(230.0, 400.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        match self.shots.first().map(|s| &s.mouse) {
            Some(Mouse::At(p)) => raw.events.push(Event::PointerMoved(*p)),
            Some(Mouse::Drag(by)) => {
                let k = (self.frame as f32 / 8.0).min(1.0);
                let at = start + vec2(by * k, 0.0);
                raw.events.push(Event::PointerMoved(at));
                match self.frame {
                    1 => raw.events.push(button(at, true)),
                    9 => raw.events.push(button(at, false)),
                    _ => {}
                }
            }
            _ => raw.events.push(Event::PointerGone),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.request_repaint();
        let Some(shot) = self.shots.first() else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        if self.frame == 0 {
            let look = Look::new(shot.look, BRIDGE_ACCENTS[0].1);
            theme::set_look_and_apply(&ctx, look);
            self.screen = Some(CockpitScreen::new(
                TelemetryHub::default(),
                gc_travel::ships::ShipsHandle::memory(),
                shot.gear.clone(),
            ));
        }
        egui::Frame::new()
            .fill(theme::bg())
            .inner_margin(12.0)
            .show(ui, |ui| {
                if let Some(s) = &mut self.screen {
                    s.show(ui, &mut self.env.cx());
                }
            });
        self.frame += 1;
        if self.frame == SETTLE {
            let slot = self.taken.clone();
            let keep = egui::ScreenshotCallback::new(move |image| {
                *slot.lock().unwrap() = Some(image);
            });
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(keep));
        }
        let taken = self.taken.lock().unwrap().take();
        if let Some(img) = taken {
            let [w, h] = img.resolution();
            let file = self.out.join(format!("{}.png", shot.name));
            image::RgbaImage::from_raw(w as u32, h as u32, img.as_raw().to_vec())
                .expect("a whole picture")
                .save(&file)
                .expect("a writable folder");
            println!("{}", file.display());
            self.shots.remove(0);
            self.frame = 0;
        }
    }
}

/// A made-up spawn in the game's own line format.
fn made_up(items: &[(&str, &str)]) -> String {
    let at = gc_travel::ships::now_stamp();
    let body = [("Body_ItemPort", "body_01")];
    items
        .iter()
        .chain(&body)
        .enumerate()
        .map(|(i, (port, class))| {
            format!(
                "<{at}> [Notice] <AttachmentReceived> Player[Tester] Attachment[{class}_{i}, \
                 {class}, {i}] Status[persistent] Port[{port}] Elapsed[0.1]\n"
            )
        })
        .collect()
}

fn gear(log: &str) -> GearHandle {
    let h = GearHandle::default();
    let lines: Vec<_> = log.lines().filter_map(gc_parse::parse_line).collect();
    h.observer().on_lines(&ObservedBatch {
        source: "picture",
        role: gc_model::LogRole::Live,
        live: true,
        lines: &lines,
        replay: false,
        end_of_file: false,
    });
    h
}

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let out = args.next().expect("a folder for the pictures");
    std::fs::create_dir_all(&out).expect("a folder for the pictures");
    let shot = |name, log: &str, look, mouse| Shot {
        name,
        gear: gear(log),
        look,
        mouse,
    };
    let holo = Profile::Hologram;
    let shots = if let Some(log) = args.next() {
        let text = String::from_utf8_lossy(&std::fs::read(log).expect("a log")).into_owned();
        vec![shot("yours", &text, holo, Mouse::Away)]
    } else {
        let all = [
            ("Armor_Helmet", "qrt_utility_heavy_helmet_01_04_01"),
            ("Armor_Torso", "qrt_utility_heavy_core_01_04_01"),
            ("Armor_Arms", "qrt_utility_heavy_arms_01_04_01"),
            ("Armor_Legs", "qrt_utility_heavy_legs_01_04_01"),
            ("backpack", "qrt_utility_heavy_backpack_01_05_01"),
            ("Armor_Undersuit", "rsi_odyssey_undersuit_01_01_01"),
            ("wep_stocked_2", "volt_rifle_energy_01"),
            ("wep_stocked_3", "grin_tractor_01"),
            ("wep_sidearm", "crlf_medgun_01"),
            ("utility_attach_1", "grin_multitool_01"),
        ];
        let full = made_up(&all);
        let light = made_up(&[
            ("Armor_Torso", "qrt_utility_light_core_01"),
            ("Armor_Legs", "qrt_utility_light_legs_01"),
            ("Armor_Undersuit", "rsi_odyssey_undersuit_01_01_01"),
            ("wep_stocked_2", "volt_rifle_energy_01"),
        ]);
        let suit = made_up(&all[5..6]);
        vec![
            shot("full", &full, holo, Mouse::Away),
            shot("pointed", &full, holo, Mouse::At(pos2(560.0, 75.0))),
            shot("behind", &full, holo, Mouse::Drag(260.0)),
            shot("light", &light, holo, Mouse::Away),
            shot("light-behind", &light, holo, Mouse::Drag(260.0)),
            shot("suit", &suit, holo, Mouse::Away),
            shot("clean", &full, Profile::Clean, Mouse::Away),
            shot("bridge", &full, Profile::Bridge, Mouse::Away),
        ]
    };
    let page = Page {
        shots,
        screen: None,
        env: TestEnv::new(FakeLocal::new(), FakeTransport::new().remote()),
        frame: 0,
        out,
        taken: Default::default(),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 760.0])
            .with_position([-6000.0, -6000.0])
            .with_active(false)
            .with_taskbar(false)
            .with_decorations(false),
        ..Default::default()
    };
    eframe::run_native("foot-pictures", options, Box::new(|_| Ok(Box::new(page))))
}
