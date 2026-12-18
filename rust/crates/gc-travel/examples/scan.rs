//! Read-only check against real logs: `cargo run -p gc-travel --example
//! scan -- <log folder or file>...`. Reads `*.log` files, writes nothing,
//! prints counts and the top pairs by destination id (no ship ids, no
//! player data).

use gc_travel::learn::{Dropped, Learner, Outcome};
use gc_travel::store::{fmt_secs, TripStore};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

fn main() {
    let mut files: Vec<PathBuf> = Vec::new();
    for a in std::env::args().skip(1) {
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
    for f in &files {
        let Ok(file) = std::fs::File::open(f) else {
            continue;
        };
        let mut l = Learner::new();
        for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            match l.feed(line.trim_end()) {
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
}
