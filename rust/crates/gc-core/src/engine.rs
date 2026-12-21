//! The live thread: locate the log, seed the monitor from its last 8 MiB,
//! then follow it. Lines are parsed once, applied to the monitor and
//! broadcast. The store is updated by the worker, which this thread wakes
//! at most every `flush_interval` while new lines arrive.

use crate::worker::WorkerMsg;
use crate::{LogLoc, Shared};
use gc_model::{BusMessage, LogRole, ParsedLine};
use gc_tail::{ArchiveReader, Tail, TailEvent, TailOptions, TailStart};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Most tail events handled under one monitor lock.
const DRAIN_MAX: usize = 4096;
/// Seed lines applied under one monitor lock.
const SEED_CHUNK: usize = 2000;
/// While idle the thread wakes this often to notice shutdown. gc-tail's own
/// thread does the file checks; this wake only reads an atomic flag.
const IDLE_WAKE: Duration = Duration::from_millis(500);

pub fn run(sh: Arc<Shared>, worker_tx: Sender<WorkerMsg>) {
    let target = match &sh.cfg.log_path {
        Some(p) => gc_tail::LogTarget {
            file: p.clone(),
            channel: gc_tail::channel_from_path(p),
            source: gc_tail::LogSource::Explicit,
        },
        None => gc_tail::locate(&sh.locate_options()),
    };
    let path = target.file.clone();
    let key = gc_tail::canonical_key(&path);
    let channel = target.channel.or_else(|| gc_tail::channel_from_path(&path));
    *sh.log.write().unwrap_or_else(|e| e.into_inner()) = LogLoc {
        path: Some(path.clone()),
        key: Some(key.clone()),
        channel: channel.clone(),
    };
    sh.lock_monitor().channel = channel;
    {
        let mut files = sh.lock_files();
        if files.is_empty() {
            files.push(crate::corpus::CorpusEntry {
                path: key,
                role: LogRole::Live,
            });
        }
    }
    if sh.stopping() {
        return;
    }

    let seed_end = seed(&sh, &path);
    let start = match seed_end {
        Some(o) => TailStart::Offset(o),
        None => TailStart::Beginning,
    };
    let tail = Tail::open(
        &path,
        TailOptions {
            start,
            role: LogRole::Live,
            poll_interval: sh.tuning.poll_interval,
        },
    );
    let mut open = path.is_file();
    sh.bus.publish(BusMessage::LogStatus {
        path: Some(path.to_string_lossy().to_string()),
        open,
    });
    sh.set_status("STARTED");
    let _ = worker_tx.send(WorkerMsg::Live(path.clone()));

    let mut dirty_since: Option<Instant> = None;
    let mut events: Vec<TailEvent> = Vec::with_capacity(64);
    while !sh.stopping() {
        let wait = match dirty_since {
            Some(t0) => sh.tuning.flush_interval.saturating_sub(t0.elapsed()),
            None => IDLE_WAKE,
        };
        events.clear();
        if let Some(ev) = tail.recv_timeout(wait) {
            events.push(ev);
            while events.len() < DRAIN_MAX {
                match tail.try_recv() {
                    Some(ev) => events.push(ev),
                    None => break,
                }
            }
        }
        if !events.is_empty() {
            let mut restarted = false;
            let mut parsed: Vec<ParsedLine> = Vec::with_capacity(events.len());
            for ev in events.drain(..) {
                match ev {
                    TailEvent::Line(l) => {
                        if let Some(p) = gc_parse::parse_line_current(&l.text) {
                            parsed.push(p);
                        }
                    }
                    TailEvent::Restarted => restarted = true,
                    TailEvent::Error(_) => {}
                }
            }
            if !parsed.is_empty() {
                {
                    let mut m = sh.lock_monitor();
                    for p in &parsed {
                        m.handle(p);
                    }
                }
                let mut out: Vec<BusMessage> = Vec::with_capacity(parsed.len() + 1);
                if !open {
                    open = true;
                    out.push(BusMessage::LogStatus {
                        path: Some(path.to_string_lossy().to_string()),
                        open: true,
                    });
                }
                if sh.bus.has_subscribers() {
                    out.extend(parsed.into_iter().map(BusMessage::LiveEvent));
                }
                sh.bus.publish_all(out);
                dirty_since.get_or_insert_with(Instant::now);
            }
            if restarted {
                sh.bus.publish(BusMessage::LogStatus {
                    path: Some(path.to_string_lossy().to_string()),
                    open: true,
                });
                // Rotation: let the worker settle the old file now.
                let _ = worker_tx.send(WorkerMsg::LiveDirty);
                dirty_since = None;
            }
        }
        if dirty_since.is_some_and(|t0| t0.elapsed() >= sh.tuning.flush_interval) {
            let _ = worker_tx.send(WorkerMsg::LiveDirty);
            dirty_since = None;
        }
    }
    if dirty_since.is_some() {
        let _ = worker_tx.send(WorkerMsg::LiveDirty);
    }
    drop(tail);
}

/// Replay the last `seed_max_bytes` of the live log into the monitor (JS
/// `replayLog` with `SEED_MAX_BYTES`). Returns the offset just after the last
/// complete line read, where the tail starts; `None` if the file is missing.
fn seed(sh: &Shared, path: &Path) -> Option<u64> {
    let st = gc_tail::stat(path).ok()?;
    let max = sh.tuning.seed_max_bytes;
    let start = if max == 0 {
        0
    } else {
        st.size.saturating_sub(max)
    };
    let mut reader = ArchiveReader::open(path, LogRole::Live, start).ok()?;
    let mut skip_first = start > 0;
    let mut chunk: Vec<ParsedLine> = Vec::with_capacity(SEED_CHUNK);
    let flush = |chunk: &mut Vec<ParsedLine>| {
        let mut m = sh.lock_monitor();
        for p in chunk.iter() {
            m.handle(p);
        }
        chunk.clear();
    };
    for line in reader.by_ref() {
        if sh.stopping() {
            break;
        }
        let Ok(line) = line else { break };
        if skip_first {
            // Probably a partial line: the window starts mid-file.
            skip_first = false;
            continue;
        }
        if let Some(p) = gc_parse::parse_line_current(&line.text) {
            chunk.push(p);
        }
        if chunk.len() >= SEED_CHUNK {
            flush(&mut chunk);
        }
    }
    flush(&mut chunk);
    Some(reader.cursor().offset)
}

/// Kinds [`session_context`] keeps, newest of each.
const CONTEXT_KINDS: [&str; 6] = [
    "session:start",
    "player:login",
    "vehicle:control",
    "quantum:select",
    "quantum:route",
    "quantum:arrive",
];

/// See [`crate::Replayer::session_context`]. Looks at the last `max` bytes
/// (0: the whole file), like the monitor's own seed.
pub(crate) fn session_context(path: &Path, max: u64) -> Vec<String> {
    let Ok(st) = gc_tail::stat(path) else {
        return Vec::new();
    };
    let start = if max == 0 {
        0
    } else {
        st.size.saturating_sub(max)
    };
    let Ok(reader) = ArchiveReader::open(path, LogRole::Live, start) else {
        return Vec::new();
    };
    let mut newest: [Option<(usize, String)>; CONTEXT_KINDS.len()] = Default::default();
    // The first line of a window that starts mid-file is probably partial.
    for (n, line) in reader.enumerate().skip(usize::from(start > 0)) {
        let Ok(line) = line else { break };
        let Some(p) = gc_parse::parse_line_current(&line.text) else {
            continue;
        };
        let Some(k) = CONTEXT_KINDS.iter().position(|k| *k == p.kind) else {
            continue;
        };
        if p.kind == "session:start" {
            newest = Default::default();
        }
        newest[k] = Some((n, p.raw));
    }
    let mut lines: Vec<(usize, String)> = newest.into_iter().flatten().collect();
    lines.sort_by_key(|(n, _)| *n);
    lines.into_iter().map(|(_, l)| l).collect()
}
