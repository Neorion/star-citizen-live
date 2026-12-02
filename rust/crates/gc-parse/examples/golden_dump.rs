//! Prints what the Rust parser makes of the golden fixtures, in the same
//! shape as `golden/gen.js` (`<name>.parse.jsonl`, one object per non-empty
//! line, with its 1-based `line`). Used by `rust/tools/upstream-sync` to show
//! exactly which lines differ between a new upstream JS parser and this port.
//!
//! `cargo run -p gc-parse --example golden_dump -- <fixtures dir> <out dir>`
//!
//! A line the port does not parse is written as `{"line":N,"unparsed":true}`.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(fixtures), Some(out)) = (args.next(), args.next()) else {
        eprintln!("usage: golden_dump <fixtures dir> <out dir>");
        return ExitCode::from(2);
    };
    let (fixtures, out) = (PathBuf::from(fixtures), PathBuf::from(out));
    if let Err(e) = run(&fixtures, &out) {
        eprintln!("golden_dump: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(fixtures: &PathBuf, out: &PathBuf) -> std::io::Result<()> {
    fs::create_dir_all(out)?;
    let mut logs: Vec<PathBuf> = fs::read_dir(fixtures)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "log"))
        .collect();
    logs.sort();
    for log in logs {
        let stem = log.file_stem().unwrap_or_default().to_string_lossy();
        let text = fs::read_to_string(&log)?;
        let mut lines = Vec::new();
        for (i, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.trim().is_empty() {
                continue;
            }
            let n = i as u32 + 1;
            let v = match gc_parse::parse_line(line) {
                Some(mut parsed) => {
                    parsed.line = Some(n);
                    serde_json::to_value(&parsed).map_err(std::io::Error::other)?
                }
                None => serde_json::json!({ "line": n, "unparsed": true }),
            };
            lines.push(v.to_string());
        }
        let mut body = lines.join("\n");
        body.push('\n');
        fs::write(out.join(format!("{stem}.parse.jsonl")), body)?;
    }
    Ok(())
}
