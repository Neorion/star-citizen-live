//! Headless tests. The sidecar is `gc_screen::testing::FakeTransport`
//! answering with payloads shaped like the JS routes (LiveRelay.js
//! `/fleets*`, `/ships`, `/profiles/:id`, `/rsi/citizens/:h`); no network.
//! Every pilot handle, pubkey and name here is a placeholder
//! (`pilot-a`, `TestPilot`, `02aa…`), never a real player.

mod fleet;
mod notes;
mod picker;
mod profile;
mod pure;

use egui_kittest::kittest::{by, Queryable};
use egui_kittest::Harness;
use gc_screen::testing::{FakeLocal, FakeTransport, TestEnv};
use gc_screen::{Action, Cx, Gates, Identity, Remote, Screen};
use gc_ui_kit::theme;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub(crate) const P: &str = "/services/star-citizen";
/// A placeholder compressed pubkey (66 hex characters).
pub(crate) const PK: &str = "02aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub(crate) fn gates() -> Gates {
    Gates {
        sidecar_up: true,
        ..Gates::default()
    }
}

pub(crate) fn signed_in() -> Gates {
    Gates {
        sidecar_up: true,
        identity: Some(Identity {
            pubkey: PK.into(),
            nickname: Some("TestPilot".into()),
        }),
        ..Gates::default()
    }
}

pub(crate) struct App<S> {
    pub screen: S,
    pub env: TestEnv,
    themed: bool,
}

pub(crate) type H<S> = Harness<'static, App<S>>;

pub(crate) fn harness_full<S: Screen + 'static>(
    screen: S,
    remote: Remote,
    local: Arc<FakeLocal>,
    gates: Gates,
) -> H<S> {
    let mut env = TestEnv::new(local, remote);
    env.gates = gates;
    Harness::builder()
        .with_size(egui::vec2(1280.0, 1600.0))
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

pub(crate) fn harness<S: Screen + 'static>(
    screen: S,
    fake: &Arc<FakeTransport>,
    gates: Gates,
) -> H<S> {
    harness_full(screen, fake.remote(), FakeLocal::new(), gates)
}

/// Step frames until `done` holds (answers come from a worker thread).
pub(crate) fn settle<S>(h: &mut H<S>, what: &str, done: impl Fn(&H<S>) -> bool) {
    for _ in 0..400 {
        h.run_steps(1);
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

/// A few frames with short pauses, for "nothing else happens" checks.
pub(crate) fn idle<S>(h: &mut H<S>) {
    for _ in 0..10 {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn has_label<S>(h: &H<S>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

pub(crate) fn has_text<S>(h: &H<S>, part: &str) -> bool {
    h.query_all_by_label_contains(part).next().is_some()
}

/// The text input whose hint text is `placeholder`.
pub(crate) fn input<'a, S>(h: &'a H<S>, placeholder: &'static str) -> egui_kittest::Node<'a> {
    h.get(by().predicate(move |n| n.placeholder() == Some(placeholder)))
}

/// Requests so far with this method whose path starts with `prefix`.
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

pub(crate) fn gets(fake: &FakeTransport, prefix: &str) -> Vec<String> {
    sent(fake, "GET", prefix)
        .into_iter()
        .map(|(p, _)| p)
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

// ---- fixtures (shapes from starjumpFleet.summarizeFleet and shipCatalog) ----

pub(crate) fn line(slug: &str, name: &str, owner: Option<&str>, count: i64, kind: &str) -> Value {
    json!({"slug": slug, "name": name, "variant": null, "owner": owner,
           "manufacturer": "Test Works", "type": kind, "size": "Large", "count": count})
}

pub(crate) fn fleet(id: &str, name: &str, ships: Vec<Value>, extra: Value) -> Value {
    let total: i64 = ships.iter().map(|s| s["count"].as_i64().unwrap_or(1)).sum();
    let mut f = json!({
        "id": id, "type": "GoonCitizenFleet", "name": name, "ownerPubkey": PK,
        "source": "custom", "sourceFile": null, "visibility": "private", "groupIds": [],
        "shipCount": total, "uniqueShips": ships.len(), "ownerCount": 0,
        "owners": [], "remote": false, "hasExport": false, "ships": ships
    });
    if let (Some(o), Some(e)) = (f.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            o.insert(k.clone(), v.clone());
        }
    }
    f
}

pub(crate) fn wing() -> Value {
    fleet(
        "f1",
        "Wing One",
        vec![
            line("test-hauler", "Test Hauler", Some("pilot-a"), 2, "Cargo"),
            line(
                "test-fighter",
                "Test Fighter",
                Some("pilot-b"),
                1,
                "Fighter",
            ),
        ],
        json!({"ownerCount": 2}),
    )
}

pub(crate) fn catalog() -> Value {
    json!({"type": "ShipCatalog", "data": [
        {"slug": "test-scout", "name": "Test Scout", "manufacturer": "Test Works", "type": "Exploration", "size": "Small"},
        {"slug": "test-carrier", "name": "Test Carrier", "manufacturer": "Test Works", "type": "Capital", "size": "Capital"}
    ], "meta": {"type": "GoonCitizenShipCatalog", "count": 295}})
}

/// A sidecar with one fleet, no samples, the catalog, one group and
/// presence.
pub(crate) fn fleet_fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/fleets"),
        200,
        json!({"type": "Collection", "data": [wing()]}),
    );
    f.on(
        &format!("GET {P}/fleets/samples"),
        200,
        json!({"type": "Collection", "data": []}),
    );
    f.on(
        &format!("GET {P}/fleets/f1"),
        200,
        json!({"type": "Fleet", "data": wing()}),
    );
    f.on(&format!("GET {P}/ships"), 200, catalog());
    f.on(
        &format!("GET {P}/groups"),
        200,
        json!({"type": "Collection", "data": [{"id": "g1", "name": "Test Group"}]}),
    );
    f.on(
        &format!("GET {P}/presence"),
        200,
        json!({"type": "PresenceStatus", "data": {
            "online": true,
            "presence": {"ship": {"slug": "test-scout", "name": "Test Scout", "type": "Exploration", "source": "log"}},
            "settings": {"sharePresence": true, "presenceVisibility": "groups"}
        }}),
    );
    f.on(
        &format!("GET {P}/presence/roster"),
        200,
        json!({"type": "PresenceRoster", "data": {
            "03bb": {"online": true, "nickname": "OtherPilot", "ship": {"name": "Test Hauler"}}
        }}),
    );
    f
}
