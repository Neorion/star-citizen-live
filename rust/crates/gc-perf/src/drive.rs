//! Launches `gc-app --perf-report` against a corpus, appends lines during
//! its active phase, and merges the per-launch reports.
//!
//! Each launch gets the same data folder (through `GC_DATA_DIR`), so the
//! second launch starts from what the first stored: that is the "no archive
//! re-read at launch" check. The data folder must start empty; the harness
//! writes `app-settings.json` there pointing the app at the corpus's live
//! log, with the sidecar off and the web server on a free port.

use crate::corpus::{self, Appender};
use crate::targets;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct DriveOptions {
    /// The `gc-app` executable.
    pub app: PathBuf,
    /// Folder holding a corpus written by [`corpus::generate`].
    pub corpus: PathBuf,
    /// The app's data folder (must be empty or missing).
    pub data: PathBuf,
    pub launches: usize,
    pub settle_secs: f64,
    pub idle_secs: f64,
    pub active_secs: f64,
    pub catchup_timeout_secs: f64,
    /// Steady append rate while the app is in its active phase.
    pub lines_per_sec: f64,
    /// Extra lines written at once every `burst_every_secs` (0: none).
    pub burst_lines: usize,
    pub burst_every_secs: f64,
    pub seed: u64,
    pub label: Option<String>,
}

impl DriveOptions {
    pub fn new(app: PathBuf, corpus: PathBuf, data: PathBuf) -> DriveOptions {
        DriveOptions {
            app,
            corpus,
            data,
            launches: 2,
            settle_secs: 5.0,
            idle_secs: 60.0,
            active_secs: 60.0,
            catchup_timeout_secs: 3600.0,
            lines_per_sec: 20.0,
            burst_lines: 300,
            burst_every_secs: 15.0,
            seed: 1,
            label: None,
        }
    }
}

/// Size of the corpus on disk: (backups, backup bytes, live bytes).
pub fn corpus_size(root: &Path) -> (u64, u64, u64) {
    let dir = corpus::channel_dir(root).join("logbackups");
    let (mut n, mut bytes) = (0u64, 0u64);
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("log")) {
                n += 1;
                bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    let live = std::fs::metadata(corpus::live_log(root))
        .map(|m| m.len())
        .unwrap_or(0);
    (n, bytes, live)
}

fn prepare_data(o: &DriveOptions, live: &Path) -> io::Result<()> {
    if o.data.exists()
        && std::fs::read_dir(&o.data)
            .map(|mut d| d.next().is_some())
            .unwrap_or(true)
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the data folder is not empty; the first launch must start from nothing",
        ));
    }
    std::fs::create_dir_all(&o.data)?;
    let settings = json!({
        "logPath": live.to_string_lossy(),
        "sidecar": false,
        "serverPort": 0,
    });
    std::fs::write(
        o.data.join("app-settings.json"),
        serde_json::to_vec_pretty(&settings).map_err(io::Error::other)?,
    )
}

/// Appends at the configured rate until `stop`.
fn append_loop(
    o: &DriveOptions,
    mut app: Appender,
    stop: &AtomicBool,
    lines: &AtomicU64,
    bytes: &AtomicU64,
) {
    let tick = Duration::from_millis(100);
    let per_tick = o.lines_per_sec * tick.as_secs_f64();
    let mut owed = 0.0f64;
    let start = Instant::now();
    let mut next_burst = (o.burst_lines > 0 && o.burst_every_secs > 0.0)
        .then(|| start + Duration::from_secs_f64(o.burst_every_secs));
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(tick);
        owed += per_tick;
        let mut n = owed.floor() as usize;
        owed -= n as f64;
        if let Some(at) = next_burst {
            if Instant::now() >= at {
                n += o.burst_lines;
                next_burst = Some(at + Duration::from_secs_f64(o.burst_every_secs));
            }
        }
        if n == 0 {
            continue;
        }
        match app.append(n) {
            Ok(b) => {
                lines.fetch_add(n as u64, Ordering::Relaxed);
                bytes.fetch_add(b, Ordering::Relaxed);
            }
            Err(e) => eprintln!("gc-perf: append failed: {e}"),
        }
    }
}

/// One launch: spawn, follow its `PERF` lines, append during the active
/// phase, then read its report and add the outside timings.
fn launch(o: &DriveOptions, n: usize, live: &Path) -> io::Result<Value> {
    let report = o.data.join(format!("perf-launch-{n}.json"));
    let _ = std::fs::remove_file(&report);
    let f = |x: f64| format!("{x}");
    let spawned = Instant::now();
    let mut child = Command::new(&o.app)
        .arg("--perf-report")
        .arg(&report)
        .args(["--perf-settle-secs", &f(o.settle_secs)])
        .args(["--perf-idle-secs", &f(o.idle_secs)])
        .args(["--perf-active-secs", &f(o.active_secs)])
        .args(["--perf-catchup-timeout-secs", &f(o.catchup_timeout_secs)])
        .env("GC_DATA_DIR", &o.data)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no stdout"))?;
    let (tx, rx) = mpsc::channel::<(Instant, String)>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if tx.send((Instant::now(), line)).is_err() {
                break;
            }
        }
    });
    let budget = Duration::from_secs_f64(
        o.catchup_timeout_secs + o.settle_secs + o.idle_secs + o.active_secs + 180.0,
    );
    let mut events = serde_json::Map::new();
    let stop = Arc::new(AtomicBool::new(true));
    let lines = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let mut appender: Option<std::thread::JoinHandle<()>> = None;
    loop {
        if spawned.elapsed() > budget {
            let _ = child.kill();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("launch {n} did not finish within {} s", budget.as_secs()),
            ));
        }
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok((at, line)) => {
                let Some(rest) = line.strip_prefix("PERF ") else {
                    continue;
                };
                let event = rest.split_whitespace().next().unwrap_or("").to_string();
                let ms = at.duration_since(spawned).as_millis() as u64;
                println!("gc-perf: launch {n}: {event} at {ms} ms");
                events.insert(event.clone(), json!(ms));
                match event.as_str() {
                    "active-start" => {
                        stop.store(false, Ordering::Release);
                        let (oo, s, l, b) = (
                            o.clone(),
                            Arc::clone(&stop),
                            Arc::clone(&lines),
                            Arc::clone(&bytes),
                        );
                        let app = Appender::new(live.to_path_buf(), o.seed.wrapping_add(n as u64));
                        appender = Some(std::thread::spawn(move || {
                            append_loop(&oo, app, &s, &l, &b)
                        }));
                    }
                    "active-end" => {
                        stop.store(true, Ordering::Release);
                        if let Some(t) = appender.take() {
                            let _ = t.join();
                        }
                    }
                    _ => {}
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    stop.store(true, Ordering::Release);
    if let Some(t) = appender.take() {
        let _ = t.join();
    }
    let status = child.wait()?;
    let wall_ms = spawned.elapsed().as_millis() as u64;
    let text = std::fs::read_to_string(&report).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("launch {n} wrote no report (exit {status}): {e}"),
        )
    })?;
    let mut v: Value = serde_json::from_str(&text).map_err(io::Error::other)?;
    v["external"] = json!({
        "live_feed_ms": events.get("live-feed-ready"),
        "history_caught_up_ms": events.get("history-caught-up"),
        "wall_ms": wall_ms,
        "exit_code": status.code(),
        "events_ms": events,
    });
    v["appended"] = json!({
        "lines": lines.load(Ordering::Relaxed),
        "bytes": bytes.load(Ordering::Relaxed),
        "lines_per_sec": o.lines_per_sec,
        "burst_lines": o.burst_lines,
        "burst_every_secs": o.burst_every_secs,
    });
    Ok(v)
}

/// Run every launch and merge the reports.
pub fn run(o: &DriveOptions) -> io::Result<Value> {
    let live = corpus::live_log(&o.corpus);
    if !live.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no corpus there (run `gc-perf gen` first)",
        ));
    }
    prepare_data(o, &live)?;
    let (files, backup_bytes, live_bytes) = corpus_size(&o.corpus);
    let mut launches = Vec::new();
    for n in 1..=o.launches.max(1) {
        launches.push(launch(o, n, &live)?);
    }
    let (rows, pass) = targets::evaluate(&launches);
    Ok(json!({
        "schema": 1,
        "label": o.label,
        "machine": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "logical_cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        },
        "corpus": {
            "backups": files,
            "backup_bytes": backup_bytes,
            "live_bytes": live_bytes,
            "total_gib": ((backup_bytes + live_bytes) as f64 / (1u64 << 30) as f64 * 100.0).round() / 100.0,
        },
        "run": {
            "launches": o.launches,
            "settle_secs": o.settle_secs,
            "idle_secs": o.idle_secs,
            "active_secs": o.active_secs,
            "lines_per_sec": o.lines_per_sec,
            "burst_lines": o.burst_lines,
            "burst_every_secs": o.burst_every_secs,
        },
        "launches": launches,
        "targets": rows,
        "pass": pass,
    }))
}

/// A short table of the targets for the console.
pub fn summary(report: &Value) -> String {
    let mut s = String::new();
    s.push_str("target               launch  value          limit   result\n");
    for r in report["targets"].as_array().into_iter().flatten() {
        let value = match &r["value"] {
            Value::Number(n) => format!(
                "{:.2} {}",
                n.as_f64().unwrap_or(0.0),
                r["unit"].as_str().unwrap_or("")
            ),
            Value::Null => "missing".into(),
            v => v.to_string(),
        };
        s.push_str(&format!(
            "{:<20} {:>6}  {:<14} {:<7} {}\n",
            r["target"].as_str().unwrap_or(""),
            r["launch"],
            value,
            r["limit"].to_string().trim_matches('"'),
            if r["pass"] == true { "pass" } else { "FAIL" }
        ));
    }
    s.push_str(if report["pass"] == true {
        "all targets met\n"
    } else {
        "targets missed\n"
    });
    s
}
