//! Checks the Cargo board's line rules against real game logs, read only.
//!
//! `cargo run -p gc-cargo --example check_logs -- <Game.log or folder>...`
//!
//! Prints counts and line shapes only. Ids, numbers and player fields are
//! replaced before anything is printed, so no handle, player id (GEID) or
//! path reaches the output. The logs are never written to.

use gc_cargo::board::{Board, Outcome};
use gc_cargo::parse::{self, Line};
use gc_cargo::route;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn logs(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                logs(&e.path(), out);
            }
        }
    } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("log")) {
        out.push(p.to_path_buf());
    }
}

struct Redact {
    guid: Regex,
    player: Regex,
    num: Regex,
}

impl Redact {
    fn new() -> Self {
        Redact {
            guid: Regex::new(
                r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}",
            )
            .unwrap(),
            player: Regex::new(
                r"(?i)(player|playerid|geid|nickname|handle|account|name)(\s*[\[=:]\s*)[^\]\s,]+",
            )
            .unwrap(),
            num: Regex::new(r"\d+").unwrap(),
        }
    }
    fn shape(&self, s: &str) -> String {
        let s = self.guid.replace_all(s, "<id>");
        let s = self.player.replace_all(&s, "$1$2<x>");
        let s = self.num.replace_all(&s, "<n>");
        s.chars().take(220).collect()
    }
}

#[derive(Default)]
struct Tally {
    lines: u64,
    accept: u64,
    deliver: u64,
    dropoff: u64,
    unmatched: BTreeMap<String, u64>,
    kinds: BTreeMap<String, u64>,
    generators: BTreeMap<String, u64>,
    hauling_markers: BTreeSet<String>,
    cargo_ids: BTreeSet<String>,
    ended: BTreeMap<String, String>,
    tracked: u64,
    tracked_delivery: u64,
    tracked_other: BTreeMap<String, u64>,
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let mut files = Vec::new();
    for a in &args {
        logs(a, &mut files);
    }
    // Oldest first, so the board sees launches in order.
    files.sort_by_key(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
    println!("{} log file(s)", files.len());
    let r = Redact::new();
    let mut t = Tally::default();
    let mut board = Board::default();
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else {
            println!("  (one file could not be read)");
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for raw in text.lines() {
            t.lines += 1;
            let Some(l) = gc_parse::parse_line(raw) else {
                continue;
            };
            if l.kind.starts_with("mission") || l.kind == "session:start" {
                *t.kinds.entry(l.kind.clone()).or_default() += 1;
            }
            match l.kind.as_str() {
                "mission:marker" => {
                    let g = l.str_field("generator").unwrap_or("?").to_string();
                    if gc_parse::mission_type(Some(&g)) == "Hauling" {
                        if let Some(id) = l.str_field("missionId") {
                            t.hauling_markers.insert(id.to_ascii_lowercase());
                        }
                    }
                    *t.generators.entry(g).or_default() += 1;
                }
                "mission:end" => {
                    if let Some(id) = l.str_field("missionId") {
                        t.ended.insert(
                            id.to_ascii_lowercase(),
                            l.str_field("completionType").unwrap_or("?").to_string(),
                        );
                    }
                }
                "mission:objective" => {
                    t.tracked += 1;
                    let text = l.str_field("text").unwrap_or("");
                    if parse::tracked_delivery(text).is_some() {
                        t.tracked_delivery += 1;
                    } else if text.to_ascii_lowercase().contains("scu")
                        || text.to_ascii_lowercase().contains("deliver")
                    {
                        *t.tracked_other.entry(r.shape(text)).or_default() += 1;
                    }
                }
                _ => {}
            }
            match parse::line(&l.raw) {
                Some(Line::Accept(a)) => {
                    t.accept += 1;
                    t.cargo_ids.insert(a.mission_id);
                }
                Some(Line::Deliver(d)) => {
                    t.deliver += 1;
                    t.cargo_ids.insert(d.mission_id);
                }
                Some(Line::Dropoff(_)) => t.dropoff += 1,
                None if parse::looks_like_cargo(&l.raw) => {
                    let tag = l.tag.clone().unwrap_or_default();
                    let rest = l.raw.split_once("> ").map_or(l.raw.as_str(), |x| x.1);
                    *t.unmatched
                        .entry(format!("[{tag}] {}", r.shape(rest)))
                        .or_default() += 1;
                }
                None => {}
            }
            board.apply(&l);
        }
    }

    println!("{} lines read", t.lines);
    println!("\nParser kinds (mission and session):");
    for (k, n) in &t.kinds {
        println!("  {k}: {n}");
    }
    println!("\nCargo rules (the fork's three patterns):");
    println!("  Contract Accepted (hauling or not): {}", t.accept);
    println!("  Deliver x/y SCU objective: {}", t.deliver);
    println!("  Dropoff created: {}", t.dropoff);
    println!("\nMission marker generators (game names, counts):");
    for (g, n) in &t.generators {
        let ty = gc_parse::mission_type(Some(g));
        println!("  {g} -> {ty}: {n}");
    }
    let joined = t.hauling_markers.intersection(&t.cargo_ids).count();
    let cargo_without_marker = t.cargo_ids.difference(&t.hauling_markers).count();
    println!("\nActive-mission check:");
    println!(
        "  missions with a hauling marker: {}",
        t.hauling_markers.len()
    );
    println!("  missions with a cargo line: {}", t.cargo_ids.len());
    println!("  both (marker id equals cargo-line id): {joined}");
    println!("  cargo-line missions with no hauling marker: {cargo_without_marker}");
    let marker_ended = t
        .hauling_markers
        .iter()
        .filter(|id| t.ended.contains_key(*id))
        .count();
    println!("  hauling-marker missions with an end line: {marker_ended}");
    let mut how: BTreeMap<&str, u64> = BTreeMap::new();
    for id in &t.cargo_ids {
        if let Some(c) = t.ended.get(id) {
            *how.entry(c.as_str()).or_default() += 1;
        }
    }
    println!("  cargo-line missions by end type: {how:?}");
    println!("\nTracked objective lines: {}", t.tracked);
    println!("  read as a delivery: {}", t.tracked_delivery);
    for (s, n) in &t.tracked_other {
        println!("  NOT read, mentions SCU/deliver ({n}x): {s}");
    }
    println!(
        "\nCargo-looking lines no rule read ({} shapes):",
        t.unmatched.len()
    );
    for (s, n) in t.unmatched.iter().take(40) {
        println!("  {n}x {s}");
    }

    let r = route::build(&board, None);
    let mut out: BTreeMap<&str, u64> = BTreeMap::new();
    for m in board.missions.values() {
        let k = match m.outcome() {
            Some(Outcome::Completed) => "completed",
            Some(Outcome::Abandoned) => "abandoned",
            Some(Outcome::Failed) => "failed",
            None if board.carried_over(m) => "open, carried over",
            None => "open, this launch",
        };
        *out.entry(k).or_default() += 1;
    }
    println!(
        "\nBoard after the last launch: {} contract(s) {out:?}",
        board.missions.len()
    );
    println!("  launches seen: {}", board.session);
    println!("  details unknown (marker only): {}", r.details_unknown);
    println!("  diagnostics this launch: {:?}", board.diagnostics);
    println!(
        "  tracked place now: {}",
        board
            .tracked
            .as_ref()
            .and_then(|t| t.place.as_deref())
            .is_some()
    );
}
