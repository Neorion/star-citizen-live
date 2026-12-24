//! `/locations/<slug>`: catalog metadata, the location on its system map,
//! who is there now and who was seen there (JS `LocationPage`).

use crate::assets::{MapAssets, TileCache};
use crate::map_page::location_route;
use crate::model::Location;
use crate::universe::{star_legend, MapCx, StarMap};
use crate::util::{dec, enc, err_text, is_offline, p, s, short_when, Load};
use egui::{RichText, ScrollArea, Ui};
use gc_screen::{Action, Cx, PageFactory, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, ghost_button, panel, pill, stat_tile};
use serde_json::Value;
use std::sync::Arc;

/// Opens `/locations/<slug>` (the JS route) and the `/location/<slug>`
/// alias.
pub struct LocationPageFactory {
    pub(crate) prefix: &'static str,
    pub(crate) assets: Arc<MapAssets>,
}

impl PageFactory for LocationPageFactory {
    fn prefix(&self) -> &str {
        self.prefix
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix(self.prefix)?;
        let seg = rest.split(['?', '#']).next().unwrap_or("");
        if seg.is_empty() || seg.contains('/') {
            return None;
        }
        let slug = dec(seg);
        if slug == "map" || slug == "reports" {
            return None;
        }
        Some(Box::new(LocationPage::new(
            &slug,
            route,
            Arc::clone(&self.assets),
        )))
    }
}

pub struct LocationPage {
    slug: String,
    route: String,
    load: Load,
    star: Option<StarMap>,
    tiles: TileCache,
    assets: Arc<MapAssets>,
}

impl LocationPage {
    pub fn new(slug: &str, route: &str, assets: Arc<MapAssets>) -> Self {
        LocationPage {
            slug: slug.to_string(),
            route: route.to_string(),
            load: Load::default(),
            star: None,
            tiles: TileCache::default(),
            assets,
        }
    }

    fn player_row(ui: &mut Ui, row: &Value, actions: &mut Vec<Action>) {
        let label = s(row, "nickname")
            .or_else(|| s(row, "handle"))
            .or_else(|| s(row, "actor"))
            .unwrap_or("Unknown pilot");
        let role = if row["enroute"].as_bool() == Some(true) {
            "en route"
        } else if row["here"].as_bool() == Some(true) {
            "here now"
        } else if s(row, "role") == Some("destination") {
            "en route"
        } else {
            "visited"
        };
        let ship = s(&row["ship"], "name").or_else(|| s(&row["ship"], "slug"));
        let when = s(row, "at").or_else(|| s(row, "updatedAt")).map(short_when);
        let meta = [Some(role.to_string()), ship.map(str::to_string), when]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        ui.horizontal_wrapped(|ui| {
            match s(row, "href").filter(|h| h.starts_with('/')) {
                Some(href) => {
                    if ui.link(RichText::new(label).strong()).clicked() {
                        actions.push(Action::Navigate(href.to_string()));
                    }
                }
                None => {
                    ui.label(RichText::new(label).strong().color(theme::ink()));
                }
            }
            ui.label(RichText::new(meta).small().color(theme::muted()));
        });
    }
}

impl Screen for LocationPage {
    fn id(&self) -> &str {
        &self.route
    }
    fn title(&self) -> &str {
        &self.slug
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }

    fn draws_back(&self) -> bool {
        true
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if ghost_button(ui, "← Back to map").clicked() {
            cx.actions.push(Action::Back);
        }
        if cx.remote.is_offline() {
            empty_state(
                ui,
                "Location details need the sidecar",
                "The catalog and local reports come from the sidecar, which is not running.",
                None,
            );
            return;
        }
        self.load
            .ensure(cx.remote, &p(&format!("/locations/{}", enc(&self.slug))));
        self.load.poll();
        if let Some(e) = self.load.error() {
            if is_offline(e) {
                let r = empty_state(
                    ui,
                    "Location details need the sidecar",
                    "The catalog and local reports come from the sidecar, which is not running.",
                    Some("Retry"),
                );
                if r.is_some_and(|r| r.clicked()) {
                    self.load.reset();
                }
            } else {
                ui.label(RichText::new(err_text(e)).color(theme::hostile()));
            }
            return;
        }
        let Some(detail) = self.load.value().cloned() else {
            ui.label(RichText::new("Loading location…").color(theme::muted()));
            return;
        };
        let Ok(loc) = serde_json::from_value::<Location>(detail["location"].clone()) else {
            ui.label(RichText::new("Location not found").color(theme::hostile()));
            return;
        };
        let reports = &detail["reports"];
        let online: Vec<Value> = detail["online"].as_array().cloned().unwrap_or_default();
        let recent: Vec<Value> = reports["recent"].as_array().cloned().unwrap_or_default();
        let system = loc
            .system
            .clone()
            .or_else(|| s(&detail, "mapSystem").map(str::to_string))
            .unwrap_or_else(|| "STANTON".into());
        let visits = reports["visitCount"].as_u64().unwrap_or(0);

        ScrollArea::vertical()
            .id_salt("gc-location-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new(loc.label())
                        .font(egui::FontId::new(20.0, theme::display()))
                        .color(theme::ink()),
                );
                let sub = [
                    loc.system.as_deref(),
                    loc.parent.as_deref(),
                    loc.kind.as_deref(),
                    loc.classification.as_deref(),
                ]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                ui.label(RichText::new(sub).color(theme::muted()));
                ui.horizontal_wrapped(|ui| {
                    if loc.quantum {
                        pill(ui, "Quantum", theme::accent_ink());
                    }
                    if loc.hotspot {
                        pill(ui, "Hotspot", theme::warning());
                    }
                    if let Some(t) = loc.tag.as_deref().filter(|t| !t.is_empty()) {
                        pill(ui, t, theme::accent_ink());
                    }
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    stat_tile(ui, &online.len().to_string(), "Online now", None);
                    stat_tile(
                        ui,
                        &reports["playerCount"].as_u64().unwrap_or(0).to_string(),
                        "Players seen",
                        None,
                    );
                    stat_tile(ui, &visits.to_string(), "Local visits", None);
                });
                ui.add_space(12.0);

                let star = self.star.get_or_insert_with(|| StarMap::new(&system));
                star.selected = Some(loc.slug.clone());
                star.destinations = vec![(loc.slug.clone(), visits.max(1) as f64)];
                let manifest = self.assets.manifest(cx.remote);
                let mut picked = None;
                panel(ui, "On the map", |ui| {
                    ui.checkbox(&mut star.hotspots, "Hotspots");
                    let mut mc = MapCx {
                        remote: cx.remote,
                        assets: &self.assets,
                        tiles: &mut self.tiles,
                        manifest: manifest.as_ref(),
                    };
                    picked = star.show(ui, &mut mc, 240.0);
                    star_legend(ui);
                });
                if let Some(route) = picked
                    .as_ref()
                    .and_then(|pt| pt.token())
                    .and_then(location_route)
                {
                    cx.actions.push(Action::Navigate(route));
                }
                ui.add_space(12.0);
                panel(ui, "Online now", |ui| {
                    if online.is_empty() {
                        ui.label(
                            RichText::new(
                                "Nobody on this node's presence roster is here right now.",
                            )
                            .color(theme::muted()),
                        );
                    }
                    for r in &online {
                        Self::player_row(ui, r, cx.actions);
                    }
                });
                ui.add_space(12.0);
                panel(ui, "Recent players", |ui| {
                    if recent.is_empty() {
                        ui.label(
                            RichText::new(
                                "No local reports yet. Quantum travel here, or wait for peers \
                                 who share presence; this node keeps a compact log as data arrives.",
                            )
                            .color(theme::muted()),
                        );
                    }
                    for r in &recent {
                        Self::player_row(ui, r, cx.actions);
                    }
                });
            });
    }
}
