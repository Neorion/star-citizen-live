//! The Cockpit's action buttons: one press by the player, one action in the
//! game.
//!
//! Each button takes one of two routes:
//!
//! 1. the game's own action service, when the game offers that action;
//! 2. else, if the player allows key presses, their own key, pressed in the
//!    game's window (`gc_gamekeys`).
//!
//! The route is chosen before the press. A failed press never tries the other
//! route, because the first may have worked. Nothing but a click starts an
//! action: no alert, timer, reading, peer or web page. Off by default.

use egui::{RichText, Ui};
use gc_gamekeys::{Bindings, KeyCombo, PressError};
use gc_telemetry::ActionOutcome;
use gc_ui_kit::{theme, widgets};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::settings::ActionSettings;
use crate::telemetry_view::{ActionSetup, TelemetryHub};

/// One button. `id` is the game's own name for the action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button {
    pub id: &'static str,
    pub label: &'static str,
}

const fn b(id: &'static str, label: &'static str) -> Button {
    Button { id, label }
}

/// The first set. No combat actions.
pub const BUTTONS: &[Button] = &[
    b("v_flightready", "Flight ready"),
    b("v_power_toggle", "Power"),
    b("v_power_toggle_thrusters", "Engines"),
    b("v_power_toggle_shields", "Shields"),
    b("v_toggle_landing_system", "Landing gear"),
    b("v_lights", "Lights"),
    b("v_toggle_all_doors", "Doors"),
    b("v_toggle_all_doorlocks", "Door locks"),
    b("v_vtol_toggle", "VTOL"),
    b("v_master_mode_cycle", "SCM / NAV"),
    b("v_ifcs_vector_decoupling_toggle", "Coupled"),
    b("v_ifcs_speed_limiter_toggle", "Speed limiter"),
    b("v_ifcs_toggle_gforce_safety", "G-safe"),
];

/// How long the last result stays on screen.
const RESULT_FOR: Duration = Duration::from_secs(8);
/// How often the player's bindings file is checked for changes.
const KEYS_EVERY: Duration = Duration::from_secs(5);
/// A press that never answers frees the buttons after this.
const GIVE_UP: Duration = Duration::from_secs(8);

/// How a button would act right now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Route {
    Service,
    Key(KeyCombo),
    /// It can't, and why.
    None(&'static str),
}

fn route(id: &str, offered: &[String], set: &ActionSettings, keys: &KeyBook) -> Route {
    if offered.iter().any(|o| o == id) {
        return Route::Service;
    }
    if !set.key_presses {
        return Route::None(
            "The game isn't offering this now. Settings > Game telemetry can press your key \
             for it instead.",
        );
    }
    match keys.key(id, set) {
        Some(k) => Route::Key(k),
        None => Route::None("No key set. Set one in Settings > Game telemetry."),
    }
}

/// The keyboard keys known for each action.
#[derive(Default)]
struct KeyBook {
    from_game: Bindings,
    file: Option<(PathBuf, SystemTime)>,
    checked: Option<Instant>,
}

impl KeyBook {
    fn key(&self, id: &str, set: &ActionSettings) -> Option<KeyCombo> {
        set.keys
            .get(id)
            .and_then(|k| KeyCombo::parse(k))
            .or_else(|| self.from_game.key(id).cloned())
    }

    /// Read the game's file again if it changed. Only ever reads.
    fn refresh(&mut self, setup: &ActionSetup) {
        if self.checked.is_some_and(|t| t.elapsed() < KEYS_EVERY) {
            return;
        }
        self.checked = Some(Instant::now());
        let file = setup
            .game_dir
            .as_deref()
            .and_then(gc_gamekeys::newest_bindings_file)
            .and_then(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
            .map(|(t, p)| (p, t));
        if file == self.file {
            return;
        }
        self.from_game = file
            .as_ref()
            .and_then(|(p, _)| Bindings::read(p).ok())
            .unwrap_or_default();
        self.file = file;
    }
}

type PressKeys = Arc<dyn Fn(&KeyCombo) -> Result<(), PressError> + Send + Sync>;

enum Answer {
    Service(Receiver<ActionOutcome>),
    Key(KeyCombo, Receiver<Result<(), PressError>>),
}

struct Pending {
    label: &'static str,
    since: Instant,
    answer: Answer,
}

/// The row of buttons and what the last one did.
pub struct ActionsPanel {
    hub: TelemetryHub,
    keys: KeyBook,
    press_keys: PressKeys,
    pending: Option<Pending>,
    /// The last result, whether it worked, and when.
    result: Option<(String, bool, Instant)>,
}

impl ActionsPanel {
    pub fn new(hub: TelemetryHub) -> Self {
        Self::with_keys(hub, Arc::new(gc_gamekeys::press))
    }

    fn with_keys(hub: TelemetryHub, press_keys: PressKeys) -> Self {
        ActionsPanel {
            hub,
            keys: KeyBook::default(),
            press_keys,
            pending: None,
            result: None,
        }
    }

    /// Whether the player switched the buttons on.
    pub fn is_on(&self) -> bool {
        self.hub.action_setup().settings.enabled
    }

    /// Whether they are any use without the game's telemetry.
    pub fn works_offline(&self) -> bool {
        let s = self.hub.action_setup().settings;
        s.enabled && s.key_presses
    }

    /// The buttons and the result line.
    pub fn show(&mut self, ui: &mut Ui) {
        // Rows take their height from the outer box, so set it out here.
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            self.rows(ui);
        });
    }

    fn rows(&mut self, ui: &mut Ui) {
        let setup = self.hub.action_setup();
        if !setup.settings.enabled {
            return;
        }
        if setup.settings.key_presses {
            self.keys.refresh(&setup);
        }
        self.collect(ui);
        let offered = self.hub.offered_actions();
        let busy = self.pending.is_some();
        ui.spacing_mut().interact_size.y = 18.0;
        ui.horizontal(|ui| {
            widgets::section_label(ui, "Actions");
            if let Some(p) = &self.pending {
                ui.label(RichText::new(format!("{}…", p.label)).color(theme::muted()));
            } else if let Some((text, ok, _)) = &self.result {
                let c = if *ok {
                    theme::success()
                } else {
                    theme::warning()
                };
                ui.label(RichText::new(text).color(c));
            }
        });
        let mut pressed = None;
        ui.spacing_mut().interact_size.y = 26.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
            for b in BUTTONS {
                let r = route(b.id, &offered, &setup.settings, &self.keys);
                let (can, hint) = match &r {
                    Route::Service => (true, "Asks the game to do this once.".to_string()),
                    Route::Key(k) => (
                        true,
                        format!("Switches to the game and presses {} once.", k.label()),
                    ),
                    Route::None(why) => (false, why.to_string()),
                };
                let resp = ui
                    // Not `add_enabled_ui`: its inner box never wraps to a new row.
                    .add_enabled(can && !busy, |ui: &mut Ui| {
                        widgets::button(ui, b.label, widgets::ButtonKind::Secondary)
                    })
                    .on_hover_text(&hint)
                    .on_disabled_hover_text(&hint);
                if resp.clicked() {
                    pressed = Some((b, r));
                }
            }
        });
        if let Some((b, r)) = pressed {
            self.start(ui, b, r);
        }
    }

    /// Start one action, for the click that was just made.
    fn start(&mut self, ui: &Ui, b: &Button, route: Route) {
        self.result = None;
        let answer = match route {
            Route::Service => self.hub.press_action(b.id).map(Answer::Service),
            Route::Key(k) => {
                let (tx, rx) = std::sync::mpsc::channel();
                let (press, combo, ctx) = (self.press_keys.clone(), k.clone(), ui.ctx().clone());
                std::thread::Builder::new()
                    .name("gc-key-press".into())
                    .spawn(move || {
                        let _ = tx.send(press(&combo));
                        ctx.request_repaint();
                    })
                    .ok()
                    .map(|_| Answer::Key(k, rx))
            }
            Route::None(_) => None,
        };
        match answer {
            Some(answer) => {
                self.pending = Some(Pending {
                    label: b.label,
                    since: Instant::now(),
                    answer,
                })
            }
            None => self.finish(b.label, "could not be sent", false),
        }
    }

    fn finish(&mut self, label: &str, text: &str, ok: bool) {
        self.pending = None;
        self.result = Some((format!("{label}: {text}"), ok, Instant::now()));
    }

    /// Pick up the answer to the running press, and drop an old result.
    fn collect(&mut self, ui: &Ui) {
        if let Some(p) = &self.pending {
            let label = p.label;
            let late = p.since.elapsed() > GIVE_UP;
            let done = match &p.answer {
                Answer::Service(rx) => match rx.try_recv() {
                    Ok(o) => Some((o.text().to_string(), o == ActionOutcome::Done)),
                    Err(TryRecvError::Empty) if !late => None,
                    Err(_) => Some((ActionOutcome::NoAnswer.text().to_string(), false)),
                },
                Answer::Key(k, rx) => match rx.try_recv() {
                    // Sent, not "done": the game never confirms a key.
                    Ok(Ok(())) => Some((format!("{} pressed", k.label()), true)),
                    Ok(Err(e)) => Some((e.text().to_string(), false)),
                    Err(TryRecvError::Empty) if !late => None,
                    Err(_) => Some(("the key press didn't finish".to_string(), false)),
                },
            };
            match done {
                Some((text, ok)) => self.finish(label, &text, ok),
                None => ui.ctx().request_repaint_after(Duration::from_millis(100)),
            }
        }
        if let Some((_, _, at)) = &self.result {
            match RESULT_FOR.checked_sub(at.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => self.result = None,
            }
        }
    }
}

/// Settings > Game telemetry > Cockpit action buttons.
#[derive(Default)]
pub struct ActionsSettingsUi {
    keys: KeyBook,
    /// The action whose key is being set.
    capturing: Option<&'static str>,
}

impl ActionsSettingsUi {
    /// Returns true when `set` changed (save it).
    pub fn show(&mut self, ui: &mut Ui, set: &mut ActionSettings, hub: &TelemetryHub) -> bool {
        let mut changed = false;
        let small = |t: &str| RichText::new(t).small().color(theme::dim());
        ui.add_space(10.0);
        widgets::section_label(ui, "Cockpit action buttons");
        ui.label(small(
            "Buttons in the Cockpit for landing gear, lights, doors and more. Each press does \
             one thing in the game, once. Nothing else in this app can set one off. In the \
             game, turn on Game Telemetry Actions, beside Game Telemetry.",
        ));
        changed |= ui
            .checkbox(&mut set.enabled, "Show action buttons in the Cockpit")
            .changed();
        ui.add_enabled_ui(set.enabled, |ui| {
            changed |= ui
                .checkbox(
                    &mut set.key_presses,
                    "Press my key for actions the game doesn't offer",
                )
                .changed();
        });
        ui.label(small(
            "This brings the game to the front and presses your key there. If a chat box is \
             open, the key is typed into it. The game maker's terms don't say whether apps \
             like this one may press keys. Windows only.",
        ));
        if set.enabled && set.key_presses {
            changed |= self.key_list(ui, set, hub);
        } else {
            self.capturing = None;
        }
        if changed {
            hub.set_actions(set);
        }
        changed
    }

    fn key_list(&mut self, ui: &mut Ui, set: &mut ActionSettings, hub: &TelemetryHub) -> bool {
        let mut changed = false;
        self.keys.refresh(&hub.action_setup());
        if let Some(id) = self.capturing {
            use gc_ptt::egui_keys::{capture_from_events, Capture};
            match ui.input(|i| capture_from_events(&i.events)) {
                Some(Capture::Bind(k)) => {
                    if let Some(k) = combo_from(&k) {
                        set.keys.insert(id.to_string(), k.to_string());
                        changed = true;
                    }
                    self.capturing = None;
                }
                Some(Capture::Cancel) => self.capturing = None,
                None => {}
            }
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Keys. Yours from the game show here when you changed them there. The game \
                 doesn't save its default keys in that file, so set those here, the same as in \
                 the game's options. The app never changes the game's own keys.",
            )
            .small()
            .color(theme::dim()),
        );
        for b in BUTTONS {
            ui.horizontal(|ui| {
                ui.label(b.label);
                let own = set.keys.get(b.id).and_then(|k| KeyCombo::parse(k));
                let text = if self.capturing == Some(b.id) {
                    "press a key, or Escape".to_string()
                } else if let Some(k) = &own {
                    k.label()
                } else if let Some(k) = self.keys.from_game.key(b.id) {
                    format!("{} (from the game)", k.label())
                } else {
                    "no key set".to_string()
                };
                ui.label(RichText::new(text).color(theme::muted()));
                if ui
                    .small_button("Set key")
                    .on_hover_text(format!("Set the key for {}", b.label))
                    .clicked()
                {
                    self.capturing = Some(b.id);
                }
                if own.is_some() && ui.small_button("Clear").clicked() {
                    set.keys.remove(b.id);
                    changed = true;
                }
            });
        }
        changed
    }
}

/// A captured key in the game's form. Modifiers become the left-hand ones:
/// the window can't tell left from right.
fn combo_from(k: &gc_ptt::PttBind) -> Option<KeyCombo> {
    let code = k.code.as_str();
    let main = match code {
        "Backquote" => "tilde".to_string(),
        "Minus" => "minus".to_string(),
        "Equal" => "equals".to_string(),
        "BracketLeft" => "lbracket".to_string(),
        "BracketRight" => "rbracket".to_string(),
        "Quote" => "apostrophe".to_string(),
        c => c
            .strip_prefix("Key")
            .or_else(|| c.strip_prefix("Digit"))
            .unwrap_or(c)
            .to_ascii_lowercase(),
    };
    let mut parts = Vec::new();
    for (on, name) in [(k.ctrl, "lctrl"), (k.alt, "lalt"), (k.shift, "lshift")] {
        if on {
            parts.push(name.to_string());
        }
    }
    parts.push(main);
    KeyCombo::parse(&parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::sync::Mutex;

    fn settings(keys: &[(&str, &str)]) -> ActionSettings {
        ActionSettings {
            enabled: true,
            key_presses: true,
            keys: keys
                .iter()
                .map(|(a, k)| (a.to_string(), k.to_string()))
                .collect(),
        }
    }

    #[test]
    fn the_games_service_comes_first_and_no_key_is_guessed() {
        let offered = ["v_lights".to_string()];
        let mut set = settings(&[("v_lights", "l"), ("v_flightready", "ralt+r")]);
        let mut keys = KeyBook {
            from_game: Bindings::parse(
                "<action name=\"v_vtol_toggle\"><rebind input=\"kb1_k\"/></action>",
            ),
            ..Default::default()
        };
        let key = |k: &str| Route::Key(KeyCombo::parse(k).unwrap());
        assert_eq!(route("v_lights", &offered, &set, &keys), Route::Service);
        assert_eq!(route("v_lights", &[], &set, &keys), key("l"));
        assert_eq!(route("v_vtol_toggle", &[], &set, &keys), key("k"));
        // The player's own choice here wins over the game's file.
        set.keys.insert("v_vtol_toggle".into(), "j".into());
        assert_eq!(route("v_vtol_toggle", &[], &set, &keys), key("j"));
        keys.from_game = Bindings::default();
        assert!(matches!(
            route("v_power_toggle", &[], &set, &keys),
            Route::None(_)
        ));
        // Key presses off: a known key is still not used.
        set.key_presses = false;
        assert!(matches!(
            route("v_lights", &[], &set, &keys),
            Route::None(_)
        ));
    }

    type Pressed = Arc<Mutex<Vec<String>>>;

    fn harness(
        set: ActionSettings,
        answer: Result<(), PressError>,
    ) -> (egui_kittest::Harness<'static>, Pressed) {
        let hub = TelemetryHub::default();
        hub.set_actions(&set);
        let log: Pressed = Arc::default();
        let l = log.clone();
        let mut panel = ActionsPanel::with_keys(
            hub,
            Arc::new(move |k| {
                l.lock().unwrap().push(k.to_string());
                std::thread::sleep(Duration::from_millis(30));
                answer
            }),
        );
        let h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1240.0, 200.0))
            .build_ui(move |ui| {
                theme::apply(ui.ctx());
                panel.show(ui);
            });
        (h, log)
    }

    fn settle(h: &mut egui_kittest::Harness<'static>) {
        std::thread::sleep(Duration::from_millis(150));
        h.run_steps(2);
    }

    #[test]
    fn one_click_presses_one_key_once() {
        let (mut h, log) = harness(settings(&[("v_lights", "l")]), Ok(()));
        h.run_steps(5);
        assert!(
            log.lock().unwrap().is_empty(),
            "drawing alone pressed a key"
        );
        h.get_by_label("Lights").click();
        h.run_steps(2);
        settle(&mut h);
        h.get_by_label("Lights: L pressed");
        h.run_steps(20);
        assert_eq!(*log.lock().unwrap(), ["l"]);
        // No key known: the button is there but can't be pressed.
        assert!(h.get_by_label("Doors").accesskit_node().is_disabled());
        h.get_by_label("Doors").click();
        h.run_steps(2);
        assert_eq!(log.lock().unwrap().len(), 1);
    }

    #[test]
    fn every_button_fits_in_a_wide_and_a_narrow_window() {
        for w in [700.0, 1240.0] {
            let hub = TelemetryHub::default();
            hub.set_actions(&settings(&[]));
            let mut panel = ActionsPanel::with_keys(hub, Arc::new(|_| Ok(())));
            let mut h = egui_kittest::Harness::builder()
                .with_size(egui::vec2(w, 300.0))
                .build_ui(move |ui| {
                    theme::apply(ui.ctx());
                    panel.show(ui);
                });
            h.run_steps(3);
            for b in BUTTONS {
                let r = h.get_by_label(b.label).rect();
                assert!(r.right() <= w && r.bottom() <= 300.0, "{} {r:?}", b.label);
                // The Cockpit keeps this much room for them in a wide window.
                let room = crate::cockpit::ACTIONS_H + 8.0;
                assert!(w < 1000.0 || r.bottom() <= room, "{} {r:?}", b.label);
            }
        }
    }

    #[test]
    fn a_failed_press_says_why_and_is_not_retried() {
        let set = settings(&[("v_lights", "l")]);
        let (mut h, log) = harness(set, Err(PressError::GameNotRunning));
        h.run_steps(2);
        h.get_by_label("Lights").click();
        h.run_steps(2);
        settle(&mut h);
        h.get_by_label("Lights: the game isn't running");
        h.run_steps(10);
        assert_eq!(log.lock().unwrap().len(), 1);
    }

    #[test]
    fn off_by_default_draws_nothing() {
        let (mut h, _) = harness(ActionSettings::default(), Ok(()));
        h.run_steps(2);
        assert!(h.query_by_label("Lights").is_none());
    }

    #[test]
    fn every_key_the_settings_can_capture_can_be_pressed() {
        for code in gc_ptt::codes::SUPPORTED {
            let k = gc_ptt::PttBind {
                shift: true,
                alt: false,
                ctrl: false,
                meta: false,
                code: code.to_string(),
            };
            let c = combo_from(&k).unwrap_or_else(|| panic!("{code}"));
            assert_eq!(KeyCombo::parse(&c.to_string()), Some(c));
        }
    }

    #[test]
    fn the_settings_say_which_keys_are_missing() {
        let hub = TelemetryHub::default();
        let mut set = settings(&[("v_lights", "lalt+l")]);
        let mut view = ActionsSettingsUi::default();
        let mut h = egui_kittest::Harness::new_ui(move |ui| {
            theme::apply(ui.ctx());
            view.show(ui, &mut set, &hub);
        });
        h.run_steps(2);
        h.get_by_label("Left Alt + L");
        assert_eq!(h.get_all_by_label("no key set").count(), BUTTONS.len() - 1);
    }
}
