//! Pictures of the Cockpit's On Foot page with its 3D figure, which the
//! picture tests can't draw. It uses a real window, placed off the screen and
//! never given the keyboard, and the graphics card.
//!
//! `cargo run -p gc-app --example foot_pictures -- <folder> [Game.log]`
//!
//! With a log, the outfit is read from it (its pictures then show your own
//! gear: don't commit them). Without one, made-up outfits are used. Set
//! `ONLY=live,large` to take just those pictures.

use eframe::egui;
use egui::{pos2, vec2, Event, PointerButton, Pos2};
use gc_app::cockpit::CockpitScreen;
use gc_app::telemetry_view::{Fixed, TelemetryHub};
use gc_core::{LineObserver, ObservedBatch};
use gc_insights::gear::GearHandle;
use gc_screen::testing::{FakeLocal, FakeTransport, TestEnv};
use gc_screen::Screen;
use gc_telemetry::{AlertKind, ContractInfo, Event as Entry, Severity, Snapshot, Vitals};
use gc_ui_kit::theme::{self, Look, Profile, BRIDGE_ACCENTS};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A picture: its name, outfit, look, and what the mouse does.
struct Shot {
    name: &'static str,
    gear: GearHandle,
    look: Profile,
    mouse: Mouse,
    hub: TelemetryHub,
    size: [f32; 2],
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
/// The window, unless a picture asks for another size.
const SIZE: [f32; 2] = [1240.0, 820.0];

impl eframe::App for Page {
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        raw.events
            .retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone));
        let start = pos2(270.0, 400.0);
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
            let size = egui::ViewportCommand::InnerSize(shot.size.into());
            ctx.send_viewport_cmd(size);
            self.screen = Some(CockpitScreen::new(
                shot.hub.clone(),
                ships(shot.name),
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

/// Made-up ships, except for the pictures of an empty page.
fn ships(picture: &str) -> gc_travel::ships::ShipsHandle {
    use gc_travel::ships::{now_stamp, Fate, ShipSpot, ShipsHandle, Source};
    let h = ShipsHandle::memory();
    if ["off", "empty"].contains(&picture) {
        return h;
    }
    for (name, place, fate) in [
        (
            "Example Hauler",
            "Example Planet › Example Station",
            Fate::Stored,
        ),
        (
            "Example Fighter",
            "Example Moon › Outpost 12",
            Fate::Destroyed,
        ),
        ("Example Ship", "Example Planet › Example City", Fate::Left),
    ] {
        h.record(ShipSpot {
            class: name.replace(' ', "_"),
            name: name.into(),
            place: Some(place.into()),
            place_at: None,
            at: now_stamp(),
            source: Source::Game,
            fate,
            landed: Some(true),
            jurisdiction: None,
            shard: None,
        });
    }
    h
}

/// Made-up readings: a calm walk in a city, or in trouble outside.
fn readings(trouble: bool) -> TelemetryHub {
    let now_ms = gc_travel::ships::ms(&gc_travel::ships::now_stamp()).unwrap_or(0);
    let bad = |a, b| if trouble { b } else { a };
    let event = |secs, text: &str, severity| Entry {
        at: Instant::now()
            .checked_sub(Duration::from_secs(secs))
            .unwrap_or_else(Instant::now),
        text: text.into(),
        severity,
    };
    let snapshot = Snapshot {
        game_state: "In the universe",
        places: ["Example System", "Example Planet", "Example City"]
            .map(String::from)
            .into(),
        jurisdiction: Some("Example Law".into()),
        armistice: !trouble,
        locomotion: Some(if trouble { "Crouching" } else { "Walking" }),
        vitals: Some(Vitals {
            health: Some(bad(1.0, 0.27)),
            oxygen: Some(bad(0.98, 0.22)),
            hunger: Some(bad(0.67, 0.35)),
            thirst: Some(bad(0.78, 0.18)),
            body_temp_c: Some(bad(36.8, 34.1)),
            heart_rate: bad(84.0, 152.0),
            gravity: bad(0.98, 0.21),
            pressure_atm: bad(1.0, 0.02),
            intoxication: if trouble { 2 } else { 0 },
            outside_temp_c: Some(bad(21.0, -86.0)),
            radiation: Some(bad(0.0, 3.4)),
            breathable: Some(!trouble),
        }),
        contract: Some(ContractInfo {
            title: "Example contract: clear the outpost".into(),
            objective: Some("Reach the outpost and find the missing data pad".into()),
            objectives_completed: 1,
            objectives_total: 4,
            ends_at_ms: Some(now_ms + if trouble { 200_000 } else { 2_650_000 }),
        }),
        crime_stat: if trouble { 2 } else { 0 },
        server_fps: Some(28.0),
        client_fps: Some(62.0),
        ping_ms: Some(41.0),
        ..Default::default()
    };
    TelemetryHub::fixed(Fixed {
        snapshot,
        active: if trouble {
            vec![AlertKind::LowOxygen, AlertKind::LowHealth]
        } else {
            Vec::new()
        },
        events: vec![
            event(4, "Entered an armistice zone", None),
            event(48, "Arrived: Example City", None),
            event(130, "Left Example Ship", None),
            event(420, "Low hydrogen fuel", Some(Severity::Warning)),
            event(700, "Left the armistice zone", Some(Severity::Notice)),
            event(1300, "Hull critical", Some(Severity::Danger)),
            event(1310, "Taking hits", Some(Severity::Warning)),
            event(4000, "Tracking: Example contract", None),
        ],
    })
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
        hub: TelemetryHub::default(),
        size: SIZE,
    };
    let live = |s: Shot, trouble| Shot {
        hub: readings(trouble),
        ..s
    };
    let sized = |s: Shot, size| Shot { size, ..s };
    let holo = Profile::Hologram;
    let mut shots = if let Some(log) = args.next() {
        let text = String::from_utf8_lossy(&std::fs::read(log).expect("a log")).into_owned();
        vec![
            shot("yours", &text, holo, Mouse::Away),
            live(shot("yours-live", &text, holo, Mouse::Away), false),
        ]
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
            live(shot("live", &full, holo, Mouse::Away), false),
            live(shot("behind", &full, holo, Mouse::Drag(260.0)), false),
            live(shot("trouble", &light, holo, Mouse::Away), true),
            shot("off", &full, holo, Mouse::Away),
            shot("pointed", &full, holo, Mouse::At(pos2(70.0, 170.0))),
            shot("suit", &suit, holo, Mouse::Away),
            shot("empty", "", holo, Mouse::Away),
            live(shot("clean", &full, Profile::Clean, Mouse::Away), false),
            live(shot("deck", &full, Profile::FlightDeck, Mouse::Away), false),
            live(shot("bridge", &full, Profile::Bridge, Mouse::Away), false),
            sized(
                live(shot("large", &full, holo, Mouse::Away), false),
                [1900.0, 1000.0],
            ),
            sized(
                live(shot("huge", &full, holo, Mouse::Away), false),
                [2560.0, 1360.0],
            ),
            sized(
                shot("large-off", &full, holo, Mouse::Away),
                [1900.0, 1000.0],
            ),
            sized(
                live(shot("narrow", &full, holo, Mouse::Away), false),
                [860.0, 1000.0],
            ),
        ]
    };
    if let Ok(only) = std::env::var("ONLY") {
        shots.retain(|s| only.split(',').any(|o| o == s.name));
    }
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
            .with_inner_size(SIZE)
            .with_position([-6000.0, -6000.0])
            .with_active(false)
            .with_taskbar(false)
            .with_decorations(false),
        ..Default::default()
    };
    eframe::run_native("foot-pictures", options, Box::new(|_| Ok(Box::new(page))))
}
