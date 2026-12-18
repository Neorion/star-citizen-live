//! The "Load plan" view: the route strip, the 3D hold with the suggested
//! placement, whether it fits, and a key of contracts with where each one's
//! cargo sits. The plan is kept on this PC (`cargo/loadplan.json`), so boxes
//! stay put between runs and a delivery clears only its own boxes.

use super::hold3d::{self, BoxDrag, Cam, Drawn};
use super::{sub, CargoScreen};
use crate::layouts::{Layout, LayoutFrom};
use crate::loadplan::{self, Item, Kind, Plan, Saved};
use egui::{Color32, RichText, Ui};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, secondary_button};
use std::collections::{HashMap, HashSet};

/// The load plan and its view.
#[derive(Default)]
pub(super) struct LoadState {
    pub(super) saved: Saved,
    loaded: bool,
    pub(super) plan: Plan,
    pub(super) items: Vec<Item>,
    /// Contracts left out because an amount is not known.
    pub(super) unknown: Vec<String>,
    pub(super) layout: Option<(Layout, LayoutFrom)>,
    /// Contract letters, by mission id.
    pub(super) letters: HashMap<String, char>,
    pub(super) dirty: bool,
    pub(super) cam: Cam,
    drag: Option<BoxDrag>,
    pub(super) note: Option<String>,
    picked: Option<String>,
    /// Where each contract's cargo sits, by mission id, for the Plan cards.
    pub(super) sits: HashMap<String, String>,
}

/// The view's height in points.
const VIEW_H: f32 = 420.0;

impl CargoScreen {
    fn plan_file(&self) -> Option<std::path::PathBuf> {
        self.h.data_dir().map(|d| d.join(loadplan::FILE_NAME))
    }

    fn save_plan(&mut self) {
        if let Some(f) = self.plan_file() {
            if let Err(e) = crate::save(&f, &self.load.saved) {
                self.load.note = Some(format!("Could not save the load plan ({e})."));
            }
        }
    }

    /// Plans again when the board, the order, the ship or a choice changed.
    pub(super) fn load_refresh(&mut self) {
        if !self.load.loaded {
            self.load.loaded = true;
            if let Some(f) = self.plan_file() {
                self.load.saved = crate::read_json(&f);
            }
            self.load.dirty = true;
        }
        if !self.load.dirty {
            return;
        }
        self.load.dirty = false;
        let model = self
            .ship
            .as_ref()
            .map(|s| s.model.clone())
            .unwrap_or_default();
        self.load.layout = self.ship.as_ref().and_then(|s| s.layout.clone());
        let mut items = Vec::new();
        let mut unknown = Vec::new();
        for (rank, stop) in self.strip.stops.iter().enumerate() {
            for d in &stop.drops {
                match d.scu {
                    Some(scu) if scu > 0 => items.push(Item {
                        mission_id: d.mission_id.clone(),
                        drop_key: d.drop_key.clone(),
                        contract: d.contract.clone(),
                        commodity: d.commodity.clone(),
                        scu,
                        rank,
                        stop: stop.label.clone(),
                    }),
                    Some(_) => {}
                    None => {
                        if !unknown.contains(&d.contract) {
                            unknown.push(d.contract.clone());
                        }
                    }
                }
            }
        }
        let mut letters = HashMap::new();
        for it in &items {
            let n = letters.len();
            letters
                .entry(it.mission_id.clone())
                .or_insert_with(|| letter(n));
        }
        let keep = if self.load.saved.model == model {
            self.load.saved.boxes.clone()
        } else {
            Vec::new()
        };
        let tight: HashSet<String> = self.load.saved.tight.iter().cloned().collect();
        let plan = match &self.load.layout {
            Some((l, _)) => loadplan::plan(l, &items, &keep, &tight, self.load.saved.all_tight),
            None => Plan::default(),
        };
        let changed = plan.boxes != self.load.saved.boxes || self.load.saved.model != model;
        self.load.saved.model = model;
        self.load.saved.boxes = plan.boxes.clone();
        self.load.plan = plan;
        self.load.items = items;
        self.load.unknown = unknown;
        self.load.letters = letters;
        let mut sits = HashMap::new();
        for it in &self.load.items {
            if sits.contains_key(&it.mission_id) {
                continue;
            }
            if let (Some(b), Some(at)) = (
                self.block_words(&it.mission_id, it.commodity.as_deref()),
                self.cargo_where(&it.mission_id, None),
            ) {
                sits.insert(it.mission_id.clone(), format!("{b}, {at}"));
            }
        }
        self.load.sits = sits;
        if changed && self.load.layout.is_some() {
            self.save_plan();
        }
    }

    /// Where a contract's cargo sits, in words (none when not planned).
    pub(super) fn cargo_where(&self, mission_id: &str, drop_key: Option<&str>) -> Option<String> {
        let (l, _) = self.load.layout.as_ref()?;
        let boxes: Vec<&loadplan::Placed> = self
            .load
            .plan
            .boxes
            .iter()
            .filter(|b| b.mission_id == mission_id && drop_key.is_none_or(|k| b.drop_key == k))
            .collect();
        loadplan::where_words(l, &boxes)
    }

    /// "block B (metals, blue)": a contract's letter and colour in words.
    pub(super) fn block_words(&self, mission_id: &str, commodity: Option<&str>) -> Option<String> {
        let l = self.load.letters.get(mission_id)?;
        let k = loadplan::kind(commodity);
        Some(format!("block {l} ({}, {})", k.label(), color_name(k)))
    }

    /// For the next stop: what to unload and where it sits, one line per
    /// parcel the load plan placed ("Unload block A (gases, cyan): Grid 1,
    /// by the ramp (rear), centre").
    pub(super) fn unload_lines(&self, parcels: &[(String, String)]) -> Vec<String> {
        parcels
            .iter()
            .filter_map(|(m, k)| {
                let it = self
                    .load
                    .items
                    .iter()
                    .find(|i| &i.mission_id == m && &i.drop_key == k)?;
                let b = self.block_words(m, it.commodity.as_deref())?;
                let at = self.cargo_where(m, Some(k))?;
                Some(format!("Unload {b}: {at}"))
            })
            .collect()
    }

    pub(super) fn load_view(&mut self, ui: &mut Ui) {
        let Some(ship) = self.ship.clone() else {
            empty(
                ui,
                "Pick your ship first: fly it (the log names it) or choose it in \"I'm crewing a\".",
            );
            return;
        };
        let Some((layout, from)) = self.load.layout.clone() else {
            empty(
                ui,
                &format!(
                    "No grids for the {} yet. They come from star-citizen.wiki when the app is \
                     online, or correct the layout to add them.",
                    ship.name
                ),
            );
            return;
        };
        let mut replan = false;
        panel(ui, "Load plan", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&ship.name).strong());
                ui.label(RichText::new(from.label()).size(12.0).color(
                    if from == LayoutFrom::You {
                        theme::MUTED
                    } else {
                        theme::WARNING
                    },
                ))
                .on_hover_text(&layout.note);
                ui.add_space(12.0);
                let mut all = self.load.saved.all_tight;
                if ui
                    .checkbox(&mut all, "Tight load (whole ship)")
                    .on_hover_text(
                        "Pack every contract with no gap. Off: a one-box gap around each \
                         contract's load so you can tell them apart.",
                    )
                    .changed()
                {
                    self.load.saved.all_tight = all;
                    replan = true;
                }
                if secondary_button(ui, "Plan again").clicked() {
                    self.load.saved.boxes.clear();
                    replan = true;
                    self.load.note = Some("Planned again from scratch.".into());
                }
                if ghost_button(ui, "Reset view").clicked() {
                    self.load.cam = Cam::default();
                }
            });
            self.fit_line(ui);
            sub(
                ui,
                "Suggested: the last drop-off deepest, the first by the ramp; boxes stack only on \
                 a full box below. Drag empty space to turn the view, the wheel to zoom, a box \
                 to move it. Planned as if all open cargo were aboard at once.",
            );
            if let Some(n) = &self.load.note {
                sub(ui, n.clone());
            }
            let drawn: Vec<Drawn<'_>> = self
                .load
                .plan
                .boxes
                .iter()
                .map(|b| {
                    let it = self
                        .load
                        .items
                        .iter()
                        .find(|i| i.mission_id == b.mission_id && i.drop_key == b.drop_key);
                    Drawn {
                        placed: b,
                        fill: hold3d::kind_color(it.and_then(|i| i.commodity.as_deref())),
                        letter: *self.load.letters.get(&b.mission_id).unwrap_or(&'?'),
                        picked: self.load.picked.as_deref() == Some(b.mission_id.as_str()),
                    }
                })
                .collect();
            let mut cam = self.load.cam;
            let mut drag = self.load.drag;
            let out = hold3d::show(ui, &layout, &drawn, &mut cam, &mut drag, VIEW_H);
            self.load.cam = cam;
            self.load.drag = drag;
            if let Some(i) = out.clicked {
                let m = self.load.plan.boxes[i].mission_id.clone();
                self.load.picked = if self.load.picked.as_ref() == Some(&m) {
                    None
                } else {
                    Some(m)
                };
            }
            if let Some((i, x, z)) = out.moved {
                let b = &self.load.plan.boxes[i];
                let key = (b.mission_id.as_str(), b.drop_key.as_str(), b.n);
                let grid = b.grid;
                match loadplan::move_box(&layout, &self.load.plan.boxes, key, (grid, x, z), false) {
                    Ok(boxes) => {
                        self.load.saved.boxes = boxes;
                        self.load.note = Some("Box moved; it stays there.".into());
                        replan = true;
                    }
                    Err(e) => self.load.note = Some(format!("Could not move it: {e}.")),
                }
            }
            ui.add_space(6.0);
            if self.contract_key(ui) {
                replan = true;
            }
            kind_key(ui, &self.load.items);
        });
        if replan {
            self.load.dirty = true;
            self.load_refresh();
            self.save_plan();
        }
    }

    fn fit_line(&self, ui: &mut Ui) {
        let p = &self.load.plan;
        let placed: u32 = p.boxes.iter().map(|b| b.scu).sum();
        if self.load.items.is_empty() {
            sub(ui, "Nothing to load: no open drop-off with a known amount.");
        } else if p.fits() {
            ui.label(
                RichText::new(format!(
                    "Everything fits: {placed} SCU in {} boxes.",
                    p.boxes.len()
                ))
                .color(theme::SUCCESS),
            );
        } else {
            let short: u32 = p.short.iter().map(|s| s.1).sum();
            let leave: Vec<String> = p
                .leave
                .iter()
                .map(|c| {
                    let scu: u32 = self
                        .load
                        .items
                        .iter()
                        .filter(|i| &i.contract == c)
                        .map(|i| i.scu)
                        .sum();
                    format!("{c} ({scu} SCU)")
                })
                .collect();
            ui.label(
                RichText::new(format!(
                    "! Does not fit: {short} SCU has no room. Leave {} for a second trip.",
                    leave.join(" and ")
                ))
                .color(theme::WARNING),
            );
        }
        if !self.load.unknown.is_empty() {
            sub(
                ui,
                format!(
                    "Not planned, amount not known: {}. Type in the SCU to plan it.",
                    self.load.unknown.join(", ")
                ),
            );
        }
    }

    /// One row per contract: letter, colour, what, where it goes, where it
    /// sits, and its tight-load switch. True when a switch changed.
    fn contract_key(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        let mut rows: Vec<(char, Item, u32)> = Vec::new();
        for it in &self.load.items {
            let l = *self.load.letters.get(&it.mission_id).unwrap_or(&'?');
            match rows
                .iter_mut()
                .find(|r| r.1.mission_id == it.mission_id && r.1.drop_key == it.drop_key)
            {
                Some(r) => r.2 += it.scu,
                None => rows.push((l, it.clone(), it.scu)),
            }
        }
        let tight_all = self.load.saved.all_tight;
        let mut flips = Vec::new();
        egui::Grid::new("cargo-load-key")
            .striped(true)
            .show(ui, |ui| {
                for (l, it, scu) in &rows {
                    let c = hold3d::kind_color(it.commodity.as_deref());
                    ui.label(RichText::new(format!(" {l} ")).strong().background_color(c));
                    ui.label(format!(
                        "{scu} SCU {} ({})",
                        it.commodity.as_deref().unwrap_or("cargo"),
                        it.contract
                    ));
                    ui.label(format!("drop at stop {}: {}", it.rank + 1, it.stop));
                    let at = self
                        .cargo_where(&it.mission_id, Some(&it.drop_key))
                        .unwrap_or_else(|| "no room".into());
                    ui.label(RichText::new(at).color(theme::MUTED));
                    let mut t = tight_all || self.load.saved.tight.contains(&it.mission_id);
                    let r = ui.add_enabled(
                        !tight_all,
                        egui::Checkbox::new(&mut t, format!("Tight load {l}")),
                    );
                    if r.changed() {
                        flips.push((it.mission_id.clone(), t));
                    }
                    ui.end_row();
                }
            });
        for (m, t) in flips {
            self.load.saved.tight.retain(|x| *x != m);
            if t {
                self.load.saved.tight.push(m);
            }
            changed = true;
        }
        changed
    }
}

fn empty(ui: &mut Ui, text: &str) {
    panel(ui, "Load plan", |ui| sub(ui, text.to_string()));
}

/// Contract letters: A to Z, then a to z.
fn letter(n: usize) -> char {
    let n = n % 52;
    if n < 26 {
        (b'A' + n as u8) as char
    } else {
        (b'a' + (n - 26) as u8) as char
    }
}

/// A plain colour word for a commodity group, for "the blue block".
pub(super) fn color_name(k: Kind) -> &'static str {
    match k {
        Kind::Waste => "brown",
        Kind::Metals => "blue",
        Kind::Gases => "cyan",
        Kind::Food => "green",
        Kind::Medical => "red",
        Kind::Minerals => "grey-green",
        Kind::Chemicals => "olive",
        Kind::Other => "grey",
    }
}

/// The colour key for the commodity groups on the board.
fn kind_key(ui: &mut Ui, items: &[Item]) {
    let mut kinds: Vec<Kind> = Vec::new();
    for it in items {
        let k = loadplan::kind(it.commodity.as_deref());
        if !kinds.contains(&k) {
            kinds.push(k);
        }
    }
    if kinds.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        sub(ui, "Colours by cargo type:");
        for k in kinds {
            let [r, g, b] = k.rgb();
            ui.label(
                RichText::new(format!(" {} ({}) ", k.label(), color_name(k)))
                    .size(12.0)
                    .color(Color32::BLACK)
                    .background_color(Color32::from_rgb(r, g, b)),
            );
        }
        sub(
            ui,
            "Letters mark contracts; a white outline marks the one you clicked.",
        );
    });
}
