//! The `stability` line observer.
//!
//! - A session is one game launch: it starts at the log's `Log started`
//!   line and is keyed by that line's time, not by the file's path, so the
//!   live `Game.log` (read under the live key) and the same file later
//!   replayed from `logbackups` land on the same row.
//! - Which session a file is in is kept per file (by a hash of its key,
//!   never the path) in the store, so a read the core resumes after a
//!   restart, mid-file, carries on in the right session with its build.
//! - The live log's newest session is remembered as "current": it is not
//!   judged (crash or clean) until the game starts a new log.
//! - Replays use their own per-file map and never move the live markers.

use crate::db::{Changes, DisconnectRec, HeaderCol};
use crate::{time, StabilityHandle, NAME};
use gc_core::{LineObserver, ObservedBatch};
use gc_model::{id_for, ParsedLine};
use gc_parse::stability::{
    build_header, crash_detail, disconnect_category, process_disconnection, BuildField, Category,
};
use std::collections::HashMap;

pub struct StabilityObserver {
    h: StabilityHandle,
    /// File key -> session, for live and archive reads.
    open: HashMap<String, String>,
    /// The same during a replay.
    replay_open: HashMap<String, String>,
    last_source: Option<String>,
}

impl StabilityObserver {
    pub(crate) fn new(h: StabilityHandle) -> Self {
        StabilityObserver {
            h,
            open: HashMap::new(),
            replay_open: HashMap::new(),
            last_source: None,
        }
    }
}

fn session_id(start: &ParsedLine) -> String {
    id_for(&[
        Some("stability-session"),
        start.timestamp.as_deref(),
        start.str_field("startedOn"),
    ])
}

/// Records a session's time span when both ends are real log times.
fn push_span(c: &mut Changes, session: &str, (lo, hi): (&str, &str)) {
    if time::ms(lo).is_some() && time::ms(hi).is_some() {
        c.time(session, lo);
        c.time(session, hi);
    }
}

/// Header lines carry no channel or tag and start with the field name;
/// checked before the header patterns run, so most lines cost nothing.
fn header(l: &ParsedLine) -> Option<(HeaderCol, String)> {
    if l.tag.is_some() || l.channel.is_some() {
        return None;
    }
    let r = l.rest.trim_start();
    if !(r.starts_with("FileVersion") || r.starts_with("Branch") || r.starts_with("Changelist")) {
        return None;
    }
    let (f, v) = build_header(&l.raw)?;
    let col = match f {
        BuildField::FileVersion => HeaderCol::FileVersion,
        BuildField::Branch => HeaderCol::Branch,
        BuildField::Changelist => HeaderCol::Changelist,
    };
    Some((col, v))
}

impl LineObserver for StabilityObserver {
    fn name(&self) -> &str {
        NAME
    }

    fn on_lines(&mut self, b: &ObservedBatch<'_>) {
        let key = id_for(&[Some("stability-file"), Some(b.source)]);
        let mut st = self.h.lock();
        let known = if b.replay {
            self.replay_open.get(&key).cloned()
        } else {
            match self.open.get(&key) {
                Some(s) => Some(s.clone()),
                None => st.db.open_session(&key),
            }
        };
        let mut session = known.clone();
        let mut c = Changes::default();
        // Earliest and latest time of the current session in this batch,
        // borrowed from the lines (no copy per line).
        let mut span: Option<(&str, &str)> = None;
        for l in b.lines {
            let ts = l.timestamp.as_deref();
            let starts = l.kind == "session:start";
            if starts || session.is_none() {
                if let (Some(s), Some(sp)) = (&session, span.take()) {
                    push_span(&mut c, s, sp);
                }
                // A file with no start line (or read from its middle with
                // nothing remembered) is keyed by its first time.
                let id = if starts {
                    session_id(l)
                } else {
                    id_for(&[Some("stability-session"), ts])
                };
                c.new_sessions.push((id.clone(), ts.map(str::to_string)));
                session = Some(id);
            }
            let Some(sid) = session.as_deref() else {
                continue;
            };
            if let Some(t) = ts.filter(|t| t.len() >= 19 && t.as_bytes()[10] == b'T') {
                span = Some(match span {
                    None => (t, t),
                    Some((lo, hi)) => (lo.min(t), hi.max(t)),
                });
            }
            if let Some((col, v)) = header(l) {
                c.headers.push((sid.to_string(), col, v));
            }
            match l.kind.as_str() {
                // The narrower tag: evidence of a disconnect line, nothing
                // more (it never carries the crash cause).
                "session:disconnect" => c.clean.push(sid.to_string()),
                "vehicle:control" if l.str_field("action") == Some("clear") => {
                    let ship = gc_parse::ship_name(l.str_field("vehicle"));
                    let hour = ts.and_then(time::hour_bucket);
                    if let (Some(ship), Some(hour), Some(t)) = (ship, hour, ts) {
                        c.ships
                            .push((sid.to_string(), ship, hour.to_string(), t.to_string()));
                    }
                }
                _ => {}
            }
            if let Some(d) = process_disconnection(l) {
                c.clean.push(sid.to_string());
                if d.is_replicant() {
                    let cat = disconnect_category(&d.cause);
                    let detail = (cat == Category::Crash)
                        .then(|| crash_detail(&d.reason))
                        .flatten();
                    let uptime = d.uptime_secs.map(|u| u.to_string());
                    c.disconnects.push(DisconnectRec {
                        id: id_for(&[
                            Some("stability-disconnect"),
                            ts,
                            Some(&d.cause),
                            uptime.as_deref(),
                            Some(&d.reason),
                        ]),
                        session: sid.to_string(),
                        at: ts.map(str::to_string),
                        cause: d.cause,
                        category: cat.as_str().to_string(),
                        uptime_secs: d.uptime_secs,
                        crash_uptime_secs: detail.as_ref().map(|x| x.uptime_secs as i64),
                        signal: detail.map(|x| x.signal),
                    });
                }
            }
        }
        if let (Some(s), Some(sp)) = (&session, span) {
            push_span(&mut c, s, sp);
        }
        c.clean.dedup();
        if let Some(s) = &session {
            if b.replay {
                self.replay_open.insert(key.clone(), s.clone());
            } else {
                if known.as_ref() != Some(s) || !self.open.contains_key(&key) {
                    c.open_file = Some((key.clone(), s.clone()));
                }
                self.open.insert(key.clone(), s.clone());
                if b.live && st.db.live_session() != Some(s.as_str()) {
                    c.live_session = Some(s.clone());
                }
            }
        }
        let new_file = self.last_source.as_deref() != Some(key.as_str());
        self.last_source = Some(key);
        if st.db.apply(c, new_file) {
            st.changed();
        }
    }

    fn on_replay_start(&mut self) {
        self.replay_open.clear();
        let mut st = self.h.lock();
        st.db.flush();
        st.replaying = true;
        st.changed();
    }

    fn on_replay_end(&mut self) {
        self.replay_open.clear();
        let mut st = self.h.lock();
        st.db.flush();
        st.db.set_covered();
        st.replaying = false;
        st.changed();
    }
}
