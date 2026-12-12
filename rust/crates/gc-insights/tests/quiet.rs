//! Headless screen tests (egui_kittest) for the Quiet servers tab: the
//! city and time-zone pickers drive the whole page and are remembered.

use egui::vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_insights::quiet::cities;
use gc_insights::ui::quiet::{PREF_CITY, PREF_ZONE};
use gc_insights::QuietServersScreen;
use gc_screen::testing::{FakeLocal, TestEnv};
use gc_screen::{Prefs, Remote, Screen};
use serde_json::json;

struct St {
    screen: QuietServersScreen,
    env: TestEnv,
    themed: bool,
}

fn harness(prefs: Prefs) -> Harness<'static, St> {
    let mut env = TestEnv::new(FakeLocal::new(), Remote::offline());
    env.prefs = prefs;
    let mut h = Harness::builder()
        .with_size(vec2(1200.0, 1600.0))
        .build_ui_state(
            |ui, s: &mut St| {
                if !s.themed {
                    gc_ui_kit::theme::apply(ui.ctx());
                    s.themed = true;
                    return;
                }
                let mut cx = s.env.cx();
                s.screen.show(ui, &mut cx);
            },
            St {
                screen: QuietServersScreen::new(),
                env,
                themed: false,
            },
        );
    h.run();
    h
}

fn has_text(h: &Harness<'static, St>, needle: &str) -> bool {
    h.query_all_by_label_contains(needle).next().is_some()
}

#[test]
fn a_saved_city_sets_the_zone_and_shows_ping_guesses() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_CITY, json!("anchorage"));
    let h = harness(prefs);
    assert_eq!(h.state().screen.zone_name(), "America/Anchorage");
    assert!(has_text(&h, "Showing America/Anchorage time."));
    assert!(has_text(&h, "Frankfurt / Ireland"));
    assert!(has_text(&h, "Best quiet windows"));
    // A city gives a ping guess in milliseconds.
    assert!(has_text(&h, " ms"));
}

#[test]
fn a_saved_zone_alone_asks_for_a_city_for_ping() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_ZONE, json!("Europe/Berlin"));
    let h = harness(prefs);
    assert_eq!(h.state().screen.zone_name(), "Europe/Berlin");
    assert!(h.state().screen.city().is_none());
    assert!(has_text(&h, "Choose a city for a ping guess."));
    assert!(has_text(&h, "same time"));
}

#[test]
fn a_bad_saved_zone_falls_back_to_this_computer() {
    let mut prefs = Prefs::default();
    prefs.set(PREF_ZONE, json!("Not/AZone"));
    let h = harness(prefs);
    assert!(gc_insights::quiet::zone_exists(
        h.state().screen.zone_name()
    ));
}

#[test]
fn picking_a_city_from_the_list_updates_the_page_and_saves_it() {
    let mut h = harness(Prefs::default());
    h.get_by_label("City").click();
    h.run();
    h.get_by_label("Anchorage, United States").click();
    h.run();
    let s = h.state();
    assert_eq!(s.screen.zone_name(), "America/Anchorage");
    assert_eq!(s.env.prefs.str(PREF_CITY), Some("anchorage"));
    assert_eq!(s.env.prefs.str(PREF_ZONE), Some("America/Anchorage"));
    assert!(has_text(&h, "Showing America/Anchorage time."));
}

#[test]
fn choosing_a_zone_clears_the_city_and_the_page_follows() {
    let mut h = harness(Prefs::default());
    {
        let s = h.state_mut();
        let mut cx = s.env.cx();
        s.screen
            .choose_city(cities::by_id("seattle").unwrap(), &mut cx);
    }
    h.run();
    assert!(has_text(&h, "Showing America/Los_Angeles time."));
    {
        let s = h.state_mut();
        let mut cx = s.env.cx();
        s.screen.choose_zone("Asia/Kolkata", &mut cx);
        // Unknown names are ignored.
        s.screen.choose_zone("Nowhere/Land", &mut cx);
    }
    h.run();
    let s = h.state();
    assert_eq!(s.screen.zone_name(), "Asia/Kolkata");
    assert!(s.screen.city().is_none());
    assert_eq!(s.env.prefs.str(PREF_CITY), None);
    assert_eq!(s.env.prefs.str(PREF_ZONE), Some("Asia/Kolkata"));
    assert!(has_text(&h, "Showing Asia/Kolkata time."));
    // India is a half hour off Europe (4h 30m in winter, 3h 30m in summer).
    assert!(has_text(&h, "h 30m"));
}

#[test]
fn day_chips_switch_the_day() {
    let mut h = harness(Prefs::default());
    h.get_by_label_contains("Tomorrow").click();
    h.run();
    assert!(has_text(&h, "Hour by hour"));
}
