//! Ships and their cargo grids (part 1 of `rust/docs/cargo-load-planner.md`).
//!
//! - **Which ship.** The ship the player flies is read from the raw log
//!   line, outside `gc-parse` (which stays matching upstream): the game
//!   names it when the pilot leaves the seat
//!   (`CVehicleMovementBase::ClearDriver ... releasing control token for
//!   '<MODEL>_<id>'`) and on every quantum target selection
//!   (`<MODEL>_<id>[<id>]|CSCItemNavigation::OnPlayerSelectedQuantumTarget`).
//!   Both shapes verified on Neo's logs (4.5 to 5.0, 2026-12-18). There is
//!   no "boarded" line, and riding as crew leaves no line at all, so the
//!   Cargo tab also has an "I'm crewing a" picker, kept for one game launch.
//! - **Hold and grids.** From the Star Citizen Wiki API v3, fetched online
//!   when it can be reached, cut down to the cargo fields and saved in
//!   `data_dir/cargo/ships.json`. Its data comes from the game files by way
//!   of a third party with no redistribution grant (DECISIONS 2026-12-18),
//!   so no copy of it is built in: the built-in fallback is a short table
//!   of hold sizes ([`BUILT_IN`]), and the grid layouts in [`crate::layouts`]
//!   are our own descriptions.
//!
//! Every value says where it came from ([`DataFrom`]).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The saved ship data and the ship last seen, under `data_dir/cargo`.
pub const FILE_NAME: &str = "ships.json";
/// Where grid data is fetched from (the class name is appended).
pub const WIKI_URL: &str = "https://api.star-citizen.wiki/api/v3/vehicles?filter%5Bclass_name%5D=";
/// Saved data older than this is fetched again when online.
pub const STALE_DAYS: f64 = 30.0;
/// A grid cell is 1.25 m (one SCU box is 1.25 m on each side).
pub const CELL_M: f64 = 1.25;

/// One cargo grid, in cells (1 cell = 1 SCU = 1.25 m cube).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grid {
    /// Across the ship.
    pub w: u32,
    /// Along the ship.
    pub l: u32,
    /// Up.
    pub h: u32,
    pub scu: u32,
    /// The largest box the grid takes (the wiki's `max_scu_box`).
    pub max_box: u32,
    #[serde(default)]
    pub external: bool,
}

/// A ship's cargo data as kept on this PC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    pub model: String,
    pub name: String,
    /// The hold size in SCU.
    pub scu: u32,
    pub grids: Vec<Grid>,
    /// When it was fetched (Unix milliseconds), for "saved on".
    #[serde(default)]
    pub fetched_ms: Option<f64>,
}

/// Where a ship value came from, shown on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataFrom {
    /// Fetched from the wiki during this run.
    Online,
    /// Fetched from the wiki earlier and saved on this PC.
    Saved,
    /// The small table built into the app.
    BuiltIn,
}

impl DataFrom {
    pub fn label(self) -> &'static str {
        match self {
            DataFrom::Online => "online (star-citizen.wiki)",
            DataFrom::Saved => "saved copy of star-citizen.wiki",
            DataFrom::BuiltIn => "built into the app",
        }
    }
}

/// Built-in hold sizes for the hauling ships Neo flies most (by his own
/// logs, 2026-12-18): class name, name, hold SCU. Hold sizes only, no
/// grids: one public number per ship, checked against the wiki on
/// 2026-12-18 (DECISIONS). The online data replaces them.
pub const BUILT_IN: &[(&str, &str, u32)] = &[
    ("ANVL_Asgard", "Asgard", 180),
    ("ARGO_MOTH", "MOTH", 224),
    ("GAMA_Railen", "Railen", 640),
    ("RSI_Hermes", "Hermes", 288),
    ("MISC_Hull_B", "Hull B", 512),
    (
        "RSI_Constellation_Mk5_Centaurus",
        "Constellation Mk V Centaurus",
        240,
    ),
    ("CRUS_Starlifter_C2", "C2 Hercules", 696),
];

/// Ships new in Star Citizen 5.0 (RSI patch notes, via the 5.0 reference
/// Doc, 2026-12-18): class name, name, hold SCU when a source gives one.
/// The ship wiki API still showed 4.10.3 on 2026-12-18, so only the
/// Pelican's 2 SCU bed is sourced; the rest are `None` (unknown, not
/// guessed) and get no built-in size. The class names are inferred from
/// CIG's maker-code naming and were not in any of Neo's logs yet: check
/// them against the first log line that names one. Not offered in the
/// picker until the log names one.
pub const NEW_IN_5_0: &[(&str, &str, Option<u32>)] = &[
    ("ORIG_M60", "M60", None),
    ("MISC_Raptor", "Raptor", None),
    ("MISC_Pelican", "Pelican", Some(2)),
    ("GRIN_MFC", "MFC", None),
    ("ANVL_HM6_Auxilia", "HM6 Auxilia", None),
];

/// A built-in entry as a spec with no grids.
pub fn built_in(model: &str) -> Option<Spec> {
    BUILT_IN
        .iter()
        .copied()
        .chain(
            NEW_IN_5_0
                .iter()
                .filter_map(|&(m, n, s)| s.map(|s| (m, n, s))),
        )
        .find(|(m, _, _)| *m == model)
        .map(|(m, n, s)| Spec {
            model: m.into(),
            name: n.into(),
            scu: s,
            grids: Vec::new(),
            fetched_ms: None,
        })
}

/// A ship's display name: the saved or built-in name, else the class name
/// with underscores as spaces and the maker's code dropped.
pub fn display_name(model: &str, saved: Option<&Spec>) -> String {
    if let Some(s) = saved {
        return s.name.clone();
    }
    if let Some((_, n, _)) = BUILT_IN.iter().find(|(m, _, _)| *m == model) {
        return (*n).into();
    }
    if let Some((_, n, _)) = NEW_IN_5_0.iter().find(|(m, _, _)| *m == model) {
        return (*n).into();
    }
    let mut parts = model.split('_');
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    if first.len() == 4 && first.chars().all(|c| c.is_ascii_uppercase()) && !rest.is_empty() {
        rest.join(" ")
    } else {
        model.replace('_', " ")
    }
}

/// The ship model a raw log line names, if it is one of the two verified
/// shapes. The trailing `_<entity id>` is dropped; the id is never kept.
pub fn model_from_line(raw: &str) -> Option<String> {
    const TOKEN: &str = "releasing control token for '";
    const QT: &str = "|CSCItemNavigation::OnPlayerSelectedQuantumTarget";
    if let Some(i) = raw.find(TOKEN).filter(|_| raw.contains("ClearDriver")) {
        let rest = &raw[i + TOKEN.len()..];
        return strip_id(&rest[..rest.find('\'')?]);
    }
    let head = &raw[..raw.find(QT)?];
    let start = head.rfind(['|', ' ']).map_or(0, |p| p + 1);
    let name = &head[start..];
    strip_id(&name[..name.find('[').unwrap_or(name.len())])
}

/// `MODEL_123456` to `MODEL`, when the part after the last underscore is
/// all digits and the rest is a plain class name.
fn strip_id(name: &str) -> Option<String> {
    let (model, id) = name.rsplit_once('_')?;
    let ok_id = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    let ok_model = !model.is_empty()
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && model
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic());
    (ok_id && ok_model).then(|| model.to_string())
}

/// A class name safe to put in the fetch URL.
pub fn safe_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 80
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Metres to whole cells.
pub fn cells(m: f64) -> u32 {
    if m.is_finite() && m > 0.0 {
        (m / CELL_M).round() as u32
    } else {
        0
    }
}

/// Reads the wiki's answer for `model`, keeping only the cargo fields. The
/// wiki's filter matches class names that start with `model`, so only the
/// exact one is taken.
pub fn parse_wiki(body: &str, model: &str, now_ms: f64) -> Result<Spec, String> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("not readable ({e})"))?;
    let list = v
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or("no ship list in the answer")?;
    let ship = list
        .iter()
        .find(|s| s.get("class_name").and_then(|c| c.as_str()) == Some(model))
        .ok_or_else(|| format!("the wiki has no ship called {model}"))?;
    let num = |o: &serde_json::Value, k: &str| o.get(k).and_then(serde_json::Value::as_f64);
    let name = ship
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or(model)
        .to_string();
    let grids = ship
        .get("cargo_grids")
        .and_then(|g| g.as_array())
        .map(|gs| {
            gs.iter()
                .map(|g| Grid {
                    w: cells(num(g, "width").unwrap_or(0.0)),
                    l: cells(num(g, "length").unwrap_or(0.0)),
                    h: cells(num(g, "height").unwrap_or(0.0)),
                    scu: num(g, "scu").unwrap_or(0.0).max(0.0) as u32,
                    max_box: num(g, "max_scu_box").unwrap_or(0.0).max(0.0) as u32,
                    external: g.get("external").and_then(|e| e.as_bool()) == Some(true),
                })
                .filter(|g| g.w > 0 && g.l > 0 && g.h > 0)
                .collect()
        })
        .unwrap_or_default();
    let scu = num(ship, "cargo_capacity").unwrap_or(0.0).max(0.0) as u32;
    Ok(Spec {
        model: model.into(),
        name,
        scu,
        grids,
        fetched_ms: Some(now_ms),
    })
}

/// Fetches the wiki's answer for a class name (on a helper thread).
pub type Fetcher = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// The real fetcher: one HTTPS GET to the wiki, 20 s at most, 8 MiB at
/// most. Sends nothing about the player: the URL holds the ship's class
/// name only.
pub fn wiki_fetcher() -> Fetcher {
    Arc::new(|model: &str| {
        if !safe_model(model) {
            return Err("not a ship class name".into());
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .https_only(true)
            .user_agent("GoonCitizen cargo planner")
            .build()
            .into();
        let url = format!("{WIKI_URL}{model}");
        let mut resp = agent
            .get(&url)
            .header("Accept", "application/json")
            .call()
            .map_err(|e| format!("could not reach star-citizen.wiki ({e})"))?;
        resp.body_mut()
            .with_config()
            .limit(8 << 20)
            .read_to_string()
            .map_err(|e| format!("could not read the answer ({e})"))
    })
}

/// The ship last flown, read from the live log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Flown {
    pub model: String,
    /// The log time of the line.
    #[serde(default)]
    pub at: Option<String>,
    /// The game launch it was seen in ([`crate::Board::session`]).
    pub session: u32,
}

/// The ship picked in "I'm crewing a", for one game launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crew {
    pub model: String,
    pub session: u32,
}

/// What is saved in [`FILE_NAME`]. Ship models and the player's choice
/// only: no entity id, no handle.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShipFile {
    pub specs: BTreeMap<String, Spec>,
    pub flown: Option<Flown>,
    pub crew: Option<Crew>,
    /// Ships the log named, with how many times (for the picker's order).
    pub seen: BTreeMap<String, u32>,
    /// Hold sizes the player set, by ship class name. They win over the
    /// online, saved and built-in sizes until reset.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub holds: BTreeMap<String, u32>,
}

/// Which ship the cargo goes in, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShipFrom {
    /// Picked in "I'm crewing a" this game launch.
    Crew,
    /// The log named it this game launch.
    Log,
    /// The log named it in an earlier game launch.
    LogEarlier,
}

impl ShipFrom {
    pub fn label(&self) -> &'static str {
        match self {
            ShipFrom::Crew => "picked by you (crewing)",
            ShipFrom::Log => "from your game log",
            ShipFrom::LogEarlier => "from your game log, an earlier game launch",
        }
    }
}

impl ShipFile {
    /// The ship in use: the crew pick for this launch, else the ship the log
    /// named last.
    pub fn current(&self, session: u32) -> Option<(String, ShipFrom)> {
        if let Some(c) = self.crew.as_ref().filter(|c| c.session == session) {
            return Some((c.model.clone(), ShipFrom::Crew));
        }
        self.flown.as_ref().map(|f| {
            let from = if f.session == session {
                ShipFrom::Log
            } else {
                ShipFrom::LogEarlier
            };
            (f.model.clone(), from)
        })
    }

    /// The best data for `model` and where it came from. `fresh` lists the
    /// models fetched during this run.
    pub fn spec(&self, model: &str, fresh: &[String]) -> Option<(Spec, DataFrom)> {
        if let Some(s) = self.specs.get(model) {
            let from = if fresh.iter().any(|m| m == model) {
                DataFrom::Online
            } else {
                DataFrom::Saved
            };
            return Some((s.clone(), from));
        }
        built_in(model).map(|s| (s, DataFrom::BuiltIn))
    }

    /// True when `model` should be fetched: never fetched, or older than
    /// [`STALE_DAYS`].
    pub fn wants_fetch(&self, model: &str, now_ms: f64) -> bool {
        match self.specs.get(model).and_then(|s| s.fetched_ms) {
            None => true,
            Some(t) => now_ms - t > STALE_DAYS * 86_400_000.0,
        }
    }

    /// Ships for the picker: the ones the log named most first, then the
    /// built-in ones, then any other saved one.
    pub fn picker(&self) -> Vec<String> {
        let mut seen: Vec<(&String, &u32)> = self.seen.iter().collect();
        seen.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let mut out: Vec<String> = seen.into_iter().map(|(m, _)| m.clone()).collect();
        for (m, _, _) in BUILT_IN {
            if !out.iter().any(|o| o == m) {
                out.push((*m).into());
            }
        }
        for m in self.specs.keys() {
            if !out.contains(m) {
                out.push(m.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAR: &str = "<2026-06-28T18:05:00.000Z> [Notice] <Vehicle Control Flow> CVehicleMovementBase::ClearDriver: Local client node [100] releasing control token for 'ANVL_Asgard_1234567' [1234567] [Team_CGP4][Vehicle]";
    const QT: &str = "<2026-06-28T18:06:00.000Z> [Notice] <Player Selected Quantum Target - Local> [ItemNavigation][CL][1] | NOT AUTH | GAMA_Railen_7654321[7654321]|CSCItemNavigation::OnPlayerSelectedQuantumTarget|Player has selected point rs_ext_x as their destination, routing locally [Team_CGP4][QuantumTravel]";

    #[test]
    fn reads_the_ship_from_both_line_shapes_and_drops_the_id() {
        assert_eq!(model_from_line(CLEAR).as_deref(), Some("ANVL_Asgard"));
        assert_eq!(model_from_line(QT).as_deref(), Some("GAMA_Railen"));
        let long = CLEAR.replace("ANVL_Asgard", "ANVL_Hornet_F7A_Mk2_Exec_Military");
        assert_eq!(
            model_from_line(&long).as_deref(),
            Some("ANVL_Hornet_F7A_Mk2_Exec_Military")
        );
        assert_eq!(model_from_line("<t> [Notice] something else"), None);
        // No id: not one of the shapes.
        assert_eq!(model_from_line(&CLEAR.replace("_1234567'", "'")), None);
    }

    #[test]
    fn reads_only_the_exact_ship_and_its_cargo_fields() {
        let body = r#"{"data":[
          {"class_name":"CRUS_Starlifter_C2_X","name":"Other","cargo_capacity":1},
          {"class_name":"CRUS_Starlifter_C2","name":"C2 Hercules Starlifter","cargo_capacity":696,
           "cargo_grids":[{"width":10,"height":5,"length":18.75,"scu":480,"max_scu_box":32,"external":false},
                          {"width":7.5,"height":5,"length":11.25,"scu":216,"max_scu_box":32}],
           "health": 123}]}"#;
        let s = parse_wiki(body, "CRUS_Starlifter_C2", 5.0).unwrap();
        assert_eq!(s.name, "C2 Hercules Starlifter");
        assert_eq!(s.scu, 696);
        assert_eq!(s.grids.len(), 2);
        assert_eq!((s.grids[0].w, s.grids[0].l, s.grids[0].h), (8, 15, 4));
        assert_eq!((s.grids[1].w, s.grids[1].l, s.grids[1].h), (6, 9, 4));
        assert_eq!(s.grids[0].max_box, 32);
        assert!(parse_wiki(body, "NOPE", 0.0).is_err());
        assert!(parse_wiki("<html>", "X", 0.0).is_err());
    }

    #[test]
    fn crew_pick_wins_for_its_launch_only() {
        let mut f = ShipFile {
            flown: Some(Flown {
                model: "ANVL_Asgard".into(),
                at: None,
                session: 2,
            }),
            ..ShipFile::default()
        };
        assert_eq!(f.current(2), Some(("ANVL_Asgard".into(), ShipFrom::Log)));
        assert_eq!(
            f.current(3),
            Some(("ANVL_Asgard".into(), ShipFrom::LogEarlier))
        );
        f.crew = Some(Crew {
            model: "RSI_Hermes".into(),
            session: 3,
        });
        assert_eq!(f.current(3), Some(("RSI_Hermes".into(), ShipFrom::Crew)));
        assert_eq!(f.current(4).unwrap().1, ShipFrom::LogEarlier);
    }

    #[test]
    fn new_5_0_ships_have_only_sourced_sizes() {
        assert_eq!(built_in("MISC_Pelican").map(|s| s.scu), Some(2));
        for m in ["ORIG_M60", "MISC_Raptor", "GRIN_MFC", "ANVL_HM6_Auxilia"] {
            assert!(built_in(m).is_none(), "{m} has no sourced size");
        }
        assert_eq!(display_name("ANVL_HM6_Auxilia", None), "HM6 Auxilia");
    }

    #[test]
    fn saved_data_wins_over_built_in_and_is_labelled() {
        let mut f = ShipFile::default();
        let (s, from) = f.spec("ANVL_Asgard", &[]).unwrap();
        assert_eq!((s.scu, from), (180, DataFrom::BuiltIn));
        assert!(f.wants_fetch("ANVL_Asgard", 0.0));
        f.specs.insert(
            "ANVL_Asgard".into(),
            Spec {
                model: "ANVL_Asgard".into(),
                name: "Asgard".into(),
                scu: 181,
                grids: vec![],
                fetched_ms: Some(0.0),
            },
        );
        assert_eq!(f.spec("ANVL_Asgard", &[]).unwrap().1, DataFrom::Saved);
        assert_eq!(
            f.spec("ANVL_Asgard", &["ANVL_Asgard".into()]).unwrap().1,
            DataFrom::Online
        );
        assert!(!f.wants_fetch("ANVL_Asgard", 1000.0));
        assert!(f.wants_fetch("ANVL_Asgard", 31.0 * 86_400_000.0));
        assert!(f.spec("NOPE", &[]).is_none());
    }

    #[test]
    fn names_and_picker_order() {
        assert_eq!(display_name("ANVL_Asgard", None), "Asgard");
        assert_eq!(display_name("DRAK_Corsair", None), "Corsair");
        assert_eq!(display_name("weird", None), "weird");
        let mut f = ShipFile::default();
        f.seen.insert("DRAK_Corsair".into(), 5);
        f.seen.insert("RSI_Hermes".into(), 9);
        let p = f.picker();
        assert_eq!(
            &p[..2],
            &["RSI_Hermes".to_string(), "DRAK_Corsair".to_string()]
        );
        assert!(p.contains(&"ANVL_Asgard".to_string()));
        assert!(safe_model("ANVL_Asgard") && !safe_model("a b") && !safe_model("x&y=1"));
    }
}
