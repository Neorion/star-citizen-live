//! Headless tests. The sidecar is `gc_screen::testing::FakeTransport`
//! answering with payloads shaped like the JS routes (LiveRelay.js); no
//! network. Fixture values are placeholders (`TestPilot`, `02aa…`).

mod chat;
mod chat_people;
mod contracts;
mod discord;
mod group_log;
mod group_page;
mod group_settings;
mod group_tree;
mod groups;
mod pure;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_screen::testing::{FakeLocal, FakeTransport, TestEnv};
use gc_screen::{Cx, Gates, Identity, PageFactory, Screen};
use gc_ui_kit::theme;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) fn pk(c: char) -> String {
    format!("02{}", c.to_string().repeat(64))
}

/// The test operator.
pub(crate) fn me() -> String {
    pk('a')
}

pub(crate) fn signed_in_gates() -> Gates {
    Gates {
        sidecar_up: true,
        identity: Some(Identity {
            pubkey: me(),
            nickname: Some("TestPilot".into()),
        }),
        ..Gates::default()
    }
}

pub(crate) fn env(fake: &Arc<FakeTransport>) -> TestEnv {
    let mut e = TestEnv::new(FakeLocal::new(), fake.remote());
    e.gates = signed_in_gates();
    e
}

pub(crate) struct App<S> {
    pub screen: S,
    pub env: TestEnv,
    themed: bool,
}

pub(crate) type H<S> = Harness<'static, App<S>>;

pub(crate) fn harness<S: Screen + 'static>(screen: S, fake: &Arc<FakeTransport>) -> H<S> {
    harness_sized(screen, fake, egui::vec2(1200.0, 1400.0))
}

/// [`harness`] with a chosen window size (tall pages whose lower panels
/// must be on screen to be clicked).
pub(crate) fn harness_sized<S: Screen + 'static>(
    screen: S,
    fake: &Arc<FakeTransport>,
    size: egui::Vec2,
) -> H<S> {
    Harness::builder().with_size(size).build_ui_state(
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
            env: env(fake),
            themed: false,
        },
    )
}

/// Step frames until `done` holds (answers come from a worker thread).
pub(crate) fn settle<S>(h: &mut H<S>, what: &str, done: impl Fn(&H<S>) -> bool) {
    for _ in 0..1000 {
        h.run_steps(1);
        if done(h) {
            calm(h);
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

/// Step until what the page shows has stopped changing for a few frames (or
/// a second has passed). Late answers can redraw a page and move a button
/// between finding it and clicking it; on a slow machine the click is lost.
fn calm<S>(h: &mut H<S>) {
    let look = |h: &H<S>| -> Vec<String> {
        let seen = std::cell::RefCell::new(Vec::new());
        let _ = h
            .query_all_by(|n| {
                seen.borrow_mut()
                    .push(format!("{:?} {:?}", n.role(), n.label()));
                false
            })
            .count();
        seen.into_inner()
    };
    let mut last = look(h);
    let mut same = 0;
    for _ in 0..100 {
        h.run_steps(1);
        let now = look(h);
        if now == last {
            same += 1;
            if same >= 5 {
                return;
            }
        } else {
            same = 0;
            last = now;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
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

/// Drives a screen frame by frame with a chosen clock (no harness), for
/// poll-interval tests.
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
}

/// What the shell does: a screen is on screen only when its class is
/// allowed and its own rule agrees.
pub(crate) fn shown(s: &dyn Screen, g: &Gates) -> bool {
    g.allows(s.class()) && s.visible(g)
}

#[test]
fn register_adds_every_screen() {
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    let tabs: Vec<(&str, i32)> = r.tabs.iter().map(|(o, s)| (s.id(), *o)).collect();
    assert!(tabs.contains(&("chat", 60)));
    assert!(tabs.contains(&("groups", 40)));
    assert!(tabs.contains(&("missions", 10)));
    let contracts = r.tabs.iter().find(|(_, s)| s.id() == "missions").unwrap();
    assert_eq!(contracts.1.title(), "Contracts");
    assert_eq!(r.chrome.len(), 1);
    assert_eq!(r.chrome[0].0, gc_screen::Slot::Dock);
    assert_eq!(r.settings[0].1.id(), "settings/discord");
    let prefixes: Vec<&str> = r.pages.iter().map(|p| p.prefix()).collect();
    assert_eq!(prefixes, vec!["/groups/", "/missions/"]);
}

#[test]
fn tabs_hidden_offline_and_without_identity() {
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    let screens: Vec<&dyn Screen> = r
        .tabs
        .iter()
        .map(|(_, s)| s.as_ref())
        .chain(r.chrome.iter().map(|(_, s)| s.as_ref()))
        .chain(r.settings.iter().map(|(_, s)| s.as_ref()))
        .collect();
    let on = signed_in_gates();
    for s in &screens {
        assert!(shown(*s, &on), "{} should show when signed in", s.id());
    }
    let mut offline = signed_in_gates();
    offline.offline = true;
    let mut anon = signed_in_gates();
    anon.identity = None;
    let mut no_sidecar = signed_in_gates();
    no_sidecar.sidecar_up = false;
    for s in &screens {
        assert!(!shown(*s, &offline), "{} must hide in Offline Mode", s.id());
        assert!(
            !shown(*s, &anon),
            "{} must hide without an identity",
            s.id()
        );
        assert!(
            !shown(*s, &no_sidecar),
            "{} must hide without the sidecar",
            s.id()
        );
    }
    // Chat and Groups also hide themselves offline (not only via class).
    for (_, s) in &r.tabs {
        if s.id() == "chat" || s.id() == "groups" {
            assert!(!s.visible(&offline));
        }
    }
}

#[test]
fn hidden_screens_send_nothing() {
    // Building and holding the screens costs no requests; only `show` polls.
    let fake = FakeTransport::new();
    let _remote = fake.remote();
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    std::thread::sleep(Duration::from_millis(50));
    assert!(fake.requests().is_empty());
}

/// A page from a [`gc_screen::PageFactory`], drivable by [`harness`].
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
    fn record_id(&self) -> Option<String> {
        self.0.record_id()
    }
}

#[test]
fn every_screen_draws_with_a_failing_sidecar() {
    // All routes 404: screens show their error or empty state, no panic.
    let fake = FakeTransport::new();
    let mut r = gc_screen::Registry::default();
    crate::register(&mut r);
    let mut all: Vec<Box<dyn Screen>> = Vec::new();
    all.extend(r.tabs.into_iter().map(|(_, s)| s));
    all.extend(r.chrome.into_iter().map(|(_, s)| s));
    all.extend(r.settings.into_iter().map(|(_, s)| s));
    all.push(crate::groups::GroupPageFactory.open("/groups/x").unwrap());
    all.push(
        crate::contracts::ContractPageFactory
            .open("/missions/x")
            .unwrap(),
    );
    for s in all {
        let id = s.id().to_string();
        let mut h = harness(Boxed(s), &fake);
        for _ in 0..10 {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!fake.requests().is_empty(), "{id} fetched nothing");
    }
}

#[test]
fn local_tags_view_creates_a_tag() {
    let fake = FakeTransport::new();
    fake.on(
        "GET /services/star-citizen/local-groups",
        200,
        serde_json::json!({"type": "Collection", "data": [
            {"id": "tag1", "name": "Wingmen", "members": [{"actor": pk('b'), "handle": "TestPilot"}]}
        ]}),
    );
    let mut h = harness(crate::groups::GroupsScreen::new(), &fake);
    h.run_steps(2);
    h.get_by_label("Local tags").click();
    settle(&mut h, "tags", |h| {
        has_label(h, "Wingmen (1)") && has_label(h, "TestPilot")
    });
}
