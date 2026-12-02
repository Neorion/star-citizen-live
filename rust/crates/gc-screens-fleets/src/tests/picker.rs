//! ShipPicker as another crate would embed it.

use super::*;
use crate::ship_picker::{ShipEvent, ShipPicker, ShipPickerProps, ShipRef};
use egui::accesskit::Role;

struct Host {
    picker: ShipPicker,
    overridden: Option<ShipRef>,
    detected: Option<ShipRef>,
    events: Vec<ShipEvent>,
}

impl Host {
    fn new() -> Self {
        Host {
            picker: ShipPicker::new("test"),
            overridden: None,
            detected: None,
            events: Vec::new(),
        }
    }
}

impl Screen for Host {
    fn id(&self) -> &str {
        "picker-host"
    }
    fn title(&self) -> &str {
        "Picker"
    }
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let props = ShipPickerProps {
            overridden: self.overridden.as_ref(),
            detected: self.detected.as_ref(),
            ..ShipPickerProps::default()
        };
        if let Some(e) = self.picker.show(ui, cx.remote, cx.now, &props) {
            self.events.push(e);
        }
    }
}

fn ship(slug: &str, name: &str) -> ShipRef {
    ShipRef {
        slug: slug.into(),
        name: Some(name.into()),
        cleared: false,
    }
}

#[test]
fn focus_lists_the_catalog_and_a_pick_reports_it() {
    let fake = fleet_fake();
    let mut h = harness(Host::new(), &fake, gates());
    h.run_steps(2);
    assert!(fake.requests().is_empty(), "nothing before focus");
    assert!(has_label(&h, "No ship yet. Search to set one."));
    h.get_by_role(Role::TextInput).focus();
    settle(&mut h, "hits", |h| has_label(h, "Test Carrier"));
    assert_eq!(gets(&fake, P), vec![format!("{P}/ships?limit=24")]);
    h.get_by_label("Test Carrier").click();
    h.run_steps(2);
    let ev = &h.state().screen.events;
    assert_eq!(ev.len(), 1);
    match &ev[0] {
        ShipEvent::Picked(s) => {
            assert_eq!(s.slug, "test-carrier");
            assert_eq!(s.kind.as_deref(), Some("Capital"));
        }
        e => panic!("unexpected {e:?}"),
    }
    assert!(!h.state().screen.picker.is_open());
}

#[test]
fn typing_waits_then_searches() {
    let fake = fleet_fake();
    let mut h = harness(Host::new(), &fake, gates());
    h.run_steps(1);
    h.get_by_role(Role::TextInput).focus();
    h.run_steps(1);
    h.get_by_role(Role::TextInput).type_text("carrier");
    settle(&mut h, "query sent", |_| {
        gets(&fake, P).contains(&format!("{P}/ships?q=carrier&limit=24"))
    });
}

#[test]
fn override_clear_and_autodetect() {
    let fake = fleet_fake();
    let mut host = Host::new();
    host.overridden = Some(ship("test-scout", "Test Scout"));
    host.detected = Some(ship("test-hauler", "Test Hauler"));
    let mut h = harness(host, &fake, gates());
    h.run_steps(2);
    assert!(has_label(&h, "Test Scout · manual"));
    assert!(has_text(&h, "Override active: peers see Test Scout"));
    h.get_by_label("Clear").click();
    h.run_steps(2);
    h.get_by_label("Autodetect").click();
    h.run_steps(2);
    assert_eq!(
        h.state().screen.events,
        vec![ShipEvent::Cleared, ShipEvent::Autodetect]
    );

    // A cleared override says so and offers no second Clear.
    let mut host = Host::new();
    host.overridden = Some(ShipRef {
        slug: SHIP_NONE.into(),
        name: None,
        cleared: true,
    });
    let mut h = harness(host, &fake, gates());
    h.run_steps(2);
    assert!(has_label(&h, "No ship · cleared"));
    assert!(!has_label(&h, "Clear"));
    assert!(has_text(&h, "Ship cleared"));

    // Autodetect only: no Autodetect button.
    let mut host = Host::new();
    host.detected = Some(ship("test-hauler", "Test Hauler"));
    let mut h = harness(host, &fake, gates());
    h.run_steps(2);
    assert!(has_label(&h, "Autodetect · Test Hauler"));
    assert!(!has_label(&h, "Autodetect"));
}

const SHIP_NONE: &str = crate::SHIP_NONE_SLUG;
