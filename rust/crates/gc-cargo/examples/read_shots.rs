//! Tries the screenshot reader on a real folder (read-only, prints only).
//!
//! `cargo run -p gc-cargo --example read_shots -- <screenshot folder> [app data folder] [picture folder]`
//!
//! Reads the newest screenshots with the system's text reader, lists the
//! contracts found (accepted ones and offers) and whether each one's
//! contract panel was found, and, given the app's data folder, says which
//! open contract on its saved board each one fits, all matched together.
//! Give `-` for the data folder to leave the board out.
//!
//! The screenshot folder and the app's data are only read. Nothing is
//! written unless a picture folder is given: then each contract panel
//! found is cut out and saved there as `panel-<n>.jpg`.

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
        eprintln!("usage: read_shots <screenshot folder> [app data folder | -] [picture folder]");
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
    let data = args
        .next()
        .filter(|d| d != "-")
        .map(|d| Path::new(&d).join("cargo"));
    let pictures = args.next();
    if let Some(dir) = &pictures {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("could not make the picture folder ({e})");
            std::process::exit(1);
        }
    }
    let board: Board = data
        .as_ref()
        .map(|d| load(&d.join("board.json")))
        .unwrap_or_default();
    let book: PlaceBook = data
        .as_ref()
        .map(|d| load(&d.join("places.json")))
        .unwrap_or_default();
    let found = shot::find_all(&board, &book, &scan.shots);
    for (n, (s, f)) in scan.shots.iter().zip(&found).enumerate() {
        println!(
            "{} from {:?}{} on {} screenshot(s):",
            if s.offer { "offer" } else { "contract" },
            shot::pickup_names(s),
            if s.pickups_cut {
                " (a pickup line not read)"
            } else {
                ""
            },
            s.files
        );
        for st in &s.stops {
            println!("  {} SCU {} to {:?}", st.scu, st.commodity, st.place);
        }
        match &s.panel {
            Some(p) => {
                println!(
                    "  contract panel found: {}x{} at {},{}",
                    p.rect.w, p.rect.h, p.rect.x, p.rect.y
                );
                if let Some(dir) = &pictures {
                    let dst = Path::new(dir).join(format!("panel-{}.jpg", n + 1));
                    match reader::crop_panel(&p.file, p.rect, &dst) {
                        Ok(()) => println!("  picture saved as {}", dst.display()),
                        Err(e) => println!("  picture not saved: {e}"),
                    }
                }
            }
            None => println!("  contract panel not found: no picture"),
        }
        if data.is_some() {
            match f {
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
