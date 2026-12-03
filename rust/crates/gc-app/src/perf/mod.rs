//! Headless measurement mode: `gc-app --perf-report <file.json>`.
//!
//! Starts the same services the window starts (`assemble`,
//! [`RuntimeConfig::for_app`], [`Runtime::start`]) and drives the same
//! [`Shell`] through a window-less egui context, repainting exactly when the
//! app would (bus wake-ups and egui's own repaint requests, at most 60 frames
//! a second). No window, GPU or Node sidecar (unless `--perf-sidecar`).
//! It then measures, in order:
//!
//! 1. **launch to live feed**: from `main` until the core reports `STARTED`
//!    (live log located and its tail seeded) and the feed holds an item;
//! 2. **history caught up**: until the archive pass (`historySync`) is done;
//! 3. a short settle, then **idle**: CPU and memory over `--perf-idle-secs`
//!    with no new lines;
//! 4. **active**: CPU and memory over `--perf-active-secs` while something
//!    else (the `gc-perf` harness, or the game) appends lines;
//!
//! and writes one JSON report. Progress goes to stdout as `PERF <event>
//! <ms>` lines, so a harness can time them from outside and knows when to
//! append. The report holds no paths or log content: counts, sizes and
//! times only.
//!
//! Archive reads come from `gc_tail::read_stats` (bytes and opens of every
//! non-live log reader in this process); a second launch over an unchanged
//! archive should show zero.

pub mod procstat;

use crate::runtime::{Runtime, RuntimeConfig, SidecarMode, Waker};
use crate::settings::{self, AppSettings};
use crate::{Shell, ShellParts};
use gc_model::{BusMessage, LocalApi};
use gc_screen::Prefs;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Report format version.
pub const SCHEMA: u32 = 1;
/// Frames are at least this far apart (a 60 Hz display).
const MIN_FRAME_GAP: Duration = Duration::from_millis(16);
/// Window size the headless shell lays out for.
const SCREEN: [f32; 2] = [1280.0, 820.0];
/// Longest wait for the live feed before giving up (no log on this machine).
const LIVE_FEED_TIMEOUT: Duration = Duration::from_secs(60);
const SHUTDOWN_BUDGET: Duration = Duration::from_millis(2600);

/// Command-line options of the measurement mode.
#[derive(Debug, Clone, PartialEq)]
pub struct PerfOptions {
    pub report: PathBuf,
    pub settle: Duration,
    pub idle: Duration,
    pub active: Duration,
    pub catchup_timeout: Duration,
    /// Start the Node sidecar as the app would (off: Node is not measured).
    pub sidecar: bool,
}

impl PerfOptions {
    pub fn new(report: PathBuf) -> PerfOptions {
        PerfOptions {
            report,
            settle: Duration::from_secs(5),
            idle: Duration::from_secs(60),
            active: Duration::from_secs(60),
            catchup_timeout: Duration::from_secs(3600),
            sidecar: false,
        }
    }
}

/// `Ok(None)` when `--perf-report` is absent (normal start).
pub fn parse_args(args: &[String]) -> Result<Option<PerfOptions>, String> {
    let Some(i) = args.iter().position(|a| a == "--perf-report") else {
        return Ok(None);
    };
    let report = args
        .get(i + 1)
        .filter(|v| !v.starts_with("--"))
        .ok_or("--perf-report needs a file path")?;
    let mut o = PerfOptions::new(PathBuf::from(report));
    let mut it = args.iter().enumerate();
    while let Some((j, a)) = it.next() {
        if j == i || j == i + 1 || !a.starts_with("--perf-") {
            continue;
        }
        if a == "--perf-sidecar" {
            o.sidecar = true;
            continue;
        }
        let v = it
            .next()
            .map(|(_, v)| v)
            .ok_or_else(|| format!("{a} needs a number of seconds"))?;
        let secs: f64 = v
            .parse()
            .ok()
            .filter(|s: &f64| s.is_finite() && *s >= 0.0)
            .ok_or_else(|| format!("{a}: not a number of seconds: {v}"))?;
        let d = Duration::from_secs_f64(secs);
        match a.as_str() {
            "--perf-settle-secs" => o.settle = d,
            "--perf-idle-secs" => o.idle = d,
            "--perf-active-secs" => o.active = d,
            "--perf-catchup-timeout-secs" => o.catchup_timeout = d,
            _ => return Err(format!("unknown option {a}")),
        }
    }
    Ok(Some(o))
}

fn say(t0: Instant, event: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "PERF {event} {}", t0.elapsed().as_millis());
    let _ = out.flush();
}

fn mb(b: u64) -> f64 {
    (b as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// When the next frame is due (`None`: no repaint requested).
#[derive(Default)]
struct Repaint {
    due: Mutex<Option<Instant>>,
    cv: Condvar,
}

impl Repaint {
    fn request(&self, delay: Duration) {
        let at = Instant::now() + delay;
        let mut g = self.due.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none_or(|d| at < d) {
            *g = Some(at);
            self.cv.notify_all();
        }
    }
}

/// Bus traffic seen by the measurement's own subscriber.
#[derive(Default)]
struct BusCounts {
    live: AtomicU64,
    history: AtomicU64,
}

/// CPU and memory over one phase.
#[derive(Debug, Default, Clone)]
struct Phase {
    secs: f64,
    cpu_secs: f64,
    rss: Vec<u64>,
    max_sample_pct: f64,
    frames: u64,
    live_lines: u64,
}

impl Phase {
    fn to_json(&self, cpus: f64) -> Value {
        let one_core = if self.secs > 0.0 {
            self.cpu_secs / self.secs * 100.0
        } else {
            0.0
        };
        let mut sorted = self.rss.clone();
        sorted.sort_unstable();
        let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0);
        json!({
            "secs": round2(self.secs),
            "cpu_pct": round2(one_core / cpus),
            "cpu_pct_one_core": round2(one_core),
            "max_sample_cpu_pct": round2(self.max_sample_pct / cpus),
            "rss_median_mb": mb(median),
            "rss_max_mb": mb(sorted.last().copied().unwrap_or(0)),
            "frames": self.frames,
            "live_lines_seen": self.live_lines,
        })
    }
}

struct Probe {
    t0: Instant,
    opts: PerfOptions,
    local: Arc<dyn LocalApi>,
    frames: Arc<AtomicU64>,
    bus: Arc<BusCounts>,
    cpus: f64,
}

impl Probe {
    fn sample(&self) -> procstat::Sample {
        procstat::sample().unwrap_or_default()
    }

    /// Sample once a second for `len`; between `start` and `end` events.
    fn phase(&self, len: Duration, start: &str, end: &str) -> Phase {
        say(self.t0, start);
        let f0 = self.frames.load(Ordering::Relaxed);
        let l0 = self.bus.live.load(Ordering::Relaxed);
        let t_start = Instant::now();
        let s_start = self.sample();
        let mut prev = (t_start, s_start);
        let mut p = Phase::default();
        while t_start.elapsed() < len {
            let left = len.saturating_sub(t_start.elapsed());
            std::thread::sleep(left.min(Duration::from_secs(1)));
            let (now, s) = (Instant::now(), self.sample());
            let dt = now.duration_since(prev.0).as_secs_f64();
            if dt > 0.0 {
                let pct = (s.cpu_secs - prev.1.cpu_secs) / dt * 100.0;
                p.max_sample_pct = p.max_sample_pct.max(pct);
            }
            p.rss.push(s.rss_bytes);
            prev = (now, s);
        }
        p.secs = t_start.elapsed().as_secs_f64();
        p.cpu_secs = (prev.1.cpu_secs - s_start.cpu_secs).max(0.0);
        p.frames = self.frames.load(Ordering::Relaxed) - f0;
        p.live_lines = self.bus.live.load(Ordering::Relaxed) - l0;
        say(self.t0, end);
        p
    }

    fn live_feed_ready(&self) -> bool {
        let started = self
            .local
            .status()
            .ok()
            .is_some_and(|v| v["data"]["status"] == "STARTED");
        started
            && self
                .local
                .feed(Some(1))
                .ok()
                .is_some_and(|v| v["items"].as_array().is_some_and(|a| !a.is_empty()))
    }

    fn history(&self) -> Value {
        self.local
            .monitor(Some(1))
            .map(|v| v["historySync"].clone())
            .unwrap_or(Value::Null)
    }

    fn run(self) -> Value {
        let begin = self.sample();
        // 1. Live feed.
        let mut live_ms = None;
        let deadline = Instant::now() + LIVE_FEED_TIMEOUT;
        while Instant::now() < deadline {
            if self.live_feed_ready() {
                live_ms = Some(self.t0.elapsed().as_millis() as u64);
                say(self.t0, "live-feed-ready");
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if live_ms.is_none() {
            say(self.t0, "live-feed-missing");
        }
        // 2. History.
        let mut caught_ms = None;
        let deadline = Instant::now() + self.opts.catchup_timeout;
        let mut sync = Value::Null;
        while Instant::now() < deadline {
            sync = self.history();
            if sync["status"] == "done" {
                caught_ms = Some(self.t0.elapsed().as_millis() as u64);
                say(self.t0, "history-caught-up");
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if caught_ms.is_none() {
            say(self.t0, "history-timeout");
        }
        let reads_at_catchup = gc_tail::read_stats();
        let after_catchup = self.sample();
        // 3. Settle, idle, active.
        std::thread::sleep(self.opts.settle);
        let idle = self.phase(self.opts.idle, "idle-start", "idle-end");
        let active = if self.opts.active.is_zero() {
            None
        } else {
            Some(self.phase(self.opts.active, "active-start", "active-end"))
        };
        let end = self.sample();
        let reads = gc_tail::read_stats();
        let mut steady: Vec<u64> = idle.rss.clone();
        if let Some(a) = &active {
            steady.extend(&a.rss);
        }
        json!({
            "schema": SCHEMA,
            "app": "gc-app",
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "logical_cpus": self.cpus,
            "launch": {
                "live_feed_ms": live_ms,
                "history_caught_up_ms": caught_ms,
                "history_files": sync["files"],
                "history_lines": sync["lines"],
                "history_error": sync.get("error").cloned().unwrap_or(Value::Null),
            },
            "reads": {
                "archive_opens": reads.archive_opens,
                "archive_bytes": reads.archive_bytes,
                "live_opens": reads.live_opens,
                "live_bytes": reads.live_bytes,
                "archive_bytes_at_catchup": reads_at_catchup.archive_bytes,
                "process_read_bytes": end.read_bytes,
                "process_read_bytes_before_start": begin.read_bytes,
            },
            "memory": {
                "peak_rss_mb": mb(end.peak_rss_bytes),
                "rss_after_catchup_mb": mb(after_catchup.rss_bytes),
                "steady_rss_mb": mb(steady.iter().copied().max().unwrap_or(0)),
                "end_rss_mb": mb(end.rss_bytes),
            },
            "idle": idle.to_json(self.cpus),
            "active": active.map(|a| a.to_json(self.cpus)),
            "ui": {
                "frames": self.frames.load(Ordering::Relaxed),
                "headless": true,
            },
            "bus": {
                "live_events": self.bus.live.load(Ordering::Relaxed),
                "history_updates": self.bus.history.load(Ordering::Relaxed),
            },
            "cpu_secs_total": round2(end.cpu_secs),
        })
    }
}

fn write_report(path: &std::path::Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(v).map_err(std::io::Error::other)?,
    )?;
    std::fs::rename(&tmp, path)
}

/// Run the measurement; returns the process exit code.
pub fn run(t0: Instant, opts: PerfOptions) -> i32 {
    let data_dir = settings::data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let app_settings = AppSettings::load(&data_dir);
    let prefs = Prefs::from_map(settings::load_prefs(&data_dir));

    let ctx = egui::Context::default();
    let repaint = Arc::new(Repaint::default());
    {
        let r = Arc::clone(&repaint);
        ctx.set_request_repaint_callback(move |info| {
            if info.viewport_id == egui::ViewportId::ROOT {
                r.request(info.delay);
            }
        });
    }
    let main_ctx = ctx.clone();
    let waker_main: Arc<dyn Fn() + Send + Sync> =
        Arc::new(move || main_ctx.request_repaint_of(egui::ViewportId::ROOT));
    let waker = Waker {
        main: Arc::clone(&waker_main),
        overlay: Arc::new(|| {}),
    };

    let t_assemble = Instant::now();
    let (registry, observers, feeds) = crate::assemble(&data_dir);
    let assemble_ms = t_assemble.elapsed().as_millis() as u64;
    let mut cfg = RuntimeConfig::for_app(&data_dir, &app_settings);
    cfg.core.observers = observers;
    cfg.feeds = Some(feeds);
    if !opts.sidecar {
        cfg.sidecar = SidecarMode::Disabled("performance run".into());
    }
    let t_runtime = Instant::now();
    let (rt, started) = match Runtime::start(cfg, waker) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("gc-app: could not start: {e}");
            return 1;
        }
    };
    let runtime_start_ms = t_runtime.elapsed().as_millis() as u64;
    let local = Arc::clone(&started.local);
    let bus = Arc::new(BusCounts::default());
    {
        let rx = local.subscribe();
        let b = Arc::clone(&bus);
        let _ = std::thread::Builder::new()
            .name("gc-perf-bus".into())
            .spawn(move || {
                for m in rx {
                    match m {
                        BusMessage::LiveEvent(_) => b.live.fetch_add(1, Ordering::Relaxed),
                        BusMessage::HistoryUpdated(_) => b.history.fetch_add(1, Ordering::Relaxed),
                        _ => 0,
                    };
                }
            });
    }
    // Voice is attached as in the window (out of voice its thread waits).
    let voice = crate::voice::app_voice(started.voice_remote, Arc::clone(&waker_main));
    let mut shell = Shell::new(ShellParts {
        registry,
        local: started.local,
        remote: started.remote,
        prefs,
        settings: app_settings,
        data_dir,
        events: started.events,
        host: started.host,
        sidecar: started.sidecar,
        overlay: Some(started.overlay),
    });
    shell.attach_voice(voice);

    let startup = json!({
        "assemble_ms": assemble_ms,
        "runtime_start_ms": runtime_start_ms,
        "shell_ready_ms": t0.elapsed().as_millis() as u64,
    });
    let frames = Arc::new(AtomicU64::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let (report_tx, report_rx) = mpsc::channel::<Value>();
    let probe = Probe {
        t0,
        opts: opts.clone(),
        local,
        frames: Arc::clone(&frames),
        bus,
        cpus: std::thread::available_parallelism()
            .map(|n| n.get() as f64)
            .unwrap_or(1.0),
    };
    {
        let done = Arc::clone(&done);
        let repaint = Arc::clone(&repaint);
        let _ = std::thread::Builder::new()
            .name("gc-perf-probe".into())
            .spawn(move || {
                let v = probe.run();
                let _ = report_tx.send(v);
                done.store(true, Ordering::Release);
                repaint.cv.notify_all();
            });
    }

    // The UI loop: draw when a repaint is due, as eframe would.
    repaint.request(Duration::ZERO);
    let start = Instant::now();
    let mut last_frame: Option<Instant> = None;
    while !done.load(Ordering::Acquire) {
        {
            let mut due = repaint.due.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if done.load(Ordering::Acquire) {
                    break;
                }
                let now = Instant::now();
                match *due {
                    Some(at) if at <= now => break,
                    Some(at) => {
                        due = repaint
                            .cv
                            .wait_timeout(due, at - now)
                            .map(|(g, _)| g)
                            .unwrap_or_else(|e| e.into_inner().0);
                    }
                    None => {
                        due = repaint.cv.wait(due).unwrap_or_else(|e| e.into_inner());
                    }
                }
            }
            if done.load(Ordering::Acquire) {
                break;
            }
            *due = None;
        }
        if let Some(t) = last_frame {
            let gap = t.elapsed();
            if gap < MIN_FRAME_GAP {
                std::thread::sleep(MIN_FRAME_GAP - gap);
            }
        }
        last_frame = Some(Instant::now());
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(SCREEN[0], SCREEN[1]),
            )),
            time: Some(start.elapsed().as_secs_f64()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| shell.ui(ui));
        // No GPU: texture uploads are dropped (a window would apply them).
        out.textures_delta.clear();
        let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
        frames.fetch_add(1, Ordering::Relaxed);
    }

    let report = report_rx.recv().ok();
    drop(shell);
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("gc-app-shutdown".into())
        .spawn(move || {
            rt.shutdown();
            let _ = tx.send(());
        });
    let stopped = rx.recv_timeout(SHUTDOWN_BUDGET).is_ok();
    let Some(mut report) = report else {
        eprintln!("gc-app: the measurement thread ended without a report");
        return 1;
    };
    report["shutdown_clean"] = Value::Bool(stopped);
    report["startup"] = startup;
    match write_report(&opts.report, &report) {
        Ok(()) => {
            say(t0, "report-written");
            0
        }
        Err(e) => {
            eprintln!("gc-app: could not write the report: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn parses_options() {
        assert_eq!(parse_args(&args("gc-app")).unwrap(), None);
        let o = parse_args(&args(
            "gc-app --perf-report r.json --perf-idle-secs 2 --perf-active-secs 0.5 --perf-sidecar",
        ))
        .unwrap()
        .unwrap();
        assert_eq!(o.report, PathBuf::from("r.json"));
        assert_eq!(o.idle, Duration::from_secs(2));
        assert_eq!(o.active, Duration::from_millis(500));
        assert_eq!(o.settle, Duration::from_secs(5));
        assert!(o.sidecar);
        assert!(parse_args(&args("gc-app --perf-report")).is_err());
        assert!(parse_args(&args("gc-app --perf-report r.json --perf-idle-secs x")).is_err());
        assert!(parse_args(&args("gc-app --perf-report r.json --perf-nope 1")).is_err());
    }

    #[test]
    fn phase_json_normalises_by_cpus() {
        let p = Phase {
            secs: 10.0,
            cpu_secs: 0.4,
            rss: vec![3 << 20, 1 << 20, 2 << 20],
            max_sample_pct: 8.0,
            frames: 3,
            live_lines: 7,
        };
        let v = p.to_json(4.0);
        assert_eq!(v["cpu_pct_one_core"], 4.0);
        assert_eq!(v["cpu_pct"], 1.0);
        assert_eq!(v["max_sample_cpu_pct"], 2.0);
        assert_eq!(v["rss_median_mb"], 2.0);
        assert_eq!(v["rss_max_mb"], 3.0);
    }
}
