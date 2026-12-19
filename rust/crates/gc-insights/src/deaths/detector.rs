//! Death detector (port of `functions/deathDetector.js`): a per-log-session
//! state machine over raw Game.log lines. Pure, no I/O: feed lines in file
//! order, get `opened` / `confirmed` / `closed` events back.
//!
//! ```text
//! IDLE --(pilot FatalCollision | ActorState Dead for me | kill of me |
//!         my vehicle destroyed | corpse body line)--> OPEN
//! OPEN --(corpse body line | kill of me)--> CONFIRMED
//! OPEN --(respawn sequence, no corpse)--> closed `unconfirmed`
//! OPEN --(10 min of log time, nothing)--> closed `unconfirmed`
//! CONFIRMED --(respawn sequence)--> closed `confirmed`
//! CONFIRMED --(new trigger before respawn)--> finalize, open a new incident
//! ```
//!
//! Rules from the real fixture (build 12660092): order by line, not time;
//! the "Incapacitated" notice only annotates; the corpse burst is bounded
//! by time; a respawn needs bind-layout + bind-end + Spawned.

use super::report::{
    build_report, ActorDeadAt, CollisionAt, ContextEntry, Evidence, Incident, IncidentItem,
    IncidentStatus, KillAt, Report, ReportMeta, VehicleDestroyedAt,
};
use super::signals::{match_signal, Kind, Signal};
use crate::time::parse_iso_ms;
use gc_model::{id_for, ParsedLine};

pub const OPEN_TIMEOUT_MS: i64 = 10 * 60 * 1000;
pub const BURST_GAP_MS: i64 = 2000;
const RESPAWN_LOCATION_WAIT_MS: i64 = 5000;
const PRECEDING_INCAP_WINDOW_MS: i64 = 10 * 60 * 1000;
const PASSENGER_COLLISION_WINDOW_MS: i64 = 30 * 1000;
const SAME_DEATH_WINDOW_MS: i64 = 15 * 1000;
/// A confirmed death waits this long (log time) for its respawn sequence.
const CONFIRMED_LINGER_MS: i64 = 10 * 60 * 1000;
const CONTROL_RELEASE_WINDOW_MS: i64 = 5 * 1000;
/// A `<Vehicle Destroyed>` line for a ship I own, seen while idle, belongs
/// to a death that opens this soon after it. In Neo's 4.10 logs the corpse
/// line came 2 to 30 s after the ship loss (16 of 41 losses; the others were
/// ship losses without a death).
const SHIP_LOSS_WINDOW_MS: i64 = 60 * 1000;
pub const MAX_EVIDENCE: usize = 400;
pub const MAX_ITEMS: usize = 600;
/// Without a clock on the trigger / confirmation, close after this many lines.
pub const NO_CLOCK_MAX_LINES: u64 = 5000;
const CONTEXT_KINDS: [&str; 5] = [
    "route",
    "quantum_target",
    "no_route",
    "inventory_closed",
    "cvar_displayinfo",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Opened,
    Confirmed,
    Closed,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Opened => "death.opened",
            EventKind::Confirmed => "death.confirmed",
            EventKind::Closed => "death.closed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeathEvent {
    pub kind: EventKind,
    pub report: Report,
}

#[derive(Debug, Clone, Default)]
pub struct DetectorOpts {
    /// Fallback handle when the log's own login lines were not seen.
    pub handle: Option<String>,
    /// Log file name recorded on reports (basename only, never a path).
    pub log_file: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Respawn {
    layout_at: Option<String>,
    end_at: Option<String>,
    spawned_at: Option<String>,
    spawned_line: u64,
    landing_to: Option<String>,
    location_expired: bool,
}

/// Detector-only incident state around the report-facing [`Incident`].
#[derive(Debug, Clone, Default)]
struct Live {
    inc: Incident,
    trigger_ms: Option<i64>,
    confirmed_ms: Option<i64>,
    lines_since_open: u64,
    lines_since_confirm: u64,
    burst_open: bool,
    burst_last_ms: Option<i64>,
    respawn: Option<Respawn>,
    announced: bool,
}

#[derive(Debug, Clone)]
struct Stamp {
    at: Option<String>,
    line: u64,
    ms: Option<i64>,
}

#[derive(Debug, Clone)]
struct Release {
    vehicle: String,
    at: Option<String>,
    ms: Option<i64>,
    line: u64,
}

/// `<2026-09-28T00:52:17.679Z> ...` -> epoch ms (hot path, no regex).
fn line_time(raw: &str) -> Option<i64> {
    let b = raw.as_bytes();
    if b.first() != Some(&b'<') || b.get(25) != Some(&b'>') {
        return None;
    }
    parse_iso_ms(&raw[1..25])
}

/// `a - b > lim` with JS NaN semantics (false when either is missing).
fn gt(a: Option<i64>, b: Option<i64>, lim: i64) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a - b > lim)
}
/// `a - b <= lim` with JS NaN semantics.
fn le(a: Option<i64>, b: Option<i64>, lim: i64) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a - b <= lim)
}

pub struct DeathDetector {
    opts: DetectorOpts,
    id_handle: Option<String>,
    id_geid: Option<String>,
    build: Option<String>,
    started_on: Option<String>,
    incident: Option<Live>,
    context: Vec<ContextEntry>,
    idle_incap: Option<Stamp>,
    /// My ship destroyed (current line) while no incident was open.
    idle_ship_loss: Option<(Stamp, VehicleDestroyedAt)>,
    passenger_collision: Option<CollisionAt>,
    last_control_release: Option<Release>,
    last_ms: Option<i64>,
}

impl DeathDetector {
    pub fn new(opts: DetectorOpts) -> Self {
        DeathDetector {
            opts,
            id_handle: None,
            id_geid: None,
            build: None,
            started_on: None,
            incident: None,
            context: Vec::new(),
            idle_incap: None,
            idle_ship_loss: None,
            passenger_collision: None,
            last_control_release: None,
            last_ms: None,
        }
    }

    /// Fallback handle (e.g. the session handle).
    pub fn set_handle(&mut self, h: &str) {
        if !h.is_empty() {
            self.opts.handle = Some(h.to_string());
        }
    }

    /// `(handle, geid known)`.
    pub fn identity(&self) -> (Option<String>, bool) {
        (self.handle(), self.id_geid.is_some())
    }

    fn handle(&self) -> Option<String> {
        self.id_handle.clone().or_else(|| self.opts.handle.clone())
    }

    fn session_id(&self) -> Option<String> {
        if self.started_on.is_none() && self.build.is_none() {
            return None;
        }
        Some(id_for(&[
            Some("session"),
            self.started_on.as_deref(),
            self.build.as_deref(),
        ]))
    }

    /// true = me, false = someone else, None = cannot tell yet.
    fn is_me(&self, geid: Option<&str>, name: Option<&str>) -> Option<bool> {
        let geid = geid.filter(|g| !g.is_empty());
        let name = name.filter(|n| !n.is_empty());
        if let (Some(g), Some(mine)) = (geid, self.id_geid.as_deref()) {
            return Some(g == mine);
        }
        if let (Some(n), Some(h)) = (name, self.handle()) {
            return Some(n == h);
        }
        None
    }

    fn report(&self) -> Report {
        let live = self.incident.as_ref().expect("open incident");
        let meta = ReportMeta {
            player: Some(
                self.handle()
                    .or_else(|| live.inc.player.clone())
                    .unwrap_or_else(|| "unknown".into()),
            ),
            session_id: self.session_id(),
            build: self.build.clone(),
            log_file: self.opts.log_file.clone(),
        };
        build_report(&live.inc, &meta)
    }

    fn evidence(&mut self, line: u64, sig: &Signal) {
        let Some(l) = self.incident.as_mut() else {
            return;
        };
        if l.inc.evidence.len() >= MAX_EVIDENCE {
            l.inc.truncated = true;
        } else {
            l.inc.evidence.push(Evidence {
                line,
                at: sig.ts.clone(),
                signal: sig.kind.signal().into(),
            });
        }
        l.inc.line_end = line;
    }

    /// Log time of a signal: its own stamp, else the last known line time.
    fn sig_ms(&self, sig: &Signal) -> Option<i64> {
        sig.ts.as_deref().and_then(parse_iso_ms).or(self.last_ms)
    }

    fn open(&mut self, line: u64, sig: &Signal, events: &mut Vec<DeathEvent>) {
        let mut context = self.context.clone();
        context.sort_by_key(|c| c.line);
        self.incident = Some(Live {
            inc: Incident {
                status: IncidentStatus::Open,
                trigger_at: sig.ts.clone(),
                line_start: line,
                line_end: line,
                player: self.handle(),
                context,
                ..Incident::default()
            },
            trigger_ms: self.sig_ms(sig),
            ..Live::default()
        });
        self.evidence(line, sig);
        // A ship of mine lost just before: part of this death.
        let trig = self.sig_ms(sig);
        if let Some((stamp, vd)) = self.idle_ship_loss.take() {
            if le(trig, stamp.ms, SHIP_LOSS_WINDOW_MS)
                && stamp.ms.zip(trig).is_some_and(|(a, b)| a <= b)
            {
                if let Some(l) = self.incident.as_mut() {
                    l.inc.vehicle_destroyed = Some(vd);
                }
            }
        }
        events.push(DeathEvent {
            kind: EventKind::Opened,
            report: self.report(),
        });
    }

    fn confirm(&mut self, line: u64, sig: &Signal) {
        let ms = self.sig_ms(sig);
        if let Some(l) = self.incident.as_mut() {
            l.inc.status = IncidentStatus::Confirmed;
            l.inc.confirmed_at = sig.ts.clone();
            l.inc.confirmed_line = line;
            l.confirmed_ms = ms;
        }
    }

    /// Emit `confirmed` once per incident.
    fn announce(&mut self, events: &mut Vec<DeathEvent>) {
        let Some(l) = self.incident.as_mut() else {
            return;
        };
        if l.announced || l.inc.status != IncidentStatus::Confirmed {
            return;
        }
        l.announced = true;
        events.push(DeathEvent {
            kind: EventKind::Confirmed,
            report: self.report(),
        });
    }

    fn close(&mut self, events: &mut Vec<DeathEvent>, why: &'static str) {
        let Some(l) = self.incident.as_mut() else {
            return;
        };
        l.burst_open = false;
        if l.inc.status == IncidentStatus::Open {
            l.inc.status = IncidentStatus::Unconfirmed;
        }
        l.inc.close_reason = Some(why);
        self.announce(events);
        events.push(DeathEvent {
            kind: EventKind::Closed,
            report: self.report(),
        });
        // A downed notice newer than this death's confirmation belongs to the next one.
        let confirmed_ms = self
            .incident
            .as_ref()
            .and_then(|l| l.inc.confirmed_at.as_deref())
            .and_then(parse_iso_ms);
        let keep = matches!((&self.idle_incap, confirmed_ms), (Some(s), Some(c)) if s.ms.is_some_and(|m| m > c));
        if !keep {
            self.idle_incap = None;
        }
        self.incident = None;
        self.passenger_collision = None;
    }

    fn reset_session(&mut self, events: &mut Vec<DeathEvent>) {
        self.close(events, "session-end");
        self.id_handle = None;
        self.id_geid = None;
        self.build = None;
        self.started_on = None;
        self.context.clear();
        self.idle_ship_loss = None;
    }

    fn try_respawn(&mut self, events: &mut Vec<DeathEvent>) {
        let Some(l) = self.incident.as_mut() else {
            return;
        };
        let Some(r) = l.respawn.as_ref() else {
            return;
        };
        if r.layout_at.is_none() || r.end_at.is_none() || r.spawned_at.is_none() {
            return;
        }
        if r.landing_to.is_none() && !r.location_expired {
            return; // wait briefly for the landing line
        }
        let (at, line, loc) = (r.spawned_at.clone(), r.spawned_line, r.landing_to.clone());
        l.inc.respawned_at = at;
        l.inc.respawn_line = line;
        l.inc.respawn_location_id = loc;
        self.close(events, "respawn");
    }

    /// Housekeeping that depends only on log time passing.
    fn tick(&mut self, ms: i64, events: &mut Vec<DeathEvent>) {
        let Some(l) = self.incident.as_mut() else {
            return;
        };
        if l.burst_open && gt(Some(ms), l.burst_last_ms, BURST_GAP_MS) {
            l.burst_open = false;
            self.announce(events);
        }
        let Some(l) = self.incident.as_mut() else {
            return;
        };
        if let Some(r) = l.respawn.as_mut() {
            if r.spawned_at.is_some()
                && r.landing_to.is_none()
                && gt(
                    Some(ms),
                    r.spawned_at.as_deref().and_then(parse_iso_ms),
                    RESPAWN_LOCATION_WAIT_MS,
                )
            {
                r.location_expired = true;
                self.try_respawn(events);
            }
        }
        let Some(l) = self.incident.as_ref() else {
            return;
        };
        if l.inc.status == IncidentStatus::Open && gt(Some(ms), l.trigger_ms, OPEN_TIMEOUT_MS) {
            self.close(events, "timeout");
            return;
        }
        if l.inc.status == IncidentStatus::Confirmed
            && !l.burst_open
            && gt(Some(ms), l.confirmed_ms, CONFIRMED_LINGER_MS)
        {
            self.close(events, "timeout");
        }
    }

    /// A fresh trigger while the previous death was confirmed but never
    /// respawned starts a new incident (unless it is right behind it).
    fn supersede(&mut self, ms: Option<i64>, events: &mut Vec<DeathEvent>) {
        let Some(l) = self.incident.as_ref() else {
            return;
        };
        if l.inc.status != IncidentStatus::Confirmed {
            return;
        }
        let confirmed = l.inc.confirmed_at.as_deref().and_then(parse_iso_ms);
        if le(ms, confirmed, SAME_DEATH_WINDOW_MS) {
            return;
        }
        self.close(events, "superseded");
    }

    /// Feed one raw line (1-based `line` is the ordering key).
    pub fn feed(&mut self, line: u64, raw: &str) -> Vec<DeathEvent> {
        self.feed_with(line, raw, None)
    }

    /// Feed one line that gc-parse already parsed.
    pub fn feed_parsed(&mut self, line: u64, p: &ParsedLine) -> Vec<DeathEvent> {
        self.feed_with(line, &p.raw, Some(p))
    }

    fn feed_with(&mut self, line: u64, raw: &str, parsed: Option<&ParsedLine>) -> Vec<DeathEvent> {
        let mut events = Vec::new();
        if self.incident.is_some() {
            if let Some(ms) = line_time(raw) {
                self.last_ms = Some(ms);
                self.tick(ms, &mut events);
            }
            // No usable clock on the trigger / confirmation: bound by lines.
            if let Some(l) = self.incident.as_mut() {
                if l.inc.status == IncidentStatus::Open {
                    l.lines_since_open += 1;
                    if l.trigger_ms.is_none() && l.lines_since_open > NO_CLOCK_MAX_LINES {
                        self.close(&mut events, "timeout");
                    }
                } else if l.inc.status == IncidentStatus::Confirmed && !l.burst_open {
                    l.lines_since_confirm += 1;
                    if l.confirmed_ms.is_none() && l.lines_since_confirm > NO_CLOCK_MAX_LINES {
                        self.close(&mut events, "timeout");
                    }
                }
            }
        }
        let Some(sig) = match_signal(raw, parsed) else {
            return events;
        };
        let ms = self.sig_ms(&sig);
        self.apply(line, &sig, ms, &mut events);
        events
    }

    fn apply(&mut self, line: u64, sig: &Signal, ms: Option<i64>, events: &mut Vec<DeathEvent>) {
        match &sig.kind {
            Kind::SessionBuild { build } => {
                if self.build.is_some() {
                    self.reset_session(events);
                }
                self.build = Some(build.clone());
            }
            Kind::SessionStart { started_on } => {
                if self.started_on.is_some() {
                    self.reset_session(events);
                }
                self.started_on = Some(started_on.clone());
            }
            Kind::LoginCharacter { geid, name, state } => {
                if state == "STATE_CURRENT" {
                    self.id_geid = Some(geid.clone());
                    if self.id_handle.is_none() {
                        self.id_handle = Some(name.clone());
                    }
                }
            }
            Kind::LoginHandle { handle } => self.id_handle = Some(handle.clone()),

            Kind::FatalCollision(c) => {
                let col = CollisionAt {
                    at: sig.ts.clone(),
                    line,
                    c: (**c).clone(),
                };
                if !c.player_pilot {
                    self.passenger_collision = Some(col.clone());
                    let attach = self.incident.as_ref().is_some_and(|l| {
                        l.inc.status == IncidentStatus::Open && l.inc.collision.is_none()
                    });
                    if attach {
                        if let Some(l) = self.incident.as_mut() {
                            l.inc.collision = Some(col);
                        }
                        self.evidence(line, sig);
                    }
                    return;
                }
                self.supersede(ms, events);
                if self.incident.is_none() {
                    self.open(line, sig, events);
                } else {
                    self.evidence(line, sig);
                }
                if let Some(l) = self.incident.as_mut() {
                    if l.inc.collision.is_none() {
                        l.inc.collision = Some(col);
                    }
                }
            }
            Kind::ClearDriver { geid, vehicle } => {
                // "Local client node [GEID]" is by definition this client.
                if self.id_geid.is_none() {
                    self.id_geid = Some(geid.clone());
                }
                self.last_control_release = Some(Release {
                    vehicle: vehicle.clone(),
                    at: sig.ts.clone(),
                    ms,
                    line,
                });
                let hit = self.incident.as_ref().is_some_and(|l| {
                    l.inc
                        .collision
                        .as_ref()
                        .is_some_and(|c| &c.c.vehicle == vehicle)
                        && l.inc.control_released_at.is_none()
                });
                if hit {
                    if let Some(l) = self.incident.as_mut() {
                        l.inc.control_released_at = sig.ts.clone();
                    }
                    self.evidence(line, sig);
                }
            }
            Kind::ActorDead {
                actor,
                geid,
                from_zone,
                to_zone,
                ..
            } => {
                let me = self.is_me(Some(geid), Some(actor));
                let same_vehicle = self.incident.as_ref().is_some_and(|l| {
                    l.inc
                        .collision
                        .as_ref()
                        .is_some_and(|c| &c.c.vehicle == from_zone)
                });
                if me == Some(false) || (me.is_none() && !same_vehicle) {
                    return;
                }
                self.supersede(ms, events);
                if self.incident.is_none() {
                    self.open(line, sig, events);
                    let pc = self.passenger_collision.clone().filter(|pc| {
                        &pc.c.vehicle == from_zone
                            && le(
                                ms,
                                pc.at.as_deref().and_then(parse_iso_ms),
                                PASSENGER_COLLISION_WINDOW_MS,
                            )
                    });
                    let rel = self.last_control_release.clone().filter(|r| {
                        &r.vehicle == from_zone && le(ms, r.ms, CONTROL_RELEASE_WINDOW_MS)
                    });
                    if let Some(l) = self.incident.as_mut() {
                        if pc.is_some() {
                            l.inc.collision = pc;
                        }
                        // No collision line, but I had just released this ship's controls.
                        if let Some(r) = rel {
                            l.inc.control_released_at = r.at.clone();
                            l.inc.evidence.insert(
                                0,
                                Evidence {
                                    line: r.line,
                                    at: r.at,
                                    signal: "clear_driver".into(),
                                },
                            );
                        }
                    }
                } else {
                    self.evidence(line, sig);
                }
                if let Some(l) = self.incident.as_mut() {
                    if l.inc.actor_dead.is_none() {
                        l.inc.actor_dead = Some(ActorDeadAt {
                            at: sig.ts.clone(),
                            line,
                            actor: actor.clone(),
                            geid: geid.clone(),
                            from_zone: from_zone.clone(),
                            to_zone: to_zone.clone(),
                        });
                    }
                }
                if self.id_geid.is_none() {
                    self.id_geid = Some(geid.clone());
                }
                if self.id_handle.is_none() {
                    self.id_handle = Some(actor.clone());
                }
            }
            Kind::ActorDeath(k) => {
                // <= 4.3.0 only. A kill line naming me is trigger and confirmation.
                if self.is_me(k.victim_id.as_deref(), k.victim.as_deref()) != Some(true) {
                    return;
                }
                self.supersede(ms, events);
                if self.incident.is_none() {
                    self.open(line, sig, events);
                } else {
                    self.evidence(line, sig);
                }
                let open = if let Some(l) = self.incident.as_mut() {
                    l.inc.kill = Some(KillAt {
                        at: sig.ts.clone(),
                        line,
                        k: (**k).clone(),
                    });
                    l.inc.status == IncidentStatus::Open
                } else {
                    false
                };
                if open {
                    self.confirm(line, sig);
                }
                self.announce(events);
            }
            Kind::VehicleDestruction(v) if v.current => {
                // `<Vehicle Destroyed>` (verified on 4.10): no driver name and
                // driver [0] on almost every line, so "mine" is the owner id.
                // A ship can be lost without its owner dying (parked, or left
                // behind), so this never opens an incident: it joins an open
                // one, or one that opens within SHIP_LOSS_WINDOW_MS.
                if self.is_me(v.owner_id.as_deref(), None) != Some(true)
                    || !matches!(
                        v.to_level.partial_cmp(&2.0),
                        Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
                    )
                {
                    return;
                }
                let at = VehicleDestroyedAt {
                    at: sig.ts.clone(),
                    line,
                    v: (**v).clone(),
                };
                let open = self.incident.as_ref().is_some_and(|l| {
                    l.inc.status == IncidentStatus::Open && l.inc.vehicle_destroyed.is_none()
                });
                if open {
                    self.evidence(line, sig);
                    if let Some(l) = self.incident.as_mut() {
                        l.inc.vehicle_destroyed = Some(at);
                    }
                } else {
                    self.idle_ship_loss = Some((
                        Stamp {
                            at: sig.ts.clone(),
                            line,
                            ms,
                        },
                        at,
                    ));
                }
            }
            Kind::VehicleDestruction(v) => {
                // <= 4.3.0 only. Hard-death level (>= 2) of a vehicle I drove.
                if self.is_me(v.driver_id.as_deref(), v.driver.as_deref()) != Some(true)
                    || !matches!(
                        v.to_level.partial_cmp(&2.0),
                        Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
                    )
                {
                    return;
                }
                self.supersede(ms, events);
                if self.incident.is_none() {
                    self.open(line, sig, events);
                } else {
                    self.evidence(line, sig);
                }
                if let Some(l) = self.incident.as_mut() {
                    if l.inc.vehicle_destroyed.is_none() {
                        l.inc.vehicle_destroyed = Some(VehicleDestroyedAt {
                            at: sig.ts.clone(),
                            line,
                            v: (**v).clone(),
                        });
                    }
                }
            }
            Kind::Incapacitated => {
                // Idle, or waiting on a respawn for a confirmed death: it
                // belongs to the NEXT incident.
                let idle = match self.incident.as_ref() {
                    None => true,
                    Some(l) => l.inc.status == IncidentStatus::Confirmed && !l.burst_open,
                };
                if idle {
                    self.idle_incap = Some(Stamp {
                        at: sig.ts.clone(),
                        line,
                        ms,
                    });
                    return;
                }
                let take = self.incident.as_ref().is_some_and(|l| {
                    l.inc.status == IncidentStatus::Open && l.inc.incapacitated_at.is_none()
                });
                if take {
                    if let Some(l) = self.incident.as_mut() {
                        l.inc.incapacitated_at = sig.ts.clone();
                        l.inc.incap_source = Some("during-incident");
                        l.inc.incap_line = line;
                    }
                    self.evidence(line, sig);
                }
            }
            Kind::CorpseItem(f) => {
                let in_burst = self.incident.as_ref().is_some_and(|l| l.burst_open);
                if f.is_body && !in_burst {
                    self.supersede(ms, events);
                    if self.incident.is_none() {
                        self.open(line, sig, events);
                        // On-foot death: the downed notice came while idle.
                        let pre = self
                            .idle_incap
                            .clone()
                            .filter(|s| le(ms, s.ms, PRECEDING_INCAP_WINDOW_MS));
                        if let (Some(s), Some(l)) = (pre, self.incident.as_mut()) {
                            l.inc.incapacitated_at = s.at;
                            l.inc.incap_source = Some("preceding-notice");
                            l.inc.incap_line = s.line;
                        }
                    } else {
                        self.evidence(line, sig);
                    }
                    if self
                        .incident
                        .as_ref()
                        .is_some_and(|l| l.inc.status == IncidentStatus::Open)
                    {
                        self.confirm(line, sig);
                    }
                    if let Some(l) = self.incident.as_mut() {
                        l.inc.body_id = f.body_id.clone();
                        l.burst_open = true;
                        l.burst_last_ms = ms;
                    }
                } else if !in_burst {
                    return; // a corpse-LOOT burst (gear first, no body): not a death
                }
                let Some(l) = self.incident.as_mut() else {
                    return;
                };
                if l.inc.items.len() >= MAX_ITEMS {
                    l.inc.truncated = true;
                } else {
                    l.inc.items.push(IncidentItem {
                        item_class: f.item_class.clone(),
                        port: f.port.clone(),
                        class_guid: f.class_guid.clone(),
                        kept: f.kept,
                    });
                }
                if let Some(m) = ms {
                    if l.burst_last_ms.is_none_or(|b| m >= b) {
                        l.burst_last_ms = Some(m);
                    }
                }
                l.inc.line_end = line;
            }
            Kind::CorpseMarker { corpse_id, actor } => {
                let me = self.is_me(None, Some(actor));
                let take = self.incident.as_ref().is_some_and(|l| {
                    l.inc.status == IncidentStatus::Confirmed && l.inc.corpse_id.is_none()
                }) && me != Some(false);
                if take {
                    if let Some(l) = self.incident.as_mut() {
                        l.inc.corpse_id = Some(corpse_id.clone());
                        l.inc.corpse_marker_at = sig.ts.clone();
                        l.inc.corpse_marker_line = line;
                    }
                    self.evidence(line, sig);
                }
            }
            Kind::BindLayout { geid } => {
                if self.incident.is_some() && self.is_me(Some(geid), None) != Some(false) {
                    if let Some(l) = self.incident.as_mut() {
                        l.respawn = Some(Respawn {
                            layout_at: sig.ts.clone(),
                            ..Respawn::default()
                        });
                    }
                    self.evidence(line, sig);
                }
            }
            Kind::BindEnd { geid } => {
                let ready = self
                    .incident
                    .as_ref()
                    .and_then(|l| l.respawn.as_ref())
                    .is_some_and(|r| r.layout_at.is_some());
                if ready && self.is_me(Some(geid), None) != Some(false) {
                    if let Some(r) = self.incident.as_mut().and_then(|l| l.respawn.as_mut()) {
                        r.end_at = sig.ts.clone();
                    }
                    self.evidence(line, sig);
                }
            }
            Kind::Spawned => {
                let ready = self
                    .incident
                    .as_ref()
                    .and_then(|l| l.respawn.as_ref())
                    .is_some_and(|r| r.end_at.is_some() && r.spawned_at.is_none());
                if ready {
                    if let Some(r) = self.incident.as_mut().and_then(|l| l.respawn.as_mut()) {
                        r.spawned_at = sig.ts.clone();
                        r.spawned_line = line;
                    }
                    self.evidence(line, sig);
                    self.try_respawn(events);
                }
            }
            Kind::InventoryLocation {
                player,
                landing_from,
                landing_to,
            } => {
                let ready = self
                    .incident
                    .as_ref()
                    .and_then(|l| l.respawn.as_ref())
                    .is_some_and(|r| r.layout_at.is_some() && r.landing_to.is_none());
                if ready
                    && landing_from == "0"
                    && landing_to != "0"
                    && self.is_me(None, Some(player)) != Some(false)
                {
                    if let Some(r) = self.incident.as_mut().and_then(|l| l.respawn.as_mut()) {
                        r.landing_to = Some(landing_to.clone());
                    }
                    self.evidence(line, sig);
                    self.try_respawn(events);
                }
            }
            other => {
                let kind = other.signal();
                if CONTEXT_KINDS.contains(&kind) {
                    let (vehicle, start, value) = match other {
                        Kind::Route { vehicle, start, .. } => {
                            (Some(vehicle.clone()), Some(start.clone()), None)
                        }
                        Kind::QuantumTarget { vehicle } => (Some(vehicle.clone()), None, None),
                        Kind::CvarDisplayInfo { value } => (None, None, Some(*value)),
                        _ => (None, None, None),
                    };
                    let entry = ContextEntry {
                        kind,
                        at: sig.ts.clone(),
                        line,
                        vehicle,
                        start,
                        value,
                    };
                    match self.context.iter_mut().find(|c| c.kind == kind) {
                        Some(c) => *c = entry,
                        None => self.context.push(entry),
                    }
                }
            }
        }
    }

    /// End of input: finalize whatever is still open.
    pub fn flush(&mut self) -> Vec<DeathEvent> {
        let mut events = Vec::new();
        self.close(&mut events, "end-of-log");
        events
    }
}
