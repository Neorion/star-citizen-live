//! The Mining calculator tab (port of the fork's `app/mining.html`): pick a
//! ship and its lasers, modules and gadget, type the rock's scan values,
//! and see whether it cracks. The loadout is kept in the shell's prefs
//! (`mining.v1`, the page's `localStorage sc-mining-v1`).

use crate::mining::{
    compute, reference, Combine, Input, LaserSlot, ModuleSlot, Options, Outcome, Reference, Rock,
    TipKind, Verdict,
};
use crate::widgets::{cell, chip, fmt_num, heading, kpi_tiles, note, Kpi};
use egui::{RichText, Ui};
use gc_screen::{Cx, Screen};
use gc_ui_kit::theme;
use serde::{Deserialize, Serialize};

/// Prefs key for the loadout and rock.
pub const PREFS_KEY: &str = "mining.v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mount {
    pub head: String,
    pub modules: Vec<Option<ModuleSlot>>,
}

impl Default for Mount {
    fn default() -> Self {
        Mount {
            head: "helix-i-mining-laser".into(),
            modules: Vec::new(),
        }
    }
}

/// The rock as typed (text, so a half-typed number stays as typed).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RockText {
    pub mass: String,
    pub resistance: String,
    pub instability: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MiningState {
    pub ship: String,
    pub mounts: Vec<Mount>,
    pub gadget: Option<String>,
    pub rock: RockText,
    pub combine: Combine,
    /// Percent, 0..30.
    pub margin: u32,
}

impl Default for MiningState {
    fn default() -> Self {
        MiningState {
            ship: "prospector".into(),
            mounts: vec![Mount::default()],
            gadget: None,
            rock: RockText::default(),
            combine: Combine::PerHead,
            margin: 15,
        }
    }
}

/// Below this width the rock and loadout panels stack instead of sitting
/// side by side.
const TWO_COLUMNS_MIN_W: f32 = 860.0;

fn num(s: &str) -> f64 {
    crate::parse::js_parse_float(s)
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

/// `Helix I` from `Helix I Mining Laser`.
pub fn short(name: &str) -> &str {
    name.strip_suffix(" Mining Laser")
        .or_else(|| name.strip_suffix(" Module"))
        .unwrap_or(name)
}

fn signed(v: f64) -> String {
    if v > 0.0 {
        format!("+{}", fmt_num(v, 1))
    } else {
        fmt_num(v, 1)
    }
}

impl MiningState {
    /// Choose a ship: keep each mount whose head still fits, else put the
    /// strongest head that fits (`setShip`).
    pub fn set_ship(&mut self, id: &str, r: &Reference) {
        let Some(ship) = r.ship(id).or_else(|| r.ships.first()) else {
            return;
        };
        self.ship = ship.id.clone();
        let heads = r.heads_for(ship.size);
        // The first of the strongest, like the JS stable sort.
        let strongest = heads
            .iter()
            .fold(None::<&&crate::mining::Laser>, |best, h| match best {
                Some(b) if b.power.max >= h.power.max => Some(b),
                _ => Some(h),
            })
            .map(|h| h.id.clone())
            .unwrap_or_default();
        let prev = std::mem::take(&mut self.mounts);
        for i in 0..ship.mounts {
            let keep = prev
                .get(i)
                .filter(|m| heads.iter().any(|h| h.id == m.head))
                .cloned();
            self.mounts.push(keep.unwrap_or(Mount {
                head: strongest.clone(),
                modules: Vec::new(),
            }));
        }
        self.normalize(r);
    }

    /// Known ship, a fitting head per mount, module slots sized to the head
    /// (`renderLoadout`).
    pub fn normalize(&mut self, r: &Reference) {
        if r.ship(&self.ship).is_none() {
            if let Some(s) = r.ships.first() {
                self.ship = s.id.clone();
            }
        }
        let Some(ship) = r.ship(&self.ship) else {
            return;
        };
        if self.mounts.len() != ship.mounts {
            // set_ship fixes the count, then normalizes again.
            let id = self.ship.clone();
            self.set_ship(&id, r);
            return;
        }
        let heads = r.heads_for(ship.size);
        for m in &mut self.mounts {
            let head = r.laser(&m.head).or(heads.first().copied());
            if let Some(h) = head {
                m.head = h.id.clone();
                m.modules.truncate(h.module_slots);
                m.modules.resize(h.module_slots, None);
            }
        }
        self.margin = self.margin.min(30);
    }

    /// The calculator input (`recompute`): empty slots are dropped.
    pub fn input(&self) -> Input {
        Input {
            rock: Rock {
                mass: num(&self.rock.mass),
                resistance: num(&self.rock.resistance),
                instability: num(&self.rock.instability),
            },
            lasers: self
                .mounts
                .iter()
                .map(|m| LaserSlot {
                    head: m.head.clone(),
                    modules: m.modules.iter().flatten().cloned().collect(),
                })
                .collect(),
            gadget: self.gadget.clone(),
            options: Options {
                combine: Some(self.combine),
                margin: Some(f64::from(self.margin) / 100.0),
            },
        }
    }

    /// Apply a tip: a gadget, or fire every slot of that module.
    pub fn apply_tip(&mut self, kind: TipKind, id: &str) {
        match kind {
            TipKind::Gadget => self.gadget = Some(id.to_string()),
            TipKind::Module => {
                for s in self
                    .mounts
                    .iter_mut()
                    .flat_map(|m| m.modules.iter_mut())
                    .flatten()
                {
                    if s.id == id {
                        s.active = true;
                    }
                }
            }
        }
    }
}

pub struct MiningScreen {
    state: MiningState,
    loaded: bool,
    last: Option<(MiningState, Outcome)>,
}

impl Default for MiningScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl MiningScreen {
    pub fn new() -> Self {
        MiningScreen {
            state: MiningState::default(),
            loaded: false,
            last: None,
        }
    }

    fn outcome(&mut self) -> Option<Outcome> {
        if num(&self.state.rock.mass) == 0.0 {
            return None;
        }
        if self.last.as_ref().is_none_or(|(s, _)| *s != self.state) {
            let out = compute(&self.state.input(), reference());
            self.last = Some((self.state.clone(), out));
        }
        self.last.as_ref().map(|(_, o)| o.clone())
    }

    fn rock_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            heading(ui, "Rock", "as shown by the scan");
            if ui.button("Clear").clicked() {
                self.state.rock = RockText::default();
            }
        });
        egui::Grid::new("mining-rock")
            .num_columns(3)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                let rows: [(&str, &str, &mut String); 3] = [
                    ("Mass", "kg", &mut self.state.rock.mass),
                    ("Resistance", "%", &mut self.state.rock.resistance),
                    (
                        "Instability",
                        "% \u{b7} advisory",
                        &mut self.state.rock.instability,
                    ),
                ];
                for (label, unit, v) in rows {
                    let l = ui.label(label);
                    // Sized, not just desired: a Grid cell remembers its
                    // first-frame width, which left these fields ~40 pt wide.
                    ui.add_sized(
                        [110.0, ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(v)
                            .hint_text("0")
                            .align(egui::Align2::LEFT_CENTER),
                    )
                    .labelled_by(l.id);
                    ui.label(RichText::new(unit).color(theme::muted()));
                    ui.end_row();
                }
            });
        // The slider's own text names the slider and its number box for
        // screen readers.
        ui.add(
            egui::Slider::new(&mut self.state.margin, 0..=30)
                .step_by(5.0)
                .suffix(" %")
                .text("Safety margin"),
        );
        ui.horizontal(|ui| {
            ui.label("Several lasers");
            if chip(ui, "per-head", self.state.combine == Combine::PerHead)
                .on_hover_text("Each head cracks its own share (conservative)")
                .clicked()
            {
                self.state.combine = Combine::PerHead;
            }
            if chip(ui, "pooled", self.state.combine == Combine::Pooled)
                .on_hover_text("Sum power, multiply every head's resistance bonus (optimistic)")
                .clicked()
            {
                self.state.combine = Combine::Pooled;
            }
        });
    }

    fn loadout_panel(&mut self, ui: &mut Ui) {
        let r = reference();
        ui.horizontal(|ui| {
            heading(ui, "Loadout", "saved on this device");
            if ui.button("Reset").clicked() {
                let rock = std::mem::take(&mut self.state.rock);
                self.state = MiningState {
                    rock,
                    ..MiningState::default()
                };
                self.state.normalize(r);
            }
        });
        let mut pick_ship = None;
        ui.horizontal_wrapped(|ui| {
            for s in &r.ships {
                let label = s
                    .name
                    .trim_start_matches("MISC ")
                    .trim_start_matches("Drake ")
                    .trim_start_matches("ARGO ")
                    .trim_start_matches("Greycat ");
                let fits = !r.heads_for(s.size).is_empty();
                let resp = ui
                    .add_enabled_ui(fits, |ui| chip(ui, label, s.id == self.state.ship))
                    .inner
                    .on_hover_text(format!("{}\u{d7} S{} \u{b7} {}", s.mounts, s.size, s.note));
                if resp.clicked() {
                    pick_ship = Some(s.id.clone());
                }
            }
        });
        if let Some(id) = pick_ship {
            self.state.set_ship(&id, r);
        }
        let ship = r.ship(&self.state.ship);
        let size = ship.map_or(1, |s| s.size);
        let many = self.state.mounts.len() > 1;
        let heads = r.heads_for(size);
        let mods: Vec<_> = r
            .modules
            .iter()
            .filter(|m| {
                m.laser_power != 0.0 || m.resistance != 0.0 || m.instability != 0.0 || m.active
            })
            .collect();
        let mut changed = false;
        for (i, m) in self.state.mounts.iter_mut().enumerate() {
            egui::Frame::new()
                .stroke(theme::hairline())
                .corner_radius(theme::radius())
                .inner_margin(8)
                .show(ui, |ui| {
                    let title = if many {
                        format!("Laser {}", i + 1)
                    } else {
                        "Laser".to_string()
                    };
                    ui.horizontal(|ui| {
                        let title_label = ui.label(RichText::new(&title).strong());
                        ui.label(RichText::new(format!("S{size}")).color(theme::muted()));
                        let cur = r.laser(&m.head).map_or(m.head.as_str(), |h| short(&h.name));
                        egui::ComboBox::from_id_salt(("mining-head", i))
                            .selected_text(cur)
                            .width(ui.available_width().clamp(120.0, 260.0))
                            .show_ui(ui, |ui| {
                                for h in &heads {
                                    let res = if h.resistance != 0.0 {
                                        format!(" \u{b7} res {}%", signed(h.resistance))
                                    } else {
                                        String::new()
                                    };
                                    let text = format!("{} \u{b7} {} MW{res}", short(&h.name), fmt_num(h.power.max, 1));
                                    if ui.selectable_label(m.head == h.id, text).clicked() && m.head != h.id {
                                        m.head = h.id.clone();
                                        m.modules.clear();
                                        changed = true;
                                    }
                                }
                            })
                            .response
                            .labelled_by(title_label.id);
                    });
                    let Some(head) = r.laser(&m.head) else {
                        return;
                    };
                    ui.add(egui::Label::new(
                        RichText::new(format!(
                            "power {}\u{2013}{} MW \u{b7} resistance {}% \u{b7} instability {}% \u{b7} {} module slot{}",
                            fmt_num(head.power.min, 1),
                            fmt_num(head.power.max, 1),
                            signed(head.resistance),
                            signed(head.instability),
                            head.module_slots,
                            if head.module_slots == 1 { "" } else { "s" }
                        ))
                        .size(11.5)
                        .color(theme::muted()),
                    ).wrap());
                    for (k, slot) in m.modules.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            let cur = slot
                                .as_ref()
                                .and_then(|s| r.module(&s.id))
                                .map_or("\u{2014} empty slot \u{2014}", |x| short(&x.name));
                            egui::ComboBox::from_id_salt(("mining-mod", i, k))
                                .selected_text(cur)
                                .width(ui.available_width().clamp(120.0, 260.0))
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(slot.is_none(), "\u{2014} empty slot \u{2014}").clicked() {
                                        *slot = None;
                                        changed = true;
                                    }
                                    for x in &mods {
                                        let mut t = format!(
                                            "{} ({})",
                                            short(&x.name),
                                            if x.active { "active" } else { "passive" }
                                        );
                                        if x.laser_power != 0.0 {
                                            t.push_str(&format!(" \u{b7} power {}%", signed(x.laser_power)));
                                        }
                                        if x.resistance != 0.0 {
                                            t.push_str(&format!(" \u{b7} res {}%", signed(x.resistance)));
                                        }
                                        let on = slot.as_ref().is_some_and(|s| s.id == x.id);
                                        if ui.selectable_label(on, t).clicked() && !on {
                                            *slot = Some(ModuleSlot {
                                                id: x.id.clone(),
                                                active: false,
                                            });
                                            changed = true;
                                        }
                                    }
                                })
                                .response
                                .widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::ComboBox,
                                        true,
                                        format!("{title} module slot {}", k + 1),
                                    )
                                });
                            if let Some(s) = slot.as_mut() {
                                if let Some(x) = r.module(&s.id).filter(|x| x.active) {
                                    let label = if s.active {
                                        "\u{25cf} firing"
                                    } else {
                                        "\u{25cb} not fired"
                                    };
                                    let uses = x.uses.map_or("?".to_string(), |u| u.to_string());
                                    let dur = x.duration.as_ref().map_or(String::new(), |d| format!(", {d}"));
                                    if chip(ui, label, s.active)
                                        .on_hover_text(format!(
                                            "Consumable: count it only when you will fire it ({uses} uses{dur})"
                                        ))
                                        .clicked()
                                    {
                                        s.active = !s.active;
                                    }
                                }
                            }
                        });
                    }
                });
        }
        if changed {
            self.state.normalize(r);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Gadget");
            if chip(ui, "none", self.state.gadget.is_none()).clicked() {
                self.state.gadget = None;
            }
            for g in &r.gadgets {
                let mut tip = Vec::new();
                if g.resistance != 0.0 {
                    tip.push(format!("resistance {}%", signed(g.resistance)));
                }
                if g.instability != 0.0 {
                    tip.push(format!("instability {}%", signed(g.instability)));
                }
                if g.charge_window != 0.0 {
                    tip.push(format!("window {}%", signed(g.charge_window)));
                }
                let tip = if tip.is_empty() {
                    "no crack-relevant effect".to_string()
                } else {
                    tip.join(" \u{b7} ")
                };
                if chip(
                    ui,
                    &g.name,
                    self.state.gadget.as_deref() == Some(g.id.as_str()),
                )
                .on_hover_text(tip)
                .clicked()
                {
                    self.state.gadget = Some(g.id.clone());
                }
            }
        });
    }

    fn result_panel(&mut self, ui: &mut Ui) {
        let Some(o) = self.outcome() else {
            ui.add_space(10.0);
            ui.label(
                RichText::new("Enter the rock's mass and resistance.")
                    .italics()
                    .color(theme::muted()),
            );
            return;
        };
        let margin = self.state.margin;
        let (title, color) = match o.verdict {
            Verdict::Ok => ("Crackable", theme::success()),
            Verdict::Marginal => ("Crackable \u{2014} barely", theme::warning()),
            Verdict::Short => ("Not with this loadout", theme::hostile()),
            Verdict::Unbreakable => ("Unbreakable", theme::hostile()),
        };
        let why = match o.verdict {
            Verdict::Ok => {
                let mut s = format!("Run every laser at {} % throttle.", fmt_num(o.throttle, 1));
                if let Some(b) = o.best_subset.as_ref().filter(|b| b.heads.len() < o.per_laser.len()) {
                    let names: Vec<&str> = b.heads.iter().map(|h| short(h)).collect();
                    s.push_str(&format!(" Or just {} at {} %.", names.join(" + "), fmt_num(b.throttle, 1)));
                }
                s
            }
            Verdict::Marginal => format!(
                "Needs {} % throttle \u{2014} inside your {margin} % safety margin. Rounded scan values or instability can push this over.",
                fmt_num(o.throttle, 1)
            ),
            Verdict::Short => format!(
                "Needs {} % throttle \u{2014} you are {} MW short at full power.",
                fmt_num(o.throttle, 1),
                fmt_num(o.shortfall_mw, 0)
            ),
            Verdict::Unbreakable => "Effective resistance reaches 100 % with this kit \u{2014} no amount of power fractures it. Lower the resistance (gadget, Helix/Klein/Hofstede heads, Rime/Lifeline/Overrun modules).".into(),
        };
        egui::Frame::new()
            .stroke(egui::Stroke::new(1.0, color))
            .corner_radius(theme::radius())
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new(title)
                        .size(20.0)
                        .family(theme::display())
                        .color(color),
                );
                ui.add(egui::Label::new(why).wrap());
                ui.label(
                    RichText::new(format!(
                        "{} rule \u{b7} {margin} % margin",
                        o.combine.as_str()
                    ))
                    .size(11.0)
                    .color(theme::faint()),
                );
            });
        ui.add_space(6.0);
        let rock_res = num(&self.state.rock.resistance);
        let (res_note, res_color) = if o.r_eff <= rock_res {
            ("after your modifiers", theme::ink_strong())
        } else {
            ("your kit raises it", theme::warning())
        };
        let ic = match o.i_band {
            "high" => theme::hostile(),
            "mid" => theme::warning(),
            _ => theme::success(),
        };
        kpi_tiles(
            ui,
            &[
                Kpi::new(
                    "Power needed",
                    &fmt_num(o.p_need, 0),
                    theme::ink_strong(),
                    Some("MW at the cracking point"),
                ),
                Kpi::new(
                    "Power available",
                    &fmt_num(o.p_available, 0),
                    theme::ink_strong(),
                    Some("MW \u{b7} all heads, modules counted"),
                ),
                Kpi::new(
                    "Effective resistance",
                    &format!("{} %", fmt_num(o.r_eff, 1)),
                    res_color,
                    Some(res_note),
                ),
                Kpi::new(
                    "Max mass at this resistance",
                    &o.mass_max.map_or("\u{2014}".into(), |m| fmt_num(m, 0)),
                    theme::ink_strong(),
                    Some("kg \u{b7} full throttle, no margin"),
                ),
                Kpi::new(
                    "Instability",
                    &format!("{} %", fmt_num(o.i_eff, 1)),
                    ic,
                    Some("effective \u{b7} advisory only"),
                ),
            ],
        );
        if !o.per_laser.is_empty() {
            ui.add_space(6.0);
            let limit = 100.0 - f64::from(margin);
            for l in &o.per_laser {
                ui.horizontal_wrapped(|ui| {
                    cell(ui, ui.available_width().min(260.0), 22.0, |ui| {
                        ui.label(short(&l.name));
                        ui.label(
                            RichText::new(format!(
                                "{} MW \u{b7} res \u{d7}{}",
                                fmt_num(l.p_max, 1),
                                l.resistance_factor
                            ))
                            .size(11.0)
                            .color(theme::muted()),
                        );
                    });
                    let t = if l.throttle.is_finite() {
                        l.throttle
                    } else {
                        100.0
                    };
                    let c = if !l.throttle.is_finite() || l.throttle > 100.0 {
                        theme::hostile()
                    } else if l.throttle > limit {
                        theme::warning()
                    } else {
                        theme::success()
                    };
                    let text = if l.throttle.is_finite() {
                        format!("{} %", fmt_num(l.throttle, 1))
                    } else {
                        "\u{221e}".into()
                    };
                    ui.add(
                        egui::ProgressBar::new((t / 100.0).clamp(0.0, 1.0) as f32)
                            .desired_width(ui.available_width().clamp(80.0, 220.0))
                            .fill(c)
                            .text(text),
                    );
                });
            }
            if o.per_laser.len() > 1 {
                let solo: Vec<String> = o
                    .per_laser
                    .iter()
                    .map(|l| {
                        let t = if l.solo_throttle.is_finite() {
                            format!("{} %", fmt_num(l.solo_throttle, 1))
                        } else {
                            "\u{221e}".into()
                        };
                        format!("{} {t}", short(&l.name))
                    })
                    .collect();
                note(ui, format!("Solo: {}", solo.join(" \u{b7} ")));
            }
        }
        if !o.tips.is_empty() {
            ui.add_space(6.0);
            note(ui, "What would tip it \u{2014} click to apply");
            let mut apply = None;
            for t in &o.tips {
                let kind = if t.kind == TipKind::Gadget {
                    "gadget"
                } else {
                    "fire"
                };
                let on = t
                    .laser
                    .as_ref()
                    .map_or(String::new(), |l| format!(" on {}", short(l)));
                let label = format!(
                    "{kind}: {}{on} \u{2192} {} %",
                    t.name,
                    fmt_num(t.throttle, 1)
                );
                if ui.button(label).clicked() {
                    apply = Some((t.kind, t.id.clone()));
                }
            }
            if let Some((k, id)) = apply {
                self.state.apply_tip(k, &id);
            }
        } else if matches!(o.verdict, Verdict::Short | Verdict::Unbreakable) {
            let more = if o.per_laser.len() < 3 {
                "Bring more lasers (MOLE / a second ship) or a stronger head."
            } else {
                "Try a stronger head or the pooled rule if your crew has seen this crack before."
            };
            note(
                ui,
                format!(
                    "No single gadget or unfired consumable gets this under {} %. {more}",
                    100 - margin
                ),
            );
        }
    }
}

impl Screen for MiningScreen {
    fn id(&self) -> &str {
        "mining"
    }
    fn title(&self) -> &str {
        "Mining"
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let r = reference();
        if !self.loaded {
            self.loaded = true;
            if let Some(s) = cx
                .prefs
                .get(PREFS_KEY)
                .and_then(|v| serde_json::from_value::<MiningState>(v.clone()).ok())
                .filter(|s| !s.mounts.is_empty())
            {
                self.state = s;
            }
            self.state.normalize(r);
        }
        let before = self.state.clone();
        heading(
            ui,
            "Mining calculator",
            &format!(
                "\u{2014} will this rock crack? \u{b7} SC {}",
                r.game_version.split("-LIVE").next().unwrap_or("")
            ),
        );
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("mining")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if ui.available_width() >= TWO_COLUMNS_MIN_W {
                    ui.columns(2, |cols| {
                        self.rock_panel(&mut cols[0]);
                        cols[0].add_space(8.0);
                        self.result_panel(&mut cols[0]);
                        self.loadout_panel(&mut cols[1]);
                    });
                } else {
                    // Narrow window: one column, rock and result first.
                    self.rock_panel(ui);
                    ui.add_space(8.0);
                    self.result_panel(ui);
                    ui.add_space(8.0);
                    self.loadout_panel(ui);
                }
                ui.add_space(10.0);
                note(
                    ui,
                    format!(
                        "Community break model (P need = 0.2 \u{d7} mass \u{f7} (1 \u{2212} effective resistance)), not \
                         published by CIG. Multi-laser stacking is the one point community tools disagree on; \
                         \"per-head\" is the conservative default. Instability is shown for awareness only. {} \
                         Snapshot {}.",
                        r.attribution,
                        r.generated_at.get(0..10).unwrap_or("")
                    ),
                );
            });
        if self.state != before {
            if let Ok(v) = serde_json::to_value(&self.state) {
                cx.prefs.set(PREFS_KEY, v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ship_change_keeps_fitting_heads_and_fills_with_the_strongest() {
        let r = reference();
        let mut s = MiningState::default();
        s.normalize(r);
        assert_eq!(s.mounts[0].modules.len(), 2, "Helix I has two slots");
        s.set_ship("mole", r);
        assert_eq!(s.mounts.len(), 3);
        // Helix I is size 1, so every MOLE mount gets the strongest S2 head.
        assert!(s.mounts.iter().all(|m| m.head == "helix-ii-mining-laser"));
        s.set_ship("prospector", r);
        assert_eq!(s.mounts.len(), 1);
        assert_eq!(s.mounts[0].head, "helix-i-mining-laser");
    }

    #[test]
    fn input_drops_empty_slots_and_tips_apply() {
        let r = reference();
        let mut s = MiningState::default();
        s.normalize(r);
        s.mounts[0].modules[1] = Some(ModuleSlot {
            id: "surge-module".into(),
            active: false,
        });
        s.rock.mass = "13000".into();
        s.rock.resistance = "55".into();
        let inp = s.input();
        assert_eq!(inp.lasers[0].modules.len(), 1);
        assert_eq!(inp.options.margin, Some(0.15));
        s.apply_tip(TipKind::Module, "surge-module");
        assert!(s.mounts[0].modules[1].as_ref().unwrap().active);
        s.apply_tip(TipKind::Gadget, "sabir");
        assert_eq!(s.gadget.as_deref(), Some("sabir"));
        assert_eq!(short("Helix I Mining Laser"), "Helix I");
        assert_eq!(short("Surge Module"), "Surge");
    }
}
