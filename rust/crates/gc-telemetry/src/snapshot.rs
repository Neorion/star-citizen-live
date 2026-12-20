//! The one latest-frame cell: what the app keeps from a telemetry frame.
//!
//! Only derived, display-ready fields. Left out on purpose: the player
//! handle (`ActorState.player_name`), the aUEC balance, vitals, weapons,
//! force feedback and everything else the app has no use for yet.

use sc_telemetry_client::TrackedContract;
use sc_telemetry_proto::v1::{
    ActorLocomotionState, ActorState, GameDebugInfo, GameState, QuantumTravelState,
    TelemetryStreamResponse, VehicleState,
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
    pub vehicle: Option<VehicleInfo>,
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
        if let Some(actor) = frame.actor.as_ref().and_then(|a| a.state.as_ref()) {
            s.actor(actor);
        }
        if let Some(v) = frame.vehicle.as_ref().and_then(|v| v.state.as_ref()) {
            s.vehicle(v);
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

    /// "Stanton › Hurston › Lorville", or `None` while the place is unknown.
    pub fn place_line(&self) -> Option<String> {
        (!self.places.is_empty()).then(|| self.places.join(" › "))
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
    fn an_empty_frame_gives_an_empty_snapshot() {
        let s = Snapshot::from_frame(&TelemetryStreamResponse::default(), None);
        assert_eq!(s.place_line(), None);
        assert!(s.vehicle.is_none());
        assert!(s.server_fps.is_none());
    }
}
