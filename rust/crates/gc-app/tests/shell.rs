//! Headless shell tests (egui_kittest): gates, gate screens, navigation,
//! header counts, the settings modal, and that an idle shell does not keep
//! repainting.

use egui::vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use gc_app::overlay_view::{GroupGate, SharedOverlay};
use gc_app::settings::AppSettings;
use gc_app::{AppEvent, HostCmd, Shell, ShellParts, SidecarPhase};
use gc_model::{BusMessage, Counts};
use gc_overlay::OverlayView;
use gc_screen::testing::{FakeLocal, FakeTransport};
use gc_screen::{
    Action, Cx, Gates, PageFactory, Prefs, Registry, Screen, ScreenClass, ShellEvent, Slot,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

type Rule = Box<dyn Fn(&Gates) -> bool>;

struct TestScreen {
    id: String,
    title: String,
    class: ScreenClass,
    visible: Rule,
    blocking: Rule,
    /// Button label -> route to navigate to.
    link: Option<(String, String)>,
    bus: Arc<AtomicUsize>,
    shell_events: Arc<AtomicUsize>,
}

impl TestScreen {
    fn new(id: &str, title: &str, class: ScreenClass) -> Self {
        TestScreen {
            id: id.into(),
            title: title.into(),
            class,
            visible: Box::new(|_| true),
            blocking: Box::new(|_| false),
            link: None,
            bus: Arc::new(AtomicUsize::new(0)),
            shell_events: Arc::new(AtomicUsize::new(0)),
        }
    }
    fn visible(mut self, f: impl Fn(&Gates) -> bool + 'static) -> Self {
        self.visible = Box::new(f);
        self
    }
    fn blocking(mut self, f: impl Fn(&Gates) -> bool + 'static) -> Self {
        self.blocking = Box::new(f);
        self
    }
    fn link(mut self, label: &str, route: &str) -> Self {
        self.link = Some((label.into(), route.into()));
        self
    }
}

impl Screen for TestScreen {
    fn id(&self) -> &str {
        &self.id
    }
    fn title(&self) -> &str {
        &self.title
    }
    fn class(&self) -> ScreenClass {
        self.class
    }
    fn visible(&self, g: &Gates) -> bool {
        (self.visible)(g)
    }
    fn blocking(&self, g: &Gates) -> bool {
        (self.blocking)(g)
    }
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        ui.label(format!("screen:{}", self.id));
        if let Some((label, route)) = &self.link {
            if ui.button(label.as_str()).clicked() {
                cx.actions.push(Action::Navigate(route.clone()));
            }
        }
    }
    fn on_bus(&mut self, _msg: &BusMessage) {
        self.bus.fetch_add(1, Ordering::SeqCst);
    }
    fn on_shell(&mut self, _ev: &ShellEvent) {
        self.shell_events.fetch_add(1, Ordering::SeqCst);
    }
}

struct Groups;

impl PageFactory for Groups {
    fn prefix(&self) -> &str {
        "/groups/"
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let id = route.strip_prefix("/groups/")?;
        Some(Box::new(TestScreen::new(
            &format!("group-{id}"),
            "Group",
            ScreenClass::Local,
        )))
    }
}

struct Env {
    h: Harness<'static, Shell>,
    events: Sender<AppEvent>,
    host: Receiver<HostCmd>,
}

impl Env {
    fn new(registry: Registry) -> Env {
        Env::build(registry, AppSettings::default(), None)
    }
    fn build(registry: Registry, settings: AppSettings, overlay: Option<SharedOverlay>) -> Env {
        let (ev_tx, ev_rx) = mpsc::channel();
        let (host_tx, host_rx) = mpsc::channel();
        let dir = std::env::temp_dir().join("gc-app-shell-test");
        let shell = Shell::new(ShellParts {
            registry,
            local: FakeLocal::new(),
            remote: FakeTransport::new().remote(),
            prefs: Prefs::default(),
            settings,
            data_dir: dir,
            events: ev_rx,
            host: host_tx,
            sidecar: SidecarPhase::Disabled("test".into()),
            overlay,
        });
        let mut h = Harness::builder()
            .with_size(vec2(1200.0, 800.0))
            .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
        h.run();
        Env {
            h,
            events: ev_tx,
            host: host_rx,
        }
    }
    fn send(&mut self, ev: AppEvent) {
        self.events.send(ev).unwrap();
        self.h.run();
    }
    fn shell(&self) -> &Shell {
        self.h.state()
    }
    fn tabs(&self) -> Vec<String> {
        self.shell().visible_tabs()
    }
    fn host_cmds(&self) -> Vec<&'static str> {
        self.host.try_iter().map(|c| c.name()).collect()
    }
    fn sidecar_up(&mut self) {
        self.send(AppEvent::Sidecar(SidecarPhase::Running));
        self.send(AppEvent::Health(true));
    }
    fn unlock(&mut self) {
        self.send(AppEvent::Unlocked {
            pubkey: "02aa00000000000000000000000000000000000000000000000000000000000001".into(),
            nickname: Some("TestPilot".into()),
        });
    }
}

fn gated_registry() -> Registry {
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    r.tab(
        30,
        TestScreen::new("documents", "Files", ScreenClass::Local)
            .visible(|g| g.advanced && g.feature("documents") && !g.offline),
    );
    r.tab(40, TestScreen::new("groups", "Groups", ScreenClass::Fabric));
    r.tab(50, TestScreen::new("fleet", "Fleets", ScreenClass::Sidecar));
    r.tab(
        70,
        TestScreen::new("wallet", "Wallet", ScreenClass::Fabric).visible(|g| g.feature("wallet")),
    );
    r.tab(
        90,
        TestScreen::new("library", "Library", ScreenClass::Local).visible(|g| g.feature("library")),
    );
    r.network(0, TestScreen::new("feed", "Feed", ScreenClass::Local));
    r.network(10, TestScreen::new("peers", "Peers", ScreenClass::Fabric));
    r
}

#[test]
fn tabs_follow_gates_and_offline_mode_keeps_network_feed() {
    let mut e = Env::new(gated_registry());
    // No sidecar: local tabs only; Network shows for its local Feed.
    assert_eq!(e.tabs(), ["home", "network"]);
    assert_eq!(e.shell().visible_network(), ["feed"]);
    assert!(e.h.query_by_label("Home").is_some());
    assert!(e.h.query_by_label("Groups").is_none());

    // Sidecar up: sidecar tabs appear, settings are fetched once.
    e.sidecar_up();
    assert_eq!(e.tabs(), ["home", "fleet", "network"]);
    assert!(e.host_cmds().contains(&"reload-settings"));

    // Identity unlocked: Fabric tabs and the Peers sub-view appear.
    e.unlock();
    assert_eq!(e.tabs(), ["home", "groups", "fleet", "wallet", "network"]);
    assert_eq!(e.shell().visible_network(), ["feed", "peers"]);
    assert!(e.shell().gates().signed_in());

    // Sidecar settings switch the wallet off and documents on.
    e.send(AppEvent::SidecarSettings(json!({
        "runtime": {"bitcoin": {"enable": false}, "documents": {"enable": true}}
    })));
    assert!(!e.shell().gates().feature("wallet"));
    assert!(e.shell().gates().feature("documents"));
    assert!(!e.shell().gates().feature("library"));
    assert_eq!(e.tabs(), ["home", "groups", "fleet", "network"]);
    e.h.state_mut()
        .prefs_mut()
        .set("advancedMode", Value::Bool(true));
    e.h.run();
    assert_eq!(
        e.tabs(),
        ["home", "documents", "groups", "fleet", "network"]
    );

    // Offline Mode hides the Fabric tabs and Files but keeps Network > Feed.
    e.h.state_mut()
        .prefs_mut()
        .set("offlineMode", Value::Bool(true));
    e.h.run();
    assert_eq!(e.tabs(), ["home", "fleet", "network"]);
    assert_eq!(e.shell().visible_network(), ["feed"]);
    e.h.get_by_label("Network").click();
    e.h.run();
    assert_eq!(e.shell().selected(), "network");
    assert!(e.h.query_by_label("screen:feed").is_some());
    assert!(e.h.query_by_label("Peers").is_none());
    assert!(e.host_cmds().contains(&"save-prefs"));
}

#[test]
fn hidden_selected_tab_falls_back_to_first() {
    let mut e = Env::new(gated_registry());
    e.sidecar_up();
    e.h.get_by_label("Fleets").click();
    e.h.run();
    assert_eq!(e.shell().selected(), "fleet");
    e.send(AppEvent::Sidecar(SidecarPhase::Down("crashed".into())));
    assert_eq!(e.shell().selected(), "home");
    assert!(!e.shell().gates().sidecar_up);
}

/// Home, a Fabric Groups tab that opens a group page, and Network > Feed.
fn fabric_registry() -> Registry {
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    r.tab(
        40,
        TestScreen::new("groups", "Groups", ScreenClass::Fabric).link("Open group", "/groups/abc"),
    );
    r.network(0, TestScreen::new("feed", "Feed", ScreenClass::Local));
    r.page(Groups);
    r
}

/// Review finding 2: when a sidecar outage hides the player's tab, the
/// shell falls back to Home, and when the sidecar answers again it returns
/// the player to the tab and the detail page they had open.
#[test]
fn sidecar_outage_returns_player_to_their_tab_and_page() {
    let mut e = Env::new(fabric_registry());
    e.sidecar_up();
    e.unlock();
    e.h.get_by_label("Groups").click();
    e.h.run();
    e.h.get_by_label("Open group").click();
    e.h.run();
    assert_eq!(e.shell().selected(), "groups");
    assert_eq!(e.shell().page(), Some("/groups/abc"));

    // The runtime reports "down" (after its misses in a row): tabs hide.
    e.send(AppEvent::Health(false));
    assert_eq!(e.tabs(), ["home", "network"]);
    assert_eq!(e.shell().selected(), "home");
    assert_eq!(e.shell().page(), None);

    // It answers again: the player is back where they were.
    e.send(AppEvent::Health(true));
    assert_eq!(e.tabs(), ["home", "groups", "network"]);
    assert_eq!(e.shell().selected(), "groups");
    assert_eq!(e.shell().page(), Some("/groups/abc"));
    assert!(e.h.query_by_label("screen:group-abc").is_some());
}

/// If the player picks another tab during the outage, that choice stands.
#[test]
fn sidecar_outage_keeps_a_tab_the_player_chose_meanwhile() {
    let mut e = Env::new(fabric_registry());
    e.sidecar_up();
    e.unlock();
    e.h.get_by_label("Groups").click();
    e.h.run();
    e.send(AppEvent::Health(false));
    assert_eq!(e.shell().selected(), "home");
    e.h.get_by_label("Network").click();
    e.h.run();
    e.send(AppEvent::Health(true));
    assert_eq!(e.shell().selected(), "network");
    assert_eq!(e.shell().page(), None);
}

#[test]
fn blocking_gate_screen_replaces_the_window() {
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    r.chrome(
        Slot::Gate,
        TestScreen::new("onboarding", "Welcome", ScreenClass::Local)
            .blocking(|g| g.identity.is_none()),
    );
    let mut e = Env::new(r);
    assert!(e.h.query_by_label("screen:onboarding").is_some());
    assert!(e.h.query_by_label("screen:home").is_none());
    assert!(e.h.query_by_label("Settings").is_none());
    e.unlock();
    assert!(e.h.query_by_label("screen:onboarding").is_none());
    assert!(e.h.query_by_label("screen:home").is_some());
    assert!(e.h.query_by_label("Settings").is_some());
}

#[test]
fn navigate_to_page_and_back() {
    let mut r = Registry::default();
    r.tab(
        0,
        TestScreen::new("home", "Home", ScreenClass::Local).link("Open group", "/groups/abc"),
    );
    r.tab(
        10,
        TestScreen::new("missions", "Missions", ScreenClass::Local).link("Nowhere", "/nope/1"),
    );
    r.page(Groups);
    let mut e = Env::new(r);
    e.h.get_by_label("Open group").click();
    e.h.run();
    assert_eq!(e.shell().page(), Some("/groups/abc"));
    assert!(e.h.query_by_label("screen:group-abc").is_some());
    assert!(e.h.query_by_label("screen:home").is_none());
    e.h.get_by_label("Back").click();
    e.h.run();
    assert_eq!(e.shell().page(), None);
    assert!(e.h.query_by_label("screen:home").is_some());

    // Unknown routes stay put (with a toast).
    e.h.get_by_label("Missions").click();
    e.h.run();
    e.h.get_by_label("Nowhere").click();
    e.h.run();
    assert_eq!(e.shell().page(), None);
    assert_eq!(e.shell().selected(), "missions");
    assert!(e.h.query_by_label_contains("Unknown page").is_some());
}

/// A detail page that draws its own Back, like the profile and group pages.
struct OwnBackPage;

impl Screen for OwnBackPage {
    fn id(&self) -> &str {
        "/places/x"
    }
    fn title(&self) -> &str {
        "Place"
    }
    fn draws_back(&self) -> bool {
        true
    }
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        if ui.button("Back to map").clicked() {
            cx.actions.push(Action::Back);
        }
    }
}

struct Places;

impl PageFactory for Places {
    fn prefix(&self) -> &str {
        "/places/"
    }
    fn open(&self, _route: &str) -> Option<Box<dyn Screen>> {
        Some(Box::new(OwnBackPage))
    }
}

#[test]
fn a_page_with_its_own_back_gets_no_second_one() {
    let mut r = Registry::default();
    r.tab(
        0,
        TestScreen::new("home", "Home", ScreenClass::Local).link("Open place", "/places/x"),
    );
    r.tab(
        10,
        TestScreen::new("missions", "Missions", ScreenClass::Local)
            .link("Open group", "/groups/abc"),
    );
    r.page(Places);
    r.page(Groups);
    let mut e = Env::new(r);
    e.h.get_by_label("Open place").click();
    e.h.run();
    assert_eq!(e.shell().page(), Some("/places/x"));
    assert!(e.h.query_by_label("Back").is_none());
    e.h.get_by_label("Back to map").click();
    e.h.run();
    assert_eq!(e.shell().page(), None);

    // A page that draws none still gets the shell's.
    e.h.get_by_label("Missions").click();
    e.h.run();
    e.h.get_by_label("Open group").click();
    e.h.run();
    assert_eq!(e.shell().page(), Some("/groups/abc"));
    assert!(e.h.query_by_label("Back").is_some());
}

#[test]
fn header_counts_follow_history_updates_and_screens_get_the_bus() {
    let home = TestScreen::new("home", "Home", ScreenClass::Local);
    let bus = Arc::clone(&home.bus);
    let shell_events = Arc::clone(&home.shell_events);
    let mut r = Registry::default();
    r.tab(0, home);
    let mut e = Env::new(r);
    assert!(e.h.query_by_label("0 missions").is_some());
    e.send(AppEvent::Bus(BusMessage::HistoryUpdated(Counts {
        missions: 12,
        deaths: 3,
        players: 41,
        ..Default::default()
    })));
    assert_eq!(e.shell().counts().missions, 12);
    assert!(e.h.query_by_label("12 missions").is_some());
    assert!(e.h.query_by_label("3 deaths").is_some());
    assert!(e.h.query_by_label("41 players").is_some());
    e.send(AppEvent::Bus(BusMessage::LogStatus {
        path: Some("Game.log".into()),
        open: true,
    }));
    assert!(e.h.query_by_label("Log: live").is_some());
    assert_eq!(bus.load(Ordering::SeqCst), 2);
    e.unlock();
    assert_eq!(shell_events.load(Ordering::SeqCst), 1);
}

#[test]
fn an_opened_link_waits_for_the_player_to_say_what_it_is() {
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    let groups = TestScreen::new("groups", "Groups", ScreenClass::Local);
    let told = Arc::clone(&groups.shell_events);
    r.tab(40, groups);
    let mut e = Env::new(r);
    e.send(AppEvent::Link("fabric:abc".into()));
    assert!(e.h.query_by_label("Fabric link").is_some());
    // Locked: nothing to do with it yet, and it is not lost.
    e.h.get_by_label("Group or contract share").click();
    e.h.run();
    assert_eq!(e.shell().selected(), "home");
    e.unlock();
    e.send(AppEvent::Sidecar(SidecarPhase::Running));
    e.send(AppEvent::Health(true));
    let before = told.load(Ordering::SeqCst);
    e.h.get_by_label("Group or contract share").click();
    e.h.run();
    assert_eq!(e.shell().selected(), "groups");
    assert_eq!(told.load(Ordering::SeqCst), before + 1);
    assert!(e.h.query_by_label("Fabric link").is_none());
}

#[test]
fn a_clicked_pop_up_opens_its_page() {
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    r.page(Groups);
    let mut e = Env::new(r);
    e.send(AppEvent::Open("/groups/abc".into()));
    assert_eq!(e.shell().page(), Some("/groups/abc"));
}

#[test]
fn settings_modal_toggles_advanced_mode() {
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    r.settings(
        10,
        TestScreen::new("settings/fabric", "Fabric", ScreenClass::Local),
    );
    let mut e = Env::new(r);
    assert!(!e.shell().settings_open());
    e.h.get_by_label("Settings").click();
    e.h.run();
    assert!(e.shell().settings_open());
    assert!(
        e.h.query_by_label("Fabric").is_some(),
        "registry section listed"
    );
    assert!(!e.shell().prefs().bool("advancedMode"));
    e.h.get_by_label("Advanced mode").click();
    e.h.run();
    assert!(e.shell().prefs().bool("advancedMode"));
    assert!(e.shell().gates().advanced);
    assert!(e.host_cmds().contains(&"save-prefs"));
    assert!(
        e.shell().prefs().str("snapshotsDir").is_some(),
        "Library finds snapshots"
    );
    // Offline Mode is told to the host, which stops the sidecar's networking.
    e.h.get_by_label("Offline Mode").click();
    e.h.run();
    assert!(e.shell().gates().offline);
    assert!(e.host_cmds().contains(&"set-offline"));
    e.h.get_by_label("Offline Mode").click();
    e.h.run();
    assert!(e.host_cmds().contains(&"set-offline"));
    e.h.get_by_label("Fabric").click();
    e.h.run();
    assert!(e.h.query_by_label("screen:settings/fabric").is_some());
    e.h.get_by_label("Close").click();
    e.h.run();
    assert!(!e.shell().settings_open());
}

#[test]
fn idle_shell_does_not_repaint_continuously() {
    let mut e = Env::new(gated_registry());
    // `run` panics if frames keep asking for an immediate repaint.
    let steps = e.h.run();
    assert!(steps <= 2, "idle shell ran {steps} frames");
}

#[test]
fn empty_registry_still_works() {
    let mut e = Env::new(Registry::default());
    assert!(e.tabs().is_empty());
    assert!(e.h.query_by_label("No screens yet").is_some());
    e.send(AppEvent::Bus(BusMessage::HistoryUpdated(Counts::default())));
    let _ = e.host_cmds();
}

/// Dock chrome that prints the active tab it is given.
struct ActiveProbe;

impl Screen for ActiveProbe {
    fn id(&self) -> &str {
        "probe"
    }
    fn title(&self) -> &str {
        "Probe"
    }
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        ui.label(format!("active:[{}]", cx.active_tab));
    }
}

/// A tab whose last row sits at the very bottom of its area.
struct FillsHeight;

impl Screen for FillsHeight {
    fn id(&self) -> &str {
        "tall"
    }
    fn title(&self) -> &str {
        "Tall"
    }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Cx<'_>) {
        ui.add_space((ui.available_height() - 24.0).max(0.0));
        ui.label("last row");
    }
}

#[test]
fn dock_never_covers_the_content() {
    let mut r = Registry::default();
    r.tab(0, FillsHeight);
    r.chrome(Slot::Dock, ActiveProbe);
    let mut e = Env::new(r);
    e.h.run();
    let row = e.h.get_by_label("last row").rect();
    let dock = e.h.get_by_label("active:[tall]").rect();
    assert!(
        row.bottom() <= dock.top(),
        "content row {row:?} runs under the dock {dock:?}"
    );
    // The strip is as tall as what it holds and shows all of it.
    assert!(dock.bottom() <= 800.0, "dock {dock:?} runs off the window");
    assert!(
        dock.top() >= 800.0 - 60.0,
        "dock {dock:?} is taller than its content"
    );
    assert!(
        dock.right() >= 1200.0 - 40.0,
        "dock {dock:?} is not right-aligned"
    );
}

#[test]
fn screens_are_told_the_active_tab() {
    let mut r = Registry::default();
    r.tab(
        0,
        TestScreen::new("home", "Home", ScreenClass::Local).link("Open group", "/groups/abc"),
    );
    r.tab(10, TestScreen::new("chat", "Chat", ScreenClass::Local));
    r.page(Groups);
    r.chrome(Slot::Dock, ActiveProbe);
    let mut e = Env::new(r);
    e.h.run();
    assert!(e.h.query_by_label("active:[home]").is_some());
    e.h.get_by_label("Chat").click();
    e.h.run();
    assert_eq!(e.shell().active_tab(), "chat");
    assert!(e.h.query_by_label("active:[chat]").is_some());
    // A detail page over a tab: no tab is active.
    e.h.get_by_label("Home").click();
    e.h.run();
    e.h.get_by_label("Open group").click();
    e.h.run();
    assert_eq!(e.shell().active_tab(), "");
    assert!(e.h.query_by_label("active:[]").is_some());
}

#[test]
fn update_prompt_installs_only_on_click() {
    use gc_update::Status;
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    let mut e = Env::new(r);
    assert_eq!(e.shell().update_status(), &Status::Off, "opt-in");
    assert!(!e.shell().settings().updates.enabled);

    // Settings > Updates: turn checks on, then check now.
    e.h.get_by_label("Settings").click();
    e.h.run();
    e.h.get_by_label("Updates").click();
    e.h.run();
    e.h.get_by_label("Check for updates once a day").click();
    e.h.run();
    assert!(e.shell().settings().updates.enabled);
    e.h.get_by_label("Check now").click();
    e.h.run();
    let cmds = e.host_cmds();
    assert!(cmds.contains(&"save-settings"), "{cmds:?}");
    assert!(cmds.contains(&"check-updates"), "{cmds:?}");
    assert!(e.h.query_by_label("Restart to install").is_none());
    e.h.get_by_label("Close").click();
    e.h.run();

    // A verified download arrives: a toast and a header button, no install.
    e.send(AppEvent::Update(Status::Checking));
    e.send(AppEvent::Update(Status::Ready {
        version: "0.2.0".into(),
    }));
    assert_eq!(e.shell().update_ready(), Some("0.2.0"));
    assert!(e
        .h
        .query_by_label(gc_app::shell::UPDATE_READY_TOAST)
        .is_some());
    assert!(!e.host_cmds().contains(&"install-update"));
    assert!(!e.shell().update_installing());

    // The header button opens Settings > Updates; the click asks the host.
    e.h.get_by_label("Update ready").click();
    e.h.run();
    assert!(e.shell().settings_open());
    e.h.get_by_label("Restart to install").click();
    e.h.run();
    assert_eq!(e.host_cmds(), ["install-update"]);
    assert!(!e.shell().update_installing(), "waits for the host's check");

    // A failed re-check re-enables the button; an armed one closes.
    e.send(AppEvent::Update(Status::Refused(
        "the signature does not match".into(),
    )));
    e.h.get_by_label("Restart to install").click();
    e.h.run();
    assert_eq!(e.host_cmds(), ["install-update"]);
    e.send(AppEvent::UpdateInstalling);
    assert!(e.shell().update_installing());
}

/// A banner with nothing to say (no broadcasts), like BroadcastBanner.
struct QuietBanner;

impl Screen for QuietBanner {
    fn id(&self) -> &str {
        "quiet"
    }
    fn title(&self) -> &str {
        "Quiet"
    }
    fn show(&mut self, _ui: &mut egui::Ui, _cx: &mut Cx<'_>) {}
}

#[test]
fn an_empty_banner_takes_no_room() {
    let tab_top = |banner: bool| {
        let mut r = Registry::default();
        r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
        if banner {
            r.chrome(Slot::Banner, QuietBanner);
        }
        let mut e = Env::new(r);
        e.h.run();
        e.h.get_by_label("Home").rect().top()
    };
    let (without, with) = (tab_top(false), tab_top(true));
    assert!(
        (with - without).abs() < 0.5,
        "an empty banner pushed the tabs down from {without} to {with}"
    );
}

/// The overlay's group view learns the chosen view and why the group can
/// or cannot be fetched from the shell's gates.
#[test]
fn overlay_group_view_follows_settings_and_gates() {
    let overlay = SharedOverlay::new(1.0);
    let mut settings = AppSettings::default();
    settings.overlay.view = OverlayView::Group;
    let mut e = Env::build(fabric_registry(), settings, Some(overlay.clone()));
    let gate = |o: &SharedOverlay| o.lock().group.gate();
    assert_eq!(overlay.lock().view, OverlayView::Group);
    assert!(!overlay.lock().visible, "the overlay is off");
    assert_eq!(gate(&overlay), GroupGate::SidecarOff);
    e.send(AppEvent::Sidecar(SidecarPhase::Starting));
    assert_eq!(gate(&overlay), GroupGate::SidecarStarting);
    e.sidecar_up();
    assert_eq!(gate(&overlay), GroupGate::NoIdentity);
    e.unlock();
    assert_eq!(gate(&overlay), GroupGate::Ready);
    e.h.state_mut()
        .prefs_mut()
        .set("offlineMode", Value::Bool(true));
    e.h.run();
    assert_eq!(gate(&overlay), GroupGate::OfflineMode);
    e.send(AppEvent::Sidecar(SidecarPhase::Down("stopped".into())));
    assert_eq!(gate(&overlay), GroupGate::SidecarOff);
}

/// Settings > Overlay offers the three views and saves the choice.
#[test]
fn overlay_settings_choose_the_view() {
    let mut e = Env::build(
        Registry::default(),
        AppSettings::default(),
        Some(SharedOverlay::new(1.0)),
    );
    e.h.state_mut().open_settings("app/overlay");
    e.h.run();
    e.h.get_by_label("My stats");
    e.h.get_by_label("Both");
    e.h.get_by_label("Primary group").click();
    e.h.run();
    assert_eq!(e.shell().settings().overlay.view, OverlayView::Group);
    assert!(e.host_cmds().contains(&"save-settings"));
}

/// Review finding 12: the Electron app's folder is looked at only after
/// the player's yes in Settings > Data folder; the import itself runs at
/// the next start, and the result clears the request.
#[test]
fn the_electron_history_is_imported_only_after_the_players_yes() {
    let tmp = tempfile::tempdir().unwrap();
    let user_data = tmp.path().join("GoonCitizen");
    let stores = user_data.join("stores").join("gooncitizen");
    std::fs::create_dir_all(&stores).unwrap();
    std::fs::write(stores.join("history.json"), "{}").unwrap();

    let mut e = Env::new(gated_registry());
    e.h.state_mut().set_electron_user_data(vec![user_data]);
    e.h.state_mut().open_settings("app/data");
    e.h.run();
    e.h.get_by_label("Import the Electron app's history")
        .click();
    e.h.run();
    assert_eq!(
        e.shell().settings().electron_import,
        None,
        "nothing asked yet"
    );
    assert!(e.h.query_by_label("Cancel").is_some());
    e.h.get_by_label("Import at next start").click();
    e.h.run();
    assert_eq!(
        e.shell().settings().electron_import.as_deref(),
        Some(stores.to_string_lossy().as_ref())
    );
    assert!(e.host_cmds().contains(&"save-settings"));
    assert!(e.h.query_by_label("Cancel import").is_some());

    // The next start imported it: the request is cleared and kept as done.
    e.send(AppEvent::ElectronImport(
        gc_core::ElectronImport::Imported { rows: 3 },
    ));
    assert_eq!(e.shell().settings().electron_import, None);
    assert!(e.shell().settings().electron_imported);
    assert!(e.host_cmds().contains(&"save-settings"));
    assert!(e
        .h
        .query_by_label("Import the Electron app's history")
        .is_none());
}

#[test]
fn the_electron_import_can_be_cancelled_and_a_missing_history_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let mut e = Env::new(gated_registry());
    e.h.state_mut()
        .set_electron_user_data(vec![tmp.path().join("GoonCitizen")]);
    e.h.state_mut().open_settings("app/data");
    e.h.run();
    e.h.get_by_label("Import the Electron app's history")
        .click();
    e.h.run();
    e.h.get_by_label("Cancel").click();
    e.h.run();
    assert!(e
        .h
        .query_by_label("Import the Electron app's history")
        .is_some());
    // Nothing there: nothing is asked for.
    e.h.get_by_label("Import the Electron app's history")
        .click();
    e.h.run();
    e.h.get_by_label("Import at next start").click();
    e.h.run();
    assert_eq!(e.shell().settings().electron_import, None);
    assert!(!e.host_cmds().contains(&"save-settings"));
}

/// The settings in the newest `save-settings` the shell sent, if any.
fn last_saved(e: &Env) -> Option<AppSettings> {
    e.host
        .try_iter()
        .filter_map(|c| match c {
            HostCmd::SaveSettings(s) => Some(*s),
            _ => None,
        })
        .last()
}

fn overlay_env() -> (Env, SharedOverlay) {
    let overlay = SharedOverlay::new(1.0);
    let mut settings = AppSettings::default();
    settings.overlay.enabled = true;
    let mut e = Env::build(Registry::default(), settings, Some(overlay.clone()));
    e.h.state_mut().open_settings("app/overlay");
    e.h.run();
    let _ = e.host_cmds();
    (e, overlay)
}

/// Review finding 17 (screens report item 4): moving the overlay in edit
/// mode and leaving edit mode from Settings (not the overlay's own Done)
/// saves the new position, so the next launch puts it back there.
#[test]
fn leaving_overlay_edit_mode_from_settings_saves_the_moved_position() {
    let (mut e, overlay) = overlay_env();
    e.h.get_by_label("Edit mode (move it)").click();
    e.h.run();
    assert!(overlay.lock().interactive, "edit mode on");
    // The player drags the overlay; its own frames record where it is.
    overlay.lock().outer_pos = Some([640.0, 120.0]);
    e.h.get_by_label("Edit mode (move it)").click();
    e.h.run();
    assert!(!overlay.lock().interactive, "edit mode off");
    assert_eq!(
        e.shell().settings().overlay.placement.pos,
        Some([640.0, 120.0])
    );
    let saved = last_saved(&e).expect("settings saved");
    assert_eq!(saved.overlay.placement.pos, Some([640.0, 120.0]));
}

/// Quitting (tray Quit or the close button) while still in edit mode
/// keeps the moved position too.
#[test]
fn quitting_in_overlay_edit_mode_saves_the_moved_position() {
    let (mut e, overlay) = overlay_env();
    e.h.get_by_label("Edit mode (move it)").click();
    e.h.run();
    overlay.lock().outer_pos = Some([20.0, 700.0]);
    let (tx, rx) = mpsc::channel();
    e.h.state_mut().attach_tray(rx);
    tx.send(gc_app::TrayCmd::Quit).unwrap();
    let ctx = e.h.ctx.clone();
    e.h.state_mut().logic(&ctx);
    assert!(e.shell().quitting());
    let saved = last_saved(&e).expect("settings saved on quit");
    assert_eq!(saved.overlay.placement.pos, Some([20.0, 700.0]));
}

/// Turning the overlay off (Settings or tray) while in edit mode also
/// keeps where it was moved.
#[test]
fn hiding_the_overlay_in_edit_mode_saves_the_moved_position() {
    let (mut e, overlay) = overlay_env();
    e.h.get_by_label("Edit mode (move it)").click();
    e.h.run();
    overlay.lock().outer_pos = Some([300.0, 40.0]);
    e.h.get_by_label("Show the in-game overlay").click();
    e.h.run();
    assert!(!overlay.lock().interactive);
    let saved = last_saved(&e).expect("settings saved");
    assert!(!saved.overlay.enabled);
    assert_eq!(saved.overlay.placement.pos, Some([300.0, 40.0]));
}

/// Review finding 17 (screens report item 5): a new game log path is used
/// only after a restart, so Settings says so plainly, keeps saying it, and
/// offers a restart; the restart closes the window for real and asks the
/// app to start again.
#[test]
fn a_new_log_path_says_a_restart_is_needed_and_offers_one() {
    let mut e = Env::new(Registry::default());
    e.h.state_mut().open_settings("app/log");
    e.h.run();
    assert!(e.h.query_by_label("Restart now").is_none());
    e.h.get_by_label("Choose file").click();
    e.h.run();
    let id = e
        .host
        .try_iter()
        .find_map(|c| match c {
            HostCmd::Pick { id, .. } => Some(id),
            _ => None,
        })
        .expect("a file pick was asked for");
    e.send(AppEvent::Picked {
        id,
        paths: vec!["/games/StarCitizen/LIVE/Game.log".into()],
    });
    e.h.run();
    assert_eq!(
        e.shell().settings().log_path.as_deref(),
        Some("/games/StarCitizen/LIVE/Game.log")
    );
    assert!(e.h.query_all_by_label_contains("after a restart").count() >= 1);
    // Still said on the next frames, not only in a passing toast.
    e.h.run_steps(3);
    assert!(e.h.query_all_by_label_contains("after a restart").count() >= 1);
    assert!(!e.shell().restart_requested());
    e.h.get_by_label("Restart now").click();
    e.h.run();
    assert!(e.shell().restart_requested());
    assert!(e.shell().quitting(), "the window closes for real");
}

/// Putting the path back to the one in use takes the restart prompt away.
#[test]
fn the_log_path_in_use_needs_no_restart() {
    let settings = AppSettings {
        log_path: Some("/games/StarCitizen/LIVE/Game.log".into()),
        ..Default::default()
    };
    let mut e = Env::build(Registry::default(), settings, None);
    e.h.state_mut().open_settings("app/log");
    e.h.run();
    assert!(e.h.query_by_label("Restart now").is_none());
    assert!(e.h.query_by_label_contains("after a restart").is_none());
}

// ----- Keyboard and screen readers (review finding 17, item 6) -----

fn page_env() -> Env {
    let mut r = Registry::default();
    r.tab(
        0,
        TestScreen::new("home", "Home", ScreenClass::Local).link("Open group", "/groups/abc"),
    );
    r.page(Groups);
    let mut e = Env::new(r);
    e.h.get_by_label("Open group").click();
    e.h.run();
    assert_eq!(e.shell().page(), Some("/groups/abc"));
    e
}

/// Back works from the keyboard: Escape (when nothing has the keyboard)
/// and Alt+Left, as in a browser.
#[test]
fn escape_and_alt_left_go_back_from_a_page() {
    let mut e = page_env();
    e.h.key_press(egui::Key::Escape);
    e.h.run();
    assert_eq!(e.shell().page(), None, "Escape goes back");

    e.h.get_by_label("Open group").click();
    e.h.run();
    e.h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowLeft);
    e.h.run();
    assert_eq!(e.shell().page(), None, "Alt+Left goes back");

    // On a tab, with no page open, the keys change nothing.
    e.h.key_press(egui::Key::Escape);
    e.h.run();
    assert_eq!(e.shell().selected(), "home");
}

/// Escape in the settings window closes it, not the page under it.
#[test]
fn escape_in_settings_does_not_leave_the_page() {
    let mut e = page_env();
    e.h.state_mut().open_settings("app/general");
    e.h.run();
    e.h.key_press(egui::Key::Escape);
    e.h.run();
    assert!(!e.shell().settings_open());
    assert_eq!(e.shell().page(), Some("/groups/abc"));
}

#[test]
fn a_clicked_chat_pop_up_opens_that_conversation() {
    let mut r = Registry::default();
    r.tab(0, TestScreen::new("home", "Home", ScreenClass::Local));
    r.tab(10, TestScreen::new("chat", "Chat", ScreenClass::Local));
    let mut e = Env::new(r);
    e.send(AppEvent::Open("chat:group:g1".into()));
    assert_eq!(e.shell().selected(), "chat");
    assert_eq!(
        e.shell().prefs().get("chat.open"),
        Some(&serde_json::json!({ "channel": "group:g1" }))
    );
}

/// Controls a screen reader would announce with no name (or only a
/// symbol): anything that takes a click or keyboard focus.
fn unnamed_controls(e: &Env) -> Vec<String> {
    use egui::accesskit::{Action, Role};
    use egui_kittest::kittest::by;
    e.h.query_all(by().predicate(|n| {
        let d = n.data();
        let control = d.supports_action(Action::Click) || d.supports_action(Action::Focus);
        let skip = matches!(
            n.role(),
            // Static text (selectable, so it takes clicks) is not a control.
            Role::ScrollBar | Role::Window | Role::Pane | Role::Splitter | Role::Label
        );
        let named = |s: &str| s.chars().any(char::is_alphanumeric);
        let has_name = n.label().is_some_and(|l| named(&l)) || n.placeholder().is_some_and(named);
        control && !skip && !has_name && !n.is_hidden()
    }))
    .map(|n| {
        let a = n.accesskit_node();
        format!(
            "{:?} {:?} {:?} {:?} at {:?}",
            a.role(),
            a.label(),
            a.value(),
            a.placeholder(),
            n.rect()
        )
    })
    .collect()
}

/// Every control in the window and in each local Settings section has a
/// name a screen reader can say.
#[test]
fn shell_and_settings_controls_have_names() {
    let mut e = page_env();
    assert_eq!(unnamed_controls(&e), Vec::<String>::new(), "page");
    for section in [
        "app/general",
        "app/log",
        "app/snapshots",
        "app/overlay",
        "app/updates",
        "app/data",
    ] {
        e.h.state_mut().open_settings(section);
        e.h.run();
        assert_eq!(unnamed_controls(&e), Vec::<String>::new(), "{section}");
    }
}

/// Every tab of the real app, with no data yet, names its controls.
#[test]
fn every_app_tab_names_its_controls() {
    let dir = std::env::temp_dir().join("gc-app-a11y-tabs");
    let _ = std::fs::create_dir_all(&dir);
    let mut e = Env::new(gc_app::registry(&dir));
    e.h.state_mut()
        .prefs_mut()
        .set("advancedMode", Value::Bool(true));
    e.h.run();
    e.sidecar_up();
    e.unlock();
    // The tab strip's buttons: toggled (selected or not), on one row.
    let tabs: Vec<(String, f32)> = {
        use egui::accesskit::Role;
        use egui_kittest::kittest::by;
        e.h.query_all(by().role(Role::Button).predicate(|n| n.toggled().is_some()))
            .filter_map(|n| n.accesskit_node().label().map(|l| (l, n.rect().top())))
            .collect()
    };
    let row = tabs.iter().map(|t| t.1).fold(f32::MAX, f32::min);
    let titles: Vec<String> = tabs
        .into_iter()
        .filter(|t| (t.1 - row).abs() < 1.0)
        .map(|t| t.0)
        .collect();
    assert!(titles.len() >= 5, "tabs found: {titles:?}");
    let mut bad = Vec::new();
    for tab in titles {
        {
            use egui::accesskit::Role;
            use egui_kittest::kittest::by;
            e.h.query_all(
                by().role(Role::Button)
                    .label(&tab)
                    .predicate(|n| n.toggled().is_some()),
            )
            .next()
            .expect("tab")
            .click();
        }
        // A tab starts background reads whose replies wake the harness again,
        // sometimes after `run`'s step budget on a busy machine: give them time.
        for _ in 0..10 {
            if e.h.run_ok().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for c in unnamed_controls(&e) {
            bad.push(format!("{tab}: {c}"));
        }
    }
    assert_eq!(bad, Vec::<String>::new());
}

/// The Cockpit tab's "Open Game telemetry settings" button navigates to
/// `settings/app/<name>`: that opens Settings at the shell's own section,
/// while a screen's whole section id (`settings/fabric`) stays whole.
#[test]
fn settings_routes_open_the_settings_window_at_their_section() {
    let mut r = Registry::default();
    r.tab(
        0,
        TestScreen::new("home", "Home", ScreenClass::Local)
            .link("Open log settings", "settings/app/log"),
    );
    r.tab(
        1,
        TestScreen::new("other", "Other", ScreenClass::Local)
            .link("Open fabric settings", "settings/fabric"),
    );
    r.settings(
        10,
        TestScreen::new("settings/fabric", "Fabric", ScreenClass::Local),
    );
    let mut e = Env::new(r);
    e.h.get_by_label("Open log settings").click();
    e.h.run();
    assert!(e.shell().settings_open());
    assert!(e.h.query_by_label("Choose file").is_some(), "log section");
    e.h.get_by_label("Close").click();
    e.h.run();
    assert!(!e.shell().settings_open());

    e.h.get_by_label("Other").click();
    e.h.run();
    e.h.get_by_label("Open fabric settings").click();
    e.h.run();
    assert!(e.shell().settings_open());
    assert!(e.h.query_by_label("screen:settings/fabric").is_some());
}

/// Settings > Appearance changes the look at once and saves it; going back to Clean restores
/// the original colours.
#[test]
fn appearance_switches_the_profile_at_once() {
    use gc_ui_kit::theme::{self, Profile};
    let mut e = page_env();
    e.h.state_mut().open_settings("app/appearance");
    // The settings window settles its size over a few frames; click only once it is still.
    e.h.run();
    assert_eq!(theme::profile(), Profile::Clean);

    e.h.get_by_label("Flight Deck").click();
    e.h.run();
    assert_eq!(theme::profile(), Profile::FlightDeck);
    assert_eq!(e.shell().settings().appearance.profile, "flight-deck");
    assert!(theme::effects().segmented);

    // Bridge animates, so the frames never stop; a few steps let its new fonts settle.
    e.h.get_by_label("Bridge").click();
    e.h.run_steps(6);
    assert_eq!(theme::profile(), Profile::Bridge);
    e.h.get_by_label_contains("Violet").click();
    e.h.run_steps(6);
    assert_eq!(theme::accent(), theme::BRIDGE_ACCENTS[2].1);
    assert_eq!(e.shell().settings().appearance.bridge_accent, "Violet");

    e.h.get_by_label("Reduce motion").click();
    e.h.run();
    assert!(theme::reduce_motion());
    assert!(!theme::motion(), "nothing animates with Reduce motion on");
    assert!(gc_ui_kit::widgets::fx::repaint_interval().is_none());

    e.h.get_by_label("Clean").click();
    e.h.run();
    assert_eq!(theme::profile(), Profile::Clean);
    assert_eq!(theme::ink(), egui::Color32::from_rgb(0xf2, 0xf1, 0xee));
    assert_eq!(theme::effects(), theme::Effects::default());
}
