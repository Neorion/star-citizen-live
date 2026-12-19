//! Headless tests. The sidecar is `gc_screen::testing::FakeTransport`
//! answering with payloads shaped like the JS routes (LiveRelay.js
//! `/locations*`, `functions/starmapLayout.js`); no network. Fixture names
//! are catalog place names; player rows use placeholders (`TestPilot`).

mod assets;
mod map;
mod page;
mod picker;
mod pure;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_screen::testing::{FakeLocal, FakeTransport, TestEnv};
use gc_screen::{Action, Cx, Gates, Remote, Screen};
use gc_ui_kit::theme;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const P: &str = "/services/star-citizen";

pub(crate) fn gates() -> Gates {
    Gates {
        sidecar_up: true,
        ..Gates::default()
    }
}

pub(crate) struct App<S> {
    pub screen: S,
    pub env: TestEnv,
    themed: bool,
}

pub(crate) type H<S> = Harness<'static, App<S>>;

pub(crate) fn harness_with<S: Screen + 'static>(screen: S, remote: Remote) -> H<S> {
    let mut env = TestEnv::new(FakeLocal::new(), remote);
    env.gates = gates();
    Harness::builder()
        .with_size(egui::vec2(1280.0, 1400.0))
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
                env,
                themed: false,
            },
        )
}

pub(crate) fn harness<S: Screen + 'static>(screen: S, fake: &Arc<FakeTransport>) -> H<S> {
    harness_with(screen, fake.remote())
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
    h.query_all_by_label(label).next().is_some()
}

pub(crate) fn has_text<S>(h: &H<S>, part: &str) -> bool {
    h.query_all_by_label_contains(part).next().is_some()
}

/// GET paths seen so far that start with `prefix`.
pub(crate) fn gets(fake: &FakeTransport, prefix: &str) -> Vec<String> {
    fake.requests()
        .into_iter()
        .filter(|(m, p, _)| m == "GET" && p.starts_with(prefix))
        .map(|(_, p, _)| p)
        .collect()
}

pub(crate) fn navigations<S>(h: &H<S>) -> Vec<String> {
    h.state()
        .env
        .actions
        .iter()
        .filter_map(|a| match a {
            Action::Navigate(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

/// A page from a factory, drivable by [`harness`].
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
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        self.0.show(ui, cx)
    }
}

// ---- fixtures (shapes from LiveRelay.js and starmapLayout.js) ----

pub(crate) fn catalog() -> Value {
    json!({"type": "LocationCatalog", "data": [
        {"slug": "area18", "name": "Area18", "system": "Stanton", "type": "LandingZone", "parent": "ArcCorp"},
        {"slug": "crusader", "name": "Crusader", "system": "Stanton", "type": "Planet"},
        {"slug": "cru-l1", "name": "CRU-L1", "system": "Stanton", "type": "NavPoint"}
    ], "meta": {"count": 3}})
}

pub(crate) fn galaxy() -> Value {
    json!({"type": "GalaxyMap", "data": {
        "systems": [
            {"code": "STANTON", "name": "Stanton", "kind": "system", "nx": 0.3, "ny": 0.5},
            {"code": "PYRO", "name": "Pyro", "kind": "system", "nx": 0.7, "ny": 0.4}
        ],
        "edges": [{"from": "STANTON", "to": "PYRO", "label": "Stanton - Pyro",
                   "x1": 0.3, "y1": 0.5, "x2": 0.7, "y2": 0.4}]
    }})
}

pub(crate) fn system_layout() -> Value {
    json!({"type": "StarMap", "data": {
        "system": {"code": "STANTON", "name": "Stanton"},
        "bodies": [
            {"code": "STANTON", "name": "Stanton Star", "type": "STAR", "kind": "body", "nx": 0.5, "ny": 0.5, "r": 8,
             "surfaceStyle": "star", "surfaceTile": "tiles/bodies/stanton-star.png"},
            {"code": "ARCCORP", "name": "ArcCorp", "type": "PLANET", "kind": "body", "nx": 0.2, "ny": 0.3, "r": 5,
             "surfaceStyle": "industrial", "surfaceTile": "tiles/bodies/arccorp.png"}
        ],
        "locations": [
            {"slug": "area18", "name": "Area18", "type": "LandingZone", "kind": "location",
             "nx": 0.8, "ny": 0.8, "r": 3, "aliases": []}
        ],
        "hotspots": [
            {"slug": "kareah", "name": "Security Post Kareah", "type": "Manmade", "kind": "hotspot",
             "hotspot": true, "nx": 0.8, "ny": 0.2, "r": 4}
        ],
        "destinations": [],
        "members": [],
        "systems": [{"code": "STANTON", "name": "Stanton"}, {"code": "PYRO", "name": "Pyro"}]
    }})
}

pub(crate) fn body_layout() -> Value {
    json!({"type": "BodyMap", "data": {
        "system": {"code": "STANTON", "name": "Stanton"},
        "body": {"code": "ARCCORP", "name": "ArcCorp", "type": "PLANET", "radiusMeters": 800000},
        "surfaceStyle": "industrial",
        "surfaceTile": "tiles/bodies/arccorp.png",
        "terrainSlug": "arccorp",
        "projection": "equirectangular",
        "pois": [
            {"slug": "area18", "name": "Area18", "type": "LandingZone", "kind": "poi",
             "latitude": 10.0, "longitude": 20.0, "quantum": true},
            {"slug": "starmap:abc", "name": "Test Outpost", "type": "Outpost", "kind": "poi",
             "latitude": -30.0, "longitude": -100.0}
        ],
        "satellites": [
            {"code": "WALA", "name": "Wala", "type": "SATELLITE", "kind": "satellite", "nx": 0.9, "ny": 0.1}
        ]
    }})
}

pub(crate) fn record() -> Value {
    json!({"type": "LocationRecord", "data": {
        "type": "LocationRecord",
        "location": {"slug": "area18", "name": "Area18", "system": "Stanton", "parent": "ArcCorp",
                     "type": "LandingZone", "quantum": true},
        "href": "/locations/area18",
        "mapSystem": "Stanton",
        "reports": {"slug": "area18", "name": "Area18", "sightingCount": 3, "visitCount": 2,
                    "playerCount": 1, "recent": [
            {"nickname": "TestPilot", "role": "location", "kind": "visit",
             "at": "2026-01-02T03:04:05.000Z", "ship": {"name": "Test Ship"}}
        ]},
        "online": [
            {"pubkey": "02aa", "nickname": "OtherPilot", "here": true, "href": "/profiles/02aa"}
        ]
    }})
}

/// A fake sidecar with every map route.
pub(crate) fn map_fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(&format!("GET {P}/locations"), 200, catalog());
    f.on(
        &format!("GET {P}/locations?limit=48&q=cru"),
        200,
        json!({"type": "LocationCatalog", "data": [
            {"slug": "cru-l1", "name": "CRU-L1", "system": "Stanton", "type": "NavPoint"}
        ]}),
    );
    f.on(
        &format!("GET {P}/locations?limit=48&q=zzz"),
        200,
        json!({"type": "LocationCatalog", "data": []}),
    );
    f.on(
        &format!("GET {P}/locations/reports"),
        200,
        json!({"type": "LocationReports", "data": [
            {"slug": "lorville", "name": "Lorville", "playerCount": 2}
        ]}),
    );
    f.on(&format!("GET {P}/locations/map?view=galaxy"), 200, galaxy());
    for sys in ["STANTON", "Stanton"] {
        f.on(
            &format!("GET {P}/locations/map?system={sys}&hotspots=1"),
            200,
            system_layout(),
        );
    }
    for body in ["ARCCORP", "ArcCorp"] {
        f.on(
            &format!("GET {P}/locations/map?view=body&system=STANTON&body={body}"),
            200,
            body_layout(),
        );
    }
    f.on(&format!("GET {P}/locations/area18"), 200, record());
    f
}

#[test]
fn register_adds_map_tab_and_pages() {
    let mut r = gc_screen::Registry::default();
    crate::register_with(&mut r, crate::MapAssets::none());
    let tabs: Vec<(&str, i32)> = r.tabs.iter().map(|(o, s)| (s.id(), *o)).collect();
    assert_eq!(tabs, vec![("map", 20)]);
    assert_eq!(r.tabs[0].1.title(), "Map");
    assert_eq!(r.tabs[0].1.class(), gc_screen::ScreenClass::Sidecar);
    let prefixes: Vec<&str> = r.pages.iter().map(|p| p.prefix()).collect();
    assert_eq!(prefixes, vec!["/locations/", "/location/"]);
    // Shown in Offline Mode (Map stays), hidden by the shell without the
    // sidecar.
    let s = r.tabs[0].1.as_ref();
    let mut g = gates();
    g.offline = true;
    assert!(g.allows(s.class()) && s.visible(&g));
    g.sidecar_up = false;
    assert!(!g.allows(s.class()));
}

#[test]
fn install_adds_one_observer_and_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut obs = gc_core::Observers::default();
    let mut r = gc_screen::Registry::default();
    crate::install(dir.path(), &mut obs, &mut r);
    assert_eq!(r.tabs.len(), 1);
    assert_eq!(r.pages.len(), 2);
    // "Where you are" (U1, in memory only).
    assert_eq!(obs.len(), 1);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn hidden_screens_send_nothing() {
    let fake = map_fake();
    let _remote = fake.remote();
    let mut r = gc_screen::Registry::default();
    crate::register_with(&mut r, crate::MapAssets::none());
    for f in &r.pages {
        let _ = f.open(&format!("{}area18", f.prefix()));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(fake.requests().is_empty());
}

#[test]
fn where_you_are_is_labelled_inferred() {
    let empty = crate::map_page::here_text(&Default::default());
    assert!(empty.contains("nothing in this game session"));
    let mut h = crate::here::Here::default();
    h.line(&gc_parse::parse_line_current("<2026-12-19T05:00:00.000Z> [Notice] <RequestLocationInventory> Player[TestPilot] requested inventory for Location[RR_P2_L4] [Team_CoreGameplayFeatures][Inventory]").unwrap());
    let t = crate::map_page::here_text(&h);
    assert!(t.contains("inferred"), "{t}");
    assert!(t.contains("last place Checkmate at 05:00 UTC"), "{t}");
    assert!(!t.contains("TestPilot"));
}
