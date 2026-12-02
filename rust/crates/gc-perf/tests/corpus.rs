//! The synthetic archive: layout, size, determinism, and that its lines are
//! the parser's kind of lines.

use gc_perf::corpus::{self, Appender, CorpusSpec};
use std::collections::BTreeMap;
use std::path::Path;

fn spec(seed: u64) -> CorpusSpec {
    CorpusSpec {
        total_bytes: 3 << 20,
        live_bytes: 512 << 10,
        backup_bytes: 512 << 10,
        seed,
        ..CorpusSpec::default()
    }
}

/// File name -> bytes, for every log in the corpus.
fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let dir = corpus::channel_dir(root);
    out.insert(
        "Game.log".to_string(),
        std::fs::read(dir.join("Game.log")).unwrap(),
    );
    for e in std::fs::read_dir(dir.join("logbackups")).unwrap() {
        let p = e.unwrap().path();
        out.insert(
            p.file_name().unwrap().to_string_lossy().to_string(),
            std::fs::read(&p).unwrap(),
        );
    }
    out
}

#[test]
fn layout_size_and_determinism() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let c = tempfile::tempdir().unwrap();
    let sum = corpus::generate(a.path(), &spec(5)).unwrap();
    corpus::generate(b.path(), &spec(5)).unwrap();
    corpus::generate(c.path(), &spec(6)).unwrap();

    let fa = files(a.path());
    assert_eq!(fa, files(b.path()), "same seed, same bytes");
    assert_ne!(fa, files(c.path()), "another seed, other bytes");

    assert!(sum.backups >= 3, "{sum:?}");
    let total = sum.backup_bytes + sum.live_bytes;
    assert!(
        ((3 << 20)..(3 << 20) + (64 << 10)).contains(&total),
        "{total}"
    );
    assert_eq!(fa.len(), sum.backups + 1);
    for name in fa.keys().filter(|n| *n != "Game.log") {
        assert!(
            name.starts_with("Game Build(") && name.ends_with(").log"),
            "{name}"
        );
    }

    // Writing over an existing corpus is refused.
    assert!(corpus::generate(a.path(), &spec(5)).is_err());

    // Backups are dated oldest first, the live log last.
    let dir = corpus::channel_dir(a.path());
    let mut times: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(dir.join("logbackups"))
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.metadata().unwrap().modified().unwrap(),
                e.file_name().to_string_lossy().to_string(),
            )
        })
        .collect();
    times.sort();
    let live_mtime = std::fs::metadata(dir.join("Game.log"))
        .unwrap()
        .modified()
        .unwrap();
    assert!(times.iter().all(|(t, _)| *t < live_mtime));
}

#[test]
fn lines_parse_like_game_logs() {
    let d = tempfile::tempdir().unwrap();
    corpus::generate(d.path(), &spec(9)).unwrap();
    let text = std::fs::read_to_string(corpus::live_log(d.path())).unwrap();
    let mut lines = 0usize;
    let mut parsed = 0usize;
    let mut kinds = std::collections::HashSet::new();
    for l in text.lines() {
        lines += 1;
        assert!(l.starts_with("<20"), "timestamped: {l}");
        if let Some(p) = gc_parse::parse_line(l) {
            parsed += 1;
            kinds.insert(p.kind);
        }
    }
    assert!(lines > 1000);
    assert!(parsed > 0);
    assert!(kinds.contains(gc_model::kinds::SESSION_START), "{kinds:?}");
    // Mostly noise, some events, as in real logs.
    assert!(kinds.len() >= 5, "{kinds:?}");
    // Exactly one session start per file.
    assert_eq!(text.matches("Log started on").count(), 1);
}

#[test]
fn appender_adds_whole_lines() {
    let d = tempfile::tempdir().unwrap();
    corpus::generate(d.path(), &spec(3)).unwrap();
    let live = corpus::live_log(d.path());
    let before = std::fs::metadata(&live).unwrap().len();
    let mut app = Appender::new(live.clone(), 3);
    let n = app.append(50).unwrap();
    let after = std::fs::read_to_string(&live).unwrap();
    assert_eq!(after.len() as u64, before + n);
    assert!(after.ends_with('\n'));
    let tail = &after[before as usize..];
    assert_eq!(tail.lines().count(), 50);
}
