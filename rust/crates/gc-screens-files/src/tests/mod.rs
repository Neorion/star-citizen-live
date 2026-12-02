//! Headless tests. The sidecar is `gc_screen::testing::FakeTransport`
//! answering with payloads shaped like the JS routes (LiveRelay.js); no
//! network. Fixture values are placeholders (`TestPilot`, `02aa…`).

mod files;
mod pages;
mod search;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_screen::testing::{FakeLocal, FakeTransport, TestEnv};
use gc_screen::{Action, Cx, Gates, Identity, PageFactory, Screen};
use gc_ui_kit::theme;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const P: &str = "/services/star-citizen";

pub(crate) fn pk(c: char) -> String {
    format!("02{}", c.to_string().repeat(64))
}

/// Sidecar up, identity unlocked, Advanced mode and the documents feature on.
pub(crate) fn gates() -> Gates {
    let mut features = BTreeMap::new();
    features.insert("documents".to_string(), true);
    Gates {
        sidecar_up: true,
        advanced: true,
        identity: Some(Identity {
            pubkey: pk('a'),
            nickname: Some("TestPilot".into()),
        }),
        features,
        ..Gates::default()
    }
}

pub(crate) fn env(fake: &Arc<FakeTransport>) -> TestEnv {
    let mut e = TestEnv::new(FakeLocal::new(), fake.remote());
    e.gates = gates();
    e
}

pub(crate) struct App<S> {
    pub screen: S,
    pub env: TestEnv,
    themed: bool,
}

pub(crate) type H<S> = Harness<'static, App<S>>;

pub(crate) fn harness_with<S: Screen + 'static>(
    screen: S,
    fake: &Arc<FakeTransport>,
    g: Gates,
) -> H<S> {
    let mut e = env(fake);
    e.gates = g;
    Harness::builder()
        .with_size(egui::vec2(1200.0, 1400.0))
        .build_ui_state(
            |ui, app: &mut App<S>| {
                if !app.themed {
                    theme::apply(ui.ctx());
                    app.themed = true;
                    return;
                }
                let mut cx = app.env.cx();
                app.screen.show(ui, &mut cx);
            },
            App {
                screen,
                env: e,
                themed: false,
            },
        )
}

pub(crate) fn harness<S: Screen + 'static>(screen: S, fake: &Arc<FakeTransport>) -> H<S> {
    harness_with(screen, fake, gates())
}

/// Step frames until `done` holds (answers come from a worker thread).
pub(crate) fn settle<S>(h: &mut H<S>, what: &str, done: impl Fn(&H<S>) -> bool) {
    for _ in 0..300 {
        h.run_steps(1);
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

pub(crate) fn has_label<S>(h: &H<S>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// Requests seen so far with this method whose path starts with `prefix`.
pub(crate) fn sent(
    fake: &FakeTransport,
    method: &str,
    prefix: &str,
) -> Vec<(String, Option<Value>)> {
    fake.requests()
        .into_iter()
        .filter(|(m, p, _)| m == method && p.starts_with(prefix))
        .map(|(_, p, b)| (p, b))
        .collect()
}

/// Routes the screen asked the shell to open.
pub(crate) fn navigations(env: &TestEnv) -> Vec<String> {
    env.actions
        .iter()
        .filter_map(|a| match a {
            Action::Navigate(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

/// Drives a screen frame by frame with a chosen clock (no harness), for
/// timing tests.
pub(crate) struct Clocked {
    pub ctx: egui::Context,
    pub env: TestEnv,
}

impl Clocked {
    pub fn new(fake: &Arc<FakeTransport>) -> Self {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        Clocked {
            ctx,
            env: env(fake),
        }
    }
    pub fn frame(&mut self, screen: &mut dyn Screen, now: Instant) {
        let env = &mut self.env;
        let mut out = self.ctx.run_ui(Default::default(), |ui| {
            let mut cx = Cx {
                local: &env.local,
                remote: &env.remote,
                gates: &env.gates,
                prefs: &mut env.prefs,
                actions: &mut env.actions,
                now,
                active_tab: &env.active_tab,
            };
            screen.show(ui, &mut cx);
        });
        out.textures_delta.clear();
    }
    /// Frames at `now` until `done` holds (worker answers are real time).
    pub fn until(
        &mut self,
        screen: &mut dyn Screen,
        now: Instant,
        what: &str,
        done: impl Fn() -> bool,
    ) {
        for _ in 0..300 {
            self.frame(screen, now);
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}");
    }
}

/// What the shell does: a screen is on screen only when its class is
/// allowed and its own rule agrees.
pub(crate) fn shown(s: &dyn Screen, g: &Gates) -> bool {
    g.allows(s.class()) && s.visible(g)
}

/// A page from a [`PageFactory`], drivable by [`harness`].
pub(crate) struct Boxed(pub Box<dyn Screen>);

impl Screen for Boxed {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn title(&self) -> &str {
        self.0.title()
    }
    fn class(&self) -> gc_screen::ScreenClass {
        self.0.class()
    }
    fn visible(&self, g: &Gates) -> bool {
        self.0.visible(g)
    }
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        self.0.show(ui, cx)
    }
}

#[test]
fn register_adds_tab_pages_and_search() {
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    let tabs: Vec<(&str, i32)> = r.tabs.iter().map(|(o, s)| (s.id(), *o)).collect();
    assert_eq!(tabs, vec![("documents", 30)]);
    assert_eq!(r.tabs[0].1.title(), "Files");
    let prefixes: Vec<&str> = r.pages.iter().map(|p| p.prefix()).collect();
    assert_eq!(prefixes, vec!["/files/", "/collections/"]);
    assert_eq!(r.chrome.len(), 1);
    assert_eq!(r.chrome[0].0, gc_screen::Slot::HeaderRight);
    assert!(r.settings.is_empty() && r.network.is_empty());
}

#[test]
fn files_tab_visibility_follows_the_spa_gates() {
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    let files = r.tabs[0].1.as_ref();
    assert!(shown(files, &gates()));
    let mut g = gates();
    g.advanced = false;
    assert!(!shown(files, &g), "needs Advanced mode");
    let mut g = gates();
    g.features.insert("documents".into(), false);
    assert!(!shown(files, &g), "needs the documents feature");
    let mut g = gates();
    g.offline = true;
    assert!(!shown(files, &g), "hidden in Offline Mode");
    let mut g = gates();
    g.sidecar_up = false;
    assert!(!shown(files, &g), "needs the sidecar");
    // Search shows with the sidecar, and hides without it.
    let search = r.chrome[0].1.as_ref();
    assert!(shown(search, &gates()));
    assert!(!shown(search, &g));
}

#[test]
fn hidden_screens_send_nothing() {
    let fake = FakeTransport::new();
    let _remote = fake.remote();
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    let _f = crate::file_page::FilePageFactory.open("/files/abc");
    std::thread::sleep(Duration::from_millis(50));
    assert!(fake.requests().is_empty());
}

#[test]
fn page_routes_parse() {
    use crate::collection_page::CollectionPageFactory;
    use crate::file_page::FilePageFactory;
    assert_eq!(
        FilePageFactory.open("/files/a%20b").unwrap().id(),
        "/files/a%20b"
    );
    assert!(FilePageFactory.open("/files/").is_none());
    assert_eq!(
        CollectionPageFactory
            .open("/collections/note/n%3A1?x=1")
            .unwrap()
            .id(),
        "/collections/note/n%3A1"
    );
    assert!(CollectionPageFactory.open("/collections/note").is_none());
}

#[test]
fn every_screen_draws_with_a_failing_sidecar() {
    // All routes 404: screens show their error or empty state, no panic.
    let fake = FakeTransport::new();
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    let mut all: Vec<Box<dyn Screen>> = Vec::new();
    all.extend(r.tabs.into_iter().map(|(_, s)| s));
    all.push(crate::file_page::FilePageFactory.open("/files/x").unwrap());
    all.push(
        crate::collection_page::CollectionPageFactory
            .open("/collections/note/x")
            .unwrap(),
    );
    for s in all {
        let id = s.id().to_string();
        let before = fake.requests().len();
        let mut h = harness(Boxed(s), &fake);
        settle(&mut h, &format!("{id} error"), |h| {
            h.query_by_label_contains("Not found").is_some()
        });
        assert!(fake.requests().len() > before, "{id} fetched nothing");
    }
}

#[test]
fn locked_identity_shows_empty_states_and_sends_nothing() {
    let fake = FakeTransport::new();
    let mut g = gates();
    g.identity = None;
    let screens: Vec<Box<dyn Screen>> = vec![
        Box::new(crate::files_tab::FilesScreen::new()),
        crate::file_page::FilePageFactory.open("/files/x").unwrap(),
        crate::collection_page::CollectionPageFactory
            .open("/collections/note/x")
            .unwrap(),
    ];
    for s in screens {
        let mut h = harness_with(Boxed(s), &fake, g.clone());
        h.run_steps(4);
        assert!(has_label(&h, "Identity locked"));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(fake.requests().is_empty());
}
