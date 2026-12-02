//! `read_stats` counts opens and bytes per role. One test in its own binary:
//! the counters are process-wide.

use gc_model::LogRole;
use gc_tail::{read_stats, ArchiveReader};
use std::io::Write;

#[test]
fn read_stats_split_archive_and_live() {
    let dir = tempfile::tempdir().unwrap();
    let backup = dir.path().join("old.log");
    let live = dir.path().join("Game.log");
    let mut f = std::fs::File::create(&backup).unwrap();
    for i in 0..1000 {
        writeln!(f, "<2026-01-01T00:00:00.000Z> line {i}").unwrap();
    }
    drop(f);
    std::fs::write(&live, "<2026-01-01T00:00:00.000Z> live\n").unwrap();
    let backup_len = std::fs::metadata(&backup).unwrap().len();
    let live_len = std::fs::metadata(&live).unwrap().len();

    let before = read_stats();
    let n = ArchiveReader::open(&backup, LogRole::Backup, 0)
        .unwrap()
        .count();
    assert_eq!(n, 1000);
    let mid = read_stats();
    assert_eq!(mid.archive_opens - before.archive_opens, 1);
    assert_eq!(mid.archive_bytes - before.archive_bytes, backup_len);
    assert_eq!(mid.live_opens, before.live_opens);
    assert_eq!(mid.live_bytes, before.live_bytes);

    let _ = ArchiveReader::open(&live, LogRole::Live, 0)
        .unwrap()
        .count();
    let after = read_stats();
    assert_eq!(after.live_opens - mid.live_opens, 1);
    assert_eq!(after.live_bytes - mid.live_bytes, live_len);
    assert_eq!(after.archive_bytes, mid.archive_bytes);

    // An unchanged file with a finished cursor is not opened at all.
    let mut r = ArchiveReader::open(&backup, LogRole::Backup, 0).unwrap();
    for l in r.by_ref() {
        l.unwrap();
    }
    let cursor = r.cursor();
    let again = read_stats();
    assert!(
        ArchiveReader::from_cursor(&backup, LogRole::Backup, Some(&cursor))
            .unwrap()
            .is_none()
    );
    assert_eq!(read_stats(), again);
}
