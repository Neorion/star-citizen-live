//! The app wires the stability observer and its tab.

#[test]
fn assemble_adds_the_stability_observer_and_tab() {
    let d = tempfile::tempdir().unwrap();
    let (r, obs, _feeds) = gc_app::assemble(d.path());
    let names: Vec<String> = obs
        .shared()
        .iter()
        .map(|o| o.lock().unwrap().name().to_string())
        .collect();
    assert!(names.iter().any(|n| n == gc_stability::NAME), "{names:?}");
    let mut tabs: Vec<(i32, &str)> = r.tabs.iter().map(|(o, s)| (*o, s.id())).collect();
    tabs.sort();
    let at = |id: &str| tabs.iter().position(|(_, t)| *t == id).unwrap();
    assert!(at("ledger") < at("stability") && at("stability") < at("map"));
    assert!(
        d.path()
            .join(gc_stability::FOLDER)
            .join(gc_stability::DB_FILE)
            .exists(),
        "the store lives in the app's data folder"
    );
}
