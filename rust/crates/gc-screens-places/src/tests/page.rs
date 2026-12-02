//! Location page.

use super::*;
use crate::location_page::LocationPageFactory;
use crate::MapAssets;
use gc_screen::PageFactory;

fn factory(prefix: &'static str) -> LocationPageFactory {
    LocationPageFactory {
        prefix,
        assets: MapAssets::none(),
    }
}

#[test]
fn factory_routes() {
    let f = factory("/locations/");
    assert!(f.open("/locations/area18").is_some());
    assert_eq!(f.open("/locations/area18").unwrap().title(), "area18");
    assert_eq!(
        f.open("/locations/cru%2Dl1%20x").unwrap().title(),
        "cru-l1 x"
    );
    assert!(f.open("/locations/").is_none());
    assert!(f.open("/locations/map").is_none());
    assert!(f.open("/locations/reports").is_none());
    assert!(f.open("/locations/a/b").is_none());
    assert!(f.open("/groups/x").is_none());
    let alias = factory("/location/");
    assert_eq!(alias.open("/location/area18").unwrap().title(), "area18");
}

#[test]
fn page_shows_details_players_and_map() {
    let fake = map_fake();
    let page = factory("/locations/").open("/locations/area18").unwrap();
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "record and map", |h| {
        has_label(h, "Area18") && has_label(h, "ArcCorp") && has_label(h, "TestPilot")
    });
    assert!(gets(&fake, P).contains(&format!("{P}/locations/area18")));
    // The map is the location's own system.
    assert!(gets(&fake, P).contains(&format!("{P}/locations/map?system=Stanton&hotspots=1")));
    assert!(has_text(&h, "Stanton · ArcCorp · LandingZone"));
    assert!(has_label(&h, "Quantum"));
    assert!(has_label(&h, "OtherPilot"));
    assert!(has_text(&h, "visited · Test Ship · 2026-01-02 03:04"));
    assert!(has_text(&h, "here now"));

    // Profile links and map clicks navigate; Back goes back.
    h.get_by_label("OtherPilot").click();
    h.run_steps(2);
    h.get_by_label("Security Post Kareah").click();
    h.run_steps(2);
    assert_eq!(
        navigations(&h),
        vec![
            "/profiles/02aa".to_string(),
            "/locations/kareah".to_string()
        ]
    );
    h.get_by_label("← Back to map").click();
    h.run_steps(2);
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Back)));
}

#[test]
fn missing_location_shows_the_error() {
    let fake = map_fake();
    fake.on(
        &format!("GET {P}/locations/nowhere"),
        404,
        json!({"error": "Location not found"}),
    );
    let page = factory("/locations/").open("/locations/nowhere").unwrap();
    let mut h = harness(Boxed(page), &fake);
    settle(&mut h, "error", |h| has_label(h, "Location not found"));
}

#[test]
fn page_without_sidecar_is_an_empty_state() {
    let page = factory("/locations/").open("/locations/area18").unwrap();
    let mut h = harness_with(Boxed(page), Remote::offline());
    h.run_steps(5);
    assert!(has_label(&h, "Location details need the sidecar"));
    assert!(!has_text(&h, "Loading"));
}
