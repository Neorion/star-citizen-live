//! Rule checker: which of the app's line rules still match a game's logs,
//! read only.
//!
//! ```text
//! cargo run -p gc-cargo --example rule_check -- <LIVE folder or log>... [--all-builds]
//! ```
//!
//! A folder is read as a game folder: its `Game.log` plus every `*.log` in
//! `logbackups`. Logs over 50 MB are skipped (one January log is 557 MB).
//! For each game branch (and, for 5.x branches, each build) it prints:
//!
//! - matched lines per `gc-parse` rule (`kind`, with `action` or `phase`
//!   when two rules share a kind), and per reading in `gc_parse::current`
//!   (lines the JavaScript parser does not read);
//! - matched lines per `gc-cargo` hauling pattern and `gc-travel` quantum
//!   pattern;
//! - counts for a list of watched markers (lines new in 5.0 and others the
//!   5.0 plan asked about);
//! - line tags that no `gc-parse` rule reads, with counts, and which of
//!   them appear in no other branch.
//!
//! It prints counts and tag names only, never line text, ids, names or
//! paths. Digits in tag names are replaced by `N`. The logs are never
//! written to.

use gc_cargo::parse::{self as cargo, Line};
use gc_travel::parse::{self as travel, QtLine};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 50 * 1024 * 1024;
/// Header lines read to find the branch and build.
const HEADER_LINES: usize = 400;

/// Substrings counted per group, whatever rule reads them.
const WATCH: &[&str] = &[
    "<Vehicle Destroyed>",
    "<Vehicle Destruction>",
    "<Actor Death>",
    "<Legacy login response>",
    "<CLoginSession>",
    "<AccountLoginCharacterStatus_Character>",
    "<Join PU>",
    "BackupNameAttachment",
    "<RequestLocationInventory>",
    "Entered Monitored Space",
    "Exited Monitored Space",
    "ClearDriver",
    "SetVehicleSpawningInformations",
    "body_01_noMagicPocket",
    "<Player entered carriage>",
    "<Player exited carriage>",
    "<Claim request sent>",
    "<Deliver request sent>",
    "<RmTokenResponseClaim>",
    "<RmTokenResponseDeliver>",
    "CWarehouseManager::PlayerExitedLocation",
    "CHubClient",
    "<Carryable PickUp Request>",
    "CMapDisplayStarMap::PopulateQuantumPath",
    "Population Manager Stats",
    "CInsuranceComponent::ResolveInsurancePromise",
    "VehicleListQuery Future Resolved",
    "GameTelemetry",
    "Contract Accepted:",
    "<ObjectiveUpserted>",
    "CreateMarker",
    "<EndMission>",
    "SCU of",
    "objective_id pickup_",
    "in grid of nyx1",
];

#[derive(Default)]
struct Group {
    files: u64,
    lines: u64,
    builds: BTreeSet<String>,
    rules: BTreeMap<String, u64>,
    current: BTreeMap<String, u64>,
    cargo: BTreeMap<&'static str, u64>,
    travel: BTreeMap<&'static str, u64>,
    watch: BTreeMap<&'static str, u64>,
    unread: BTreeMap<String, u64>,
}

fn game_logs(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let g = p.join("Game.log");
        if g.is_file() {
            out.push(g);
        }
        let b = p.join("logbackups");
        let dir = if b.is_dir() { b } else { p.to_path_buf() };
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let f = e.path();
                if f.extension().is_some_and(|x| x.eq_ignore_ascii_case("log"))
                    && f.file_name().is_some_and(|n| n != "Game.log")
                {
                    out.push(f);
                }
            }
        }
    } else if p.is_file() {
        out.push(p.to_path_buf());
    }
}

/// Text between `start` and the next `end`, after the first `start`.
fn between<'a>(s: &'a str, start: &str, end: char) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let rest = &s[i..];
    Some(rest[..rest.find(end)?].trim())
}

/// `(branch, build)` from the first lines of a log.
fn header(path: &Path) -> (String, String) {
    let (mut branch, mut build) = (None, None);
    if let Ok(f) = std::fs::File::open(path) {
        let mut rd = BufReader::new(f.take(1 << 20));
        let mut buf = Vec::new();
        for _ in 0..HEADER_LINES {
            buf.clear();
            if rd.read_until(b'\n', &mut buf).unwrap_or(0) == 0 {
                break;
            }
            let l = String::from_utf8_lossy(&buf);
            if build.is_none() {
                build = between(&l, "Build(", ')').map(str::to_string);
            }
            if branch.is_none() {
                branch = between(&l, "> Branch: ", '\n')
                    .map(|b| b.split_whitespace().next().unwrap_or("").to_string());
            }
            if branch.is_some() && build.is_some() {
                break;
            }
        }
    }
    let name_build = path
        .file_name()
        .and_then(|n| between(&n.to_string_lossy(), "Build(", ')').map(str::to_string));
    (
        branch.unwrap_or_else(|| "unknown-branch".into()),
        build.or(name_build).unwrap_or_else(|| "unknown".into()),
    )
}

/// A tag name safe to print: digits become `N`, kept short.
fn tag_name(t: &str) -> String {
    let mut out = String::new();
    let mut last_n = false;
    for c in t.chars().take(80) {
        if c.is_ascii_digit() {
            if !last_n {
                out.push('N');
            }
            last_n = true;
        } else {
            out.push(c);
            last_n = false;
        }
    }
    out
}

fn rule_label(p: &gc_model::ParsedLine) -> String {
    let sub = p.str_field("action").or_else(|| p.str_field("phase"));
    match sub {
        Some(s) if p.kind != "inventory:personal" => format!("{} ({s})", p.kind),
        _ => p.kind.clone(),
    }
}

fn scan(path: &Path, g: &mut Group) {
    let Ok(f) = std::fs::File::open(path) else {
        return;
    };
    let mut rd = BufReader::new(f);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match rd.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let raw = String::from_utf8_lossy(&buf);
        let raw = raw.trim_end_matches(['\r', '\n']);
        if raw.trim().is_empty() {
            continue;
        }
        g.lines += 1;
        for w in WATCH {
            if raw.contains(w) {
                *g.watch.entry(w).or_default() += 1;
            }
        }
        let Some(p) = gc_parse::parse_line(raw) else {
            continue;
        };
        if p.kind == "log:notice" {
            if let Some(c) = gc_parse::current::read(&p) {
                *g.current.entry(rule_label(&c)).or_default() += 1;
            } else if let Some(t) = &p.tag {
                *g.unread.entry(tag_name(t)).or_default() += 1;
            }
        } else if p.kind != "log:raw" {
            *g.rules.entry(rule_label(&p)).or_default() += 1;
        }
        let c = match cargo::line(raw) {
            Some(Line::Accept(_)) => Some("accept (Contract Accepted)"),
            Some(Line::Deliver(_)) => Some("deliver (N SCU of ...)"),
            Some(Line::Dropoff(_)) => Some("dropoff marker"),
            Some(Line::Objective(_)) => Some("objective state"),
            None => None,
        };
        if let Some(c) = c {
            *g.cargo.entry(c).or_default() += 1;
        }
        let q = match travel::read(raw) {
            Some(QtLine::Selected { .. }) => Some("selected"),
            Some(QtLine::Route { .. }) => Some("route"),
            Some(QtLine::Arrived { .. }) => Some("arrived"),
            None => None,
        };
        if let Some(q) = q {
            *g.travel.entry(q).or_default() += 1;
        }
    }
}

fn print_counts<K: std::fmt::Display>(title: &str, m: &BTreeMap<K, u64>) {
    println!("  {title}:");
    if m.is_empty() {
        println!("    (none)");
    }
    for (k, n) in m {
        println!("    {n:>8}  {k}");
    }
}

fn main() {
    let mut all_builds = false;
    let mut files = Vec::new();
    for a in std::env::args().skip(1) {
        if a == "--all-builds" {
            all_builds = true;
            continue;
        }
        game_logs(Path::new(&a), &mut files);
    }
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut skipped = 0u64;
    for f in &files {
        if std::fs::metadata(f).map(|m| m.len()).unwrap_or(0) > MAX_BYTES {
            skipped += 1;
            continue;
        }
        let (branch, build) = header(f);
        let key = if all_builds || branch.starts_with("sc-alpha-5") {
            format!("{branch} build {build}")
        } else {
            branch
        };
        let g = groups.entry(key).or_default();
        g.files += 1;
        g.builds.insert(build);
        scan(f, g);
    }
    println!(
        "{} log file(s) read, {skipped} skipped (over 50 MB)",
        files.len() as u64 - skipped
    );
    // Tag -> groups it appears in, for "only in this group".
    let mut tag_groups: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (k, g) in &groups {
        for t in g.unread.keys() {
            tag_groups.entry(t).or_default().insert(k);
        }
    }
    let all_rules: Vec<String> = {
        let mut v: Vec<String> = gc_parse::rules()
            .iter()
            .map(|r| r.kind.to_string())
            .collect();
        v.dedup();
        v
    };
    for (k, g) in &groups {
        println!();
        println!("== {k}: {} file(s), {} lines", g.files, g.lines);
        let builds: Vec<&str> = g.builds.iter().map(String::as_str).collect();
        println!("  builds: {}", builds.join(", "));
        print_counts("gc-parse rules (matched lines)", &g.rules);
        let silent: Vec<&str> = all_rules
            .iter()
            .filter(|r| {
                !g.rules
                    .keys()
                    .any(|k| k == *r || k.starts_with(&format!("{r} (")))
            })
            .map(String::as_str)
            .collect();
        println!("  gc-parse rules with no match: {}", silent.join(", "));
        print_counts(
            "gc_parse::current readings (lines the JS parser does not read)",
            &g.current,
        );
        print_counts("gc-cargo hauling patterns", &g.cargo);
        print_counts("gc-travel quantum patterns", &g.travel);
        print_counts("watched markers (lines containing)", &g.watch);
        let mut top: Vec<(&String, &u64)> = g.unread.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        println!(
            "  tags no gc-parse rule reads: {} distinct; top 40:",
            top.len()
        );
        for (t, n) in top.iter().take(40) {
            println!("    {n:>8}  <{t}>");
        }
        let only: Vec<(&String, &u64)> = top
            .iter()
            .filter(|(t, _)| tag_groups.get(t.as_str()).is_some_and(|s| s.len() == 1))
            .copied()
            .collect();
        println!(
            "  of those, seen in no other group: {}; top 40:",
            only.len()
        );
        for (t, n) in only.iter().take(40) {
            println!("    {n:>8}  <{t}>");
        }
    }
}
