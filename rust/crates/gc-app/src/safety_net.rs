//! What the disconnect safety net (gc-safety) keeps when the game drops
//! you: read from the app's own stores at that moment. Nothing is sent
//! anywhere and no player or ship id is kept.
//!
//! - **Contracts and cargo aboard**: the Cargo board (open contracts only;
//!   cargo aboard is the route's picked-up-and-not-delivered amount,
//!   inferred).
//! - **Ship**: the ship in use for this game launch, as the Cargo tab knows
//!   it, else the ship last left; its place from "where you left your
//!   ships" (the game's telemetry is verified, the log's guess inferred).
//! - **Place**: the last place the log named (inferred).

use gc_safety::{AtRisk, Basis, Capture, ContractAtRisk, ShipAtRisk};
use gc_travel::ships::{Fate, ShipSpot, ShipsHandle, Source};
use std::sync::Arc;

fn fate(f: Fate) -> &'static str {
    match f {
        Fate::Left => "left",
        Fate::Stored => "stored",
        Fate::Destroyed => "destroyed",
    }
}

fn with_spot(mut s: ShipAtRisk, spot: Option<&ShipSpot>) -> ShipAtRisk {
    if let Some(p) = spot {
        s.left_at_place = p.place.clone();
        s.left_at_time = Some(p.at.clone());
        s.place_basis = p.place.as_ref().map(|_| match p.source {
            Source::Game => Basis::Verified,
            Source::Log => Basis::Inferred,
        });
        s.fate = Some(fate(p.fate).to_string());
        s.law = p.jurisdiction.clone();
    }
    s
}

/// What was at risk now.
pub fn at_risk(
    cargo: &gc_cargo::CargoHandle,
    ships: &ShipsHandle,
    here: &gc_travel::here::HereHandle,
) -> AtRisk {
    let board = cargo.board();
    let tracked_id = board.tracked.as_ref().and_then(|t| t.mission_id.clone());
    let contracts: Vec<ContractAtRisk> = gc_cargo::route::cards(&board)
        .into_iter()
        .filter(|c| c.outcome.is_none())
        .map(|c| ContractAtRisk {
            tracked: tracked_id.as_deref() == Some(c.mission_id.as_str()),
            title: c.contract_type,
            stage: c.stage.label().to_string(),
            reward: c.reward,
            cargo: c.commodity,
            scu_done: c.scu_done,
            scu_total: c.scu_total,
            dropoffs: c.dropoffs,
        })
        .collect();
    let route = gc_cargo::route::build(&board, None);
    let carrying = gc_cargo::route::carrying_scu(&route);
    let spots = ships.ships();
    let ship = match cargo.current_ship() {
        Some(now) => {
            let spot = spots
                .iter()
                .find(|s| s.class.eq_ignore_ascii_case(&now.model));
            Some(with_spot(
                ShipAtRisk {
                    name: now.name,
                    why: Some(now.from.label().to_string()),
                    ..Default::default()
                },
                spot,
            ))
        }
        None => spots.iter().max_by(|a, b| a.at.cmp(&b.at)).map(|s| {
            with_spot(
                ShipAtRisk {
                    name: s.name.clone(),
                    why: Some("the ship you last left".into()),
                    ..Default::default()
                },
                Some(s),
            )
        }),
    };
    let h = here.get();
    let place = h.place.or(h.arrived);
    AtRisk {
        ship,
        carrying_scu: Some(carrying),
        contracts,
        tracked: board.tracked.map(|t| t.text),
        place_time: place.as_ref().and_then(|p| p.at.clone()),
        place: place.map(|p| p.value),
    }
}

/// The capture function for [`gc_safety::SafetyHandle::observer`].
pub fn capture(
    cargo: gc_cargo::CargoHandle,
    ships: ShipsHandle,
    here: gc_travel::here::HereHandle,
) -> Capture {
    Arc::new(move || at_risk(&cargo, &ships, &here))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_travel::ships::now_stamp;

    #[test]
    fn nothing_known_is_an_empty_risk_with_no_cargo() {
        let r = at_risk(
            &gc_cargo::CargoHandle::in_memory(),
            &ShipsHandle::memory(),
            &Default::default(),
        );
        assert!(r.ship.is_none());
        assert!(r.contracts.is_empty());
        assert_eq!(r.carrying_scu, Some(0));
        assert!(r.is_empty());
    }

    #[test]
    fn the_last_left_ship_and_its_place_are_kept() {
        let ships = ShipsHandle::memory();
        ships.record(ShipSpot {
            class: "TEST_Hauler".into(),
            name: "Test Hauler".into(),
            place: Some("Test Station".into()),
            place_at: None,
            at: now_stamp(),
            source: Source::Game,
            fate: Fate::Left,
            landed: Some(true),
            jurisdiction: Some("Test Law".into()),
            shard: None,
        });
        let r = at_risk(
            &gc_cargo::CargoHandle::in_memory(),
            &ships,
            &Default::default(),
        );
        let s = r.ship.unwrap();
        assert_eq!(s.name, "Test Hauler");
        assert_eq!(s.left_at_place.as_deref(), Some("Test Station"));
        assert_eq!(s.place_basis, Some(Basis::Verified));
        assert_eq!(s.fate.as_deref(), Some("left"));
        assert_eq!(s.law.as_deref(), Some("Test Law"));
    }
}
