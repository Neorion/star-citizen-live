//! The roster ports against the cases of `tests/relay/starjump-fleet.test.js`
//! (handles replaced by placeholders), plus parsing and route helpers.

use super::*;
use crate::model::{short_key, Fleet, Sample, Visibility};
use crate::profile::{
    format_bytes, format_sats, heat_cells, is_application, profile_short_key, ProfilePageFactory,
};
use crate::roster::*;
use crate::ship_picker::{is_cleared, ships_path, ShipRef};
use crate::{fleet, profile_route};
use gc_screen::PageFactory;

fn l(slug: &str, name: &str, owner: Option<&str>, count: i64, kind: Option<&str>) -> ShipLine {
    ShipLine {
        slug: slug.into(),
        name: Some(name.into()),
        owner: owner.map(str::to_string),
        kind: kind.map(str::to_string),
        count,
        ..ShipLine::default()
    }
}

fn export() -> Value {
    json!({
        "type": "starjumpFleetviewer", "version": 2, "name": "Test Export",
        "backgroundImageBase64": "AAAA",
        "canvasItems": [
            {"itemType": "SHIP", "shipSlug": "test-assault", "defaultText": "Test Assault\nsecond line"},
            {"itemType": "SHIP", "shipSlug": "test-hauler", "variantSlug": "", "defaultText": "Test Hauler"},
            {"itemType": "TEXTGROUP", "text": "Wing"},
            {"itemType": "SHIP", "shipSlug": ""}
        ]
    })
}

#[test]
fn owner_from_source_file_matches_the_js_cases() {
    // JS: 'starjump-<handle>.json', 'STARJUMP_FleetViewer-<handle>.json',
    // '<handle>-only', '<Handle> Fleet.json', 'fleetviewer-<handle>.json'.
    let o = |f: &str| owner_from_source_file(Some(f));
    assert_eq!(o("starjump-pilot-a.json").as_deref(), Some("pilot-a"));
    assert_eq!(
        o("STARJUMP_FleetViewer-pilotb.json").as_deref(),
        Some("pilotb")
    );
    assert_eq!(o("starjump-pilotb-only.json").as_deref(), Some("pilotb"));
    assert_eq!(o("Pilot23 Fleet.json").as_deref(), Some("Pilot23"));
    assert_eq!(o("fleetviewer-pilotc.json").as_deref(), Some("pilotc"));
    // Aggregate dumps name no pilot.
    assert_eq!(o("starjump-permafleet-all.json"), None);
    assert_eq!(o("starjump-all.json"), None);
    assert_eq!(o("full.json"), None);
    // Beyond the JS cases: folders, browser copy suffixes, bare names.
    assert_eq!(
        o(r"C:\exports\starjump-pilot-a.json").as_deref(),
        Some("pilot-a")
    );
    assert_eq!(
        o("/tmp/x/starjump-pilot-a (1).json").as_deref(),
        Some("pilot-a")
    );
    assert_eq!(o("STARJUMP_FleetViewer.json"), None);
    assert_eq!(o(""), None);
    assert_eq!(owner_from_source_file(None), None);
}

#[test]
fn owner_tagged_extract_and_filters() {
    // JS: parseStarjumpExport(sample, {sourceFile}) tags every line.
    let ships = extract_ships(
        &export(),
        owner_from_source_file(Some("fleetviewer-pilotc.json")).as_deref(),
    );
    assert_eq!(ships.len(), 2);
    assert!(ships.iter().all(|s| s.owner.as_deref() == Some("pilotc")));
    assert_eq!(list_owners(&ships), vec!["pilotc".to_string()]);
    assert_eq!(
        ships[0].name.as_deref(),
        Some("Test Assault"),
        "first line of the label"
    );

    // JS: the same hull under different owners stays separate.
    let mut merged = ships.clone();
    merged.push(l("test-polaris", "Polaris", Some("pilot-a"), 3, None));
    merged.push(l("test-polaris", "Polaris", Some("pilot-d"), 1, None));

    let by_owner = filter_sort_ships(
        &merged,
        &RosterFilter {
            owner: Some("PILOT-A".into()),
            sort: SortBy::CountDesc,
            ..RosterFilter::default()
        },
    );
    assert!(!by_owner.is_empty());
    assert!(by_owner
        .iter()
        .all(|s| s.owner.as_deref() == Some("pilot-a")));

    let by_qty = filter_sort_ships(
        &merged,
        &RosterFilter {
            min_count: Some(2),
            sort: SortBy::CountDesc,
            ..RosterFilter::default()
        },
    );
    assert!(!by_qty.is_empty());
    assert!(by_qty.iter().all(|s| s.qty() >= 2));

    let search = filter_sort_ships(
        &merged,
        &RosterFilter {
            q: "pilotc".into(),
            ..RosterFilter::default()
        },
    );
    assert_eq!(search.len(), 2);
    assert!(search.iter().all(|s| s.owner.as_deref() == Some("pilotc")));

    let by_hull = filter_sort_ships(
        &merged,
        &RosterFilter {
            consolidate: Consolidate::Hull,
            sort: SortBy::CountDesc,
            ..RosterFilter::default()
        },
    );
    let polaris = by_hull.iter().find(|s| s.slug == "test-polaris").unwrap();
    assert_eq!(polaris.consolidated.as_deref(), Some("hull"));
    assert_eq!(polaris.count, 4, "counts from both owners sum");
    assert_eq!(polaris.owners.len(), 2);
    assert_eq!(polaris.owner_summary.as_deref(), Some("pilot-a, pilot-d"));
    assert_eq!(by_hull[0].slug, "test-polaris", "count sort puts it first");

    // Owner filter runs before the roll-up ("pilot-a's hull totals").
    let mine = filter_sort_ships(
        &merged,
        &RosterFilter {
            owner: Some("pilot-a".into()),
            consolidate: Consolidate::Hull,
            ..RosterFilter::default()
        },
    );
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].count, 3);

    let unowned = filter_sort_ships(
        &[
            l("a", "A", None, 1, None),
            l("b", "B", Some("pilot-a"), 1, None),
        ],
        &RosterFilter {
            owner: Some(OWNER_NONE.into()),
            ..RosterFilter::default()
        },
    );
    assert_eq!(unowned.len(), 1);
    assert_eq!(unowned[0].slug, "a");
}

#[test]
fn consolidate_by_class() {
    // JS: consolidateShips([...], 'type').
    let rows = consolidate_ships(
        &[
            l("a", "A", Some("pilot-a"), 2, Some("Fighter")),
            l("b", "B", Some("pilot-d"), 3, Some("Fighter")),
            l("c", "C", Some("pilot-a"), 1, Some("Capital")),
        ],
        Consolidate::Type,
    );
    assert_eq!(rows.len(), 2);
    let fighters = rows
        .iter()
        .find(|r| r.name.as_deref() == Some("Fighter"))
        .unwrap();
    assert_eq!(fighters.count, 5);
    assert_eq!(fighters.unique_hulls, Some(2));
    assert_eq!(fighters.slug, "fighter");
    assert_eq!(fighters.consolidated.as_deref(), Some("type"));
    assert_eq!(fighters.owner_count, 2);

    // Unclassified lines share one row; unowned shares sort last.
    let rows = consolidate_ships(
        &[
            l("x", "X", None, 1, None),
            l("y", "Y", Some("pilot-a"), 0, None),
        ],
        Consolidate::Type,
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name.as_deref(), Some("Unclassified"));
    assert_eq!(rows[0].slug, "unknown");
    assert_eq!(rows[0].count, 2, "a zero count counts as one");
    assert_eq!(rows[0].owners[0].owner.as_deref(), Some("pilot-a"));
    assert_eq!(rows[0].owners[1].owner, None);

    // More than three owners: two names and "+N".
    let many: Vec<ShipLine> = ["pilot-a", "pilot-b", "pilot-c", "pilot-d"]
        .iter()
        .map(|o| l("h", "H", Some(o), 1, None))
        .collect();
    let rows = consolidate_ships(&many, Consolidate::Hull);
    assert_eq!(
        rows[0].owner_summary.as_deref(),
        Some("pilot-a, pilot-b +2")
    );
    assert_eq!(consolidate_ships(&many, Consolidate::None), many);
}

#[test]
fn sort_orders_and_ties() {
    let rows = vec![
        l("b", "bravo", Some("pilot-b"), 1, Some("Fighter")),
        l("a", "Alpha", None, 5, None),
        l("c", "charlie", Some("pilot-a"), 3, Some("Cargo")),
    ];
    let names = |s: SortBy| -> Vec<String> {
        filter_sort_ships(
            &rows,
            &RosterFilter {
                sort: s,
                ..RosterFilter::default()
            },
        )
        .iter()
        .map(|r| r.label().to_string())
        .collect()
    };
    assert_eq!(names(SortBy::Name), ["Alpha", "bravo", "charlie"]);
    assert_eq!(names(SortBy::CountDesc), ["Alpha", "charlie", "bravo"]);
    assert_eq!(names(SortBy::CountAsc), ["bravo", "charlie", "Alpha"]);
    // Unowned sorts last A to Z and last Z to A (JS sentinels).
    assert_eq!(names(SortBy::Owner), ["charlie", "bravo", "Alpha"]);
    assert_eq!(names(SortBy::OwnerDesc), ["bravo", "charlie", "Alpha"]);
    assert_eq!(names(SortBy::Type), ["charlie", "bravo", "Alpha"]);
    let bounded = filter_sort_ships(
        &rows,
        &RosterFilter {
            min_count: Some(2),
            max_count: Some(4),
            ..RosterFilter::default()
        },
    );
    assert_eq!(bounded.len(), 1);
    assert_eq!(bounded[0].slug, "c");
}

#[test]
fn import_preview_checks_like_parse_starjump_export() {
    // JS: isStarjumpExport(sample) and two unique / two ships.
    assert!(is_starjump_export(&export()));
    assert!(is_starjump_export(&json!({"type": "FleetViewer"})));
    assert!(is_starjump_export(&json!({"canvasItems": []})));
    assert!(!is_starjump_export(&json!({"type": "other"})));
    assert!(!is_starjump_export(&json!([1])));

    let prev = preview_import(&export().to_string(), "starjump-pilot-a.json").unwrap();
    assert_eq!(prev.lines, 2);
    assert_eq!(prev.ships, 2);
    assert_eq!(prev.owner.as_deref(), Some("pilot-a"));
    assert_eq!(prev.source_file, "starjump-pilot-a.json");
    assert_eq!(
        prev.json["backgroundImageBase64"], "",
        "heavy field dropped"
    );
    assert_eq!(prev.json["canvasItems"].as_array().unwrap().len(), 4);
    assert_eq!(prev.json["name"], "Test Export");

    let e = preview_import("{nope", "x.json").unwrap_err();
    assert!(e.starts_with("Invalid JSON"), "{e}");
    let e = preview_import(r#"{"type":"other"}"#, "x.json").unwrap_err();
    assert!(e.contains("not a Starjump / FleetViewer export"), "{e}");
    let e = preview_import(
        r#"{"type":"starjump","canvasItems":[{"itemType":"TEXTGROUP"}]}"#,
        "x.json",
    )
    .unwrap_err();
    assert_eq!(e, "export contains no SHIP items");

    // Repeated hulls count up on one line.
    let doc = json!({"canvasItems": [
        {"itemType": "SHIP", "shipSlug": "s"}, {"itemType": "SHIP", "shipSlug": "s"},
        {"itemType": "SHIP", "shipSlug": "s", "variantSlug": "v"}
    ]});
    let lines = extract_ships(&doc, None);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines.iter().map(|l| l.count).sum::<i64>(), 3);

    // Huge canvases keep ships and labels only.
    let mut items: Vec<Value> = (0..5001).map(|_| json!({"itemType": "IMAGE"})).collect();
    items.push(json!({"itemType": "SHIP", "shipSlug": "s"}));
    let out = sanitize_export(&json!({"canvasItems": items}));
    assert_eq!(out["canvasItems"].as_array().unwrap().len(), 1);
}

#[test]
fn small_helpers() {
    assert_eq!(slugify("  Heavy Fighter / Mk II "), "heavy-fighter-mk-ii");
    assert_eq!(slugify("***"), "");
    assert_eq!(
        sanitize_owner(Some("  pilot\u{1}\u{2}a   b ")).as_deref(),
        Some("pilot a b")
    );
    assert_eq!(sanitize_owner(Some("   ")), None);
    assert_eq!(
        sanitize_owner(Some(&"x".repeat(80))).unwrap().len(),
        OWNER_MAX
    );
    assert_eq!(
        unique_hull_count(&[
            l("a", "A", Some("p"), 1, None),
            l("a", "A", Some("q"), 1, None)
        ]),
        1
    );
    assert_eq!(cmp_locale("a", "A"), std::cmp::Ordering::Less);
    assert_eq!(cmp_base("a", "A"), std::cmp::Ordering::Equal);

    let line =
        ShipLine::from_value(&json!({"slug": "s", "count": "3", "size": 2, "type": ""})).unwrap();
    assert_eq!(line.count, 3);
    assert_eq!(line.size.as_deref(), Some("2"));
    assert_eq!(line.kind, None);
    assert_eq!(
        ShipLine::from_value(&json!({"slug": "s"})).unwrap().qty(),
        1
    );
    assert!(ShipLine::from_value(&json!("s")).is_none());
}

#[test]
fn models_and_routes() {
    let f = Fleet::from_value(&wing()).unwrap();
    assert_eq!(f.id, "f1");
    assert_eq!(f.ships.len(), 2);
    assert_eq!(f.ship_count, 3);
    assert!(f.is_custom());
    assert!(Fleet::from_value(&json!({"name": "no id"})).is_none());
    assert_eq!(Visibility::parse(Some("PUBLIC")), Visibility::Public);
    assert_eq!(Visibility::parse(Some("weird")), Visibility::Private);
    let samples = Sample::list(&json!([{"name": "starjump-pilot-a.JSON", "shipCount": 3}]));
    assert_eq!(samples[0].label(), "starjump-pilot-a");
    assert_eq!(short_key("02abcdef0123456789"), "02abcdef…");
    assert_eq!(short_key("short"), "short");

    assert_eq!(ships_path("", 24), format!("{P}/ships?limit=24"));
    assert_eq!(
        ships_path(" cut lass ", 30),
        format!("{P}/ships?q=cut%20lass&limit=30")
    );
    assert_eq!(
        fleet::list_path(fleet::Scope::Shared),
        format!("{P}/fleets?scope=shared")
    );
    assert_eq!(
        fleet::fleet_path("a/b", "/ships"),
        format!("{P}/fleets/a%2Fb/ships")
    );
    assert_eq!(profile_route("discord:123"), "/profiles/discord%3A123");

    let cleared = ShipRef {
        slug: "__none__".into(),
        ..ShipRef::default()
    };
    assert!(is_cleared(Some(&cleared)));
    assert!(!is_cleared(None));
}

#[test]
fn profile_factory_and_formatting() {
    let f = ProfilePageFactory;
    assert_eq!(f.open(&format!("/profiles/{PK}")).unwrap().title(), PK);
    assert_eq!(
        f.open("/profiles/discord%3A123?x=1").unwrap().title(),
        "discord:123"
    );
    assert!(f.open("/profiles/").is_none());
    assert!(f.open("/profiles/a/b").is_none());
    assert!(f.open("/groups/x").is_none());

    assert_eq!(format_bytes(&json!(512)), "512 B");
    assert_eq!(format_bytes(&json!(2048)), "2 KB");
    assert_eq!(format_bytes(&json!(3_145_728)), "3.0 MB");
    assert_eq!(format_bytes(&json!(-1)), "");
    assert_eq!(format_sats(&json!(0)), "free");
    assert_eq!(format_sats(&json!(21.7)), "21 sats");
    assert!(is_application(&json!({"name": "TestApp-Setup.EXE"})));
    assert!(is_application(&json!({"name": "app-win64-build.zip"})));
    assert!(is_application(
        &json!({"name": "notes.txt", "kind": "application"})
    ));
    assert!(!is_application(&json!({"name": "notes.zip"})));
    assert_eq!(profile_short_key(PK), "02aaaaaaaa…aaaaaa");
    let cells = heat_cells(&json!([{"d": 1, "h": 2, "n": 3}, {"d": 1}]));
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].n, 3.0);
}
