//! What the observer costs on the store thread, on a synthetic archive
//! from `gc-perf gen` (placeholder data). Ignored by default; run with
//! `cargo test --release -p gc-stability --test cost -- --ignored --nocapture`.
//! Prints the time to parse the lines alone and with the observer fed in
//! 64 KiB batches, as the core reads them.

use gc_core::{LineObserver, ObservedBatch};
use gc_model::LogRole;
use gc_perf::corpus::{generate, CorpusSpec};
use gc_stability::StabilityHandle;
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn observer_cost_on_a_synthetic_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("corpus");
    let spec = CorpusSpec {
        total_bytes: 256 << 20,
        live_bytes: 8 << 20,
        backup_bytes: 32 << 20,
        ..Default::default()
    };
    generate(&out, &spec).unwrap();
    let mut files = Vec::new();
    let mut stack = vec![out.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "log") {
                files.push(p);
            }
        }
    }
    files.sort();
    let h = StabilityHandle::open(&tmp.path().join("data"), &tmp.path().join("data"));
    let mut o = h.observer();
    let (mut parse_t, mut obs_t, mut lines, mut bytes) =
        (Duration::ZERO, Duration::ZERO, 0usize, 0usize);
    for f in &files {
        let src = f.to_string_lossy().to_string();
        let mut r = BufReader::new(std::fs::File::open(f).unwrap());
        let mut batch = Vec::new();
        let mut batch_bytes = 0;
        let mut line = String::new();
        loop {
            line.clear();
            let n = r.read_line(&mut line).unwrap();
            if n > 0 {
                let t = Instant::now();
                batch.push(gc_parse::parse_line(line.trim_end()).unwrap());
                parse_t += t.elapsed();
                batch_bytes += n;
                bytes += n;
                lines += 1;
            }
            if (n == 0 && !batch.is_empty()) || batch_bytes >= 64 << 10 {
                let t = Instant::now();
                o.on_lines(&ObservedBatch {
                    source: &src,
                    role: LogRole::Live,
                    live: false,
                    lines: &batch,
                    replay: false,
                    end_of_file: false,
                });
                obs_t += t.elapsed();
                batch.clear();
                batch_bytes = 0;
            }
            if n == 0 {
                break;
            }
        }
    }
    let s = h.snapshot();
    println!(
        "{} files, {} lines, {} MiB: parse {:?}, observer {:?} ({:.1} % of parse); {} sessions, {} ship rows",
        files.len(),
        lines,
        bytes >> 20,
        parse_t,
        obs_t,
        100.0 * obs_t.as_secs_f64() / parse_t.as_secs_f64(),
        s.totals.sessions,
        s.ships.len()
    );
    assert!(s.totals.sessions as usize >= files.len());
}
