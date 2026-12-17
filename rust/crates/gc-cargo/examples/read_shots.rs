//! Tries the screenshot reader on a real folder (read-only, prints only).
//!
//! `cargo run -p gc-cargo --example read_shots -- <screenshot folder> [app data folder]`
//!
//! Reads the newest screenshots with the system's text reader, lists the
//! accepted contracts found, and, given the app's data folder, says which
//! open contract on its saved board each one fits. Nothing is written.

use gc_cargo::reader::{self, Seen};
use gc_cargo::shot::{self, Found};
use gc_cargo::{Board, PlaceBook};
use std::path::Path;

fn load<T: serde::de::DeserializeOwned + Default>(file: &Path) -> T {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(folder) = args.next() else {
        eprintln!("usage: read_shots <screenshot folder> [app data folder]");
        std::process::exit(2);
    };
    let Some(reader) = reader::system() else {
        eprintln!("no text reader on this system");
        std::process::exit(1);
    };
    let t0 = std::time::Instant::now();
    let scan = reader::scan(Path::new(&folder), None, &Seen::default(), reader.as_ref());
    println!(
        "read {} screenshot(s) in {:.1} s: {} contract(s), {} unclear, {} other, error: {:?}",
        scan.read,
        t0.elapsed().as_secs_f32(),
        scan.shots.len(),
        scan.unclear,
        scan.others.len(),
        scan.error
    );
    let data = args.next().map(|d| Path::new(&d).join("cargo"));
    let board: Board = data
        .as_ref()
        .map(|d| load(&d.join("board.json")))
        .unwrap_or_default();
    let book: PlaceBook = data
        .as_ref()
        .map(|d| load(&d.join("places.json")))
        .unwrap_or_default();
    for s in &scan.shots {
        println!(
            "contract from {:?} on {} screenshot(s):",
            s.pickup.as_deref().unwrap_or("?"),
            s.files
        );
        for st in &s.stops {
            println!("  {} SCU {} to {:?}", st.scu, st.commodity, st.place);
        }
        if data.is_some() {
            match shot::find(&board, &book, s) {
                Found::None => println!("  fits no open contract on the board"),
                Found::One(f) => println!(
                    "  fits one contract: {} stop(s) placed, {} kept loose, adds {}",
                    f.pairs.len(),
                    f.loose.len(),
                    f.adds
                ),
                Found::Many(fs) => println!("  fits {} contracts equally", fs.len()),
            }
        }
    }
}
