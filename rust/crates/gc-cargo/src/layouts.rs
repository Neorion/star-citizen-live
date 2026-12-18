//! Where each cargo grid sits in a ship: our own short descriptions.
//!
//! No machine-readable source gives grid placement (front or back, deck,
//! side, which face the ramp is on). We wrote these by reading Erec's Cargo
//! Grid Reference Guide (the 5.0 community fork, which keeps Erec's
//! drawings; credit to Erec), copied no image, and mark each one "not
//! checked in game". The player can correct one in the app; the
//! correction is saved in `data_dir/cargo/layouts.json` and wins.
//!
//! Coordinates are in cells (1 cell = 1 SCU box, 1.25 m): `x` across from
//! the port side, `y` up from the lowest deck, `z` along from the stern.

use crate::ships::Spec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Corrections saved on this PC.
pub const FILE_NAME: &str = "layouts.json";

/// Credit and status shown with each of our layouts.
pub const OURS_NOTE: &str = "Our description, read from Erec's Cargo Grid Reference Guide \
     (5.0 community fork; credit Erec). Not checked in game.";

/// The face the cargo goes in by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ramp {
    Stern,
    Bow,
    Port,
    Starboard,
    /// External grids, loaded from outside. Depth is counted from the stern.
    Outside,
    /// Not known: grids side by side, depth counted from the stern.
    Unknown,
}

impl Ramp {
    pub const ALL: [Ramp; 6] = [
        Ramp::Stern,
        Ramp::Bow,
        Ramp::Port,
        Ramp::Starboard,
        Ramp::Outside,
        Ramp::Unknown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Ramp::Stern => "Ramp at the stern",
            Ramp::Bow => "Ramp at the bow",
            Ramp::Port => "Door on the port side",
            Ramp::Starboard => "Door on the starboard side",
            Ramp::Outside => "External grids, loaded from outside",
            Ramp::Unknown => "Ramp and bow unknown",
        }
    }
}

/// The face of a grid its cargo goes in by. The first drop-off is planned
/// nearest it and the last furthest from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Rear,
    Front,
    Port,
    Starboard,
    /// From above (a hatch or a crane): the bottom layer is deepest.
    Top,
    /// From beneath: the top layer is deepest, and the grid fills from its
    /// top face down (each box against the grid's top or a full box above).
    Below,
}

impl Side {
    pub const ALL: [Side; 6] = [
        Side::Rear,
        Side::Front,
        Side::Port,
        Side::Starboard,
        Side::Top,
        Side::Below,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Side::Rear => "rear (stern)",
            Side::Front => "front (bow)",
            Side::Port => "port side",
            Side::Starboard => "starboard side",
            Side::Top => "top",
            Side::Below => "below",
        }
    }

    /// The side a ramp gives: external and unknown count from the rear.
    pub fn from_ramp(r: Ramp) -> Side {
        match r {
            Ramp::Bow => Side::Front,
            Ramp::Port => Side::Port,
            Ramp::Starboard => Side::Starboard,
            Ramp::Stern | Ramp::Outside | Ramp::Unknown => Side::Rear,
        }
    }
}

/// One grid's place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// Across, along, up (cells).
    pub w: u32,
    pub l: u32,
    pub h: u32,
    /// Corner nearest port, stern and the deck.
    pub x: u32,
    pub y: u32,
    pub z: u32,
    /// The largest box (SCU) this grid takes.
    pub max_box: u32,
    /// Where it is, in words ("rear, lower deck, port").
    #[serde(default)]
    pub note: String,
    /// The face it loads by, when not the ship's ramp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_from: Option<Side>,
}

impl Place {
    pub fn scu(&self) -> u32 {
        self.w * self.l * self.h
    }
}

/// A ship's grids in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub ramp: Ramp,
    pub grids: Vec<Place>,
    #[serde(default)]
    pub note: String,
    /// Corrected by the player (saved on this PC).
    #[serde(default)]
    pub by_you: bool,
}

impl Layout {
    /// The face grid `g` loads by: its own, else the ship's ramp.
    pub fn side(&self, g: usize) -> Side {
        self.grids
            .get(g)
            .and_then(|p| p.load_from)
            .unwrap_or_else(|| Side::from_ramp(self.ramp))
    }
}

/// Where a layout came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutFrom {
    /// Corrected by the player.
    You,
    /// Ours (written from Erec's guide), not checked in game.
    Ours,
    /// The online grids side by side: no layout known.
    SideBySide,
}

impl LayoutFrom {
    pub fn label(self) -> &'static str {
        match self {
            LayoutFrom::You => "layout changed by you",
            LayoutFrom::Ours => "our layout, not checked in game",
            LayoutFrom::SideBySide => "layout from online sizes, placement guessed",
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn g(w: u32, l: u32, h: u32, x: u32, y: u32, z: u32, max_box: u32, note: &str) -> Place {
    Place {
        w,
        l,
        h,
        x,
        y,
        z,
        max_box,
        note: note.into(),
        load_from: None,
    }
}

/// Our layout for `model`, if we wrote one.
pub fn ours(model: &str) -> Option<Layout> {
    let (ramp, grids, extra) = match model {
        // One hold, seen from the rear ramp: four 32 SCU boxes wide-and-high
        // on the port side, a one-box column of small boxes to starboard.
        "ANVL_Asgard" | "ANVL_Asgard_Collector_Military" => (
            Ramp::Stern,
            vec![g(5, 9, 4, 0, 0, 0, 32, "the hold, from the rear ramp forward")],
            "Erec draws 32 SCU boxes; the wiki says 16 at most. Correct the largest box if the game refuses 32.",
        ),
        // A low 32 SCU grid nearest the viewer, two tall 96 SCU grids
        // behind it, port and starboard.
        "ARGO_MOTH" => (
            Ramp::Outside,
            vec![
                g(4, 4, 2, 2, 0, 0, 16, "rear centre, low"),
                g(4, 6, 4, 0, 0, 4, 24, "front, port, tall"),
                g(4, 6, 4, 5, 0, 4, 24, "front, starboard, tall"),
            ],
            "External grids. Erec's drawing is taken as seen from the stern. Erec draws 24 SCU \
             boxes in the tall grids; the wiki says 8 at most.",
        ),
        // Six external grids: two 128 SCU low in the middle, two 64 SCU on
        // their sides outboard, two 128 SCU raised behind.
        "GAMA_Railen" => (
            Ramp::Outside,
            vec![
                g(2, 8, 4, 0, 2, 4, 32, "port side, raised (64 SCU on its side)"),
                g(2, 8, 4, 13, 2, 4, 32, "starboard side, raised (64 SCU on its side)"),
                g(4, 8, 4, 3, 0, 0, 32, "rear centre, port of the middle, low"),
                g(4, 8, 4, 8, 0, 0, 32, "rear centre, starboard of the middle, low"),
                g(4, 8, 4, 3, 2, 8, 32, "front centre, port of the middle, raised"),
                g(4, 8, 4, 8, 2, 8, 32, "front centre, starboard of the middle, raised"),
            ],
            "Rough: Erec's drawing of the Railen is hard to read. Check it in game first.",
        ),
        // Two long grids side by side on one deck, from the rear ramp.
        "RSI_Hermes" => (
            Ramp::Stern,
            vec![
                g(4, 18, 2, 0, 0, 0, 32, "port, full length"),
                g(4, 18, 2, 6, 0, 0, 32, "starboard, full length"),
            ],
            "Erec draws 32 and 16 SCU boxes; the wiki says 1 SCU at most, which looks wrong.",
        ),
        // Sixteen one-box grids (32 SCU each) around the spine. Erec draws one
        // set of four (two across, two along) and "4x"; where the four sets sit
        // is our guess: one behind the other along the spine.
        "MISC_Hull_B" => (
            Ramp::Outside,
            (0..4)
                .flat_map(|set| {
                    (0..2).flat_map(move |along| {
                        (0..2).map(move |across| {
                            g(
                                2,
                                8,
                                2,
                                across * 2,
                                0,
                                set * 16 + along * 8,
                                32,
                                &format!(
                                    "set {} from the stern, {} {}",
                                    set + 1,
                                    if along == 0 { "rear" } else { "front" },
                                    if across == 0 { "port" } else { "starboard" }
                                ),
                            )
                        })
                    })
                })
                .collect(),
            "Where the four sets sit on the spine is our guess.",
        ),
        _ => return None,
    };
    Some(Layout {
        ramp,
        grids,
        note: format!("{OURS_NOTE} {extra}"),
        by_you: false,
    })
}

/// The online grids laid side by side (no layout known).
pub fn side_by_side(spec: &Spec) -> Layout {
    let mut x = 0;
    let grids = spec
        .grids
        .iter()
        .enumerate()
        .map(|(i, gr)| {
            let p = g(
                gr.w,
                gr.l,
                gr.h,
                x,
                0,
                0,
                gr.max_box.max(1),
                &format!("grid {} (place unknown)", i + 1),
            );
            x += gr.w + 1;
            p
        })
        .collect();
    Layout {
        ramp: Ramp::Unknown,
        grids,
        note: "Grid sizes from star-citizen.wiki; where each grid sits is not online, so \
               they are placed side by side from the port side, loading from the rear. \
               Correct the layout to put them in place."
            .into(),
        by_you: false,
    }
}

/// The player's corrections, by ship class name.
pub type Corrections = BTreeMap<String, Layout>;

/// The layout to use for `model`: the player's, else ours, else the online
/// grids side by side, else none.
pub fn for_ship(
    model: &str,
    spec: Option<&Spec>,
    fixed: &Corrections,
) -> Option<(Layout, LayoutFrom)> {
    if let Some(l) = fixed.get(model) {
        return Some((l.clone(), LayoutFrom::You));
    }
    if let Some(l) = ours(model) {
        return Some((l, LayoutFrom::Ours));
    }
    spec.filter(|s| !s.grids.is_empty())
        .map(|s| (side_by_side(s), LayoutFrom::SideBySide))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ships::Grid;

    #[test]
    fn our_layouts_hold_what_the_ship_holds() {
        for (model, scu) in [
            ("ANVL_Asgard", 180),
            ("ARGO_MOTH", 224),
            ("GAMA_Railen", 640),
            ("RSI_Hermes", 288),
            ("MISC_Hull_B", 512),
        ] {
            let l = ours(model).unwrap();
            let sum: u32 = l.grids.iter().map(Place::scu).sum();
            assert_eq!(sum, scu, "{model}");
            assert!(l.note.contains("Erec") && l.note.contains("Not checked in game"));
        }
        assert!(ours("DRAK_Corsair").is_none());
    }

    #[test]
    fn our_grids_do_not_overlap() {
        for model in [
            "ANVL_Asgard",
            "ARGO_MOTH",
            "GAMA_Railen",
            "RSI_Hermes",
            "MISC_Hull_B",
        ] {
            let l = ours(model).unwrap();
            for (i, a) in l.grids.iter().enumerate() {
                for b in &l.grids[i + 1..] {
                    let apart = a.x + a.w <= b.x
                        || b.x + b.w <= a.x
                        || a.y + a.h <= b.y
                        || b.y + b.h <= a.y
                        || a.z + a.l <= b.z
                        || b.z + b.l <= a.z;
                    assert!(apart, "{model}: {} and {}", a.note, b.note);
                }
            }
        }
    }

    #[test]
    fn a_correction_wins_then_ours_then_side_by_side() {
        let spec = Spec {
            model: "X".into(),
            name: "X".into(),
            scu: 8,
            grids: vec![
                Grid {
                    w: 2,
                    l: 2,
                    h: 1,
                    scu: 4,
                    max_box: 2,
                    external: false,
                };
                2
            ],
            fetched_ms: None,
        };
        let (l, from) = for_ship("X", Some(&spec), &Corrections::new()).unwrap();
        assert_eq!(from, LayoutFrom::SideBySide);
        assert_eq!(l.ramp, Ramp::Unknown);
        assert_eq!((l.grids[0].x, l.grids[1].x), (0, 3));
        assert_eq!(
            for_ship("RSI_Hermes", None, &Corrections::new()).unwrap().1,
            LayoutFrom::Ours
        );
        let mut fixed = Corrections::new();
        let mut mine = ours("RSI_Hermes").unwrap();
        mine.ramp = Ramp::Bow;
        mine.by_you = true;
        fixed.insert("RSI_Hermes".into(), mine);
        let (l, from) = for_ship("RSI_Hermes", None, &fixed).unwrap();
        assert_eq!((l.ramp, from), (Ramp::Bow, LayoutFrom::You));
        assert!(for_ship("NOPE", None, &fixed).is_none());
    }
}
