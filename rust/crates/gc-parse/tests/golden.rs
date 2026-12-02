//! Wave 1 gate for gc-parse. Ignored until the parser exists; the Wave 1
//! worker removes the `#[ignore]` and makes it pass without editing goldens.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;

#[test]
#[ignore = "Wave 1: gc-parse not built yet"]
fn every_fixture_line_matches_the_js_parser() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden");
    let mut fixtures: Vec<_> = fs::read_dir(root.join("fixtures"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .collect();
    fixtures.sort();
    for fx in fixtures {
        let stem = fx.file_stem().unwrap().to_string_lossy().to_string();
        let expected =
            fs::read_to_string(root.join("expected").join(format!("{stem}.parse.jsonl"))).unwrap();
        let mut want = expected.lines();
        for (i, line) in fs::read_to_string(&fx).unwrap().split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.trim().is_empty() {
                continue;
            }
            let mut got =
                gc_parse::parse_line(line).unwrap_or_else(|| panic!("{stem}:{} not parsed", i + 1));
            got.line = Some(i as u32 + 1);
            let want: Value =
                serde_json::from_str(want.next().expect("more golden lines")).unwrap();
            assert_eq!(
                serde_json::to_value(&got).unwrap(),
                want,
                "{stem}:{}",
                i + 1
            );
        }
    }
}
