//! Shard tracker (port of `functions/shardTracker.js`): a per-log-session
//! state machine recording which shard this client joined, which
//! replication endpoint it was attached to, and when its own actor was
//! handed between servers, each stamped with the last place the log named.
//!
//! Claims: `join` is read verbatim (verified). `handoff` (endpoint changed)
//! and `authority` (own actor lost authority) are inferred boundary
//! evidence, not proof of a server boundary. A place is the last kiosk /
//! quantum target / route start before the event, never a position.
//! Records carry no handle, GEID, session id or node id.

use super::signals::{match_signal, Kind};
use gc_model::id_for;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub address: String,
    pub port: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
}

/// Shard and place stamped on every record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stamp {
    pub shard_id: Option<String>,
    pub region: Option<String>,
    pub build: Option<String>,
    pub place: Option<String>,
    pub place_kind: Option<String>,
    pub place_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Join {
    pub id: String,
    pub at: Option<String>,
    pub address: String,
    pub port: i64,
    pub location_id: Option<String>,
    pub log_file: Option<String>,
    #[serde(flatten)]
    pub stamp: Stamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Handoff {
    pub id: String,
    pub at: Option<String>,
    pub from: Endpoint,
    pub to: Endpoint,
    pub log_file: Option<String>,
    #[serde(flatten)]
    pub stamp: Stamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Authority {
    pub id: String,
    pub at: Option<String>,
    pub replicant: Option<Endpoint>,
    pub log_file: Option<String>,
    #[serde(flatten)]
    pub stamp: Stamp,
}

/// Loading-screen transition; read but never stored (no server identity).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeServer {
    pub id: String,
    pub at: Option<String>,
    pub phase: String,
    pub shard_persisted: bool,
    pub server: bool,
    pub multiplayer: bool,
    pub stamp: Stamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShardEvent {
    Join(Join),
    Handoff(Handoff),
    Authority(Authority),
    ChangeServer(ChangeServer),
}

impl ShardEvent {
    pub fn kind(&self) -> &'static str {
        match self {
            ShardEvent::Join(_) => "join",
            ShardEvent::Handoff(_) => "handoff",
            ShardEvent::Authority(_) => "authority",
            ShardEvent::ChangeServer(_) => "changeServer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentShard {
    pub id: String,
    pub region: Option<String>,
    pub build: Option<String>,
    pub address: String,
    pub port: i64,
    pub joined_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub token: String,
    pub kind: &'static str,
    pub at: Option<String>,
}

/// What the tracker holds now (`current()` in the JS).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Current {
    pub shard: Option<CurrentShard>,
    pub replicant: Option<Endpoint>,
    pub place: Option<Place>,
    pub build: Option<String>,
}

#[derive(Debug, Default)]
pub struct ShardTracker {
    log_file: Option<String>,
    cur: Current,
    seen_build: bool,
}

fn port_s(p: i64) -> String {
    p.to_string()
}

impl ShardTracker {
    pub fn new(log_file: Option<String>) -> Self {
        ShardTracker {
            log_file,
            ..Default::default()
        }
    }

    pub fn current(&self) -> &Current {
        &self.cur
    }

    fn stamp(&self) -> Stamp {
        let sh = self.cur.shard.as_ref();
        let (place, place_kind, place_at) = match &self.cur.place {
            Some(p) => (
                Some(p.token.clone()),
                Some(p.kind.to_string()),
                p.at.clone(),
            ),
            None => (None, None, None),
        };
        Stamp {
            shard_id: sh.map(|s| s.id.clone()),
            region: sh.and_then(|s| s.region.clone()),
            build: sh
                .and_then(|s| s.build.clone())
                .or_else(|| self.cur.build.clone()),
            place,
            place_kind,
            place_at,
        }
    }

    /// Feed one raw line; nothing is buffered.
    pub fn feed(&mut self, raw: &str) -> Vec<ShardEvent> {
        let Some(sig) = match_signal(raw) else {
            return Vec::new();
        };
        let at = sig.ts;
        let mut out = Vec::new();
        match sig.kind {
            Kind::SessionBuild { build } => {
                if self.seen_build {
                    // A new log header: new game launch.
                    self.cur.shard = None;
                    self.cur.replicant = None;
                    self.cur.place = None;
                }
                self.seen_build = true;
                self.cur.build = Some(build);
            }
            Kind::JoinPu {
                address,
                port,
                location_id,
                shard,
            } => {
                self.cur.shard = Some(CurrentShard {
                    id: shard.id.clone(),
                    region: shard.region.clone(),
                    build: shard.build.clone(),
                    address: address.clone(),
                    port,
                    joined_at: at.clone(),
                });
                self.cur.replicant = None; // the next replicant is this shard's first
                out.push(ShardEvent::Join(Join {
                    id: id_for(&[
                        Some("shard-join"),
                        at.as_deref(),
                        Some(&shard.id),
                        Some(&address),
                        Some(&port_s(port)),
                    ]),
                    at,
                    address,
                    port,
                    location_id,
                    log_file: self.log_file.clone(),
                    stamp: self.stamp(),
                }));
            }
            Kind::Replicant { address, port } => {
                let changed = self
                    .cur
                    .replicant
                    .as_ref()
                    .is_none_or(|r| r.address != address || r.port != port);
                if let Some(r) = self.cur.replicant.clone().filter(|_| changed) {
                    out.push(ShardEvent::Handoff(Handoff {
                        id: id_for(&[
                            Some("shard-handoff"),
                            at.as_deref(),
                            Some(&r.address),
                            Some(&port_s(r.port)),
                            Some(&address),
                            Some(&port_s(port)),
                        ]),
                        at: at.clone(),
                        from: r,
                        to: Endpoint {
                            address: address.clone(),
                            port,
                            since: None,
                        },
                        log_file: self.log_file.clone(),
                        stamp: self.stamp(),
                    }));
                }
                if changed {
                    self.cur.replicant = Some(Endpoint {
                        address,
                        port,
                        since: at,
                    });
                }
            }
            Kind::LostAuthority { player } => {
                // Only the player's own actor; UI pseudo-entities also log this.
                if player.starts_with("ui_entity") {
                    return out;
                }
                let rep = self.cur.replicant.as_ref().map(|r| Endpoint {
                    address: r.address.clone(),
                    port: r.port,
                    since: None,
                });
                let rep_key = rep
                    .as_ref()
                    .map(|r| format!("{}:{}", r.address, r.port))
                    .unwrap_or_default();
                out.push(ShardEvent::Authority(Authority {
                    id: id_for(&[Some("shard-authority"), at.as_deref(), Some(&rep_key)]),
                    at,
                    replicant: rep,
                    log_file: self.log_file.clone(),
                    stamp: self.stamp(),
                }));
            }
            Kind::ChangeServer {
                phase,
                shard_persisted,
                server,
                multiplayer,
            } => out.push(ShardEvent::ChangeServer(ChangeServer {
                id: id_for(&[Some("shard-changeserver"), at.as_deref(), Some(&phase)]),
                at,
                phase,
                shard_persisted,
                server,
                multiplayer,
                stamp: self.stamp(),
            })),
            Kind::PlaceLocation { place } => {
                self.cur.place = Some(Place {
                    token: place,
                    kind: "kiosk",
                    at,
                })
            }
            Kind::PlaceQuantum { place } => {
                self.cur.place = Some(Place {
                    token: place,
                    kind: "quantum-target",
                    at,
                })
            }
            Kind::PlaceRoute { place, .. } => {
                self.cur.place = Some(Place {
                    token: place,
                    kind: "route-start",
                    at,
                })
            }
            Kind::LoginHandle { .. } | Kind::ShardSeed { .. } => {}
        }
        out
    }
}
