use gc_model::{FileCursor, LogRole};
use gc_tail::{ArchiveReader, READ_BUF_BYTES};
use std::fs::OpenOptions;
use std::io::Write;

#[test]
fn bounded_memory_on_large_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("Game Build(1) 01 Jan 26 (00 00 00).log");
    let mut f = std::io::BufWriter::new(std::fs::File::create(&p).unwrap());
    let mut total = 0u64;
    let mut n = 0u64;
    while total < 48 * 1024 * 1024 {
        let line = format!(
            "<2026-01-01T00:00:00.000Z> [Notice] line {n} payload {}\n",
            "x".repeat(60)
        );
        f.write_all(line.as_bytes()).unwrap();
        total += line.len() as u64;
        n += 1;
    }
    f.flush().unwrap();
    drop(f);

    let mut r = ArchiveReader::open(&p, LogRole::Backup, 0).unwrap();
    let mut count = 0u64;
    let mut last_end = 0;
    for l in r.by_ref() {
        let l = l.unwrap();
        count += 1;
        assert_eq!(l.line_no, Some(count));
        last_end = l.end_offset;
    }
    assert_eq!(count, n);
    assert_eq!(last_end, total);
    assert_eq!(r.buffer_capacity(), READ_BUF_BYTES);
    assert!(
        r.max_partial_capacity() < 4 * 1024,
        "{}",
        r.max_partial_capacity()
    );
    let c = r.cursor();
    assert_eq!((c.offset, c.size), (total, total));
}

#[test]
fn resume_from_cursor_and_append() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    std::fs::write(&p, "one\ntwo\nthree\r\nfour-partial").unwrap();
    let mut r = ArchiveReader::open(&p, LogRole::Corpus, 0).unwrap();
    let lines: Vec<_> = r.by_ref().map(|l| l.unwrap()).collect();
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["one", "two", "three"]
    );
    let cur = r.cursor();
    assert_eq!(cur.offset, 15, "partial excluded");

    // Unchanged file: nothing to do.
    assert!(ArchiveReader::from_cursor(&p, LogRole::Corpus, Some(&cur))
        .unwrap()
        .is_none());

    // Append the rest of the partial line plus more.
    OpenOptions::new()
        .append(true)
        .open(&p)
        .unwrap()
        .write_all(b"-done\nfive\n")
        .unwrap();
    let r2 = ArchiveReader::from_cursor(&p, LogRole::Corpus, Some(&cur))
        .unwrap()
        .unwrap();
    let got: Vec<_> = r2.map(|l| l.unwrap()).collect();
    assert_eq!(
        got.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["four-partial-done", "five"]
    );
    assert_eq!(got[0].line_no, None);
    assert_eq!(got[1].end_offset, std::fs::metadata(&p).unwrap().len());

    // Truncated/rotated file: restart at 0.
    std::fs::write(&p, "x\n").unwrap();
    let r3 = ArchiveReader::from_cursor(&p, LogRole::Corpus, Some(&cur))
        .unwrap()
        .unwrap();
    assert_eq!(r3.count(), 1);

    // Mid-iteration cursor never makes a re-open skip.
    let mut r4 = ArchiveReader::open(&p, LogRole::Corpus, 0).unwrap();
    let mid: FileCursor = r4.cursor();
    assert!(ArchiveReader::from_cursor(&p, LogRole::Corpus, Some(&mid))
        .unwrap()
        .is_some());
    let _ = r4.next();
}

#[test]
fn unterminated_tail_is_optional() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.log");
    std::fs::write(&p, "a\nb").unwrap();
    let r = ArchiveReader::open(&p, LogRole::Corpus, 0)
        .unwrap()
        .include_unterminated_tail(true);
    let v: Vec<_> = r.map(|l| l.unwrap()).collect();
    assert_eq!(v.len(), 2);
    assert_eq!(v[1].end_offset, 3);
}
