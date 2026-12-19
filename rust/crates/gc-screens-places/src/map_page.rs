//! The Map tab (JS `MapPage`): the map browser, catalog search and the
//! node's recent location reports.

use crate::assets::MapAssets;
use crate::model::{self, Location};
use crate::universe::UniverseMap;
use crate::util::{enc, err_text, is_offline, p, s, Load};
use egui::{RichText, ScrollArea, Ui, Vec2};
use gc_screen::{Action, Cx, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, panel};
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Search typing delay before the catalog is asked (JS: 180 ms).
pub const SEARCH_DELAY: Duration = Duration::from_millis(180);
/// Map stage height (JS: 400).
const MAP_H: f32 = 400.0;

/// `/locations/<token>` (JS `locationHref`).
pub fn location_route(token: &str) -> Option<String> {
    let t = token.trim();
    (!t.is_empty()).then(|| format!("/locations/{}", enc(t)))
}

/// `GET P/locations?limit=..&q=..&system=..`.
pub fn catalog_path(limit: u32, q: &str, system: Option<&str>) -> String {
    let mut path = format!("/locations?limit={limit}");
    let q = q.trim();
    if !q.is_empty() {
        path.push_str(&format!("&q={}", enc(q)));
    }
    if let Some(sys) = system.filter(|s| !s.is_empty()) {
        path.push_str(&format!("&system={}", enc(sys)));
    }
    p(&path)
}

pub struct MapScreen {
    map: UniverseMap,
    query: String,
    typed_at: Option<Instant>,
    browse: Load,
    reports: Load,
    here: crate::here::HereHandle,
}

impl MapScreen {
    pub fn new(assets: Arc<MapAssets>) -> Self {
        MapScreen {
            map: UniverseMap::new(assets),
            query: String::new(),
            typed_at: None,
            browse: Load::default(),
            reports: Load::default(),
            here: Default::default(),
        }
    }

    /// Shows "where you are" from this handle (fed by the live log).
    pub fn with_here(mut self, here: crate::here::HereHandle) -> Self {
        self.here = here;
        self
    }

    /// Where the map is looking (tests).
    pub fn focus(&self) -> &crate::universe::Focus {
        &self.map.focus
    }

    fn offline(&self, cx: &Cx<'_>) -> bool {
        cx.remote.is_offline() || self.browse.error().is_some_and(is_offline) || self.map.offline()
    }

    fn retry(&mut self) {
        self.browse.reset();
        self.reports.reset();
        self.map.retry();
    }

    /// JS `onSearchHit`: bodies and things on a body zoom the map; the
    /// rest open their page.
    fn on_search_hit(&mut self, loc: &Location, actions: &mut Vec<Action>) {
        let system = model::system_code_from_loc(loc.system.as_deref(), &self.map.focus.system);
        if model::is_body_type(loc.kind.as_deref()) {
            self.map.focus.system = system;
            self.map.go_body(loc.label(), loc.label());
            return;
        }
        if let Some(parent) = loc.parent.as_deref().filter(|p| !p.is_empty()) {
            self.map.focus.system = system;
            self.map.go_body(parent, parent);
            return;
        }
        if let Some(r) = location_route(&loc.slug) {
            actions.push(Action::Navigate(r));
        }
    }

    fn search_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        panel(ui, "Find a location", |ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Area18, CRU-L1, Daymar…")
                    .desired_width(f32::INFINITY),
            );
            if resp.changed() {
                self.typed_at = Some(cx.now);
            }
            if let Some(t) = self.typed_at {
                let waited = cx.now.saturating_duration_since(t);
                if waited >= SEARCH_DELAY {
                    self.typed_at = None;
                    self.browse
                        .ensure(cx.remote, &catalog_path(48, &self.query, None));
                } else {
                    ui.ctx()
                        .request_repaint_after(SEARCH_DELAY.saturating_sub(waited));
                }
            }
            ui.add_space(6.0);
            let rows = self
                .browse
                .value()
                .map(model::locations)
                .unwrap_or_default();
            if let Some(e) = self.browse.error() {
                ui.label(RichText::new(err_text(e)).color(theme::HOSTILE));
            } else if !rows.is_empty() {
                let mut hit = None;
                ScrollArea::vertical()
                    .id_salt("gc-map-search")
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for loc in &rows {
                            let meta = [loc.system.as_deref(), loc.kind.as_deref()]
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                                .join(" · ");
                            if row(ui, loc.label(), &meta).clicked() {
                                hit = Some(loc.clone());
                            }
                        }
                    });
                if let Some(loc) = hit {
                    self.on_search_hit(&loc, cx.actions);
                }
            } else if self.browse.loading() || self.typed_at.is_some() {
                ui.label(RichText::new("Searching the catalog…").color(theme::MUTED));
            } else if self.browse.path().is_some_and(|p| p.contains("&q=")) {
                ui.label(RichText::new("No catalog matches.").color(theme::MUTED));
            } else {
                ui.label(RichText::new("The location catalog is empty.").color(theme::MUTED));
            }
        });
    }

    fn reports_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        panel(ui, "Recent on this node", |ui| {
            // A 401 (no session) or any failure shows the empty hint, like
            // the JS.
            let rows: Vec<Value> = self
                .reports
                .value()
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if self.reports.loading() {
                ui.label(RichText::new("Loading reports…").color(theme::MUTED));
            } else if rows.is_empty() {
                ui.label(
                    RichText::new(
                        "No location reports yet. QT in-game or share presence with peers; \
                         this node keeps a local log of who was where.",
                    )
                    .color(theme::MUTED),
                );
            } else {
                for r in &rows {
                    let Some(slug) = s(r, "slug") else { continue };
                    let name = s(r, "name").unwrap_or(slug);
                    let n = r["playerCount"].as_u64().unwrap_or(0);
                    let meta = format!("{n} player{}", if n == 1 { "" } else { "s" });
                    if row(ui, name, &meta).clicked() {
                        if let Some(route) = location_route(slug) {
                            cx.actions.push(Action::Navigate(route));
                        }
                    }
                }
            }
        });
    }
}

/// A full-width clickable row: bold name, muted meta.
pub fn row(ui: &mut Ui, name: &str, meta: &str) -> egui::Response {
    let text = if meta.is_empty() {
        RichText::new(name).strong().color(theme::INK)
    } else {
        RichText::new(format!("{name}   {meta}")).color(theme::INK)
    };
    let b = egui::Button::new(text)
        .fill(theme::WASH)
        .min_size(Vec2::new(ui.available_width(), theme::ROW_H));
    let resp = ui.add(b);
    let label = name.to_string();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    resp
}

/// `05:03` (log time, UTC) from an ISO timestamp.
fn hhmm(at: &Option<String>) -> String {
    at.as_deref()
        .and_then(|t| t.get(11..16))
        .map(|t| format!(" at {t} UTC"))
        .unwrap_or_default()
}

/// One line: what the live Game.log says about where you are. Inferred,
/// never reported by the game as a position.
pub fn here_text(h: &crate::here::Here) -> String {
    if h.is_empty() {
        return "Where you are: nothing in this game session's log yet. \
                Inferred from Game.log when the game names a place."
            .to_string();
    }
    let mut parts = Vec::new();
    if let Some(p) = &h.place {
        parts.push(format!("last place {}{}", p.value, hhmm(&p.at)));
    }
    if let Some(a) = &h.arrived {
        parts.push(format!("quantum arrival {}{}", a.value, hhmm(&a.at)));
    }
    if let Some(m) = &h.monitored {
        let s = if m.value {
            "in monitored space"
        } else {
            "out of monitored space"
        };
        parts.push(format!("{s}{}", hhmm(&m.at)));
    }
    format!(
        "Where you are (inferred from your Game.log, not reported by the game): {}",
        parts.join(" \u{b7} ")
    )
}

fn here_strip(ui: &mut Ui, h: &crate::here::Here) {
    ui.label(RichText::new(here_text(h)).color(theme::MUTED));
    ui.add_space(6.0);
}

fn map_panel(ui: &mut Ui, map: &mut UniverseMap, remote: &gc_screen::Remote) -> Option<String> {
    panel(ui, "Universe map", |ui| map.show(ui, remote, MAP_H)).inner
}

impl Screen for MapScreen {
    fn id(&self) -> &str {
        crate::MAP_TAB.0
    }
    fn title(&self) -> &str {
        "Map"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        here_strip(ui, &self.here.get());
        if self.offline(cx) {
            let r = empty_state(
                ui,
                "Map needs the sidecar",
                "The location catalog and map layouts come from the sidecar, which is not running.",
                (!cx.remote.is_offline()).then_some("Retry"),
            );
            if r.is_some_and(|r| r.clicked()) {
                self.retry();
            }
            return;
        }
        if self.browse.path().is_none() && self.typed_at.is_none() {
            self.browse.ensure(cx.remote, &catalog_path(48, "", None));
        }
        self.reports
            .ensure(cx.remote, &p("/locations/reports?limit=24"));
        self.browse.poll();
        self.reports.poll();

        ScrollArea::vertical()
            .id_salt("gc-map-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Map")
                        .font(egui::FontId::new(18.0, theme::display()))
                        .color(theme::INK),
                );
                ui.label(
                    RichText::new(
                        "One continuous browser from the universe down to a planetary surface: \
                         click a system, then a star or planet, then a POI. Zoom out to step back. \
                         Surfaces and starfields are procedural or CC0, not RSI art.",
                    )
                    .color(theme::MUTED),
                );
                ui.add_space(10.0);
                let w = ui.available_width();
                let wide = w >= 900.0;
                let gap = 12.0;
                let left_w = if wide { (w - gap) * 1.4 / 2.2 } else { w };
                let open;
                if wide {
                    open = ui
                        .horizontal_top(|ui| {
                            let col = egui::Layout::top_down(egui::Align::Min);
                            let open = ui
                                .allocate_ui_with_layout(Vec2::new(left_w, 0.0), col, |ui| {
                                    ui.set_width(left_w);
                                    map_panel(ui, &mut self.map, cx.remote)
                                })
                                .inner;
                            ui.add_space(gap);
                            let right = Vec2::new(ui.available_width(), 0.0);
                            ui.allocate_ui_with_layout(right, col, |ui| {
                                ui.set_width(right.x);
                                self.search_panel(ui, cx);
                                ui.add_space(gap);
                                self.reports_panel(ui, cx);
                            });
                            open
                        })
                        .inner;
                } else {
                    open = map_panel(ui, &mut self.map, cx.remote);
                    ui.add_space(gap);
                    self.search_panel(ui, cx);
                    ui.add_space(gap);
                    self.reports_panel(ui, cx);
                }
                if let Some(route) = open.as_deref().and_then(location_route) {
                    cx.actions.push(Action::Navigate(route));
                }
            });
    }
}
