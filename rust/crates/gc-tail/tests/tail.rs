use gc_model::LogRole;
use gc_tail::{Tail, TailEvent, TailOptions, TailStart};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const T: Duration = Duration::from_secs(10);

fn opts(start: TailStart) -> TailOptions {
    TailOptions {
        start,
        role: LogRole::Live,
        poll_interval: Duration::from_millis(30),
    }
}

fn append(p: &Path, s: &str) {
    let mut f = OpenOptions::new()
        .append(true)
        .create(true)
        .open(p)
        .unwrap();
    f.write_all(s.as_bytes()).unwrap();
}

fn next_line(t: &Tail) -> (String, u64) {
    match t.recv_timeout(T) {
        Some(TailEvent::Line(l)) => (l.text, l.end_offset),
        other => panic!("expected line, got {other:?}"),
    }
}

#[test]
fn starts_at_end_and_follows_with_partial_held_back() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Game.log");
    std::fs::write(&p, "old1\nold2\n").unwrap();
    let t = Tail::open(&p, opts(TailStart::End));
    append(&p, "new1\r\nhal");
    assert_eq!(next_line(&t), ("new1".into(), 16));
    // Partial must not appear.
    assert!(t.recv_timeout(Duration::from_millis(300)).is_none());
    append(&p, "f\n\n  \nlast\n");
    assert_eq!(next_line(&t), ("half".into(), 21));
    assert_eq!(next_line(&t), ("last".into(), 30));
    assert_eq!(t.key(), gc_tail::canonical_key(&p));
}

#[test]
fn resume_from_offset_and_beginning() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Game.log");
    std::fs::write(&p, "a\nb\nc\n").unwrap();
    let t = Tail::open(&p, opts(TailStart::Offset(2)));
    assert_eq!(next_line(&t), ("b".into(), 4));
    assert_eq!(next_line(&t), ("c".into(), 6));
    let t = Tail::open(&p, opts(TailStart::Beginning));
    assert_eq!(next_line(&t).0, "a");
}

#[test]
fn truncation_restarts_from_zero() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Game.log");
    std::fs::write(&p, "aaaa\nbbbb\n").unwrap();
    let t = Tail::open(&p, opts(TailStart::End));
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_len(0)
        .unwrap();
    // Poll sees the shrink before new data (wait for the check).
    std::thread::sleep(Duration::from_millis(200));
    append(&p, "x\n");
    assert_eq!(t.recv_timeout(T), Some(TailEvent::Restarted));
    assert_eq!(next_line(&t), ("x".into(), 2));
}

#[cfg(unix)]
#[test]
fn recreation_with_larger_size_is_detected_by_identity() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Game.log");
    std::fs::write(&p, "old\n").unwrap();
    let _keep_old_inode_alive = File::open(&p).unwrap();
    let t = Tail::open(&p, opts(TailStart::End));
    // New file is already bigger than the old offset when swapped in.
    let tmp = d.path().join("Game.log.new");
    std::fs::write(&tmp, "fresh-one\nfresh-two\n").unwrap();
    std::fs::rename(&tmp, &p).unwrap();
    assert_eq!(t.recv_timeout(T), Some(TailEvent::Restarted));
    assert_eq!(next_line(&t), ("fresh-one".into(), 10));
    assert_eq!(next_line(&t), ("fresh-two".into(), 20));
}

#[test]
fn file_appearing_later_is_read_from_start() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Game.log");
    let t = Tail::open(&p, opts(TailStart::End));
    std::thread::sleep(Duration::from_millis(100));
    append(&p, "hello\n");
    assert_eq!(next_line(&t), ("hello".into(), 6));
}

#[test]
fn symlink_and_direct_path_share_one_key() {
    #[cfg(unix)]
    {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Game.log");
        std::fs::write(&p, "a\n").unwrap();
        let l = d.path().join("link.log");
        std::os::unix::fs::symlink(&p, &l).unwrap();
        assert_eq!(gc_tail::canonical_key(&p), gc_tail::canonical_key(&l));
    }
}

#[test]
fn drop_stops_worker_promptly() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Game.log");
    std::fs::write(&p, "a\n").unwrap();
    let start = std::time::Instant::now();
    drop(Tail::open(&p, TailOptions::default()));
    assert!(start.elapsed() < Duration::from_secs(2));
}
