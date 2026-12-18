//! Read-only check against real logs. Reads `*.log` files, writes nothing,
//! prints counts and the top pairs by destination id (no ship ids, no
//! player data).
//!
//! ```text
//! cargo run -p gc-travel --example scan -- [--labels <file>] [--next-start] <log folder or file>...
//! ```
//!
//! - `--labels <file>`: one place label per line (e.g. the Cargo board's
//!   place names); says which match a learned trip the way the route strip
//!   matches them (start name, or destination id or name, any case).
//! - `--next-start`: for each destination id, the start name the game gave
//!   in the same ship's next route line within 10 minutes of arriving there:
//!   evidence for naming the id.

use gc_travel::learn::{Dropped, Learner, Outcome};
use gc_travel::parse::{self, QtLine};
use gc_travel::store::{dest_matches, fmt_secs, start_matches, TripStore};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

fn main() {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut labels: Option<PathBuf> = None;
    let mut next_start = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--labels" {
            labels = args.next().map(PathBuf::from);
            continue;
        }
        if a == "--next-start" {
            next_start = true;
            continue;
        }
        let p = PathBuf::from(a);
        if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                for e in rd.flatten() {
                    let f = e.path();
                    if f.extension().is_some_and(|x| x == "log") {
                        files.push(f);
                    }
                }
            }
        } else {
            files.push(p);
        }
    }
    let mut store = TripStore::memory();
    let (mut found, mut drops) = (0usize, [0usize; 4]);
    // (destination id, next start name) -> count.
    let mut after: BTreeMap<(String, String), usize> = BTreeMap::new();
    for f in &files {
        let Ok(file) = std::fs::File::open(f) else {
            continue;
        };
        let mut l = Learner::new();
        // Per ship: open selection, then the id just arrived at and when.
        let mut sel: HashMap<String, String> = HashMap::new();
        let mut arrived: HashMap<String, (String, i64)> = HashMap::new();
        for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end();
            if next_start {
                if let (Some(q), Some((t, _))) = (parse::read(line), parse::time(line)) {
                    let id = q.ship().id.clone();
                    match q {
                        QtLine::Selected { dest, .. } => {
                            sel.insert(id, dest);
                        }
                        QtLine::Arrived { .. } => {
                            if let Some(d) = sel.remove(&id) {
                                arrived.insert(id, (d, t));
                            }
                        }
                        QtLine::Route { origin, .. } => {
                            if let Some((d, at)) = arrived.remove(&id) {
                                if t - at <= 600_000 {
                                    *after.entry((d, origin)).or_default() += 1;
                                }
                            }
                        }
                    }
                }
            }
            match l.feed(line) {
                Some(Outcome::Trip(t)) => {
                    found += 1;
                    store.add(t);
                }
                Some(Outcome::Dropped(d)) => {
                    drops[match d {
                        Dropped::NotAPlace => 0,
                        Dropped::NoStart => 1,
                        Dropped::Implausible => 2,
                        Dropped::SamePlace => 3,
                    }] += 1
                }
                None => {}
            }
        }
    }
    let pairs = store.pairs();
    println!(
        "files {}, trips {found} (unique {}), pairs {}; dropped: not a place {}, no start {}, implausible {}, same place {}",
        files.len(),
        store.len(),
        pairs.len(),
        drops[0],
        drops[1],
        drops[2],
        drops[3]
    );
    let named = pairs.iter().filter(|p| !p.name.unnamed()).count();
    println!("pairs with a named destination: {named} of {}", pairs.len());
    for p in pairs.iter().take(10) {
        println!(
            "{} -> {} [{}]: {} trips, middle {}, fastest {}",
            p.origin,
            p.dest,
            p.name.text,
            p.trips,
            fmt_secs(p.median),
            fmt_secs(p.fastest)
        );
    }
    if let Some(path) = labels {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut hit = 0;
        let mut total = 0;
        for label in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            total += 1;
            let as_start = pairs.iter().any(|p| start_matches(&p.origin, label));
            let as_dest = pairs.iter().any(|p| dest_matches(&p.dest, label));
            if as_start || as_dest {
                hit += 1;
            }
            println!(
                "label {label:?}: {}",
                match (as_start, as_dest) {
                    (true, true) => "matches a start and a destination",
                    (true, false) => "matches a start only",
                    (false, true) => "matches a destination only",
                    (false, false) => "UNMATCHED",
                }
            );
        }
        println!("labels matched: {hit} of {total}");
    }
    if next_start {
        let mut by: BTreeMap<&str, Vec<(&str, usize)>> = BTreeMap::new();
        for ((d, s), n) in &after {
            by.entry(d).or_default().push((s, *n));
        }
        for (d, mut v) in by {
            v.sort_by_key(|x| std::cmp::Reverse(x.1));
            let total: usize = v.iter().map(|x| x.1).sum();
            let top: Vec<String> = v.iter().take(4).map(|(s, n)| format!("{s} {n}")).collect();
            println!("next start after {d} ({total}): {}", top.join(", "));
        }
    }
}
