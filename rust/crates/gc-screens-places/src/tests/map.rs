//! Map tab: loading, navigation through the three scales, search,
//! reports, offline and idle behaviour.

use super::*;
use crate::map_page::MapScreen;
use crate::universe::Scale;
use crate::MapAssets;
use egui::accesskit::Role;
use gc_screen::testing::FakeTransport;

fn screen() -> MapScreen {
    MapScreen::new(MapAssets::none())
}

fn loaded(fake: &Arc<FakeTransport>) -> H<MapScreen> {
    let mut h = harness(screen(), fake);
    settle(&mut h, "galaxy, catalog and reports", |h| {
        has_label(h, "Stanton") && has_label(h, "Crusader") && has_label(h, "Lorville")
    });
    h
}

#[test]
fn map_tab_loads_galaxy_catalog_and_reports() {
    let fake = map_fake();
    let h = loaded(&fake);
    let paths = gets(&fake, P);
    assert!(paths.contains(&format!("{P}/locations?limit=48")));
    assert!(paths.contains(&format!("{P}/locations/reports?limit=24")));
    assert!(paths.contains(&format!("{P}/locations/map?view=galaxy")));
    assert!(has_label(&h, "Pyro"));
    assert!(has_label(&h, "Area18") && has_label(&h, "CRU-L1"));
    // The manifest is asked for once from the sidecar when there is no
    // local assets folder (404 here: the JS defaults apply).
    assert_eq!(gets(&fake, "/assets/map/manifest.json").len(), 1);
}

#[test]
fn galaxy_to_system_to_body_then_poi_opens_its_page() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_label("Stanton").click();
    settle(&mut h, "system map", |h| has_label(h, "ArcCorp"));
    assert_eq!(h.state().screen.focus().scale, Scale::System);
    assert!(gets(&fake, P).contains(&format!("{P}/locations/map?system=STANTON&hotspots=1")));
    assert!(has_label(&h, "Stanton Star") && has_label(&h, "Security Post Kareah"));

    h.get_by_label("ArcCorp").click();
    settle(&mut h, "body map", |h| has_label(h, "Test Outpost"));
    let f = h.state().screen.focus().clone();
    assert_eq!(f.scale, Scale::Body);
    assert_eq!(f.body.as_deref(), Some("ARCCORP"));
    assert_eq!(f.body_name.as_deref(), Some("ArcCorp"));
    assert!(gets(&fake, P).contains(&format!(
        "{P}/locations/map?view=body&system=STANTON&body=ARCCORP"
    )));
    assert!(has_text(&h, "2 POIs"));

    h.get_by_label("Test Outpost").click();
    h.run_steps(2);
    assert_eq!(
        navigations(&h),
        vec!["/locations/starmap%3Aabc".to_string()]
    );

    h.get_by_label("Zoom out").click();
    h.run_steps(2);
    assert_eq!(h.state().screen.focus().scale, Scale::System);
    h.get_by_label("Zoom out").click();
    h.run_steps(2);
    assert_eq!(h.state().screen.focus().scale, Scale::Galaxy);
}

#[test]
fn globe_shows_moons_that_zoom_to_their_surface() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_label("Stanton").click();
    settle(&mut h, "system map", |h| has_label(h, "ArcCorp"));
    h.get_by_label("ArcCorp").click();
    settle(&mut h, "body map", |h| has_label(h, "Globe"));
    assert!(!has_label(&h, "Wala"), "moons show on the globe only");
    h.get_by_label("Globe").click();
    settle(&mut h, "moon", |h| has_label(h, "Wala"));
    h.get_by_label("Wala").click();
    settle(&mut h, "moon focus", |h| {
        h.state().screen.focus().body.as_deref() == Some("WALA")
    });
    // Not in the fake: the 404 shows as an error line, not a spinner.
    settle(&mut h, "error line", |h| has_label(h, "Not found"));
}

#[test]
fn system_hotspot_click_opens_the_location_page() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_label("Stanton").click();
    settle(&mut h, "system map", |h| {
        has_label(h, "Security Post Kareah")
    });
    h.get_by_label("Security Post Kareah").click();
    h.run_steps(2);
    assert_eq!(navigations(&h), vec!["/locations/kareah".to_string()]);
    // Turning hotspots off asks for the layout without them.
    let cb = h.get_by_label("Hotspots");
    cb.click();
    settle(&mut h, "no-hotspot layout", |_| {
        gets(&fake, P).contains(&format!("{P}/locations/map?system=STANTON&hotspots=0"))
    });
}

#[test]
fn search_waits_for_typing_then_opens_a_place() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_role(Role::TextInput).focus();
    h.run_steps(1);
    h.get_by_role(Role::TextInput).type_text("cru");
    settle(&mut h, "search answer", |h| {
        has_label(h, "CRU-L1") && !has_label(h, "Crusader")
    });
    let searches: Vec<String> = gets(&fake, &format!("{P}/locations?"))
        .into_iter()
        .filter(|p| p.contains("q="))
        .collect();
    // Debounced: one request for the whole word.
    assert_eq!(searches, vec![format!("{P}/locations?limit=48&q=cru")]);
    h.get_by_label("CRU-L1").click();
    h.run_steps(2);
    assert_eq!(navigations(&h), vec!["/locations/cru-l1".to_string()]);
}

#[test]
fn search_with_no_matches_says_so() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_role(Role::TextInput).focus();
    h.run_steps(1);
    h.get_by_role(Role::TextInput).type_text("zzz");
    settle(&mut h, "empty answer", |h| {
        has_label(h, "No catalog matches.")
    });
}

#[test]
fn search_hits_on_bodies_zoom_the_map() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_label("Crusader").click();
    h.run_steps(2);
    let f = h.state().screen.focus().clone();
    assert_eq!(f.scale, Scale::Body);
    assert_eq!(f.system, "STANTON");
    assert_eq!(f.body.as_deref(), Some("Crusader"));
    // Something on a body zooms to its parent.
    h.get_by_label("Area18").click();
    h.run_steps(2);
    assert_eq!(h.state().screen.focus().body.as_deref(), Some("ArcCorp"));
    settle(&mut h, "parent body map", |h| has_label(h, "Test Outpost"));
    assert!(navigations(&h).is_empty());
}

#[test]
fn report_rows_open_their_page() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_label("Lorville").click();
    h.run_steps(2);
    assert_eq!(navigations(&h), vec!["/locations/lorville".to_string()]);
}

#[test]
fn reports_without_a_session_show_the_empty_hint() {
    let fake = map_fake();
    fake.on(
        &format!("GET {P}/locations/reports"),
        401,
        json!({"error": "Unauthorized"}),
    );
    let mut h = harness(screen(), &fake);
    settle(&mut h, "hint", |h| has_text(h, "No location reports yet"));
}

#[test]
fn no_sidecar_renders_an_empty_state_and_sends_nothing() {
    let mut h = harness_with(screen(), Remote::offline());
    h.run_steps(5);
    assert!(has_label(&h, "Map needs the sidecar"));
    assert!(!has_text(&h, "Loading"));
    assert!(!has_text(&h, "Searching"));
    assert!(!has_label(&h, "Retry"), "nothing to retry with no sidecar");
}

#[test]
fn sidecar_down_shows_retry_that_fetches_again() {
    let fake = FakeTransport::new();
    for r in ["/locations", "/locations/reports", "/locations/map"] {
        fake.on(
            &format!("GET {P}{r}"),
            503,
            json!({"error": "sidecar not running"}),
        );
    }
    let mut h = harness(screen(), &fake);
    settle(&mut h, "empty state", |h| {
        has_label(h, "Map needs the sidecar")
    });
    assert!(!has_text(&h, "Loading"));
    let before = fake.requests().len();
    h.run_steps(10);
    assert_eq!(fake.requests().len(), before, "no retry loop");
    h.get_by_label("Retry").click();
    settle(&mut h, "retry", |_| fake.requests().len() > before);
}

#[test]
fn idle_map_sends_nothing_more() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    std::thread::sleep(Duration::from_millis(50));
    h.run_steps(2);
    let before = fake.requests().len();
    for _ in 0..20 {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(fake.requests().len(), before);
}

#[test]
fn dragging_the_terrain_map_turns_it() {
    let fake = map_fake();
    let mut h = loaded(&fake);
    h.get_by_label("Stanton").click();
    settle(&mut h, "system map", |h| has_label(h, "ArcCorp"));
    h.get_by_label("ArcCorp").click();
    settle(&mut h, "body map", |h| has_label(h, "Test Outpost"));
    h.run_steps(2);
    let before = h.get_by_label("Test Outpost").rect();
    let start = egui::pos2(before.center().x + 40.0, before.center().y + 40.0);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    for i in 1..=6 {
        h.event(egui::Event::PointerMoved(
            start + egui::vec2(10.0 * i as f32, 0.0),
        ));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton {
        pos: start + egui::vec2(60.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    let after = h.get_by_label("Test Outpost").rect();
    assert!(
        (after.center().x - before.center().x).abs() > 5.0,
        "{before:?} {after:?}"
    );
    assert!(navigations(&h).is_empty(), "a drag is not a click");
}
