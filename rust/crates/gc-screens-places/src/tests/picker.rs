//! LocationPicker as another crate would embed it.

use super::*;
use crate::picker::{is_cleared, LocationPicker, PickerEvent, PickerProps, Place, PLACE_NONE_SLUG};
use egui::accesskit::Role;

struct Host {
    picker: LocationPicker,
    overridden: Option<Place>,
    detected: Option<Place>,
    events: Vec<PickerEvent>,
}

impl Host {
    fn new() -> Self {
        Host {
            picker: LocationPicker::new("test"),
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
        let props = PickerProps {
            overridden: self.overridden.as_ref(),
            detected: self.detected.as_ref(),
            system: Some("Stanton"),
            ..PickerProps::default()
        };
        if let Some(e) = self.picker.show(ui, cx.remote, cx.now, &props) {
            self.events.push(e);
        }
    }
}

fn place(slug: &str, name: &str) -> Place {
    Place {
        slug: slug.into(),
        name: Some(name.into()),
        cleared: false,
    }
}

#[test]
fn focus_lists_the_catalog_and_a_pick_reports_it() {
    let fake = map_fake();
    let mut h = harness(Host::new(), &fake);
    h.run_steps(2);
    assert!(fake.requests().is_empty(), "nothing before focus");
    assert!(has_label(&h, "No location yet. Search to set one."));
    h.get_by_role(Role::TextInput).focus();
    settle(&mut h, "hits", |h| has_label(h, "Crusader"));
    assert_eq!(
        gets(&fake, P),
        vec![format!("{P}/locations?limit=24&system=Stanton")]
    );
    h.get_by_label("Crusader").click();
    h.run_steps(2);
    let ev = &h.state().screen.events;
    assert_eq!(ev.len(), 1);
    match &ev[0] {
        PickerEvent::Picked(l) => {
            assert_eq!(l.slug, "crusader");
            assert_eq!(l.kind.as_deref(), Some("Planet"));
        }
        e => panic!("unexpected {e:?}"),
    }
    assert!(!h.state().screen.picker.is_open());
}

#[test]
fn typing_searches_after_a_pause() {
    let fake = map_fake();
    let mut h = harness(Host::new(), &fake);
    h.run_steps(1);
    h.get_by_role(Role::TextInput).focus();
    h.run_steps(1);
    h.get_by_role(Role::TextInput).type_text("area");
    settle(&mut h, "query sent", |_| {
        gets(&fake, P).contains(&format!("{P}/locations?limit=24&q=area&system=Stanton"))
    });
}

#[test]
fn override_offers_clear_and_autodetect() {
    let fake = map_fake();
    let mut host = Host::new();
    host.overridden = Some(place("area18", "Area18"));
    host.detected = Some(place("crusader", "Crusader"));
    let mut h = harness(host, &fake);
    h.run_steps(2);
    assert!(has_label(&h, "Area18 · manual"));
    assert!(has_text(&h, "Override active: peers see Area18"));
    h.get_by_label("Autodetect").click();
    h.run_steps(2);
    h.get_by_label("Clear").click();
    h.run_steps(2);
    assert_eq!(
        h.state().screen.events,
        vec![PickerEvent::Autodetect, PickerEvent::Cleared]
    );
}

#[test]
fn cleared_override_shows_none_and_no_clear() {
    let fake = map_fake();
    let mut host = Host::new();
    host.overridden = Some(Place {
        slug: PLACE_NONE_SLUG.into(),
        name: None,
        cleared: true,
    });
    assert!(is_cleared(host.overridden.as_ref()));
    let mut h = harness(host, &fake);
    h.run_steps(2);
    assert!(has_label(&h, "None · cleared"));
    assert!(!has_label(&h, "Clear"));
    assert!(has_label(&h, "Autodetect"));
    assert!(has_text(&h, "Location cleared"));
}

#[test]
fn picker_without_sidecar_says_so() {
    let mut h = harness_with(Host::new(), Remote::offline());
    h.run_steps(1);
    h.get_by_role(Role::TextInput).focus();
    for _ in 0..5 {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(has_label(
        &h,
        "Catalog unavailable (is the sidecar running?)"
    ));
    assert!(!has_label(&h, "Searching…"));
}
