//! `gc-perf gen` writes a synthetic log archive; `gc-perf run` measures
//! `gc-app` against it. See the crate docs and `--help`.

use gc_perf::corpus::{self, CorpusSpec};
use gc_perf::drive::{self, DriveOptions};
use gc_perf::parse_size;
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
gc-perf gen --out <dir> [--size 1GiB] [--live-size 40MiB] [--backup-size 32MiB]
            [--seed 1] [--event-permille 10]
    Write a synthetic Star Citizen log archive under <dir>/StarCitizen/LIVE
    (Game.log plus logbackups/*.log). Placeholder names and ids only.

gc-perf run --app <gc-app> --corpus <dir> --data <empty dir> --out <report.json>
            [--launches 2] [--settle-secs 5] [--idle-secs 60] [--active-secs 60]
            [--catchup-timeout-secs 3600] [--rate 20] [--burst 300]
            [--burst-every-secs 15] [--seed 1] [--label text] [--check]
    Launch gc-app in its measurement mode against the corpus (same data
    folder each time), append lines while it measures its active phase,
    write the merged JSON report and print a target table. With --check the
    exit code is 1 when a target is missed.
";

fn take(args: &mut Vec<String>, flag: &str) -> Option<String> {
    let i = args.iter().position(|a| a == flag)?;
    if i + 1 >= args.len() {
        return None;
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Some(v)
}

fn flag(args: &mut Vec<String>, flag: &str) -> bool {
    match args.iter().position(|a| a == flag) {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    }
}

fn num<T: std::str::FromStr>(args: &mut Vec<String>, f: &str, default: T) -> Result<T, String> {
    match take(args, f) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| format!("{f}: not a number: {v}")),
    }
}

fn size(args: &mut Vec<String>, f: &str, default: u64) -> Result<u64, String> {
    match take(args, f) {
        None => Ok(default),
        Some(v) => parse_size(&v).ok_or(format!("{f}: not a size: {v}")),
    }
}

fn gen(mut args: Vec<String>) -> Result<(), String> {
    let out = take(&mut args, "--out").ok_or("--out is required")?;
    let d = CorpusSpec::default();
    let spec = CorpusSpec {
        total_bytes: size(&mut args, "--size", d.total_bytes)?,
        live_bytes: size(&mut args, "--live-size", d.live_bytes)?,
        backup_bytes: size(&mut args, "--backup-size", d.backup_bytes)?,
        seed: num(&mut args, "--seed", d.seed)?,
        event_permille: num(&mut args, "--event-permille", d.event_permille)?,
    };
    if let Some(a) = args.first() {
        return Err(format!("unknown argument {a}"));
    }
    let t = std::time::Instant::now();
    let sum = corpus::generate(&PathBuf::from(out), &spec).map_err(|e| e.to_string())?;
    let mut v = sum.to_json();
    v["seconds"] = serde_json::json!((t.elapsed().as_secs_f64() * 10.0).round() / 10.0);
    println!("{v}");
    Ok(())
}

fn run(mut args: Vec<String>) -> Result<bool, String> {
    let app = take(&mut args, "--app").ok_or("--app is required")?;
    let corpus = take(&mut args, "--corpus").ok_or("--corpus is required")?;
    let data = take(&mut args, "--data").ok_or("--data is required")?;
    let out = PathBuf::from(take(&mut args, "--out").ok_or("--out is required")?);
    let check = flag(&mut args, "--check");
    let mut o = DriveOptions::new(app.into(), corpus.into(), data.into());
    o.launches = num(&mut args, "--launches", o.launches)?;
    o.settle_secs = num(&mut args, "--settle-secs", o.settle_secs)?;
    o.idle_secs = num(&mut args, "--idle-secs", o.idle_secs)?;
    o.active_secs = num(&mut args, "--active-secs", o.active_secs)?;
    o.catchup_timeout_secs = num(&mut args, "--catchup-timeout-secs", o.catchup_timeout_secs)?;
    o.lines_per_sec = num(&mut args, "--rate", o.lines_per_sec)?;
    o.burst_lines = num(&mut args, "--burst", o.burst_lines)?;
    o.burst_every_secs = num(&mut args, "--burst-every-secs", o.burst_every_secs)?;
    o.seed = num(&mut args, "--seed", o.seed)?;
    o.label = take(&mut args, "--label");
    if let Some(a) = args.first() {
        return Err(format!("unknown argument {a}"));
    }
    let report = drive::run(&o).map_err(|e| e.to_string())?;
    if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&out, body).map_err(|e| e.to_string())?;
    print!("{}", drive::summary(&report));
    Ok(!check || report["pass"] == true)
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let cmd = args.remove(0);
    let r = match cmd.as_str() {
        "gen" => gen(args).map(|()| true),
        "run" => run(args),
        other => Err(format!("unknown command {other}\n\n{HELP}")),
    };
    match r {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("gc-perf: {e}");
            ExitCode::from(2)
        }
    }
}
