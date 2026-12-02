//! Golden replay: every split point must give the same lines as one read.

use gc_tail::{LineSplitter, SplitLine};
use std::path::PathBuf;

fn fixtures() -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/fixtures");
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap(),
            )
        })
        .collect();
    v.sort();
    assert!(!v.is_empty());
    v
}

/// Independent whole-buffer reference.
fn reference(data: &[u8]) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    while let Some(rel) = data[start..].iter().position(|&b| b == b'\n') {
        let end = start + rel;
        let mut line = &data[start..end];
        if line.last() == Some(&b'\r') {
            line = &line[..line.len() - 1];
        }
        let t = String::from_utf8_lossy(line).into_owned();
        if !t.trim().is_empty() {
            out.push((t, (end + 1) as u64));
        }
        start = end + 1;
    }
    out
}

fn split(chunks: &[&[u8]]) -> (Vec<(String, u64)>, LineSplitter) {
    let mut s = LineSplitter::new(0);
    let mut out: Vec<SplitLine> = Vec::new();
    for c in chunks {
        s.push(c, &mut out);
    }
    (out.into_iter().map(|l| (l.text, l.end_offset)).collect(), s)
}

fn crlf(data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(data.len() * 2);
    for &b in data {
        if b == b'\n' {
            v.push(b'\r');
        }
        v.push(b);
    }
    v
}

fn tricky() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend("caf\u{e9} \u{20ac} \u{1F680} done\r\n\r\n   \r\nsecond \u{1F680}\nthird".as_bytes());
    v.extend([0xFF, 0xFE, b'\n']); // invalid UTF-8
    v.extend(b"tail-without-newline");
    v
}

fn all_splits(name: &str, data: &[u8]) {
    let want = reference(data);
    let (whole, _) = split(&[data]);
    assert_eq!(whole, want, "{name}: whole read");
    for i in 0..=data.len() {
        let (got, s) = split(&[&data[..i], &data[i..]]);
        assert_eq!(got, want, "{name}: split at {i}");
        // The held-back tail never enters the cursor.
        let last_nl = data.iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
        assert_eq!(s.consumed_offset(), last_nl as u64, "{name}: cursor at {i}");
        assert_eq!(
            s.partial_len(),
            data.len() - last_nl,
            "{name}: partial at {i}"
        );
    }
}

#[test]
fn every_split_point_small_inputs() {
    all_splits("tricky", &tricky());
    all_splits("tricky-crlf", &crlf(&tricky()));
    for (name, data) in fixtures() {
        if data.len() < 8000 {
            all_splits(&name, &data);
            all_splits(&format!("{name}-crlf"), &crlf(&data));
        }
    }
}

#[test]
fn large_fixture_split_points_and_byte_at_a_time() {
    for (name, data) in fixtures() {
        if data.len() < 8000 {
            continue;
        }
        let want = reference(&data);
        // Every split point near the start, then a stride, plus every
        // newline boundary and the bytes around each non-ASCII character.
        let mut points: Vec<usize> = (0..2000).collect();
        points.extend((0..data.len()).step_by(997));
        for (i, &b) in data.iter().enumerate() {
            if b == b'\n' || b == b'\r' || b >= 0x80 {
                points.extend(
                    [i.saturating_sub(1), i, i + 1]
                        .into_iter()
                        .filter(|&p| p <= data.len()),
                );
            }
        }
        points.sort_unstable();
        points.dedup();
        for p in points {
            let (got, _) = split(&[&data[..p], &data[p..]]);
            assert_eq!(got, want, "{name}: split at {p}");
        }
        let singles: Vec<&[u8]> = data.chunks(1).collect();
        assert_eq!(split(&singles).0, want, "{name}: 1-byte chunks");
        let cr = crlf(&data);
        let want_cr = reference(&cr);
        assert_eq!(want_cr.len(), want.len());
        let chunks: Vec<&[u8]> = cr.chunks(7).collect();
        assert_eq!(
            split(&chunks).0.iter().map(|l| &l.0).collect::<Vec<_>>(),
            want_cr.iter().map(|l| &l.0).collect::<Vec<_>>()
        );
    }
}

#[test]
fn three_way_splits_of_tricky_input() {
    let data = crlf(&tricky());
    let want = reference(&data);
    for i in 0..=data.len() {
        for j in i..=data.len() {
            let (got, _) = split(&[&data[..i], &data[i..j], &data[j..]]);
            assert_eq!(got, want, "split {i},{j}");
        }
    }
}
