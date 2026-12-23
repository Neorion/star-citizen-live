//! The one latest-frame cell: what the app keeps from a telemetry frame.
//!
//! Only derived, display-ready fields. Left out on purpose: the player
//! handle (`ActorState.player_name`), the aUEC balance, force feedback,
//! weapon display settings, doors, lights and everything else the app has
//! no use for yet. Vitals, the ship's instruments, shields, power, warning
//! lights, weapons and countermeasures feed the Cockpit tab and the alerts
//! (U3, items T1 and T2); they are the player's own data, shown to them on
//! this PC only.

use sc_telemetry_client::TrackedContract;
use sc_telemetry_proto::v1::countermeasures::CountermeasureType;
use sc_telemetry_proto::v1::vehicle_annunciator::AnnunciatorState;
use sc_telemetry_proto::v1::{
    ActorCrewRole, ActorEnvironment, ActorLocomotionState, ActorOperatorMode, ActorState,
    ActorVitals, GameDebugInfo, GameState, Gauge, QuantumTravelState, TelemetryStreamResponse,
    VehicleMasterMode, VehicleState, WeaponsFrame,
};

/// What the app shows from the latest frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// "Main menu", "Loading" or "In the universe".
    pub game_state: &'static str,
    pub menu_open: bool,
    /// Star map names, outermost first (system, planet, moon, place).
    pub places: Vec<String>,
    /// The law jurisdiction the HUD names, if any.
    pub jurisdiction: Option<String>,
    pub armistice: bool,
    /// "On foot", "EVA" (extra-vehicular activity) or "Seated".
    pub locomotion: Option<&'static str>,
    pub seat: Option<String>,
    /// "Pilot", "Gunner" or "Crew" (only while seated).
    pub crew_role: Option<&'static str>,
    /// The seat's mode: "Flight", "Combat", "Mining", ... (only while seated).
    pub operator_mode: Option<&'static str>,
    /// The player's own body and surroundings.
    pub vitals: Option<Vitals>,
    pub vehicle: Option<VehicleInfo>,
    /// Instruments, shields, power and warning lights of the vehicle the
    /// player controls.
    pub ship: Option<ShipPanel>,
    /// Weapons and countermeasures, while the player has weapon controls.
    pub weapons: Option<WeaponsPanel>,
    pub quantum: Option<QuantumInfo>,
    pub contract: Option<ContractInfo>,
    /// The player's own CrimeStat level (0 is clean).
    pub crime_stat: u32,
    /// Present only while the game's "Game Telemetry Debug Info" option is on.
    pub shard: Option<String>,
    pub server_fps: Option<f32>,
    pub server_hitches: Option<u32>,
    pub client_fps: Option<f32>,
    pub ping_ms: Option<f32>,
    pub packet_loss_percent: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VehicleInfo {
    pub name: String,
    pub class_name: String,
    pub manufacturer: String,
}

/// The player's vitals and surroundings. Ratios are 0.0 to 1.0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vitals {
    pub health: Option<f32>,
    pub oxygen: Option<f32>,
    pub hunger: Option<f32>,
    pub thirst: Option<f32>,
    /// Core body temperature, degrees Celsius.
    pub body_temp_c: Option<f32>,
    /// Beats per minute (0 when the game sends none).
    pub heart_rate: f32,
    /// In G (1.0 is Earth gravity).
    pub gravity: f32,
    /// In atmospheres.
    pub pressure_atm: f32,
    /// 0 sober, 1 mildly intoxicated, 2 intoxicated, 3 overdosed.
    pub intoxication: i32,
    /// Outside the suit, degrees Celsius.
    pub outside_temp_c: Option<f32>,
    /// The game's radiation exposure rate at the player's position.
    pub radiation: Option<f32>,
    /// Safe to breathe without a helmet.
    pub breathable: Option<bool>,
}

/// One light of the ship's warning panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    /// Not reported.
    Unknown,
    Nominal,
    Off,
    Minor {
        flashing: bool,
    },
    Major {
        flashing: bool,
    },
}

impl Light {
    fn from_i32(v: i32) -> Light {
        match AnnunciatorState::try_from(v) {
            Ok(AnnunciatorState::Nominal) => Light::Nominal,
            Ok(AnnunciatorState::Off) => Light::Off,
            Ok(AnnunciatorState::MinorFlashing) => Light::Minor { flashing: true },
            Ok(AnnunciatorState::MinorOn) => Light::Minor { flashing: false },
            Ok(AnnunciatorState::MajorFlashing) => Light::Major { flashing: true },
            Ok(AnnunciatorState::MajorOn) => Light::Major { flashing: false },
            _ => Light::Unknown,
        }
    }
    /// A minor or major warning (steady or flashing).
    pub fn is_warning(self) -> bool {
        matches!(self, Light::Minor { .. } | Light::Major { .. })
    }
    pub fn is_major(self) -> bool {
        matches!(self, Light::Major { .. })
    }
}

/// The ten warning lights, in the game's order.
pub const LIGHT_NAMES: [(&str, &str); 10] = [
    ("PWR", "Power"),
    ("WPN", "Weapons"),
    ("THR", "Thrusters"),
    ("SHLD", "Shields"),
    ("COOL", "Coolers"),
    ("QDRV", "Quantum drive"),
    ("RADR", "Radar"),
    ("PROX", "Proximity"),
    ("HIT", "Taking hits"),
    ("MISL", "Incoming missile"),
];

/// Power per system group, in this order: powerplants, engines, weapons,
/// coolers, life support, gravity, sensors, shield generators, shield
/// emitters.
pub const POWER_NAMES: [&str; 9] = [
    "Power plant",
    "Engines",
    "Weapons",
    "Coolers",
    "Life support",
    "Gravity",
    "Sensors",
    "Shield gen.",
    "Shield emit.",
];

/// The ship's instruments and state, as the cockpit shows them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShipPanel {
    /// "Spaceship", "Ground", "Gravlev" or "Boat".
    pub kind: Option<&'static str>,
    /// Metres a second.
    pub speed: Option<f32>,
    /// 0.0 to 1.0.
    pub hydrogen_fuel: Option<f32>,
    /// 0.0 to 1.0; `None` when the ship has no quantum fuel tank.
    pub quantum_fuel: Option<f32>,
    /// Current and peak G.
    pub g_now: Option<f32>,
    pub g_peak: Option<f32>,
    /// Above sea level, metres; only near a planet.
    pub altitude: Option<f32>,
    /// Above the ground below, metres.
    pub radar_altitude: Option<f32>,
    /// Metres a second, negative when falling.
    pub vertical_speed: Option<f32>,
    /// Degrees, 0 to 360.
    pub heading: Option<f32>,
    pub boost_reserves: Option<f32>,
    pub boost_critical: bool,
    pub landed: bool,
    /// "NAV", "SCM" or "Stealth".
    pub master_mode: Option<&'static str>,
    /// False while spooling into the mode.
    pub master_spooled: bool,
    /// Overall shield level, 0.0 to 1.0.
    pub shield_level: Option<f32>,
    /// Shield faces in the game's order: Front, Back, Left, Right (1, 2
    /// or 4 of them).
    pub shield_faces: Vec<f32>,
    /// Hull and items, 0.0 to 1.0 (1.0 undamaged).
    pub health: Option<f32>,
    /// On or off per system, in [`POWER_NAMES`] order; `None` when the
    /// game sends no power state.
    pub power: Option<[bool; 9]>,
    /// In [`LIGHT_NAMES`] order; `None` when the game sends no panel.
    pub lights: Option<[Light; 10]>,
}

impl ShipPanel {
    pub fn light(&self, code: &str) -> Light {
        let Some(lights) = self.lights else {
            return Light::Unknown;
        };
        LIGHT_NAMES
            .iter()
            .position(|(c, _)| *c == code)
            .map_or(Light::Unknown, |i| lights[i])
    }

    /// The name of shield face `i` for a ship with `n` faces.
    pub fn face_name(n: usize, i: usize) -> &'static str {
        match (n, i) {
            (1, _) => "Bubble",
            (2, 0) | (4, 0) => "Front",
            (2, 1) | (4, 1) => "Back",
            (4, 2) => "Left",
            (4, 3) => "Right",
            _ => "Face",
        }
    }
}

/// Weapons and countermeasures.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponsPanel {
    pub preset: Option<String>,
    pub weapons: Vec<WeaponInfo>,
    /// Decoys (flares) left, if the ship carries them.
    pub decoys: Option<u32>,
    /// Noise (chaff) left, if the ship carries it.
    pub noise: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponInfo {
    pub name: String,
    pub powered: bool,
    pub ready: bool,
    pub in_preset: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuantumInfo {
    /// "Off", "Idle", "Aligning", "Travelling" or "Cooldown".
    pub state: &'static str,
    pub destination: Option<String>,
    pub eta_seconds: Option<f32>,
    pub remaining_km: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContractInfo {
    pub title: String,
    pub objective: Option<String>,
    pub objectives_completed: u32,
    pub objectives_total: u32,
    /// When it times out, UTC milliseconds since 1970; `None` without a
    /// time limit.
    pub ends_at_ms: Option<i64>,
}

impl Snapshot {
    /// Build the snapshot from a frame and the SDK's latched tracked
    /// contract (contract details arrive only when they change).
    pub fn from_frame(frame: &TelemetryStreamResponse, contract: Option<&TrackedContract>) -> Self {
        let mut s = Snapshot::default();
        if let Some(game) = &frame.game {
            s.game_state = match GameState::try_from(game.state) {
                Ok(GameState::FrontEnd) => "Main menu",
                Ok(GameState::Loading) => "Loading",
                Ok(GameState::InGame) => "In the universe",
                _ => "Unknown",
            };
            s.menu_open = game.menu_open;
            if let Some(d) = &game.debug {
                s.debug(d);
            }
        }
        if let Some(actor) = frame.actor.as_ref() {
            if let Some(state) = actor.state.as_ref() {
                s.actor(state);
            }
            if actor.vitals.is_some() || actor.environment.is_some() {
                s.vitals = Some(Vitals::from_frame(
                    actor.vitals.as_ref(),
                    actor.environment.as_ref(),
                ));
            }
        }
        if let Some(v) = frame.vehicle.as_ref().and_then(|v| v.state.as_ref()) {
            s.vehicle(v);
        }
        if let Some(w) = frame.weapons.as_ref() {
            s.weapons = Some(WeaponsPanel::from_frame(w));
        }
        if let Some(details) = contract.and_then(|c| c.details.as_deref()) {
            s.contract = Some(ContractInfo {
                title: details.title.clone(),
                objective: details
                    .current_objective
                    .as_ref()
                    .map(|o| o.text.clone())
                    .filter(|t| !t.is_empty()),
                objectives_completed: details.objectives_completed,
                objectives_total: details.objectives_total,
                ends_at_ms: details.ends_at_unix_ms,
            });
        }
        s
    }

    fn debug(&mut self, d: &GameDebugInfo) {
        self.client_fps = Some(d.fps);
        self.shard = d
            .shard_name
            .clone()
            .or_else(|| d.shard_id.clone())
            .filter(|s| !s.is_empty());
        if let Some(n) = &d.network {
            self.ping_ms = Some(n.ping_ms);
            self.packet_loss_percent = Some(n.packet_loss_percent);
        }
        if let Some(srv) = &d.server {
            self.server_fps = Some(srv.fps);
            self.server_hitches = Some(srv.hitch_count);
        }
    }

    fn actor(&mut self, a: &ActorState) {
        // `a.player_name` and `a.uec_balance` are read by nobody.
        self.locomotion = match ActorLocomotionState::try_from(a.locomotion) {
            Ok(ActorLocomotionState::OnFoot) => Some("On foot"),
            Ok(ActorLocomotionState::Eva) => Some("EVA"),
            Ok(ActorLocomotionState::Seated) => Some("Seated"),
            _ => None,
        };
        self.seat = Some(a.seat_name.clone()).filter(|s| !s.is_empty());
        self.crew_role = match ActorCrewRole::try_from(a.crew_role) {
            Ok(ActorCrewRole::Pilot) => Some("Pilot"),
            Ok(ActorCrewRole::Gunner) => Some("Gunner"),
            Ok(ActorCrewRole::Crew) => Some("Crew"),
            _ => None,
        };
        self.operator_mode = a
            .operator_mode
            .and_then(|m| ActorOperatorMode::try_from(m).ok())
            .and_then(|m| match m {
                ActorOperatorMode::Inactive => Some("Inactive"),
                ActorOperatorMode::Flight => Some("Flight"),
                ActorOperatorMode::Combat => Some("Combat"),
                ActorOperatorMode::Turret => Some("Turret"),
                ActorOperatorMode::Missile => Some("Missile"),
                ActorOperatorMode::Scanning => Some("Scanning"),
                ActorOperatorMode::Mining => Some("Mining"),
                ActorOperatorMode::QuantumNavigation => Some("Quantum"),
                ActorOperatorMode::Refuel => Some("Refuel"),
                ActorOperatorMode::Salvage => Some("Salvage"),
                _ => None,
            });
        self.crime_stat = a.crime_stat;
        if let Some(loc) = &a.location {
            self.places = loc
                .hierarchy
                .iter()
                .map(|l| l.display_name.clone())
                .filter(|n| !n.is_empty())
                .collect();
            self.jurisdiction = loc
                .jurisdiction
                .as_ref()
                .map(|j| j.display_name.clone())
                .filter(|n| !n.is_empty());
            self.armistice = loc.armistice_zone;
        }
    }

    fn vehicle(&mut self, v: &VehicleState) {
        self.vehicle = Some(VehicleInfo {
            name: v.name.clone(),
            class_name: v.class_name.clone(),
            manufacturer: v.manufacturer.clone(),
        });
        self.ship = Some(ShipPanel::from_state(v));
        if let Some(q) = &v.quantum_travel {
            self.quantum = Some(QuantumInfo {
                state: match QuantumTravelState::try_from(q.state) {
                    Ok(QuantumTravelState::Off) => "Off",
                    Ok(QuantumTravelState::Idle) => "Idle",
                    Ok(QuantumTravelState::Aligning) => "Aligning",
                    Ok(QuantumTravelState::Traveling) => "Travelling",
                    Ok(QuantumTravelState::Cooldown) => "Cooldown",
                    _ => "Unknown",
                },
                destination: q
                    .destination
                    .as_ref()
                    .map(|d| d.display_name.clone())
                    .filter(|n| !n.is_empty()),
                eta_seconds: q.eta_seconds,
                remaining_km: q.remaining_distance_m.map(|m| m / 1000.0),
            });
        }
    }

    /// The player sits in the pilot's seat of a vehicle.
    pub fn is_piloting(&self) -> bool {
        self.ship.is_some() && self.crew_role == Some("Pilot")
    }

    /// "Stanton › Hurston › Lorville", or `None` while the place is unknown.
    pub fn place_line(&self) -> Option<String> {
        (!self.places.is_empty()).then(|| self.places.join(" › "))
    }
}

fn ratio(g: Option<&Gauge>) -> Option<f32> {
    g.filter(|g| g.max > 0.0)
        .map(|g| (g.current / g.max).clamp(0.0, 1.0))
}

impl Vitals {
    fn from_frame(v: Option<&ActorVitals>, e: Option<&ActorEnvironment>) -> Vitals {
        let mut out = Vitals::default();
        if let Some(v) = v {
            out.health = ratio(v.health.as_ref());
            out.oxygen = ratio(v.oxygen.as_ref());
            out.hunger = ratio(v.hunger.as_ref());
            out.thirst = ratio(v.thirst.as_ref());
            out.body_temp_c = v.body_temperature.as_ref().map(|g| g.current);
            out.heart_rate = v.heart_rate;
            out.gravity = v.gravity;
            out.pressure_atm = v.pressure;
            out.intoxication = v.intoxication_level;
        }
        if let Some(e) = e {
            out.outside_temp_c = Some(e.external_temperature);
            out.radiation = Some(e.ambient_radiation_rate);
            out.breathable = Some(e.breathable_atmosphere);
        }
        out
    }
}

impl ShipPanel {
    fn from_state(v: &VehicleState) -> ShipPanel {
        use sc_telemetry_proto::v1::VehicleType;
        let mut p = ShipPanel {
            kind: match VehicleType::try_from(v.r#type) {
                Ok(VehicleType::Spaceship) => Some("Spaceship"),
                Ok(VehicleType::Ground) => Some("Ground"),
                Ok(VehicleType::Gravlev) => Some("Gravlev"),
                Ok(VehicleType::Boat) => Some("Boat"),
                _ => None,
            },
            health: v.health.map(|h| h.clamp(0.0, 1.0)),
            ..Default::default()
        };
        if let Some(f) = &v.flight {
            if let Some(st) = &f.state {
                p.landed = st.is_landed;
            }
            if let Some(i) = &f.instruments {
                p.speed = Some(i.speed);
                p.hydrogen_fuel = Some(i.hydrogen_fuel.clamp(0.0, 1.0));
                p.quantum_fuel = i.quantum_fuel.map(|q| q.clamp(0.0, 1.0));
                if let Some(g) = &i.g_meter {
                    p.g_now = Some(g.current);
                    p.g_peak = Some(g.max);
                }
                p.altitude = i.altitude;
                p.radar_altitude = Some(i.radar_altitude);
                p.vertical_speed = Some(i.vertical_speed_indicator);
                p.heading = Some(i.heading);
                if let Some(b) = &i.boost {
                    p.boost_reserves = Some(b.reserves.clamp(0.0, 1.0));
                    p.boost_critical = b.critical;
                }
            }
        }
        if let Some(m) = &v.master_mode {
            p.master_mode = match VehicleMasterMode::try_from(m.mode) {
                Ok(VehicleMasterMode::Navigation) => Some("NAV"),
                Ok(VehicleMasterMode::Scm) => Some("SCM"),
                Ok(VehicleMasterMode::Stealth) => Some("Stealth"),
                _ => None,
            };
            p.master_spooled = m.spooled;
        }
        if let Some(sh) = &v.shields {
            p.shield_level = Some(sh.level.clamp(0.0, 1.0));
            p.shield_faces = sh.faces.iter().map(|f| f.clamp(0.0, 1.0)).collect();
        }
        if let Some(pw) = &v.power {
            p.power = Some([
                pw.powerplants,
                pw.engines,
                pw.weapons,
                pw.coolers,
                pw.life_support,
                pw.gravity_generators,
                pw.sensors,
                pw.shield_generators,
                pw.shield_emitters,
            ]);
        }
        if let Some(a) = &v.annunciators {
            p.lights = Some([
                Light::from_i32(a.pwr),
                Light::from_i32(a.wpn),
                Light::from_i32(a.thr),
                Light::from_i32(a.shld),
                Light::from_i32(a.cool),
                Light::from_i32(a.qdrv),
                Light::from_i32(a.radr),
                Light::from_i32(a.prox),
                Light::from_i32(a.hit),
                Light::from_i32(a.misl),
            ]);
        }
        p
    }
}

impl WeaponsPanel {
    fn from_frame(w: &WeaponsFrame) -> WeaponsPanel {
        let mut p = WeaponsPanel {
            preset: Some(w.preset_name.clone()).filter(|n| !n.is_empty()),
            weapons: w
                .weapons
                .iter()
                .map(|x| WeaponInfo {
                    name: x.name.clone(),
                    powered: x.is_powered,
                    ready: x.ready_to_fire,
                    in_preset: x.contained_in_preset,
                })
                .collect(),
            ..Default::default()
        };
        for c in &w.countermeasures {
            match CountermeasureType::try_from(c.r#type) {
                Ok(CountermeasureType::Decoy) => {
                    *p.decoys.get_or_insert(0) += c.amount;
                }
                Ok(CountermeasureType::Noise) => {
                    *p.noise.get_or_insert(0) += c.amount;
                }
                _ => {}
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_telemetry_proto::v1::{
        ActorFrame, ActorLocation, GameFrame, LocationName, VehicleFrame,
    };

    fn name(n: &str) -> LocationName {
        LocationName {
            id: format!("id-{n}"),
            display_name: n.to_string(),
        }
    }

    #[test]
    fn keeps_place_ship_and_state_but_not_the_handle_or_balance() {
        let frame = TelemetryStreamResponse {
            game: Some(GameFrame {
                state: GameState::InGame as i32,
                ..Default::default()
            }),
            actor: Some(ActorFrame {
                state: Some(ActorState {
                    locomotion: ActorLocomotionState::Seated as i32,
                    seat_name: "Pilot".into(),
                    uec_balance: 123_456,
                    player_name: "Placeholder_Pilot".into(),
                    location: Some(ActorLocation {
                        hierarchy: vec![name("Stanton"), name("Hurston"), name("Lorville")],
                        jurisdiction: Some(name("Hurston Dynamics")),
                        armistice_zone: true,
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            vehicle: Some(VehicleFrame {
                state: Some(VehicleState {
                    name: "Placeholder Ship".into(),
                    class_name: "PLACEHOLDER_SHIP".into(),
                    manufacturer: "Placeholder Works".into(),
                    ..Default::default()
                }),
            }),
            ..Default::default()
        };
        let s = Snapshot::from_frame(&frame, None);
        assert_eq!(s.game_state, "In the universe");
        assert_eq!(
            s.place_line().as_deref(),
            Some("Stanton › Hurston › Lorville")
        );
        assert_eq!(s.jurisdiction.as_deref(), Some("Hurston Dynamics"));
        assert!(s.armistice);
        assert_eq!(s.locomotion, Some("Seated"));
        assert_eq!(s.vehicle.as_ref().unwrap().name, "Placeholder Ship");
        let dbg = format!("{s:?}");
        assert!(!dbg.contains("Placeholder_Pilot"), "no player handle");
        assert!(!dbg.contains("123456"), "no balance");
    }

    #[test]
    fn reads_vitals_air_weapons_and_countermeasures() {
        use sc_telemetry_proto::v1::{
            countermeasures::CountermeasureType as Cm, ActorEnvironment, ActorFrame, ActorVitals,
            Countermeasures, Gauge, WeaponState, WeaponsFrame,
        };
        let g = |current, max| Some(Gauge { current, max });
        let frame = TelemetryStreamResponse {
            actor: Some(ActorFrame {
                vitals: Some(ActorVitals {
                    health: g(40.0, 100.0),
                    oxygen: g(150.0, 100.0),
                    hunger: g(0.0, 0.0),
                    body_temperature: g(36.6, 45.0),
                    heart_rate: 88.0,
                    gravity: 0.3,
                    ..Default::default()
                }),
                environment: Some(ActorEnvironment {
                    external_temperature: -40.0,
                    ambient_radiation_rate: 0.0,
                    breathable_atmosphere: false,
                }),
                ..Default::default()
            }),
            weapons: Some(WeaponsFrame {
                preset_name: "Placeholder preset".into(),
                weapons: vec![WeaponState {
                    name: "Placeholder Cannon".into(),
                    is_powered: true,
                    ready_to_fire: false,
                    contained_in_preset: true,
                }],
                countermeasures: vec![
                    Countermeasures {
                        r#type: Cm::Decoy as i32,
                        amount: 6,
                    },
                    Countermeasures {
                        r#type: Cm::Decoy as i32,
                        amount: 2,
                    },
                    Countermeasures {
                        r#type: Cm::Noise as i32,
                        amount: 3,
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let s = Snapshot::from_frame(&frame, None);
        let v = s.vitals.unwrap();
        assert_eq!(v.health, Some(0.4));
        assert_eq!(v.oxygen, Some(1.0), "clamped to full");
        assert_eq!(v.hunger, None, "a gauge with no maximum is not reported");
        assert_eq!(v.body_temp_c, Some(36.6));
        assert_eq!((v.outside_temp_c, v.breathable), (Some(-40.0), Some(false)));
        let w = s.weapons.unwrap();
        assert_eq!(w.preset.as_deref(), Some("Placeholder preset"));
        assert!(w.weapons[0].powered && !w.weapons[0].ready && w.weapons[0].in_preset);
        assert_eq!((w.decoys, w.noise), (Some(8), Some(3)));
        assert!(s.ship.is_none());
    }

    #[test]
    fn an_empty_frame_gives_an_empty_snapshot() {
        let s = Snapshot::from_frame(&TelemetryStreamResponse::default(), None);
        assert_eq!(s.place_line(), None);
        assert!(s.vehicle.is_none());
        assert!(s.server_fps.is_none());
    }
}
