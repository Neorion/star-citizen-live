//! Pure helpers against the JS behaviour.

use crate::map_page::{catalog_path, location_route};
use crate::model::*;
use crate::util::{dec, enc};
use serde_json::json;

#[test]
fn percent_and_longitude() {
    assert_eq!(to_pct(None), 50.0);
    assert_eq!(to_pct(Some(f64::NAN)), 50.0);
    assert_eq!(to_pct(Some(0.5)), 50.0);
    assert_eq!(to_pct(Some(0.0)), 4.0);
    assert_eq!(to_pct(Some(2.0)), 96.0);
    assert_eq!(wrap_lon(190.0), -170.0);
    assert_eq!(wrap_lon(-180.0), 180.0);
    assert_eq!(wrap_lon(180.0), 180.0);
    assert_eq!(wrap_lon(-540.0), 180.0);
    assert_eq!(wrap_lon(725.0), 5.0);
}

#[test]
fn projections() {
    assert_eq!(project_equirect(0.0, 0.0, 0.0), (0.5, 0.5));
    assert_eq!(project_equirect(90.0, -180.0 + 1e-9, 0.0).1, 0.0);
    let (x, _) = project_equirect(0.0, 90.0, 90.0);
    assert!((x - 0.5).abs() < 1e-9);
    let (x, y, far) = project_globe(0.0, 0.0, 0.0);
    assert!((x - 0.5).abs() < 1e-9 && (y - 0.5).abs() < 1e-9 && !far);
    let (_, y, far) = project_globe(90.0, 0.0, 0.0);
    assert!((y - 0.08).abs() < 1e-9 && !far);
    let (x, _, far) = project_globe(0.0, 180.0, 0.0);
    assert!(far);
    assert!((x - 0.5).abs() < 1e-9);
}

#[test]
fn system_codes_and_body_types() {
    assert_eq!(system_code_from_loc(Some("Stanton"), "PYRO"), "STANTON");
    assert_eq!(system_code_from_loc(Some("Pyro system"), "STANTON"), "PYRO");
    assert_eq!(system_code_from_loc(Some("nyx"), "STANTON"), "NYX");
    assert_eq!(system_code_from_loc(Some("Castra"), "PYRO"), "PYRO");
    assert_eq!(system_code_from_loc(None, "STANTON"), "STANTON");
    assert!(is_body_type(Some("Planet")) && is_body_type(Some("Moon")));
    assert!(!is_body_type(Some("LandingZone")) && !is_body_type(None));
    let p = |t: &str| Point {
        kind_type: Some(t.into()),
        ..Point::default()
    };
    assert!(is_zoomable_body(&p("SATELLITE")) && is_zoomable_body(&p("star")));
    assert!(!is_zoomable_body(&p("LandingZone")));
    assert!(is_orbital(&p("MOON")) && !is_orbital(&p("BODY")));
}

#[test]
fn point_matching_like_the_js() {
    assert_eq!(slugish("  CRU-L1 Station! "), "cru-l1-station");
    assert_eq!(
        token_keys("RS_Ext_cru-Leo1"),
        vec![
            "rs_ext_cru-leo1",
            "rs-ext-cru-leo1",
            "cru-l1",
            "cru_l1",
            "cru l1"
        ]
    );
    let lookup: Vec<Point> = serde_json::from_value(json!([
        {"slug": "area18", "name": "Area18"},
        {"slug": "cru-l1", "name": "CRU-L1 Ambitious Dream Station", "aliases": ["CRU L1"]}
    ]))
    .unwrap();
    assert_eq!(
        match_point(&lookup, "Area18").unwrap().slug.as_deref(),
        Some("area18")
    );
    assert_eq!(
        match_point(&lookup, "rs_ext_cru_leo1")
            .unwrap()
            .slug
            .as_deref(),
        Some("cru-l1")
    );
    assert!(match_point(&lookup, "nowhere").is_none());
    assert!(match_point(&lookup, " ").is_none());
}

#[test]
fn starfield_matches_the_js_generator() {
    // Values printed by functions/proceduralStarfield.js under Node 22.
    assert_eq!(hash_seed("galaxy"), 2_130_426_641);
    assert_eq!(hash_seed("STANTON"), 2_000_821_486);
    let mut r = Mulberry32::new(hash_seed("galaxy"));
    for want in [
        0.717_188_35f64,
        0.886_830_646_777_525_5,
        0.029_523_469_740_524_888,
    ] {
        assert!((r.next_f32() as f64 - want).abs() < 1e-6);
    }
    let a = starfield("STANTON", 180);
    assert_eq!(a.len(), 184);
    assert_eq!(a, starfield("STANTON", 180), "deterministic");
    assert_ne!(a, starfield("PYRO", 180));
}

#[test]
fn colours_follow_the_manifest_then_js_defaults() {
    let m = json!({"defaults": {"starfield": "tiles/starfield-01.png", "tint": "#0b0e14"},
                   "systems": {"PYRO": {"tint": "#3a1020", "nebula": "tiles/nebula-purple-01.png"}}});
    let c = colours_for_system("pyro", Some(&m));
    assert_eq!(c.tint, "#3a1020");
    assert_eq!(c.nebula, "#5a2040");
    assert_eq!(c.starfield.as_deref(), Some("tiles/starfield-01.png"));
    assert_eq!(c.nebula_path.as_deref(), Some("tiles/nebula-purple-01.png"));
    let d = colours_for_system("STANTON", None);
    assert_eq!(d.tint, "#0b0e14");
    assert_eq!(d.nebula, "#1a3050");
    assert!(d.starfield.is_none());
}

#[test]
fn tile_paths_are_allow_listed() {
    assert_eq!(
        safe_tile("tiles/starfield-01.png"),
        Some("tiles/starfield-01.png")
    );
    assert_eq!(
        safe_tile("/tiles/bodies/nyx-star.png"),
        Some("tiles/bodies/nyx-star.png")
    );
    for bad in [
        "",
        "../x.png",
        "tiles/bodies/../../etc.png",
        "tiles/bodies/Upper.png",
        "tiles/bodies/-x.png",
        "tiles\\bodies\\a.png",
        "C:/x.png",
        "manifest.json",
        "tiles/new.png",
    ] {
        assert_eq!(safe_tile(bad), None, "{bad}");
    }
}

#[test]
fn routes_and_encoding() {
    assert_eq!(enc("starmap:a b/c"), "starmap%3Aa%20b%2Fc");
    assert_eq!(dec("starmap%3Aa%20b"), "starmap:a b");
    assert_eq!(dec("100%"), "100%");
    assert_eq!(dec("%zz"), "%zz");
    assert_eq!(location_route(" area18 "), Some("/locations/area18".into()));
    assert_eq!(location_route(""), None);
    assert_eq!(
        catalog_path(48, "", None),
        "/services/star-citizen/locations?limit=48"
    );
    assert_eq!(
        catalog_path(24, " port olisar ", Some("Stanton")),
        "/services/star-citizen/locations?limit=24&q=port%20olisar&system=Stanton"
    );
}

#[test]
fn layouts_parse_loosely() {
    let v = json!({"bodies": [
        {"code": "A", "nx": 0.1, "ny": null, "aliases": []},
        {"code": "B", "nx": "bad"},
        "junk"
    ]});
    let pts = points(&v, "bodies");
    assert_eq!(pts.len(), 1);
    assert_eq!(pts[0].title(), "A");
    assert!(points(&v, "missing").is_empty());
    let locs = locations(&json!([{"slug": "a", "type": "Planet"}, {"name": "no slug"}]));
    assert_eq!(locs.len(), 1);
    assert_eq!(locs[0].label(), "a");
}
