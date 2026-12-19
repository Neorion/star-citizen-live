//! Game.log signatures for shard / server-topology capture (port of
//! `functions/shardSignals.js`). Matched (per the JS source) against one
//! player's 4.10 logs, builds 12660092 to 12913470; what each line means at
//! the server-meshing level is partly inferred (see the tracker).

use regex::{Captures, Regex};
use std::sync::LazyLock;

/// A shard id split by its grammar. Unknown shapes keep only `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardId {
    pub id: String,
    pub env: Option<String>,
    pub region: Option<String>,
    pub build: Option<String>,
    pub index: Option<String>,
}

static SHARD_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,64}$").expect("re"));
static SHARD_GRAMMAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^([a-z]+)_([a-z]+\d*[a-z]?)_(\d{6,})_(\d+)$").expect("re"));
/// Valid by the pattern but object-prototype names in the JS; refused for parity.
const RESERVED_IDS: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// True for an id that may be stored as shard identity.
pub fn valid_shard_id(id: &str) -> bool {
    SHARD_ID_RE.is_match(id) && !RESERVED_IDS.contains(&id)
}

/// `pub_use1b_12660092_010` -> env `pub`, region `use1b`, build, index.
/// `None` for ids that fail validation; never a guessed region.
pub fn parse_shard_id(id: &str) -> Option<ShardId> {
    if !valid_shard_id(id) {
        return None;
    }
    let Some(m) = SHARD_GRAMMAR.captures(id) else {
        return Some(ShardId {
            id: id.into(),
            env: None,
            region: None,
            build: None,
            index: None,
        });
    };
    let g = |i: usize| Some(m[i].to_string());
    Some(ShardId {
        id: id.into(),
        env: g(1),
        region: g(2),
        build: g(3),
        index: g(4),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    SessionBuild {
        build: String,
    },
    LoginHandle {
        handle: String,
    },
    JoinPu {
        address: String,
        port: i64,
        location_id: Option<String>,
        shard: ShardId,
    },
    Replicant {
        address: String,
        port: i64,
    },
    LostAuthority {
        player: String,
    },
    ChangeServer {
        phase: String,
        shard_persisted: bool,
        server: bool,
        multiplayer: bool,
    },
    ShardSeed {
        shard_id: String,
    },
    PlaceLocation {
        place: String,
    },
    PlaceQuantum {
        place: String,
    },
    PlaceRoute {
        place: String,
        destination: String,
    },
}

impl Kind {
    pub fn signal(&self) -> &'static str {
        match self {
            Kind::SessionBuild { .. } => "session_build",
            Kind::LoginHandle { .. } => "login_handle",
            Kind::JoinPu { .. } => "join_pu",
            Kind::Replicant { .. } => "replicant",
            Kind::LostAuthority { .. } => "lost_authority",
            Kind::ChangeServer { .. } => "change_server",
            Kind::ShardSeed { .. } => "shard_seed",
            Kind::PlaceLocation { .. } => "place_location",
            Kind::PlaceQuantum { .. } => "place_quantum",
            Kind::PlaceRoute { .. } => "place_route",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signal {
    pub kind: Kind,
    pub ts: Option<String>,
}

struct Sig {
    hint: &'static str,
    re: Regex,
    /// `None`: the shape matched but validation failed (no signal at all).
    make: fn(&Captures) -> Option<Kind>,
}

fn s(c: &Captures, i: usize) -> String {
    c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()
}

fn port(c: &Captures, i: usize) -> i64 {
    c.get(i).and_then(|m| m.as_str().parse().ok()).unwrap_or(0)
}

const IP: &str = r"(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})";

static TS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^<(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z)> ?").expect("ts regex")
});

static SIGS: LazyLock<Vec<Sig>> = LazyLock::new(|| {
    let re = |p: &str| Regex::new(p).expect("shard signature regex");
    vec![
        Sig {
            hint: "BackupNameAttachment",
            re: re(r#"BackupNameAttachment="\s*Build\((\d+)\)"#),
            make: |c| Some(Kind::SessionBuild { build: s(c, 1) }),
        },
        Sig {
            hint: "<Legacy login response>",
            re: re(r"<Legacy login response> .*?Handle\[([^\]]+)\]"),
            make: |c| Some(Kind::LoginHandle { handle: s(c, 1) }),
        },
        Sig {
            // Since 5.0 (verified on builds 13119881 and 13468618), where
            // `<Legacy login response>` is gone.
            hint: "<CLoginSession>",
            re: re(r"<CLoginSession> \[CompleteAuthentication\] .*?handle\[([^\]]+)\]"),
            make: |c| Some(Kind::LoginHandle { handle: s(c, 1) }),
        },
        Sig {
            hint: "<Join PU>",
            re: re(&format!(
                r"<Join PU> address\[{IP}\] port\[(\d+)\] shard\[([A-Za-z0-9_-]{{1,64}})\](?: locationId\[(-?\d+)\])?"
            )),
            make: |c| {
                let shard = parse_shard_id(&s(c, 3))?;
                Some(Kind::JoinPu {
                    address: s(c, 1),
                    port: port(c, 2),
                    location_id: c.get(4).map(|m| m.as_str().to_string()),
                    shard,
                })
            },
        },
        Sig {
            hint: "ViewName=\"Replicant ",
            re: re(&format!(r#"ViewName="Replicant {IP}:(\d+)""#)),
            make: |c| {
                Some(Kind::Replicant {
                    address: s(c, 1),
                    port: port(c, 2),
                })
            },
        },
        Sig {
            hint: "Reason: Lost authority",
            re: re(
                r"<ActorAction_ResetActionState> .*?Player: (\S+) \[(\d+)\], Reason: Lost authority",
            ),
            make: |c| Some(Kind::LostAuthority { player: s(c, 1) }),
        },
        Sig {
            hint: "<Change Server ",
            re: re(
                r"<Change Server (Start|End)> IsShardPersisted\[(\d)\] IsServer\[(\d)\] IsMultiplayer\[(\d)\]",
            ),
            make: |c| {
                Some(Kind::ChangeServer {
                    phase: s(c, 1).to_lowercase(),
                    shard_persisted: s(c, 2) == "1",
                    server: s(c, 3) == "1",
                    multiplayer: s(c, 4) == "1",
                })
            },
        },
        Sig {
            hint: "<ShardSeeding Success>",
            re: re(r"<ShardSeeding Success> ShardId\[([^\]]*)\]"),
            make: |c| Some(Kind::ShardSeed { shard_id: s(c, 1) }),
        },
        Sig {
            hint: "<RequestLocationInventory>",
            re: re(
                r"<RequestLocationInventory> Player\[([^\]]+)\] requested inventory for Location\[([^\]]+)\]",
            ),
            make: |c| Some(Kind::PlaceLocation { place: s(c, 2) }),
        },
        Sig {
            hint: "OnPlayerSelectedQuantumTarget",
            re: re(
                r"OnPlayerSelectedQuantumTarget\|Player has selected point (\S+) as their destination",
            ),
            make: |c| Some(Kind::PlaceQuantum { place: s(c, 1) }),
        },
        Sig {
            hint: "CSCItemNavigation::CalculateRoute|Projected Start Location is",
            re: re(
                r"CalculateRoute\|Projected Start Location is (.+?) for route to destination (\S+)",
            ),
            make: |c| {
                Some(Kind::PlaceRoute {
                    place: s(c, 1),
                    destination: s(c, 2),
                })
            },
        },
    ]
});

/// Classify one raw line.
pub fn match_signal(line: &str) -> Option<Signal> {
    for sig in SIGS.iter() {
        if !line.contains(sig.hint) {
            continue;
        }
        if let Some(c) = sig.re.captures(line) {
            // Matched shape, failed validation: no signal (like the JS).
            let kind = (sig.make)(&c)?;
            let ts = TS
                .captures(line)
                .and_then(|t| t.get(1))
                .map(|m| m.as_str().to_string());
            return Some(Signal { kind, ts });
        }
    }
    None
}
