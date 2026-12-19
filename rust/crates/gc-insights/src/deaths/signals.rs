//! Game.log signatures for local-player death detection (port of
//! `functions/deathSignatures.js`). A line in, a classified signal out.
//!
//! Verified (per the JS source): every signature below matched a real
//! Game.log of build 12660092, one player, one pilot fatal-collision death
//! (`rust/golden/fixtures/death-fatal-collision-pilot.log`, scrubbed).
//! `<Actor Death>` / `<Vehicle Destruction>` reuse the parser rules
//! (format-verified on SC <= 4.3.0 only).

use gc_model::{kinds, ParsedLine};
use regex::{Captures, Regex};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl serde::Serialize for Vec3 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("Vec3", 3)?;
        st.serialize_field("x", &self.x)?;
        st.serialize_field("y", &self.y)?;
        st.serialize_field("z", &self.z)?;
        st.end()
    }
}

impl<'de> serde::Deserialize<'de> for Vec3 {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct V {
            x: Option<f64>,
            y: Option<f64>,
            z: Option<f64>,
        }
        let v = V::deserialize(d)?;
        let n = |o: Option<f64>| o.unwrap_or(f64::NAN);
        Ok(Vec3 {
            x: n(v.x),
            y: n(v.y),
            z: n(v.z),
        })
    }
}

/// `<Vehicle> Fatal Collision` fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Collision {
    pub vehicle: String,
    pub part: String,
    pub pos: Vec3,
    pub zone: String,
    pub player_pilot: bool,
    pub hit_entity: String,
    pub distance: f64,
    pub rel_vel: Vec3,
    /// Magnitude of the relative velocity = impact speed (m/s).
    pub speed: f64,
    pub collider_id: f64,
    pub collider_name: String,
    pub collider_entity: String,
    pub frame_ms: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CorpseItem {
    pub instance: String,
    pub item_class: String,
    pub port: String,
    pub class_guid: String,
    pub kept: bool,
    pub is_body: bool,
    pub body_id: Option<String>,
}

/// One classified line.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    SessionBuild {
        build: String,
    },
    SessionStart {
        started_on: String,
    },
    LoginCharacter {
        geid: String,
        name: String,
        state: String,
    },
    LoginHandle {
        handle: String,
    },
    FatalCollision(Box<Collision>),
    ClearDriver {
        geid: String,
        vehicle: String,
    },
    ActorDead {
        actor: String,
        geid: String,
        from_zone: String,
        to_zone: String,
        reason: String,
    },
    Incapacitated,
    CorpseItem(Box<CorpseItem>),
    CorpseMarker {
        corpse_id: String,
        actor: String,
    },
    BindLayout {
        geid: String,
    },
    BindEnd {
        geid: String,
    },
    Spawned,
    InventoryLocation {
        player: String,
        landing_from: String,
        landing_to: String,
    },
    Route {
        vehicle: String,
        start: String,
        destination: String,
    },
    QuantumTarget {
        vehicle: String,
    },
    NoRoute,
    InventoryClosed {
        player: String,
    },
    CvarDisplayInfo {
        value: f64,
    },
    /// `<Actor Death>` (SC <= 4.3.0).
    ActorDeath(Box<KillFields>),
    /// `<Vehicle Destruction>` (SC <= 4.3.0), or `<Vehicle Destroyed>`
    /// (SC 4.x and later, verified on 4.10 only; `current` is true).
    VehicleDestruction(Box<VehicleDestroyedFields>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KillFields {
    pub victim: Option<String>,
    pub victim_id: Option<String>,
    pub zone: Option<String>,
    pub killer: Option<String>,
    pub killer_id: Option<String>,
    pub weapon: Option<String>,
    pub weapon_class: Option<String>,
    pub damage_type: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VehicleDestroyedFields {
    pub vehicle: Option<String>,
    pub zone: Option<String>,
    pub driver: Option<String>,
    pub driver_id: Option<String>,
    pub from_level: f64,
    pub to_level: f64,
    pub causer: Option<String>,
    pub causer_id: Option<String>,
    pub damage_type: Option<String>,
    /// `<Vehicle Destroyed>` only: owner's player id (GEID), the reason
    /// (`Combat`, `Collision`, `SelfDestruct`, ...). No zone, no driver name.
    pub owner_id: Option<String>,
    pub reason: Option<String>,
    /// The current `<Vehicle Destroyed>` line rather than the old one.
    pub current: bool,
}

impl Kind {
    /// The JS signal name (`fatal_collision`, ...).
    pub fn signal(&self) -> &'static str {
        match self {
            Kind::SessionBuild { .. } => "session_build",
            Kind::SessionStart { .. } => "session_start",
            Kind::LoginCharacter { .. } => "login_character",
            Kind::LoginHandle { .. } => "login_handle",
            Kind::FatalCollision(_) => "fatal_collision",
            Kind::ClearDriver { .. } => "clear_driver",
            Kind::ActorDead { .. } => "actor_dead",
            Kind::Incapacitated => "incapacitated",
            Kind::CorpseItem(_) => "corpse_item",
            Kind::CorpseMarker { .. } => "corpse_marker",
            Kind::BindLayout { .. } => "bind_layout",
            Kind::BindEnd { .. } => "bind_end",
            Kind::Spawned => "spawned",
            Kind::InventoryLocation { .. } => "inventory_location",
            Kind::Route { .. } => "route",
            Kind::QuantumTarget { .. } => "quantum_target",
            Kind::NoRoute => "no_route",
            Kind::InventoryClosed { .. } => "inventory_closed",
            Kind::CvarDisplayInfo { .. } => "cvar_displayinfo",
            Kind::ActorDeath(_) => "actor_death",
            Kind::VehicleDestruction(_) => "vehicle_destruction",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signal {
    pub kind: Kind,
    /// The line's own `<ISO>` stamp, if it has one.
    pub ts: Option<String>,
}

const NUM: &str = r"(-?[\d.]+)";

struct Sig {
    hint: &'static str,
    re: Regex,
    make: fn(&Captures) -> Kind,
}

fn s(c: &Captures, i: usize) -> String {
    c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()
}

/// JS `Number(text)` for the digit-and-dot captures used here.
fn n(c: &Captures, i: usize) -> f64 {
    c.get(i)
        .and_then(|m| m.as_str().parse::<f64>().ok())
        .unwrap_or(f64::NAN)
}

static TS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^<(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z)> ?").expect("ts regex")
});
static BODY_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_(\d+)$").expect("body id"));

const BODY_CLASS: &str = "body_01_noMagicPocket";

static SIGS: LazyLock<Vec<Sig>> = LazyLock::new(|| {
    let re = |p: &str| Regex::new(p).expect("death signature regex");
    let fatal = format!(
        concat!(
            r"<FatalCollision> Fatal Collision occured for vehicle (\S+) ",
            r"\[Part: ([^,]+), Pos: x: {n}, y: {n}, z: {n}, Zone: ([^,]+), PlayerPilot: ([01])\] ",
            r"after hitting entity: (.+?) \[Zone: ([^\s\]]*) State: ([^\]]*)\]\. ",
            r"Hit Pos: x: {n}, y: {n}, z: {n}, Distance: {n}, ",
            r"Relative Vel: x: {n}, y: {n}, z: {n}, ",
            r"Collider \[Id: (-?\d+), Name: ([^,]*), PhysType: (-?\d+), Entity: ([^,]*), LocalExtents: [^\]]*\], ",
            r"LastFrameTime \(ms\): ([\d.]+)"
        ),
        n = NUM
    );
    vec![
        Sig {
            hint: "BackupNameAttachment",
            re: re(r#"BackupNameAttachment="\s*Build\((\d+)\)"#),
            make: |c| Kind::SessionBuild { build: s(c, 1) },
        },
        Sig {
            hint: "Log started on",
            re: re(r"Log started on (.+?)\s*$"),
            make: |c| Kind::SessionStart {
                started_on: s(c, 1),
            },
        },
        Sig {
            hint: "<AccountLoginCharacterStatus_Character>",
            re: re(
                r"<AccountLoginCharacterStatus_Character> Character: .*? geid (\d+) - accountId \d+ - name (\S+) - state (\S+)",
            ),
            make: |c| Kind::LoginCharacter {
                geid: s(c, 1),
                name: s(c, 2),
                state: s(c, 3),
            },
        },
        Sig {
            hint: "<Legacy login response>",
            re: re(r"<Legacy login response> .*?Handle\[([^\]]+)\]"),
            make: |c| Kind::LoginHandle { handle: s(c, 1) },
        },
        Sig {
            // Since 5.0 (verified on builds 13119881 and 13468618), where
            // `<Legacy login response>` is gone.
            hint: "<CLoginSession>",
            re: re(r"<CLoginSession> \[CompleteAuthentication\] .*?handle\[([^\]]+)\]"),
            make: |c| Kind::LoginHandle { handle: s(c, 1) },
        },
        Sig {
            // CIG's own typo "occured" is in the real line.
            hint: "<FatalCollision>",
            re: re(&fatal),
            make: |c| {
                let rel_vel = Vec3 {
                    x: n(c, 15),
                    y: n(c, 16),
                    z: n(c, 17),
                };
                Kind::FatalCollision(Box::new(Collision {
                    vehicle: s(c, 1),
                    part: s(c, 2),
                    pos: Vec3 {
                        x: n(c, 3),
                        y: n(c, 4),
                        z: n(c, 5),
                    },
                    zone: s(c, 6),
                    player_pilot: s(c, 7) == "1",
                    hit_entity: s(c, 8),
                    distance: n(c, 14),
                    speed: (rel_vel.x.powi(2) + rel_vel.y.powi(2) + rel_vel.z.powi(2)).sqrt(),
                    rel_vel,
                    collider_id: n(c, 18),
                    collider_name: s(c, 19),
                    collider_entity: s(c, 21),
                    frame_ms: n(c, 22),
                }))
            },
        },
        Sig {
            hint: "CVehicleMovementBase::ClearDriver",
            re: re(
                r"CVehicleMovementBase::ClearDriver: Local client node \[(\d+)\] releasing control token for '([^']+)' \[(\d+)\]",
            ),
            make: |c| Kind::ClearDriver {
                geid: s(c, 1),
                vehicle: s(c, 2),
            },
        },
        Sig {
            hint: "<[ActorState] Dead>",
            re: re(
                r"<\[ActorState\] Dead> .*?Actor '([^']+)' \[(\d+)\] ejected from zone '([^']+)' \[(\d+)\] to zone '([^']+)' \[(\d+)\] due to ([^\[]+?)\.?\s*\[",
            ),
            make: |c| Kind::ActorDead {
                actor: s(c, 1),
                geid: s(c, 2),
                from_zone: s(c, 3),
                to_zone: s(c, 5),
                reason: s(c, 7),
            },
        },
        Sig {
            // WEAK: replayed after respawn in the fixture; never opens an incident.
            hint: "\"Incapacitated:",
            re: re(r#"<SHUDEvent_OnNotification> Added notification "Incapacitated:"#),
            make: |_| Kind::Incapacitated,
        },
        Sig {
            hint: "PopulateItemPortForItemRecoveryEntitlement",
            re: re(
                r"\[CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement\]> Item '([^\s']+) - Class\(([^)]+)\)[^']*', Recorded data is: Port Name '([^']+)', Class GUID: '([0-9a-f-]+)'(?:, KeptId: '(\d+)')?",
            ),
            make: |c| {
                let instance = s(c, 1);
                let item_class = s(c, 2);
                let is_body = item_class == BODY_CLASS;
                let body_id = if is_body {
                    BODY_ID.captures(&instance).map(|m| s(&m, 1))
                } else {
                    None
                };
                Kind::CorpseItem(Box::new(CorpseItem {
                    instance,
                    item_class,
                    port: s(c, 3),
                    class_guid: s(c, 4),
                    kept: c.get(5).is_some(),
                    is_body,
                    body_id,
                }))
            },
        },
        Sig {
            hint: "name = CorpseMarker_",
            re: re(
                r"Force detaching ENTITY ATTACHMENT id = (\d+) name = CorpseMarker_\d+ to unblock removal of parent id = (\d+) name = (\S+)",
            ),
            make: |c| Kind::CorpseMarker {
                corpse_id: s(c, 2),
                actor: s(c, 3),
            },
        },
        Sig {
            hint: "<Bind Change Layout Player>",
            re: re(r#"<Bind Change Layout Player> .*?entityId=(\d+), className="Player""#),
            make: |c| Kind::BindLayout { geid: s(c, 1) },
        },
        Sig {
            hint: "<Recv Bind Batch End Player>",
            re: re(r"<Recv Bind Batch End Player> .*?playerGEID=(\d+)"),
            make: |c| Kind::BindEnd { geid: s(c, 1) },
        },
        Sig {
            hint: "[CSessionManager::OnClientSpawned]",
            re: re(r"\[CSessionManager::OnClientSpawned\] Spawned!"),
            make: |_| Kind::Spawned,
        },
        Sig {
            hint: "<Update Inventory Location>",
            re: re(
                r"<Update Inventory Location> Player \[([^\]]+)\] is changing location\. Landing \[(\d+)\] -> \[(\d+)\]\. Location \[(\d+)\] -> \[(\d+)\]",
            ),
            make: |c| Kind::InventoryLocation {
                player: s(c, 1),
                landing_from: s(c, 2),
                landing_to: s(c, 3),
            },
        },
        Sig {
            hint: "CSCItemNavigation::CalculateRoute",
            re: re(
                r"\| (\S+)\[\d+\]\|CSCItemNavigation::CalculateRoute\|Projected Start Location is (.+?) for route to destination (\S+)",
            ),
            make: |c| Kind::Route {
                vehicle: s(c, 1),
                start: s(c, 2),
                destination: s(c, 3),
            },
        },
        Sig {
            hint: "OnPlayerSelectedQuantumTarget",
            re: re(r"\| (\S+)\[\d+\]\|CSCItemNavigation::OnPlayerSelectedQuantumTarget\|"),
            make: |c| Kind::QuantumTarget { vehicle: s(c, 1) },
        },
        Sig {
            hint: "GetStarmapRouteSegmentData|No Route loaded!",
            re: re(r"CSCItemNavigation::GetStarmapRouteSegmentData\|No Route loaded!"),
            make: |_| Kind::NoRoute,
        },
        Sig {
            hint: "<Close Inventory Grid>",
            re: re(r"<Close Inventory Grid> Player\[([^\]]+)\] closing inventory"),
            make: |c| Kind::InventoryClosed { player: s(c, 1) },
        },
        Sig {
            hint: "r_DisplayInfo = ",
            re: re(r"^\s*r_DisplayInfo = (\d+)"),
            make: |c| Kind::CvarDisplayInfo { value: n(c, 1) },
        },
    ]
});

/// Every signal name of the signature table, in table order.
pub fn signal_names() -> Vec<&'static str> {
    vec![
        "session_build",
        "session_start",
        "login_character",
        "login_handle",
        "fatal_collision",
        "clear_driver",
        "actor_dead",
        "incapacitated",
        "corpse_item",
        "corpse_marker",
        "bind_layout",
        "bind_end",
        "spawned",
        "inventory_location",
        "route",
        "quantum_target",
        "no_route",
        "inventory_closed",
        "cvar_displayinfo",
    ]
}

/// Split the leading `<ISO timestamp> ` prefix off a raw line.
pub fn split_timestamp(line: &str) -> (Option<&str>, &str) {
    match TS.captures(line) {
        Some(c) => {
            let all = c.get(0).map(|m| m.end()).unwrap_or(0);
            (c.get(1).map(|m| m.as_str()), &line[all..])
        }
        None => (None, line),
    }
}

/// Classify one raw line. `parsed` is the gc-parse result for it when the
/// caller already has one; kill and vehicle-destruction lines need it (it
/// is computed here when missing).
pub fn match_signal(line: &str, parsed: Option<&ParsedLine>) -> Option<Signal> {
    for sig in SIGS.iter() {
        if !line.contains(sig.hint) {
            continue;
        }
        let (ts, rest) = split_timestamp(line);
        if let Some(c) = sig.re.captures(rest) {
            return Some(Signal {
                kind: (sig.make)(&c),
                ts: ts.map(str::to_string),
            });
        }
    }
    if line.contains("<Actor Death>")
        || line.contains("<Vehicle Destruction>")
        || line.contains("<Vehicle Destroyed>")
    {
        let own;
        let ev = match parsed {
            Some(p) if p.kind != kinds::LOG_NOTICE => p,
            Some(p) => {
                own = gc_parse::current::read(p)?;
                &own
            }
            None => {
                own = gc_parse::parse_line_current(line)?;
                &own
            }
        };
        let f = |k: &str| ev.str_field(k).map(str::to_string);
        if ev.kind == kinds::KILL {
            return Some(Signal {
                ts: ev.timestamp.clone(),
                kind: Kind::ActorDeath(Box::new(KillFields {
                    victim: f("victim"),
                    victim_id: f("victimId"),
                    zone: f("zone"),
                    killer: f("killer"),
                    killer_id: f("killerId"),
                    weapon: f("weapon"),
                    weapon_class: f("weaponClass"),
                    damage_type: f("damageType"),
                })),
            });
        }
        if ev.kind == kinds::VEHICLE_DESTROY {
            let num = |k: &str| {
                ev.str_field(k)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(f64::NAN)
            };
            return Some(Signal {
                ts: ev.timestamp.clone(),
                kind: Kind::VehicleDestruction(Box::new(VehicleDestroyedFields {
                    vehicle: f("vehicle"),
                    zone: f("zone"),
                    driver: f("driver"),
                    driver_id: f("driverId"),
                    from_level: num("fromLevel"),
                    to_level: num("toLevel"),
                    causer: f("attacker"),
                    causer_id: f("attackerId"),
                    damage_type: f("damageType"),
                    owner_id: f("ownerId"),
                    reason: f("reason"),
                    current: ev.tag.as_deref() == Some("Vehicle Destroyed"),
                })),
            });
        }
    }
    None
}
