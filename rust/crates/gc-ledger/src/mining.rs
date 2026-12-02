//! The mining rock-crack calculator (port of the fork's `app/mining-calc.js`,
//! feature/mining-calculator 47def5c). Pure calculation, no log input.
//!
//! Community model, not published by CIG:
//! - `R_eff = R_rock/100 × M`, `M = Π (1 + mod/100)` over head, counted
//!   modules and gadget.
//! - `P_need = c × mass / (1 − R_eff)` with `c = 0.2`, so
//!   `mass_max = 5 × P × (1 − R_eff)`.
//! - `P_head = P_max × Π (1 + laserPower/100)` over counted modules.
//!
//! Passive modules always count; active (consumable) modules only when
//! fired. Several lasers combine `per-head` (default, conservative: each
//! head cracks its share) or `pooled` (sum power, multiply resistances).
//!
//! Item stats are the fork's baked Star Citizen 4.10.1 snapshot
//! ([`REFERENCE_JSON`], from the Star Citizen Wiki and UEX).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

/// `C` in the JS.
pub const C: f64 = 0.2;

/// The baked reference data (`data/mining-reference.json`).
pub const REFERENCE_JSON: &str = include_str!("../data/mining-reference.json");

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Power {
    #[serde(default)]
    pub min: f64,
    #[serde(default)]
    pub max: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Laser {
    pub id: String,
    pub name: String,
    pub size: u32,
    pub power: Power,
    pub module_slots: usize,
    pub resistance: f64,
    pub instability: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Module {
    pub id: String,
    pub name: String,
    /// A consumable: counts only when fired.
    pub active: bool,
    pub uses: Option<u32>,
    pub duration: Option<String>,
    pub laser_power: f64,
    pub resistance: f64,
    pub instability: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Gadget {
    pub id: String,
    pub name: String,
    pub resistance: f64,
    pub instability: f64,
    pub charge_window: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Ship {
    pub id: String,
    pub name: String,
    pub mounts: usize,
    pub size: u32,
    pub note: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Model {
    pub c: f64,
    pub combine: Combine,
    pub margin: f64,
}

impl Default for Model {
    fn default() -> Self {
        Model {
            c: C,
            combine: Combine::PerHead,
            margin: 0.15,
        }
    }
}

/// The reference file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reference {
    pub attribution: String,
    pub generated_at: String,
    pub game_version: String,
    pub model: Model,
    pub ships: Vec<Ship>,
    pub lasers: Vec<Laser>,
    pub modules: Vec<Module>,
    pub gadgets: Vec<Gadget>,
}

impl Reference {
    pub fn laser(&self, id: &str) -> Option<&Laser> {
        self.lasers.iter().find(|l| l.id == id)
    }
    pub fn module(&self, id: &str) -> Option<&Module> {
        self.modules.iter().find(|m| m.id == id)
    }
    pub fn gadget(&self, id: &str) -> Option<&Gadget> {
        self.gadgets.iter().find(|g| g.id == id)
    }
    pub fn ship(&self, id: &str) -> Option<&Ship> {
        self.ships.iter().find(|s| s.id == id)
    }
    /// Heads that fit a mount of this size.
    pub fn heads_for(&self, size: u32) -> Vec<&Laser> {
        self.lasers.iter().filter(|l| l.size == size).collect()
    }
}

/// The embedded reference, parsed once.
pub fn reference() -> &'static Reference {
    static R: OnceLock<Reference> = OnceLock::new();
    R.get_or_init(|| serde_json::from_str(REFERENCE_JSON).unwrap_or_default())
}

/// How several lasers combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Combine {
    #[default]
    #[serde(rename = "per-head")]
    PerHead,
    #[serde(rename = "pooled")]
    Pooled,
}

impl Combine {
    pub fn as_str(self) -> &'static str {
        match self {
            Combine::PerHead => "per-head",
            Combine::Pooled => "pooled",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rock {
    pub mass: f64,
    pub resistance: f64,
    pub instability: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModuleSlot {
    pub id: String,
    /// Fired (only matters for active modules).
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaserSlot {
    pub head: String,
    pub modules: Vec<ModuleSlot>,
}

impl LaserSlot {
    pub fn head(id: &str) -> Self {
        LaserSlot {
            head: id.into(),
            modules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub combine: Option<Combine>,
    /// 0..1 (0.15 = 15 %).
    pub margin: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub rock: Rock,
    pub lasers: Vec<LaserSlot>,
    pub gadget: Option<String>,
    pub options: Options,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Marginal,
    Short,
    Unbreakable,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Marginal => "marginal",
            Verdict::Short => "short",
            Verdict::Unbreakable => "unbreakable",
        }
    }
}

/// One head after its modules.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub name: String,
    pub head: String,
    pub p_max: f64,
    pub p_min: f64,
    /// Resistance factor, gadget excluded.
    pub m: f64,
    pub inst: f64,
    pub slots: usize,
}

/// Throttle `t` (0..∞, ∞ = unbreakable), the MW needed at it, and the
/// effective resistance (0..1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solution {
    pub t: f64,
    pub p_need: f64,
    pub r_eff: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PerLaser {
    pub head: String,
    pub name: String,
    pub p_max: f64,
    pub p_min: f64,
    pub resistance_factor: f64,
    /// Percent at the common throttle (∞ when unbreakable).
    pub throttle: f64,
    pub solo_throttle: f64,
    pub solo_verdict: Verdict,
    pub mw_at_throttle: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Subset {
    pub heads: Vec<String>,
    pub throttle: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipKind {
    Gadget,
    Module,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tip {
    pub kind: TipKind,
    pub id: String,
    pub name: String,
    pub laser: Option<String>,
    pub throttle: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub combine: Combine,
    pub margin: f64,
    pub verdict: Verdict,
    /// Percent, one decimal (∞ when unbreakable).
    pub throttle: f64,
    pub p_need: f64,
    pub p_available: f64,
    pub shortfall_mw: f64,
    /// Percent, one decimal.
    pub r_eff: f64,
    pub i_eff: f64,
    /// `low`, `mid` or `high` (advisory only).
    pub i_band: &'static str,
    pub mass_max: Option<f64>,
    pub per_laser: Vec<PerLaser>,
    pub best_subset: Option<Subset>,
    pub tips: Vec<Tip>,
}

fn factor(pct: f64) -> f64 {
    let pct = if pct.is_finite() { pct } else { 0.0 };
    1.0 + pct / 100.0
}

/// JS `Math.round(v × 10^d) / 10^d` (halves round up).
pub fn round(v: f64, d: i32) -> f64 {
    if !v.is_finite() {
        return v;
    }
    let p = 10f64.powi(d);
    (v * p + 0.5).floor() / p
}

struct Index<'a> {
    lasers: HashMap<&'a str, &'a Laser>,
    modules: HashMap<&'a str, &'a Module>,
}

impl<'a> Index<'a> {
    fn new(r: &'a Reference) -> Self {
        Index {
            lasers: r.lasers.iter().map(|l| (l.id.as_str(), l)).collect(),
            modules: r.modules.iter().map(|m| (m.id.as_str(), m)).collect(),
        }
    }
}

fn resolve_laser(slot: &LaserSlot, ix: &Index<'_>) -> Option<Resolved> {
    let head = ix.lasers.get(slot.head.as_str())?;
    let mut r = Resolved {
        name: head.name.clone(),
        head: head.id.clone(),
        p_max: head.power.max,
        p_min: head.power.min,
        m: factor(head.resistance),
        inst: factor(head.instability),
        slots: head.module_slots,
    };
    for s in slot.modules.iter().take(head.module_slots) {
        let Some(m) = ix.modules.get(s.id.as_str()) else {
            continue;
        };
        if m.active && !s.active {
            continue; // consumable not fired: no effect
        }
        r.p_max *= factor(m.laser_power);
        r.p_min *= factor(m.laser_power);
        r.m *= factor(m.resistance);
        r.inst *= factor(m.instability);
    }
    Some(r)
}

/// The same-throttle solution for `lasers` against `rock`.
pub fn solve(lasers: &[Resolved], rock: &Rock, gadget_m: f64, combine: Combine) -> Solution {
    let r = rock.resistance / 100.0;
    let mass = rock.mass;
    if lasers.is_empty() || mass.is_nan() || mass <= 0.0 {
        return Solution {
            t: 0.0,
            p_need: 0.0,
            r_eff: r * gadget_m,
        };
    }
    if combine == Combine::Pooled {
        let p: f64 = lasers.iter().map(|l| l.p_max).sum();
        let m: f64 = lasers.iter().map(|l| l.m).product::<f64>() * gadget_m;
        let r_eff = (r * m).min(1.0);
        if r_eff >= 1.0 {
            return Solution {
                t: f64::INFINITY,
                p_need: f64::INFINITY,
                r_eff,
            };
        }
        let p_need = C * mass / (1.0 - r_eff);
        return Solution {
            t: p_need / p,
            p_need,
            r_eff,
        };
    }
    let (mut cap, mut p, mut r_sum) = (0.0, 0.0, 0.0);
    for l in lasers {
        let r_eff = (r * l.m * gadget_m).min(1.0);
        r_sum += r_eff;
        p += l.p_max;
        cap += 5.0 * l.p_max * (1.0 - r_eff);
    }
    let r_eff = r_sum / lasers.len() as f64;
    if cap <= 0.0 {
        return Solution {
            t: f64::INFINITY,
            p_need: f64::INFINITY,
            r_eff,
        };
    }
    let t = mass / cap;
    Solution {
        t,
        p_need: t * p,
        r_eff,
    }
}

fn verdict_for(t: f64, margin: f64) -> Verdict {
    if !t.is_finite() {
        Verdict::Unbreakable
    } else if t <= 1.0 - margin {
        Verdict::Ok
    } else if t <= 1.0 {
        Verdict::Marginal
    } else {
        Verdict::Short
    }
}

fn pct(t: f64) -> f64 {
    if t.is_finite() {
        round(t * 100.0, 1)
    } else {
        f64::INFINITY
    }
}

/// Work out whether `input` cracks its rock with `reference`.
pub fn compute(input: &Input, reference: &Reference) -> Outcome {
    let ix = Index::new(reference);
    let combine = input.options.combine.unwrap_or(reference.model.combine);
    let model_margin = if reference.model.margin > 0.0 {
        reference.model.margin
    } else {
        0.15
    };
    let margin = input.options.margin.unwrap_or(model_margin);
    let rock = input.rock;
    let lasers: Vec<Resolved> = input
        .lasers
        .iter()
        .filter_map(|s| resolve_laser(s, &ix))
        .collect();
    let gadget = input.gadget.as_deref().and_then(|g| reference.gadget(g));
    let gadget_m = gadget.map_or(1.0, |g| factor(g.resistance));
    let gadget_i = gadget.map_or(1.0, |g| factor(g.instability));

    let all = solve(&lasers, &rock, gadget_m, combine);
    let verdict = verdict_for(all.t, margin);
    let p_avail: f64 = lasers.iter().map(|l| l.p_max).sum();

    let per_laser = lasers
        .iter()
        .map(|l| {
            let solo = solve(std::slice::from_ref(l), &rock, gadget_m, combine);
            PerLaser {
                head: l.head.clone(),
                name: l.name.clone(),
                p_max: round(l.p_max, 1),
                p_min: round(l.p_min, 1),
                resistance_factor: round(l.m * gadget_m, 3),
                throttle: pct(all.t),
                solo_throttle: pct(solo.t),
                solo_verdict: verdict_for(solo.t, margin),
                mw_at_throttle: if all.t.is_finite() {
                    round(all.t * l.p_max, 0)
                } else {
                    f64::INFINITY
                },
            }
        })
        .collect();

    // Fewest heads that can do it.
    let mut best_subset = None;
    let n = lasers.len();
    if n > 1 && n < 16 && verdict != Verdict::Unbreakable {
        'outer: for size in 1..=n {
            for mask in 1u32..(1 << n) {
                if mask.count_ones() as usize != size {
                    continue;
                }
                let sub: Vec<Resolved> = lasers
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, l)| l.clone())
                    .collect();
                let s = solve(&sub, &rock, gadget_m, combine);
                if s.t <= 1.0 - margin {
                    best_subset = Some(Subset {
                        heads: sub.iter().map(|l| l.name.clone()).collect(),
                        throttle: round(s.t * 100.0, 1),
                    });
                    break 'outer;
                }
            }
        }
    }

    // What would tip it: each other gadget, each unfired consumable.
    let mut tips = Vec::new();
    if verdict != Verdict::Ok {
        for g in &reference.gadgets {
            if gadget.is_some_and(|cur| cur.id == g.id) {
                continue;
            }
            let s = solve(&lasers, &rock, factor(g.resistance), combine);
            if s.t <= 1.0 - margin {
                tips.push(Tip {
                    kind: TipKind::Gadget,
                    id: g.id.clone(),
                    name: g.name.clone(),
                    laser: None,
                    throttle: round(s.t * 100.0, 1),
                });
            }
        }
        for (li, slot) in input.lasers.iter().enumerate() {
            for (mi, s) in slot.modules.iter().enumerate() {
                let Some(m) = ix.modules.get(s.id.as_str()) else {
                    continue;
                };
                if !(m.active && !s.active) {
                    continue;
                }
                let mut clone = input.lasers.clone();
                clone[li].modules[mi].active = true;
                let rs: Vec<Resolved> =
                    clone.iter().filter_map(|x| resolve_laser(x, &ix)).collect();
                let sol = solve(&rs, &rock, gadget_m, combine);
                if sol.t <= 1.0 - margin {
                    tips.push(Tip {
                        kind: TipKind::Module,
                        id: m.id.clone(),
                        name: m.name.clone(),
                        laser: lasers.get(li).map(|l| l.name.clone()),
                        throttle: round(sol.t * 100.0, 1),
                    });
                }
            }
        }
        tips.sort_by(|a, b| a.throttle.total_cmp(&b.throttle));
    }

    let inst_factor = lasers.iter().map(|l| l.inst).product::<f64>() * gadget_i;
    let i_eff = rock.instability * if lasers.is_empty() { 1.0 } else { inst_factor };
    let i_eff = round(i_eff, 1);
    Outcome {
        combine,
        margin,
        verdict,
        throttle: pct(all.t),
        p_need: if all.p_need.is_finite() {
            round(all.p_need, 0)
        } else {
            f64::INFINITY
        },
        p_available: round(p_avail, 0),
        shortfall_mw: if all.p_need.is_finite() {
            round(all.p_need - p_avail, 0).max(0.0)
        } else {
            f64::INFINITY
        },
        r_eff: round(all.r_eff * 100.0, 1),
        i_eff,
        i_band: if i_eff >= 60.0 {
            "high"
        } else if i_eff >= 35.0 {
            "mid"
        } else {
            "low"
        },
        mass_max: (all.t.is_finite() && all.t > 0.0).then(|| round(rock.mass / all.t, 0)),
        per_laser,
        best_subset,
        tips,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELIX1: &str = "helix-i-mining-laser";
    const HELIX2: &str = "helix-ii-mining-laser";
    const ARBOR2: &str = "arbor-mh2-mining-laser";

    fn rock(mass: f64, resistance: f64) -> Rock {
        Rock {
            mass,
            resistance,
            instability: 0.0,
        }
    }
    fn slot(head: &str, mods: &[(&str, bool)]) -> LaserSlot {
        LaserSlot {
            head: head.into(),
            modules: mods
                .iter()
                .map(|(id, a)| ModuleSlot {
                    id: (*id).into(),
                    active: *a,
                })
                .collect(),
        }
    }
    fn run(rock: Rock, lasers: Vec<LaserSlot>) -> Outcome {
        compute(
            &Input {
                rock,
                lasers,
                ..Input::default()
            },
            reference(),
        )
    }

    #[test]
    fn reference_is_the_4_10_snapshot() {
        let r = reference();
        assert!(r.game_version.starts_with("4.10"), "{}", r.game_version);
        assert_eq!(r.laser(HELIX1).unwrap().power.max, 3900.0);
        assert_eq!(r.laser(HELIX1).unwrap().resistance, -30.0);
        let surge = r.module("surge-module").unwrap();
        assert_eq!(surge.laser_power, 50.0);
        assert!(surge.active);
        assert_eq!(r.gadget("sabir").unwrap().resistance, -50.0);
        assert_eq!(r.lasers.len(), 15);
        assert_eq!(r.modules.len(), 30);
        assert_eq!(r.gadgets.len(), 6);
        for l in &r.lasers {
            assert!(l.power.min > 0.0 && l.power.max > l.power.min, "{}", l.name);
            assert!(l.size <= 2, "{}", l.name);
        }
        for m in &r.modules {
            for v in [m.laser_power, m.resistance, m.instability] {
                assert!(v.is_finite(), "{}", m.name);
            }
        }
        assert!(r
            .ships
            .iter()
            .any(|s| s.id == "mole" && s.mounts == 3 && s.size == 2));
    }

    #[test]
    fn single_helix_on_a_zero_rock() {
        let r = run(rock(10000.0, 0.0), vec![LaserSlot::head(HELIX1)]);
        assert_eq!(C, 0.2);
        assert_eq!(r.throttle, 51.3);
        assert_eq!(r.p_need, 2000.0);
        assert_eq!(r.verdict, Verdict::Ok);
        assert_eq!(r.mass_max, Some(19500.0));
    }

    #[test]
    fn head_modifier_scales_resistance() {
        let r = run(rock(10000.0, 50.0), vec![LaserSlot::head(HELIX1)]);
        assert_eq!(r.r_eff, 35.0);
        assert_eq!(r.throttle, 78.9);
        assert_eq!(r.verdict, Verdict::Ok);
    }

    #[test]
    fn active_module_counts_only_when_fired() {
        let off = run(
            rock(15000.0, 40.0),
            vec![slot(HELIX1, &[("surge-module", false)])],
        );
        let on = run(
            rock(15000.0, 40.0),
            vec![slot(HELIX1, &[("surge-module", true)])],
        );
        assert_eq!(off.per_laser[0].p_max, 3900.0);
        assert_eq!(on.per_laser[0].p_max, 5850.0);
        assert!(on.throttle < off.throttle);
        assert_eq!(on.r_eff, 23.7);
    }

    #[test]
    fn module_slots_are_capped_by_the_head() {
        let r = run(
            rock(10000.0, 0.0),
            vec![slot(
                "klein-s2-mining-laser",
                &[("rieger-c3-module", false), ("rieger-c3-module", false)],
            )],
        );
        assert_eq!(r.per_laser[0].p_max, 5437.5);
    }

    #[test]
    fn sabir_halves_resistance() {
        let plain = run(rock(20000.0, 60.0), vec![LaserSlot::head(HELIX2)]);
        let sabir = compute(
            &Input {
                rock: rock(20000.0, 60.0),
                lasers: vec![LaserSlot::head(HELIX2)],
                gadget: Some("sabir".into()),
                ..Input::default()
            },
            reference(),
        );
        assert_eq!(plain.r_eff, 42.0);
        assert_eq!(sabir.r_eff, 21.0);
        assert!(sabir.throttle < plain.throttle);
    }

    #[test]
    fn per_head_is_more_conservative_than_pooled() {
        let mole = vec![LaserSlot::head(HELIX2); 3];
        let per = run(rock(40000.0, 60.0), mole.clone());
        let pooled = compute(
            &Input {
                rock: rock(40000.0, 60.0),
                lasers: mole,
                options: Options {
                    combine: Some(Combine::Pooled),
                    margin: None,
                },
                ..Input::default()
            },
            reference(),
        );
        assert_eq!(per.combine, Combine::PerHead);
        assert_eq!(per.r_eff, 42.0);
        assert_eq!(pooled.r_eff, 20.6);
        assert!(pooled.throttle < per.throttle);
        assert_eq!(per.p_available, 14790.0);
    }

    #[test]
    fn small_rock_on_a_mole_needs_one_head() {
        let r = run(rock(8000.0, 20.0), vec![LaserSlot::head(HELIX2); 3]);
        assert_eq!(r.best_subset.unwrap().heads.len(), 1);
    }

    #[test]
    fn verdicts() {
        let marginal = run(rock(18000.0, 0.0), vec![LaserSlot::head(HELIX1)]);
        assert_eq!(marginal.verdict, Verdict::Marginal);
        let short = run(rock(30000.0, 0.0), vec![LaserSlot::head(HELIX1)]);
        assert_eq!(short.verdict, Verdict::Short);
        assert_eq!(short.shortfall_mw, 2100.0);
        let unb = run(rock(5000.0, 80.0), vec![LaserSlot::head(ARBOR2)]);
        assert_eq!(unb.verdict, Verdict::Unbreakable);
        assert_eq!(unb.throttle, f64::INFINITY);
    }

    #[test]
    fn tips_list_a_gadget_and_an_unfired_consumable() {
        let r = run(
            rock(13000.0, 55.0),
            vec![slot(HELIX1, &[("surge-module", false)])],
        );
        assert_eq!(r.verdict, Verdict::Short);
        assert!(r
            .tips
            .iter()
            .any(|t| t.kind == TipKind::Gadget && t.id == "sabir"));
        assert!(r
            .tips
            .iter()
            .any(|t| t.kind == TipKind::Module && t.id == "surge-module"));
        assert!(r.tips.iter().all(|t| t.throttle <= 85.0));
        assert!(r.tips.windows(2).all(|w| w[0].throttle <= w[1].throttle));
    }

    #[test]
    fn instability_is_advisory() {
        let a = run(
            Rock {
                mass: 5000.0,
                resistance: 10.0,
                instability: 40.0,
            },
            vec![LaserSlot::head("pitman-mining-laser")],
        );
        assert_eq!(a.i_eff, 54.0);
        assert_eq!(a.i_band, "mid");
        let b = run(
            rock(5000.0, 10.0),
            vec![LaserSlot::head("pitman-mining-laser")],
        );
        assert_eq!(a.verdict, b.verdict);
    }

    #[test]
    fn empty_or_unknown_input_is_safe() {
        let r = run(rock(0.0, 0.0), vec![LaserSlot::head("nope")]);
        assert_eq!(r.verdict, Verdict::Ok);
        assert!(r.per_laser.is_empty());
        assert_eq!(r.p_need, 0.0);
        assert_eq!(r.mass_max, None);
    }

    #[test]
    fn rounding_matches_math_round() {
        assert_eq!(round(2.5, 0), 3.0);
        assert_eq!(round(-2.5, 0), -2.0);
        assert_eq!(round(51.28, 1), 51.3);
    }
}
