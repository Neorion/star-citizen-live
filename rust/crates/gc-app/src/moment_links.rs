//! Where the telemetry reader's derived moments go: the ship list, the
//! Cargo tab's "you are here", the Stability tab's server health and the
//! overlay's tracked contract. All of it stays on this PC.
//!
//! Runs on the reader's thread, so it works while the window is minimised.
//! Each store asks for its own repaint when it changed.

use crate::overlay_view::SharedOverlay;
use crate::LocalStores;
use gc_overlay::TrackedContract;
use gc_stability::HealthSample;
use gc_telemetry::{ContractInfo, HealthMinute, LeftShip, Moment, MomentSink};
use gc_travel::ships::{now_stamp, Fate, ShipSpot, Source};
use std::sync::Arc;

/// What the Cargo tab calls this source.
pub const SOURCE: &str = "the game's telemetry";

/// The sink for [`crate::telemetry_view::TelemetryHub`]. `wake_overlay`
/// asks for one overlay repaint.
pub fn sink(
    stores: LocalStores,
    overlay: SharedOverlay,
    wake_overlay: Arc<dyn Fn() + Send + Sync>,
) -> MomentSink {
    Arc::new(move |m| match m {
        Moment::LeftShip(l) => {
            if let Some(s) = spot(l, now_stamp()) {
                stores.ships.record(s);
            }
        }
        Moment::Place(places) => {
            let at = (!places.is_empty()).then(|| gc_cargo::route::Position {
                places,
                source: SOURCE.into(),
            });
            stores.cargo.set_position(at);
        }
        Moment::Health(h) => stores.stability.add_health(&sample(h, now_stamp())),
        Moment::Contract(c) => {
            if overlay.set_tracked(c.and_then(tracked)) {
                wake_overlay();
            }
        }
    })
}

fn spot(l: LeftShip, at: String) -> Option<ShipSpot> {
    let v = l.vehicle;
    let class = if v.class_name.is_empty() {
        v.name.clone()
    } else {
        v.class_name
    };
    if class.is_empty() {
        return None;
    }
    Some(ShipSpot {
        name: if v.name.is_empty() {
            class.clone()
        } else {
            v.name
        },
        class,
        place: (!l.places.is_empty()).then(|| l.places.join(" \u{203a} ")),
        place_at: None,
        at,
        source: Source::Game,
        fate: Fate::Left,
        landed: Some(l.landed),
        jurisdiction: l.jurisdiction,
        shard: l.shard,
    })
}

fn sample(h: HealthMinute, at: String) -> HealthSample {
    HealthSample {
        at,
        shard: h.shard,
        server_fps: h.server_fps.map(f64::from),
        server_fps_low: h.server_fps_low.map(f64::from),
        hitches: h.hitches,
        ping_ms: h.ping_ms.map(f64::from),
        loss_percent: h.packet_loss_percent.map(f64::from),
        client_fps: h.client_fps.map(f64::from),
    }
}

fn tracked(c: ContractInfo) -> Option<TrackedContract> {
    (!c.title.is_empty() || c.objective.is_some()).then_some(TrackedContract {
        title: c.title,
        objective: c.objective,
        done: c.objectives_completed,
        total: c.objectives_total,
        ends_at_ms: c.ends_at_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_telemetry::VehicleInfo;

    #[test]
    fn each_moment_reaches_its_store() {
        let d = tempfile::tempdir().unwrap();
        let (_r, _o, _f, stores) = crate::assemble_with_stores(d.path());
        let overlay = SharedOverlay::new(1.0);
        overlay.lock().visible = true;
        let woken = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let w = woken.clone();
        let send = sink(
            stores.clone(),
            overlay.clone(),
            Arc::new(move || {
                w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }),
        );

        send(Moment::LeftShip(LeftShip {
            vehicle: VehicleInfo {
                name: "Placeholder Ship".into(),
                class_name: "PLACEHOLDER_Ship".into(),
                manufacturer: String::new(),
            },
            places: vec!["Stanton".into(), "Placeholder Port".into()],
            landed: true,
            ..Default::default()
        }));
        let s = &stores.ships.ships()[0];
        assert_eq!(s.source, Source::Game);
        assert_eq!(
            s.place.as_deref(),
            Some("Stanton \u{203a} Placeholder Port")
        );

        send(Moment::Place(vec![
            "Stanton".into(),
            "Everus Harbor".into(),
        ]));
        assert!(stores.cargo.position().unwrap().at("Everus Harbor"));
        send(Moment::Place(Vec::new()));
        assert!(stores.cargo.position().is_none());

        send(Moment::Health(HealthMinute {
            shard: Some("pub_test_one".into()),
            server_fps: Some(25.0),
            ..Default::default()
        }));
        assert_eq!(stores.stability.server_health().recent.len(), 1);

        let c = ContractInfo {
            title: "Placeholder haul".into(),
            ..Default::default()
        };
        send(Moment::Contract(Some(c)));
        assert_eq!(
            overlay.lock().model.tracked.as_ref().unwrap().title,
            "Placeholder haul"
        );
        send(Moment::Contract(None));
        assert!(overlay.lock().model.tracked.is_none());
        assert_eq!(woken.load(std::sync::atomic::Ordering::Relaxed), 2);
    }
}
