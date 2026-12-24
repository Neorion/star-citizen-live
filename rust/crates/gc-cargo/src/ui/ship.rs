//! The ship line of the Cargo tab: which ship (from the log, or "I'm crewing
//! a"), its hold and where that came from, its grids and layout, and the
//! layout correction panel. Also fetches ship data online on a helper
//! thread.

use super::{sub, CargoScreen};
use crate::layouts::{Layout, LayoutFrom, Place, Ramp, Side};
use crate::ships::{self, DataFrom, Spec};
use crate::ShipNow;
use egui::{RichText, Ui};
use gc_screen::Cx;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, primary_button, secondary_button};
use serde_json::json;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A failed fetch is not tried again for this long.
pub(super) const FETCH_RETRY: Duration = Duration::from_secs(10 * 60);

/// Ship data being fetched, and what came of earlier tries.
#[derive(Default)]
pub(super) struct Fetch {
    pub(super) fetcher: Option<ships::Fetcher>,
    pub(super) rx: Option<mpsc::Receiver<(String, Result<String, String>)>>,
    pub(super) tried: Vec<(String, Instant)>,
    pub(super) note: Option<String>,
}

/// A layout being corrected.
pub(super) struct LayoutEdit {
    pub(super) model: String,
    pub(super) layout: Layout,
    /// The side each grid loads from (`None`: the ship's ramp), the same
    /// choice as "Grid N loads from" in the Load plan view.
    pub(super) sides: Vec<Option<Side>>,
    /// The reset button's words: what the layout goes back to.
    pub(super) reset_to: &'static str,
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// "2026-12-18" for a saved fetch time.
fn day(ms: f64) -> String {
    let days = (ms / 86_400_000.0).floor() as i64;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Where the hold size came from, in words.
pub(super) fn data_words(spec: &Spec, from: DataFrom) -> String {
    match (from, spec.fetched_ms) {
        (DataFrom::Saved, Some(t)) => format!("{}, fetched {}", from.label(), day(t)),
        _ => from.label().to_string(),
    }
}

/// The time part of a log time ("12:11").
fn clock(at: &str) -> String {
    at.split('T')
        .nth(1)
        .map(|t| t.chars().take(5).collect())
        .unwrap_or_default()
}

impl CargoScreen {
    /// Sets the ship data fetcher (the app uses [`ships::wiki_fetcher`]; none
    /// in tests unless they give one).
    pub fn with_ship_fetcher(mut self, f: Option<ships::Fetcher>) -> Self {
        self.fetch.fetcher = f;
        self
    }

    /// Travel times for the route strip (none: the strip says so).
    pub fn with_travel(mut self, t: Option<Arc<dyn crate::legs::Times>>) -> Self {
        self.travel = t;
        self
    }

    /// The hold size in use: the one set for this ship, else the one typed
    /// in with no ship known, else the ship's.
    pub(super) fn hold(&self) -> u32 {
        if let Some(h) = self.ship.as_ref().and_then(|s| s.my_hold) {
            return h;
        }
        if self.ship_scu > 0 {
            return self.ship_scu;
        }
        self.ship_hold().unwrap_or(0)
    }

    /// The current ship's hold size, if known.
    pub(super) fn ship_hold(&self) -> Option<u32> {
        self.ship
            .as_ref()
            .and_then(|s| s.spec.as_ref())
            .map(|(s, _)| s.scu)
            .filter(|s| *s > 0)
    }

    /// Starts a fetch for the current ship when its data is missing or old,
    /// and takes a finished one.
    pub(super) fn fetch_tick(&mut self, ui: &Ui, cx: &Cx<'_>) {
        if let Some(rx) = &self.fetch.rx {
            match rx.try_recv() {
                Ok((model, Ok(body))) => {
                    self.fetch.rx = None;
                    match ships::parse_wiki(&body, &model, now_ms()) {
                        Ok(spec) => {
                            self.fetch.note = None;
                            self.h.save_spec(spec);
                        }
                        Err(e) => {
                            self.fetch.note = Some(format!(
                                "Ship data for {}: {e}.",
                                ships::display_name(&model, None)
                            ))
                        }
                    }
                }
                Ok((model, Err(e))) => {
                    self.fetch.rx = None;
                    self.fetch.note = Some(format!(
                        "Could not fetch ship data for {}: {e}. Using what is on this PC.",
                        ships::display_name(&model, None)
                    ));
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.fetch.rx = None,
            }
        }
        let Some(f) = self.fetch.fetcher.clone() else {
            return;
        };
        let Some(model) = self.ship.as_ref().map(|s| s.model.clone()) else {
            return;
        };
        if self.fetch.rx.is_some() || cx.gates.offline || !ships::safe_model(&model) {
            return;
        }
        let recent = self
            .fetch
            .tried
            .iter()
            .any(|(m, t)| *m == model && cx.now.duration_since(*t) < FETCH_RETRY);
        if recent || !self.h.ships().wants_fetch(&model, now_ms()) {
            return;
        }
        self.fetch.tried.retain(|(m, _)| *m != model);
        self.fetch.tried.push((model.clone(), cx.now));
        let (tx, rx) = mpsc::channel();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let r = f(&model);
            let _ = tx.send((model, r));
            ctx.request_repaint();
        });
        self.fetch.rx = Some(rx);
    }

    /// The words after the hold field: whose hold size is in use.
    pub(super) fn hold_note(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let ship = self.ship.clone();
        let spec = ship.as_ref().and_then(|s| s.spec.clone());
        if let Some((s, mine)) = ship.as_ref().and_then(|s| s.my_hold.map(|h| (s, h))) {
            let theirs = spec
                .as_ref()
                .filter(|(sp, _)| sp.scu > 0 && sp.scu != mine)
                .map(|(sp, from)| {
                    format!("; the ship's is {} SCU, {}", sp.scu, data_words(sp, *from))
                })
                .unwrap_or_default();
            sub(ui, format!("{}'s hold, changed by you{theirs}", s.name));
            if ghost_button(ui, "Use ship's hold").clicked() {
                self.h.set_hold(&s.model, None);
            }
            return;
        }
        match (self.ship_scu, spec) {
            (0, Some((s, from))) if s.scu > 0 => {
                sub(ui, format!("{}'s hold, {}", s.name, data_words(&s, from)));
            }
            (0, _) => sub(ui, "0 = not set"),
            (typed, Some((s, _))) if s.scu > 0 && s.scu != typed => {
                sub(ui, format!("typed in; {} holds {} SCU", s.name, s.scu));
                if ghost_button(ui, "Use ship's hold").clicked() {
                    self.ship_scu = 0;
                    cx.prefs.set(super::PREF_SHIP_SCU, json!(0));
                }
            }
            _ => sub(ui, "typed in"),
        }
    }

    /// The ship line: ship, crew picker, grids and layout.
    /// The ship and the crew picker, inline (in the toolbar while no ship is
    /// known, so the tab keeps its height).
    pub(super) fn ship_inline(&mut self, ui: &mut Ui) {
        match self.ship.clone() {
            Some(s) => {
                ui.label(RichText::new(format!("Ship: {}", s.name)).strong());
                let when =
                    s.at.as_deref()
                        .map(|a| format!(" (log time {})", clock(a)))
                        .unwrap_or_default();
                sub(ui, format!("{}{when}", s.from.label()));
            }
            None => {
                ui.label(RichText::new("Ship: not known yet").strong())
                    .on_hover_text(
                        "The log names your ship when you leave the pilot seat or pick a \
                         quantum target.",
                    );
            }
        }
        ui.add_space(8.0);
        self.crew_picker(ui);
    }

    /// The ship line under the toolbar once a ship is known: ship, crew
    /// picker, grids and layout; then fetch notes and the layout panel.
    pub(super) fn ship_row(&mut self, ui: &mut Ui) {
        if let Some(s) = self.ship.clone() {
            ui.horizontal_wrapped(|ui| {
                self.ship_inline(ui);
                ui.add_space(12.0);
                self.grids_line(ui, &s);
            });
        }
        if let Some(n) = &self.fetch.note {
            ui.label(RichText::new(n).size(12.0).color(theme::warning()));
        }
        if self.fetch.rx.is_some() {
            sub(ui, "Fetching ship data from star-citizen.wiki\u{2026}");
        }
        self.layout_panel(ui);
    }

    fn crew_picker(&mut self, ui: &mut Ui) {
        let file = self.h.ships();
        let crewing = self
            .ship
            .as_ref()
            .filter(|s| s.from == ships::ShipFrom::Crew)
            .map(|s| s.model.clone());
        let label = ui.label("I'm crewing a:").id;
        let shown = match &crewing {
            Some(m) => ships::display_name(m, file.specs.get(m)),
            None => "No, my own ship".to_string(),
        };
        let mut pick: Option<Option<String>> = None;
        egui::ComboBox::from_id_salt("cargo-crew")
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(crewing.is_none(), "No, my own ship (from the log)")
                    .clicked()
                {
                    pick = Some(None);
                }
                for m in file.picker() {
                    let name = ships::display_name(&m, file.specs.get(&m));
                    if ui
                        .selectable_label(crewing.as_deref() == Some(m.as_str()), name)
                        .clicked()
                    {
                        pick = Some(Some(m));
                    }
                }
            })
            .response
            .labelled_by(label)
            .on_hover_text(
                "Riding on someone else's ship leaves no line in your log. Pick it here; it is \
                 kept until the game starts again.",
            );
        if let Some(p) = pick {
            self.h.set_crew(p.as_deref());
        }
    }

    fn grids_line(&mut self, ui: &mut Ui, s: &ShipNow) {
        match &s.layout {
            Some((l, from)) => {
                let n = l.grids.len();
                let scu: u32 = l.grids.iter().map(Place::scu).sum();
                ui.label(format!(
                    "{n} cargo grid{} ({scu} SCU), {}",
                    if n == 1 { "" } else { "s" },
                    l.ramp.label().to_lowercase()
                ));
                let color = match from {
                    LayoutFrom::You => theme::muted(),
                    _ => theme::warning(),
                };
                let words = match (from, &s.spec) {
                    (LayoutFrom::SideBySide, Some((sp, df))) => {
                        format!("{} ({})", from.label(), data_words(sp, *df))
                    }
                    _ => from.label().to_string(),
                };
                ui.label(RichText::new(words).size(12.0).color(color))
                    .on_hover_text(&l.note);
                if self.layout_edit.is_none()
                    && secondary_button(ui, "Correct the layout").clicked()
                {
                    let mut sides = self
                        .load
                        .saved
                        .sides
                        .get(&s.model)
                        .cloned()
                        .unwrap_or_default();
                    sides.resize(l.grids.len(), None);
                    self.layout_edit = Some(LayoutEdit {
                        model: s.model.clone(),
                        layout: l.clone(),
                        sides,
                        reset_to: crate::layouts::ours(&s.model)
                            .map(|_| "Back to our layout")
                            .unwrap_or("Back to online sizes"),
                    });
                }
            }
            None => {
                sub(
                    ui,
                    "No grid data for this ship yet: it comes from star-citizen.wiki when \
                         the app is online.",
                );
            }
        }
    }

    fn layout_panel(&mut self, ui: &mut Ui) {
        let Some(edit) = self.layout_edit.as_mut() else {
            return;
        };
        let mut done: Option<Option<Option<Layout>>> = None;
        let ramp_side = Side::from_ramp(edit.layout.ramp);
        let title = format!(
            "Correct the layout: {}",
            ships::display_name(&edit.model, None)
        );
        panel(ui, &title, |ui| {
            sub(
                ui,
                "Cells are SCU boxes (1.25 m). x is across from the port side, y up from the \
                 lowest deck, z along from the stern. Saved on this PC only.",
            );
            ui.horizontal(|ui| {
                let label = ui.label("Cargo goes in by:").id;
                egui::ComboBox::from_id_salt("cargo-ramp")
                    .selected_text(edit.layout.ramp.label())
                    .show_ui(ui, |ui| {
                        for r in Ramp::ALL {
                            ui.selectable_value(&mut edit.layout.ramp, r, r.label());
                        }
                    })
                    .response
                    .labelled_by(label);
            });
            let mut remove = None;
            egui::Grid::new("cargo-layout-grid")
                .striped(true)
                .show(ui, |ui| {
                    let heads: Vec<egui::Id> = [
                        "Grid",
                        "Across",
                        "Along",
                        "Up",
                        "x",
                        "y",
                        "z",
                        "Largest box",
                        "Loads from",
                        "Where",
                    ]
                    .iter()
                    .map(|h| {
                        ui.label(RichText::new(*h).size(12.0).color(theme::muted()))
                            .id
                    })
                    .collect();
                    ui.end_row();
                    for (i, g) in edit.layout.grids.iter_mut().enumerate() {
                        ui.label(format!("{}", i + 1));
                        for (k, v) in [&mut g.w, &mut g.l, &mut g.h].into_iter().enumerate() {
                            ui.add(egui::DragValue::new(v).range(1..=64))
                                .labelled_by(heads[1 + k]);
                        }
                        for (k, v) in [&mut g.x, &mut g.y, &mut g.z].into_iter().enumerate() {
                            ui.add(egui::DragValue::new(v).range(0..=200))
                                .labelled_by(heads[4 + k]);
                        }
                        ui.add(egui::DragValue::new(&mut g.max_box).range(1..=32))
                            .labelled_by(heads[7]);
                        let side = &mut edit.sides[i];
                        let shown = match side {
                            Some(s) => s.label().to_string(),
                            None => format!("{}, by the ramp", ramp_side.label()),
                        };
                        egui::ComboBox::from_id_salt(("cargo-layout-side", i))
                            .selected_text(shown)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(side, None, "The ship's ramp");
                                for s in Side::ALL {
                                    ui.selectable_value(side, Some(s), s.label());
                                }
                            })
                            .response
                            .labelled_by(heads[8]);
                        ui.add(egui::TextEdit::singleline(&mut g.note).desired_width(220.0))
                            .labelled_by(heads[9]);
                        if ghost_button(ui, "Remove").clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
            if let Some(i) = remove {
                edit.layout.grids.remove(i);
                edit.sides.remove(i);
            }
            ui.horizontal(|ui| {
                if secondary_button(ui, "Add a grid").clicked() {
                    edit.layout.grids.push(Place {
                        w: 2,
                        l: 2,
                        h: 2,
                        x: 0,
                        y: 0,
                        z: 0,
                        max_box: 8,
                        note: String::new(),
                        load_from: None,
                    });
                    edit.sides.push(None);
                }
                if primary_button(ui, "Save layout").clicked() {
                    done = Some(Some(Some(edit.layout.clone())));
                }
                if edit.layout.by_you && secondary_button(ui, edit.reset_to).clicked() {
                    done = Some(Some(None));
                }
                if ghost_button(ui, "Cancel").clicked() {
                    done = Some(None);
                }
            });
        });
        if let Some(d) = done {
            let model = edit.model.clone();
            let sides = std::mem::take(&mut edit.sides);
            self.layout_edit = None;
            if let Some(save) = d {
                if save.is_some() {
                    self.set_sides(&model, sides);
                }
                self.h.set_layout(&model, save);
                self.message = Some("Ship layout saved on this PC.".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_clock() {
        assert_eq!(day(0.0), "1970-01-01");
        assert_eq!(day(1_797_552_000_000.0), "2026-12-18");
        assert_eq!(clock("2026-12-18T12:11:54.854Z"), "12:11");
    }
}
