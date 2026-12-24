//! The Home tab (`renderHome`, Dashboard.js ~2985): Analyze filters, KPIs
//! and the views Missions, Quantum, Pilots, Deaths & kills and When you fly;
//! in Advanced mode also Activity Tree, Parser rules and Raw log (reparse,
//! log slice viewer, corpus sync).
//!
//! Every `LocalApi` call runs on a worker thread ([`Slot`]). Analytics is read
//! when the tab is first shown and again after `HistoryUpdated`, at most
//! every 2 s and only while the tab is on screen.

use crate::bg::{Refresh, Slot};
use crate::charts;
use crate::model::{self, active_filters, Dataset, FilterKey, Filters, Model, MONTHS, OUTCOMES};
use crate::rules::{self, Rule};
use crate::widgets::{chip, chip_row, fmt_bytes, short_date_time, short_time, sub};
use gc_model::{BusMessage, LocalApi};
use gc_screen::{Action, Cx, Pending, Screen, ScreenClass, P};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{
    empty_state, panel, secondary_button, stat_tile, tab_bar, Column, ColumnWidth, DataTable,
    LogLevel, LogView, LogViewState, TableState,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

pub const LOG_SCOPE_KEY: &str = "homeLogScope";
pub const ADVANCED_KEY: &str = "advancedMode";
/// One filter chip row: label, (value, text) options, filter key.
type ChipRow = (&'static str, Vec<(String, String)>, FilterKey);

/// Log slice page size (`bytes=65536`).
pub const SLICE_BYTES: u64 = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Missions,
    Quantum,
    Pilots,
    Deaths,
    Heat,
    Tree,
    Rules,
    RawLog,
}

impl View {
    fn advanced(self) -> bool {
        matches!(self, View::Tree | View::Rules | View::RawLog)
    }
}

/// True when Advanced mode is on (gate or Prefs `advancedMode`).
pub fn advanced(cx: &Cx<'_>) -> bool {
    cx.gates.advanced || cx.prefs.bool(ADVANCED_KEY)
}

#[derive(Debug, Clone, Default)]
pub struct Kill {
    pub ts: String,
    pub killer: String,
    pub victim: String,
    pub weapon: String,
    pub damage: String,
    pub involves: String,
}

#[derive(Debug, Clone, Default)]
pub struct Leaf {
    pub kind: String,
    pub id: String,
    pub player: String,
    pub ts: String,
    pub digest: String,
}

#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub leaf_count: u64,
    pub root: String,
    pub leaves: Vec<Leaf>,
}

#[derive(Debug, Clone, Default)]
pub struct Slice {
    pub start: u64,
    pub end: u64,
    pub size: u64,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct LogInfo {
    pub path: Option<String>,
    pub channel: Option<String>,
    pub exists: bool,
    pub size: u64,
    pub mtime: Option<String>,
}

fn err_text(e: &gc_model::ApiError) -> String {
    e.body["error"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", e.status))
}

fn short_hex(s: &str, n: usize) -> String {
    if s.is_empty() {
        "\u{2014}".into()
    } else if s.chars().count() > n {
        format!("{}\u{2026}", s.chars().take(n).collect::<String>())
    } else {
        s.to_string()
    }
}

/// Load the analytics payload and parse it (worker thread).
pub fn load_dataset(api: &dyn LocalApi) -> Result<Dataset, String> {
    let v = api.analytics().map_err(|e| err_text(&e))?;
    Dataset::parse(&v).ok_or_else(|| "analytics payload has no missions".to_string())
}

fn load_kills(api: &dyn LocalApi) -> Result<Vec<Kill>, String> {
    let v = api.monitor(Some(300)).map_err(|e| err_text(&e))?;
    let s = |k: &Value, f: &str| k[f].as_str().unwrap_or_default().to_string();
    Ok(v["kills"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|k| {
                    let npc = |name: String, flag: &str| {
                        if k[flag].as_bool() == Some(true) {
                            format!("{name} (NPC)")
                        } else {
                            name
                        }
                    };
                    Kill {
                        ts: s(k, "timestamp"),
                        killer: npc(s(k, "killer"), "killerNpc"),
                        victim: npc(s(k, "victim"), "victimNpc"),
                        weapon: s(k, "weapon"),
                        damage: s(k, "damageType"),
                        involves: s(k, "involves"),
                    }
                })
                .collect()
        })
        .unwrap_or_default())
}

fn load_tree(api: &dyn LocalApi) -> Result<Tree, String> {
    let v = api.activity_tree().map_err(|e| err_text(&e))?;
    let digests: Vec<String> = v["digests"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|d| d.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    let leaves = v["leaves"]
        .as_array()
        .map(|a| {
            a.iter()
                .enumerate()
                .map(|(i, l)| Leaf {
                    kind: l["kind"].as_str().unwrap_or("\u{2014}").to_string(),
                    id: l["id"].as_str().unwrap_or_default().to_string(),
                    player: l["player"].as_str().unwrap_or_default().to_string(),
                    ts: l["ts"].as_str().unwrap_or_default().to_string(),
                    digest: digests.get(i).cloned().unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Tree {
        leaf_count: v["leafCount"].as_u64().unwrap_or(0),
        root: v["root"].as_str().unwrap_or_default().to_string(),
        leaves,
    })
}

fn parse_log_info(v: &Value) -> LogInfo {
    let d = gc_screen::data(v);
    LogInfo {
        path: d["path"].as_str().map(str::to_string),
        channel: d["channel"].as_str().map(str::to_string),
        exists: d["exists"].as_bool().unwrap_or(false),
        size: d["size"].as_u64().unwrap_or(0),
        mtime: d["mtime"].as_str().map(str::to_string),
    }
}

fn load_slice(api: &dyn LocalApi, start: Option<u64>) -> Result<Slice, String> {
    let v = api
        .log_slice(start, Some(SLICE_BYTES))
        .map_err(|e| err_text(&e))?;
    let d = gc_screen::data(&v);
    let start = d["start"].as_u64().unwrap_or(0);
    let text = d["text"].as_str().unwrap_or_default();
    // Drop the partial first line mid-file.
    let lines = text
        .split('\n')
        .skip(usize::from(start > 0))
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    Ok(Slice {
        start,
        end: d["end"].as_u64().unwrap_or(0),
        size: d["size"].as_u64().unwrap_or(0),
        lines,
    })
}

/// The Home tab.
pub struct HomeScreen {
    data_job: Slot<Result<Dataset, String>>,
    data: Option<Arc<Dataset>>,
    error: Option<String>,
    refresh: Refresh,
    filters: Filters,
    filters_open: bool,
    model: Option<Model>,
    model_dirty: bool,
    view: View,
    progress: Option<(u32, u32)>,

    kills_job: Slot<Result<Vec<Kill>, String>>,
    kills: Option<Result<Vec<Kill>, String>>,
    kills_stale: bool,

    tree_job: Slot<Result<Tree, String>>,
    tree: Option<Result<Tree, String>>,
    show_leaves: bool,
    groups: Option<Pending>,
    group_list: Vec<(String, String)>,
    publish_group: String,
    publish: Option<Pending>,
    publish_status: Option<String>,

    rules_job: Slot<Vec<Rule>>,
    rules: Option<Vec<Rule>>,

    info_job: Slot<Result<LogInfo, String>>,
    info: Option<Result<LogInfo, String>>,
    slice_job: Slot<Result<Slice, String>>,
    slice: Option<Result<Slice, String>>,
    slice_view: LogViewState,
    reparse_job: Slot<Result<Value, String>>,
    reparse: Option<Value>,
    reparse_poll: Refresh,
    sync_job: Slot<Result<Value, String>>,
    sync_status: Option<String>,

    t_deaths: TableState,
    t_kills: TableState,
    t_pilots: TableState,
    t_dest: TableState,
    t_leaves: TableState,
    t_rules: TableState,

    /// "Where you are" from the live log, when the app gives one.
    here: Option<gc_travel::here::HereHandle>,
}

impl Default for HomeScreen {
    fn default() -> Self {
        HomeScreen {
            data_job: Slot::default(),
            data: None,
            error: None,
            refresh: Refresh::new(Duration::from_secs(2)),
            filters: Filters::default(),
            filters_open: false,
            model: None,
            model_dirty: true,
            view: View::Missions,
            progress: None,
            kills_job: Slot::default(),
            kills: None,
            kills_stale: true,
            tree_job: Slot::default(),
            tree: None,
            show_leaves: false,
            groups: None,
            group_list: Vec::new(),
            publish_group: String::new(),
            publish: None,
            publish_status: None,
            rules_job: Slot::default(),
            rules: None,
            info_job: Slot::default(),
            info: None,
            slice_job: Slot::default(),
            slice: None,
            slice_view: LogViewState::default(),
            reparse_job: Slot::default(),
            reparse: None,
            reparse_poll: Refresh::new(Duration::from_secs(1)),
            sync_job: Slot::default(),
            sync_status: None,
            t_deaths: TableState::default(),
            t_kills: TableState::default(),
            t_pilots: TableState::default(),
            t_dest: TableState::default(),
            t_leaves: TableState::default(),
            t_rules: TableState::default(),
            here: None,
        }
    }
}

impl HomeScreen {
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows "where you are" from this handle, the one the Map tab reads.
    /// Game-log only, so it shows with no sidecar and in Offline Mode.
    pub fn with_here(mut self, here: gc_travel::here::HereHandle) -> Self {
        self.here = Some(here);
        self
    }

    /// The current view model (tests).
    pub fn model(&self) -> Option<&Model> {
        self.model.as_ref()
    }

    fn api(cx: &Cx<'_>) -> Arc<dyn LocalApi> {
        Arc::clone(cx.local)
    }

    fn collect(&mut self) {
        if let Some(r) = self.data_job.poll() {
            match r {
                Ok(d) => {
                    self.data = Some(Arc::new(d));
                    self.error = None;
                    self.model_dirty = true;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(r) = self.kills_job.poll() {
            self.kills = Some(r);
        }
        if let Some(r) = self.tree_job.poll() {
            self.tree = Some(r);
        }
        if let Some(r) = self.rules_job.poll() {
            self.rules = Some(r);
        }
        if let Some(r) = self.info_job.poll() {
            self.info = Some(r);
        }
        if let Some(r) = self.slice_job.poll() {
            self.slice = Some(r);
        }
        if let Some(r) = self.reparse_job.poll() {
            match r {
                Ok(v) => {
                    let running = v["status"] == "running";
                    self.reparse = Some(v);
                    if running {
                        self.reparse_poll.mark();
                    }
                }
                Err(e) => self.reparse = Some(json!({"status": "error", "error": e})),
            }
        }
        if let Some(r) = self.sync_job.poll() {
            self.sync_status = Some(match r {
                Ok(v) => {
                    let res = &v["result"];
                    format!(
                        "Re-scan done \u{b7} {} files \u{b7} {} new lines",
                        res["files"].as_u64().unwrap_or(0),
                        res["lines"].as_u64().unwrap_or(0)
                    )
                }
                Err(e) => format!("Re-scan failed: {e}"),
            });
            self.refresh.mark();
            self.kills_stale = true;
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("GoonCitizen");
            sub(ui, "cumulative history on this machine");
            let mine = self.filters.mine;
            if chip(ui, "All logs", !mine).clicked() {
                self.set_scope(cx, false);
            }
            if chip(ui, "My logs", mine).clicked() {
                self.set_scope(cx, true);
            }
            let n = self
                .data
                .as_ref()
                .map_or(0, |d| self.filters.active_count(d));
            let label = if n > 0 {
                format!("{n} filter{} active", if n == 1 { "" } else { "s" })
            } else {
                "Filters".into()
            };
            if chip(ui, &label, self.filters_open).clicked() {
                self.filters_open = !self.filters_open;
            }
            if let Some((done, total)) = self.progress.filter(|(d, t)| d < t) {
                sub(ui, format!("Indexing {done}/{total} logs\u{2026}"));
            }
            if secondary_button(ui, "My logs\u{2026}").clicked() {
                cx.actions.push(Action::Navigate("/logs".into()));
            }
        });
    }

    fn set_scope(&mut self, cx: &mut Cx<'_>, mine: bool) {
        self.filters.mine = mine;
        cx.prefs.set(
            LOG_SCOPE_KEY,
            Value::from(if mine { "mine" } else { "all" }),
        );
        self.model_dirty = true;
    }

    fn filters_panel(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>, d: &Dataset) {
        let mut changed = false;
        panel(ui, "Filters", |ui| {
            sub(
                ui,
                format!(
                    "Filters cross-cut KPIs and the selected view \u{b7} {} log files{}{}",
                    d.file_count,
                    if d.imported_dirs + d.imported_files > 0 {
                        format!(
                            " \u{b7} {} folders \u{b7} {} files imported",
                            d.imported_dirs, d.imported_files
                        )
                    } else {
                        String::new()
                    },
                    if d.pending_files > 0 {
                        format!(" \u{b7} {} pending", d.pending_files)
                    } else {
                        String::new()
                    }
                ),
            );
            // Period.
            let asc = d.months_asc();
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    [64.0, 20.0],
                    egui::Label::new(
                        egui::RichText::new("period")
                            .size(11.0)
                            .color(theme::faint()),
                    ),
                );
                if chip(ui, "All", self.filters.months.is_none()).clicked() {
                    self.filters.months = None;
                    changed = true;
                }
                if chip(
                    ui,
                    "None",
                    self.filters.months.as_ref().is_some_and(|m| m.is_empty()),
                )
                .clicked()
                {
                    self.filters.months = Some(BTreeSet::new());
                    changed = true;
                }
                if !asc.is_empty() {
                    let sel: Vec<String> = match &self.filters.months {
                        Some(s) => s.iter().cloned().collect(),
                        None => asc.clone(),
                    };
                    let mut lo = sel.first().cloned().unwrap_or_else(|| asc[0].clone());
                    let mut hi = sel
                        .last()
                        .cloned()
                        .unwrap_or_else(|| asc[asc.len() - 1].clone());
                    let (lo0, hi0) = (lo.clone(), hi.clone());
                    sub(ui, "range");
                    egui::ComboBox::from_id_salt("home-month-from")
                        .selected_text(&lo)
                        .show_ui(ui, |ui| {
                            for m in &asc {
                                ui.selectable_value(&mut lo, m.clone(), m);
                            }
                        });
                    sub(ui, "to");
                    egui::ComboBox::from_id_salt("home-month-to")
                        .selected_text(&hi)
                        .show_ui(ui, |ui| {
                            for m in &asc {
                                ui.selectable_value(&mut hi, m.clone(), m);
                            }
                        });
                    if lo != lo0 || hi != hi0 {
                        if lo > hi {
                            std::mem::swap(&mut lo, &mut hi);
                        }
                        self.filters.months = Some(
                            asc.iter()
                                .filter(|m| **m >= lo && **m <= hi)
                                .cloned()
                                .collect(),
                        );
                        changed = true;
                    }
                }
            });
            let mut years: Vec<&str> = Vec::new();
            for m in &d.months {
                let y = m.get(0..4).unwrap_or("");
                if !years.contains(&y) {
                    years.push(y);
                }
            }
            for y in years {
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [64.0, 20.0],
                        egui::Label::new(egui::RichText::new(y).size(11.0).color(theme::faint())),
                    );
                    for m in d.months.iter().filter(|m| m.starts_with(y)) {
                        let mi: usize = m.get(5..7).and_then(|s| s.parse().ok()).unwrap_or(1);
                        let name = MONTHS.get(mi.saturating_sub(1)).copied().unwrap_or("?");
                        let on = self.filters.month_selected(m);
                        if chip(ui, name, on).clicked() {
                            let mut next: BTreeSet<String> = match &self.filters.months {
                                Some(s) => s.clone(),
                                None => d.months.iter().cloned().collect(),
                            };
                            if !next.remove(m) {
                                next.insert(m.clone());
                            }
                            self.filters.months = Some(next);
                            changed = true;
                        }
                    }
                });
            }
            let opts = |v: Vec<String>| -> Vec<(String, String)> {
                v.into_iter().map(|x| (x.clone(), x)).collect()
            };
            let rows: [ChipRow; 4] = [
                ("pilot", opts(d.players.clone()), FilterKey::Players),
                ("mission", opts(d.types()), FilterKey::Types),
                ("faction", opts(d.factions()), FilterKey::Factions),
                (
                    "outcome",
                    OUTCOMES
                        .iter()
                        .map(|o| (o.to_string(), model::outcome_label(o).to_string()))
                        .collect(),
                    FilterKey::Outcomes,
                ),
            ];
            for (label, options, key) in rows {
                let set = match key {
                    FilterKey::Players => &mut self.filters.players,
                    FilterKey::Types => &mut self.filters.types,
                    FilterKey::Factions => &mut self.filters.factions,
                    _ => &mut self.filters.outcomes,
                };
                if let Some(v) = chip_row(ui, label, &options, set) {
                    if v.is_empty() {
                        *set = None;
                    } else {
                        model::toggle(set, &v);
                    }
                    changed = true;
                }
            }
            let af = active_filters(&self.filters, d);
            if !af.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (key, text) in &af {
                        if chip(ui, &format!("{text} \u{d7}"), true).clicked() {
                            match key {
                                FilterKey::Scope => self.set_scope(cx, false),
                                FilterKey::Players => self.filters.players = None,
                                FilterKey::Types => self.filters.types = None,
                                FilterKey::Factions => self.filters.factions = None,
                                FilterKey::Outcomes => self.filters.outcomes = None,
                                FilterKey::Months => self.filters.months = None,
                            }
                            changed = true;
                        }
                    }
                    if chip(ui, "\u{21ba} reset", false).clicked() {
                        self.set_scope(cx, false);
                        self.filters = Filters::default();
                        changed = true;
                    }
                });
            }
        });
        if changed {
            self.model_dirty = true;
        }
    }

    fn kpis(ui: &mut egui::Ui, m: &Model) {
        ui.horizontal_wrapped(|ui| {
            for k in &m.kpis {
                ui.vertical(|ui| {
                    stat_tile(ui, &k.value, k.label, None);
                    if let Some(d) = &k.delta {
                        ui.label(egui::RichText::new(d).size(11.0).color(theme::faint()));
                    }
                });
            }
        });
    }

    fn view_missions(&mut self, ui: &mut egui::Ui, m: &Model) {
        let mut toggled: Option<(FilterKey, String)> = None;
        panel(
            ui,
            "Mission outcomes \u{2014} click a slice to filter",
            |ui| {
                if let Some(o) = charts::outcomes_donut(ui, &m.ms_main, &self.filters.outcomes) {
                    toggled = Some((FilterKey::Outcomes, o.to_string()));
                }
            },
        );
        ui.add_space(8.0);
        let f = self.filters.clone();
        panel(ui, "By mission type \u{2014} click a bar to focus", |ui| {
            if let Some(t) = charts::outcome_bars(
                ui,
                "type",
                &m.ms_bars,
                |x| x.kind.as_str(),
                |t| f.t_sel(t),
                |o| f.o_sel(Some(o)),
                false,
            ) {
                toggled = Some((FilterKey::Types, t));
            }
            let open = charts::open_count(&m.ms_bars);
            if open > 0 {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Bars count every mission started; {open} have no outcome yet \
                         (hollow tail). The donut above counts ended missions only."
                    ))
                    .size(11.0)
                    .color(theme::faint()),
                );
            }
        });
        ui.add_space(8.0);
        panel(ui, "By faction \u{2014} click a row to filter", |ui| {
            if let Some(t) = charts::outcome_bars(
                ui,
                "faction",
                &m.ms_fac,
                |x| x.faction.as_str(),
                |t| f.f_sel(t),
                |o| f.o_sel(Some(o)),
                true,
            ) {
                toggled = Some((FilterKey::Factions, t));
            }
        });
        if let Some((k, v)) = toggled {
            let set = match k {
                FilterKey::Outcomes => &mut self.filters.outcomes,
                FilterKey::Types => &mut self.filters.types,
                _ => &mut self.filters.factions,
            };
            model::toggle(set, &v);
            self.model_dirty = true;
        }
    }

    fn view_quantum(&mut self, ui: &mut egui::Ui, m: &Model) {
        ui.horizontal(|ui| {
            stat_tile(ui, &m.qt_select.to_string(), "QT selects", None);
            stat_tile(ui, &m.qt_arrive.to_string(), "Arrivals", None);
            stat_tile(ui, &m.destinations.len().to_string(), "Destinations", None);
        });
        ui.add_space(8.0);
        panel(
            ui,
            "Quantum destinations \u{2014} QT visit hotspots in the filtered period",
            |ui| {
                if m.destinations.is_empty() {
                    sub(ui, "no QT hops in the filtered period");
                    return;
                }
                let cols = [
                    Column::new(
                        "Destination",
                        ColumnWidth::Fill(1.0),
                        |r: &(String, u32)| r.0.clone(),
                    )
                    .sortable(|a, b| a.0.cmp(&b.0)),
                    Column::new("Hops", ColumnWidth::Fixed(80.0), |r: &(String, u32)| {
                        r.1.to_string()
                    })
                    .right()
                    .mono()
                    .sortable(|a, b| a.1.cmp(&b.1)),
                ];
                ui.allocate_ui(egui::vec2(ui.available_width(), 340.0), |ui| {
                    DataTable::new("home-dest", &cols, &m.destinations).show(ui, &mut self.t_dest);
                });
            },
        );
    }

    fn view_pilots(&mut self, ui: &mut egui::Ui, m: &Model) {
        let mut clicked: Option<String> = None;
        panel(ui, "Pilots \u{2014} click a row to filter", |ui| {
            if m.pilots.is_empty() {
                sub(ui, "no pilot activity in range yet");
                return;
            }
            let cols = [
                Column::new("Pilot", ColumnWidth::Fill(1.0), |r: &model::PilotRow| {
                    r.name.clone()
                })
                .sortable(|a, b| a.name.cmp(&b.name)),
                Column::new(
                    "Missions",
                    ColumnWidth::Fixed(90.0),
                    |r: &model::PilotRow| r.total.to_string(),
                )
                .right()
                .mono()
                .sortable(|a, b| a.total.cmp(&b.total)),
                Column::new(
                    "Completion",
                    ColumnWidth::Fixed(100.0),
                    |r: &model::PilotRow| {
                        let pc = if r.total > 0 {
                            (100.0 * r.done as f64 / r.total as f64).round() as u32
                        } else {
                            0
                        };
                        format!("{pc}%")
                    },
                )
                .right()
                .mono(),
                Column::new("Deaths", ColumnWidth::Fixed(80.0), |r: &model::PilotRow| {
                    r.deaths.to_string()
                })
                .right()
                .mono()
                .sortable(|a, b| a.deaths.cmp(&b.deaths)),
            ];
            let h = (m.pilots.len() as f32 * theme::ROW_H + 40.0).min(320.0);
            ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| {
                let out =
                    DataTable::new("home-pilots", &cols, &m.pilots).show(ui, &mut self.t_pilots);
                if let Some(i) = out.clicked {
                    clicked = m.pilots.get(i).map(|p| p.name.clone());
                }
            });
        });
        ui.add_space(8.0);
        panel(ui, "Pilot comparison", |ui| {
            if m.compare.len() < 2 {
                sub(ui, "needs \u{2265}2 pilots with activity");
                return;
            }
            ui.horizontal_wrapped(|ui| {
                for r in &m.compare {
                    gc_ui_kit::widgets::panel_frame()
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(170.0);
                            ui.label(egui::RichText::new(&r.name).strong());
                            ui.label(
                                egui::RichText::new(format!("{}% completion", r.rate))
                                    .size(18.0)
                                    .color(theme::ink_strong()),
                            );
                            let (rect, _) = ui
                                .allocate_exact_size(egui::vec2(150.0, 6.0), egui::Sense::hover());
                            ui.painter().rect_filled(rect, 3.0, theme::wash());
                            let mut fill = rect;
                            fill.set_width(rect.width() * r.rate as f32 / 100.0);
                            ui.painter().rect_filled(fill, 3.0, theme::success());
                            sub(
                                ui,
                                format!("{} missions \u{b7} {} sessions", r.total, r.sessions),
                            );
                            sub(
                                ui,
                                format!(
                                    "{} deaths \u{b7} {:.2}/session",
                                    r.deaths, r.deaths_per_session
                                ),
                            );
                        });
                }
            });
        });
        if let Some(p) = clicked {
            model::toggle(&mut self.filters.players, &p);
            self.model_dirty = true;
        }
    }

    fn view_deaths(&mut self, ui: &mut egui::Ui, cx: &Cx<'_>, m: &Model) {
        if self.kills_stale && !self.kills_job.busy() {
            let api = Self::api(cx);
            if self
                .kills_job
                .start(ui.ctx(), "kills", move || load_kills(api.as_ref()))
            {
                self.kills_stale = false;
            }
        }
        panel(
            ui,
            &format!("Deaths \u{2014} {} in range", m.deaths.len()),
            |ui| {
                if m.deaths.is_empty() {
                    sub(ui, "no deaths in range");
                    return;
                }
                let cols = [
                    Column::new("When", ColumnWidth::Fixed(140.0), |r: &model::Death| {
                        short_date_time(&r.row.ts)
                    })
                    .mono()
                    .sortable(|a, b| a.row.ts.cmp(&b.row.ts)),
                    Column::new("Pilot", ColumnWidth::Fill(1.0), |r: &model::Death| {
                        r.row.player.clone().unwrap_or_else(|| "?".into())
                    })
                    .sortable(|a, b| a.row.player.cmp(&b.row.player)),
                    Column::new("Body", ColumnWidth::Fill(1.0), |r: &model::Death| {
                        r.body_id.clone().unwrap_or_default()
                    })
                    .mono(),
                    Column::new("Source", ColumnWidth::Fixed(80.0), |r: &model::Death| {
                        if r.row.local { "local" } else { "peer" }.to_string()
                    }),
                ];
                let h = (m.deaths.len() as f32 * theme::ROW_H + 40.0).min(300.0);
                ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| {
                    DataTable::new("home-deaths", &cols, &m.deaths).show(ui, &mut self.t_deaths);
                });
            },
        );
        ui.add_space(8.0);
        panel(ui, "Kills \u{2014} this session", |ui| match &self.kills {
            None => {
                sub(ui, "loading\u{2026}");
            }
            Some(Err(e)) => {
                ui.colored_label(theme::hostile(), e);
            }
            Some(Ok(k)) if k.is_empty() => {
                sub(
                    ui,
                    "no kills yet \u{2014} the game stopped logging kills in 4.3, so this stays empty on current builds",
                );
            }
            Some(Ok(k)) => {
                let cols = [
                    Column::new("Time", ColumnWidth::Fixed(80.0), |r: &Kill| {
                        short_time(&r.ts)
                    })
                    .mono(),
                    Column::new("Kind", ColumnWidth::Fixed(60.0), |r: &Kill| {
                        if r.involves == "death" {
                            "death"
                        } else {
                            "kill"
                        }
                        .to_string()
                    })
                    .colored(|r: &Kill| {
                        Some(match r.involves.as_str() {
                            "kill" => theme::success(),
                            "death" => theme::hostile(),
                            _ => theme::warning(),
                        })
                    }),
                    Column::new(
                        "Killer \u{2192} victim",
                        ColumnWidth::Fill(1.0),
                        |r: &Kill| format!("{} \u{2192} {}", r.killer, r.victim),
                    ),
                    Column::new("Weapon", ColumnWidth::Fill(1.0), |r: &Kill| {
                        if r.damage.is_empty() {
                            r.weapon.clone()
                        } else {
                            format!("{} \u{b7} {}", r.weapon, r.damage)
                        }
                    }),
                ];
                let h = (k.len() as f32 * theme::ROW_H + 40.0).min(300.0);
                ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| {
                    DataTable::new("home-kills", &cols, k).show(ui, &mut self.t_kills);
                });
            }
        });
    }

    fn view_tree(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        if self.tree.is_none() && !self.tree_job.busy() {
            let api = Self::api(cx);
            self.tree_job
                .start(ui.ctx(), "tree", move || load_tree(api.as_ref()));
        }
        let fabric = cx.gates.allows(ScreenClass::Fabric);
        if fabric && self.groups.is_none() {
            self.groups = Some(cx.remote.get(&format!("{P}/groups")));
        }
        if let Some(p) = self.groups.as_mut() {
            if let Some(Ok(v)) = p.poll() {
                if self.group_list.is_empty() {
                    self.group_list = gc_screen::data(v)
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|g| {
                                    let id = g["id"].as_str()?.to_string();
                                    let name = g["name"]
                                        .as_str()
                                        .or(g["slug"].as_str())
                                        .unwrap_or(&id)
                                        .to_string();
                                    Some((id, name))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if self.publish_group.is_empty() {
                        if let Some((id, _)) = self.group_list.first() {
                            self.publish_group = id.clone();
                        }
                    }
                }
            }
        }
        if let Some(p) = self.publish.as_mut() {
            if let Some(r) = p.take() {
                self.publish_status = Some(match r {
                    Ok(v) => format!(
                        "Published tree root {} ({} leaves) to group",
                        short_hex(v["tree"]["root"].as_str().unwrap_or(""), 16),
                        v["tree"]["leafCount"].as_u64().unwrap_or(0)
                    ),
                    Err(e) => err_text(&e),
                });
                self.publish = None;
            }
        }
        panel(
            ui,
            "Activity Tree \u{2014} composed history root and leaf provenance",
            |ui| {
                sub(
                    ui,
                    "Local tree is built from cumulative history leaves (content-addressed).",
                );
                match &self.tree {
                    None => {
                        sub(ui, "Building tree preview\u{2026}");
                    }
                    Some(Err(e)) => {
                        ui.colored_label(theme::hostile(), e);
                    }
                    Some(Ok(t)) => {
                        ui.horizontal_wrapped(|ui| {
                            sub(ui, format!("local leaves {}", t.leaf_count));
                            sub(ui, format!("local root {}", short_hex(&t.root, 24)));
                        });
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    if fabric {
                        let label = self
                            .group_list
                            .iter()
                            .find(|g| g.0 == self.publish_group)
                            .map_or("Select a group\u{2026}".to_string(), |g| g.1.clone());
                        egui::ComboBox::from_id_salt("home-tree-group")
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                for (id, name) in &self.group_list {
                                    ui.selectable_value(&mut self.publish_group, id.clone(), name);
                                }
                            });
                        let busy = self.publish.is_some();
                        let enabled = !busy && !self.publish_group.is_empty();
                        if ui
                            .add_enabled_ui(enabled, |ui| {
                                secondary_button(
                                    ui,
                                    if busy {
                                        "Publishing\u{2026}"
                                    } else {
                                        "Publish to Group"
                                    },
                                )
                            })
                            .inner
                            .clicked()
                        {
                            self.publish = Some(cx.remote.post(
                                &format!("{P}/activity-tree/publish"),
                                &json!({"groupId": self.publish_group, "publish": true}),
                            ));
                        }
                    }
                    if secondary_button(ui, "Refresh tree").clicked() {
                        self.tree = None;
                    }
                    if secondary_button(
                        ui,
                        if self.show_leaves {
                            "Hide leaves"
                        } else {
                            "Inspect leaves"
                        },
                    )
                    .clicked()
                    {
                        self.show_leaves = !self.show_leaves;
                    }
                });
                if let Some(s) = &self.publish_status {
                    sub(ui, s);
                } else {
                    sub(
                    ui,
                    "Leaves are content-addressed mission/death/QT/incap/CrimeStat/session records \u{2014} not raw log lines.",
                );
                }
            },
        );
        if self.show_leaves {
            if let Some(Ok(t)) = &self.tree {
                if t.leaves.is_empty() {
                    empty_state(
                        ui,
                        "No leaves",
                        "No history leaves yet \u{2014} play or import Game.logs.",
                        None,
                    );
                } else {
                    let cols = [
                        Column::new("Kind", ColumnWidth::Fixed(90.0), |l: &Leaf| l.kind.clone())
                            .sortable(|a, b| a.kind.cmp(&b.kind)),
                        Column::new("Id / player", ColumnWidth::Fill(1.0), |l: &Leaf| {
                            if l.player.is_empty() {
                                short_hex(&l.id, 18)
                            } else {
                                format!("{} \u{b7} {}", short_hex(&l.id, 18), l.player)
                            }
                        })
                        .mono(),
                        Column::new("When", ColumnWidth::Fixed(140.0), |l: &Leaf| {
                            short_date_time(&l.ts)
                        })
                        .mono()
                        .sortable(|a, b| a.ts.cmp(&b.ts)),
                        Column::new("Digest", ColumnWidth::Fixed(150.0), |l: &Leaf| {
                            short_hex(&l.digest, 12)
                        })
                        .mono(),
                    ];
                    ui.allocate_ui(egui::vec2(ui.available_width(), 420.0), |ui| {
                        DataTable::new("home-leaves", &cols, &t.leaves)
                            .show(ui, &mut self.t_leaves);
                    });
                }
            }
        }
    }

    fn view_rules(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        if self.rules.is_none() && !self.rules_job.busy() {
            let api = Self::api(cx);
            self.rules_job.start(ui.ctx(), "rules", move || {
                api.rules().map(|v| rules::parse(&v)).unwrap_or_default()
            });
        }
        let Some(list) = &self.rules else {
            sub(ui, "loading parser rules\u{2026}");
            return;
        };
        let mut off = rules::disabled(cx.prefs);
        ui.horizontal_wrapped(|ui| {
            ui.heading("Parser rules");
            sub(
                ui,
                "the configured regular expressions, all highlighting by default. Click a row to toggle its highlight in the feed and raw log.",
            );
        });
        ui.horizontal(|ui| {
            if off.len() < list.len() {
                if secondary_button(ui, "Clear highlights").clicked() {
                    off = list.iter().map(|r| r.id.clone()).collect();
                    rules::set_disabled(cx.prefs, &off);
                }
            } else if secondary_button(ui, "Enable all").clicked() {
                off.clear();
                rules::set_disabled(cx.prefs, &off);
            }
            let skipped = list.iter().filter(|r| r.re.is_none()).count();
            if skipped > 0 {
                sub(
                    ui,
                    format!("{skipped} pattern(s) use lookaround and do not highlight here"),
                );
            }
        });
        struct R {
            id: String,
            on: bool,
            kind: String,
            pattern: String,
            verified: bool,
        }
        let rows: Vec<R> = list
            .iter()
            .map(|r| R {
                id: r.id.clone(),
                on: !off.contains(&r.id),
                kind: match &r.tag {
                    Some(t) => format!("{} <{t}>", r.kind),
                    None => r.kind.clone(),
                },
                pattern: r.pattern.clone(),
                verified: r.verified,
            })
            .collect();
        let cols = [
            Column::new("Highlight", ColumnWidth::Fixed(90.0), |r: &R| {
                if r.on { "\u{25cf} on" } else { "\u{25cb} off" }.to_string()
            })
            .colored(|r: &R| {
                Some(if r.on {
                    theme::accent_ink()
                } else {
                    theme::faint()
                })
            }),
            Column::new("Event", ColumnWidth::Fill(1.0), |r: &R| r.kind.clone())
                .sortable(|a, b| a.kind.cmp(&b.kind)),
            Column::new("Pattern", ColumnWidth::Fill(2.0), |r: &R| r.pattern.clone()).mono(),
            Column::new("Status", ColumnWidth::Fixed(110.0), |r: &R| {
                if r.verified { "VERIFIED" } else { "UNVERIFIED" }.to_string()
            })
            .colored(|r: &R| {
                Some(if r.verified {
                    theme::success()
                } else {
                    theme::warning()
                })
            }),
        ];
        let out = ui
            .allocate_ui(egui::vec2(ui.available_width(), 520.0), |ui| {
                DataTable::new("home-rules", &cols, &rows).show(ui, &mut self.t_rules)
            })
            .inner;
        if let Some(i) = out.clicked {
            if let Some(r) = rows.get(i) {
                if !off.remove(&r.id) {
                    off.insert(r.id.clone());
                }
                rules::set_disabled(cx.prefs, &off);
            }
            self.t_rules.selected = None;
        }
    }

    fn start_slice(&mut self, ctx: &egui::Context, cx: &Cx<'_>, start: Option<u64>) {
        let api = Self::api(cx);
        self.slice_job
            .start(ctx, "logslice", move || load_slice(api.as_ref(), start));
    }

    fn view_raw(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        if self.info.is_none() && !self.info_job.busy() {
            let api = Self::api(cx);
            self.info_job.start(&ctx, "loginfo", move || {
                api.log_info()
                    .map(|v| parse_log_info(&v))
                    .map_err(|e| err_text(&e))
            });
        }
        if self.reparse.is_none() && !self.reparse_job.busy() {
            let api = Self::api(cx);
            self.reparse_job.start(&ctx, "reparse-status", move || {
                api.reparse_status()
                    .map(|v| gc_screen::data(&v).clone())
                    .map_err(|e| err_text(&e))
            });
        }
        let running = self
            .reparse
            .as_ref()
            .is_some_and(|r| r["status"] == "running");
        if running && !self.reparse_job.busy() && self.reparse_poll.due(&ctx, cx.now) {
            let api = Self::api(cx);
            self.reparse_job.start(&ctx, "reparse-status", move || {
                api.reparse_status()
                    .map(|v| gc_screen::data(&v).clone())
                    .map_err(|e| err_text(&e))
            });
        }
        if self.rules.is_none() && !self.rules_job.busy() {
            let api = Self::api(cx);
            self.rules_job.start(&ctx, "rules", move || {
                api.rules().map(|v| rules::parse(&v)).unwrap_or_default()
            });
        }

        // Game.log info + slice viewer.
        let exists = matches!(&self.info, Some(Ok(i)) if i.exists);
        panel(ui, "Game.log", |ui| {
            match &self.info {
                None => {
                    sub(ui, "locating\u{2026}");
                }
                Some(Err(e)) => {
                    ui.colored_label(theme::hostile(), e);
                }
                Some(Ok(i)) if i.exists => {
                    sub(
                        ui,
                        format!(
                            "{} \u{b7} {} \u{b7} {}",
                            i.channel.as_deref().unwrap_or("log"),
                            fmt_bytes(i.size),
                            short_time(i.mtime.as_deref().unwrap_or(""))
                        ),
                    );
                }
                Some(Ok(_)) => {
                    ui.colored_label(
                        theme::warning(),
                        "The configured Game.log is not visible \u{2014} check the path in Settings, or that the game has started at least once.",
                    );
                }
            }
            ui.horizontal_wrapped(|ui| {
                let open = self.slice.is_some();
                if ui
                    .add_enabled_ui(exists, |ui| {
                        secondary_button(
                            ui,
                            if open {
                                "Close browser"
                            } else {
                                "Browse raw log"
                            },
                        )
                    })
                    .inner
                    .clicked()
                {
                    if open {
                        self.slice = None;
                    } else {
                        self.start_slice(&ctx, cx, None);
                    }
                }
                if self.slice_job.busy() {
                    sub(ui, "reading\u{2026}");
                }
            });
        });
        let mut nav: Option<Option<u64>> = None;
        match &self.slice {
            Some(Err(e)) => {
                ui.colored_label(theme::hostile(), e);
            }
            Some(Ok(s)) => {
                ui.horizontal_wrapped(|ui| {
                    let at_start = s.start == 0;
                    if ui
                        .add_enabled_ui(!at_start, |ui| secondary_button(ui, "\u{21e4} oldest"))
                        .inner
                        .clicked()
                    {
                        nav = Some(Some(0));
                    }
                    if ui
                        .add_enabled_ui(!at_start, |ui| secondary_button(ui, "\u{2190} older"))
                        .inner
                        .clicked()
                    {
                        nav = Some(Some(s.start.saturating_sub(SLICE_BYTES)));
                    }
                    sub(
                        ui,
                        format!("bytes {}\u{2013}{} of {}", s.start, s.end, s.size),
                    );
                    if ui
                        .add_enabled_ui(s.end < s.size, |ui| secondary_button(ui, "newer \u{2192}"))
                        .inner
                        .clicked()
                    {
                        nav = Some(Some(s.end));
                    }
                    if secondary_button(ui, "newest \u{21e5}").clicked() {
                        nav = Some(None);
                    }
                });
                let off = rules::disabled(cx.prefs);
                let active = self
                    .rules
                    .as_ref()
                    .map(|r| rules::active(r, &off))
                    .unwrap_or_default();
                let levels: Vec<LogLevel> = s
                    .lines
                    .iter()
                    .map(|l| {
                        if rules::hits(&active, l) {
                            LogLevel::Warn
                        } else {
                            LogLevel::Info
                        }
                    })
                    .collect();
                LogView::new("home-logslice").height(360.0).show_with(
                    ui,
                    &mut self.slice_view,
                    s.lines.len(),
                    |i| (s.lines[i].as_str(), levels[i]),
                );
            }
            None => {}
        }
        if let Some(start) = nav {
            self.start_slice(&ctx, cx, start);
        }
        ui.add_space(8.0);

        // Reparse + corpus sync.
        panel(ui, "History", |ui| {
            ui.horizontal_wrapped(|ui| {
                let running = self
                    .reparse
                    .as_ref()
                    .is_some_and(|r| r["status"] == "running");
                let starting = self.reparse_job.busy() && !running;
                if ui
                    .add_enabled_ui(!running && !starting, |ui| {
                        secondary_button(
                            ui,
                            if running {
                                "Re-parsing\u{2026}"
                            } else {
                                "\u{27f2} Re-parse history (oldest \u{2192} newest)"
                            },
                        )
                    })
                    .inner
                    .clicked()
                {
                    let api = Self::api(cx);
                    self.reparse_job.start(&ctx, "reparse", move || {
                        api.reparse_start()
                            .map(|v| gc_screen::data(&v).clone())
                            .map_err(|e| err_text(&e))
                    });
                }
                let syncing = self.sync_job.busy();
                if ui
                    .add_enabled_ui(!syncing, |ui| {
                        secondary_button(
                            ui,
                            if syncing {
                                "Re-scanning\u{2026}"
                            } else {
                                "Re-scan logs"
                            },
                        )
                    })
                    .inner
                    .clicked()
                {
                    let api = Self::api(cx);
                    self.sync_job.start(&ctx, "corpus-sync", move || {
                        api.corpus_sync().map_err(|e| err_text(&e))
                    });
                    self.sync_status = None;
                }
            });
            if let Some(s) = &self.sync_status {
                sub(ui, s);
            }
            match &self.reparse {
                Some(rp) if rp["status"] != "idle" => {
                    let n = |k: &str| rp[k].as_u64().unwrap_or(0);
                    let line = match rp["status"].as_str().unwrap_or("") {
                        "running" => format!(
                            "file {}/{} ({}) \u{b7} {} lines \u{b7} {} entries",
                            n("fileIndex"),
                            n("files"),
                            rp["currentFile"].as_str().unwrap_or("\u{2026}"),
                            n("lines"),
                            n("entries")
                        ),
                        "done" => format!(
                            "done \u{2014} {} files \u{b7} {} lines \u{b7} {} entries \u{b7} digest {}",
                            n("files"),
                            n("lines"),
                            n("entries"),
                            short_hex(rp["digest"].as_str().unwrap_or(""), 16)
                        ),
                        _ => format!("error: {}", rp["error"].as_str().unwrap_or("unknown")),
                    };
                    sub(ui, line);
                    if rp["status"] == "done" {
                        if let Some(by) = rp["byKind"].as_object() {
                            let mut kinds: Vec<(&String, u64)> = by
                                .iter()
                                .map(|(k, v)| (k, v.as_u64().unwrap_or(0)))
                                .collect();
                            kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
                            ui.horizontal_wrapped(|ui| {
                                for (k, n) in kinds {
                                    chip(ui, &format!("{k} {n}"), true);
                                }
                            });
                        }
                    }
                }
                _ => {
                    sub(
                        ui,
                        "counts every line across all logbackups; each entry gets a deterministic id, chained into one reproducible digest",
                    );
                }
            }
        });
    }
}

impl Screen for HomeScreen {
    fn id(&self) -> &str {
        "home"
    }
    fn title(&self) -> &str {
        "Home"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn on_bus(&mut self, msg: &BusMessage) {
        match msg {
            BusMessage::HistoryUpdated(_) => {
                self.refresh.mark();
                self.kills_stale = true;
                self.progress = None;
            }
            BusMessage::ArchiveProgress { done, total } => self.progress = Some((*done, *total)),
            BusMessage::LogStatus { .. } => self.info = None,
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        self.collect();
        let mine = cx.prefs.str(LOG_SCOPE_KEY) == Some("mine");
        if mine != self.filters.mine {
            self.filters.mine = mine;
            self.model_dirty = true;
        }
        if !self.data_job.busy() && self.refresh.due(&ctx, cx.now) {
            let api = Self::api(cx);
            self.data_job
                .start(&ctx, "analytics", move || load_dataset(api.as_ref()));
        }
        let adv = advanced(cx);
        if self.view.advanced() && !adv {
            self.view = View::Missions;
        }

        egui::ScrollArea::vertical()
            .id_salt("home-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.header(ui, cx);
                if let Some(here) = &self.here {
                    ui.label(
                        egui::RichText::new(gc_travel::here::text(&here.get()))
                            .color(theme::muted()),
                    );
                    ui.add_space(6.0);
                }
                if let Some(d) = self.data.clone() {
                    if self.filters_open {
                        self.filters_panel(ui, cx, &d);
                    }
                    if self.model_dirty || self.model.is_none() {
                        self.model = Some(model::build(&d, &self.filters));
                        self.model_dirty = false;
                    }
                }
                let mut views: Vec<(View, &str)> = vec![
                    (View::Missions, "Missions"),
                    (View::Quantum, "Quantum"),
                    (View::Pilots, "Pilots"),
                    (View::Deaths, "Deaths & kills"),
                    (View::Heat, "When you fly"),
                ];
                if adv {
                    views.push((View::Tree, "Activity Tree"));
                    views.push((View::Rules, "Parser rules"));
                    views.push((View::RawLog, "Raw log"));
                }
                tab_bar(ui, &mut self.view, &views);
                ui.add_space(8.0);
                if let Some(e) = &self.error {
                    ui.colored_label(theme::hostile(), format!("Could not load history: {e}"));
                }
                let model = self.model.clone();
                match self.view {
                    View::Tree => return self.view_tree(ui, cx),
                    View::Rules => return self.view_rules(ui, cx),
                    View::RawLog => return self.view_raw(ui, cx),
                    _ => {}
                }
                let Some(m) = model else {
                    let msg = match self.progress {
                        Some((d, t)) if d < t => format!("indexing logs ({d}/{t})\u{2026}"),
                        _ if self.data_job.busy() => "loading cumulative activity\u{2026}".into(),
                        _ => "no activity history yet \u{2014} open My logs to import, or start the game".into(),
                    };
                    empty_state(ui, "Home", &msg, None);
                    return;
                };
                Self::kpis(ui, &m);
                ui.add_space(8.0);
                match self.view {
                    View::Missions => self.view_missions(ui, &m),
                    View::Quantum => self.view_quantum(ui, &m),
                    View::Pilots => self.view_pilots(ui, &m),
                    View::Deaths => self.view_deaths(ui, cx, &m),
                    View::Heat => {
                        panel(ui, "When you fly \u{2014} day & hour; brighter = busier", |ui| {
                            charts::activity_heatmap(ui, &m.heat);
                        });
                    }
                    _ => {}
                }
            });
    }
}
