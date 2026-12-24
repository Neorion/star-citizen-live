//! One continuous map browser: galaxy, then a star system, then a body's
//! surface (JS `UniverseMap` with its `GalaxyMap`, `StarMap` and `BodyMap`
//! layers), drawn with the egui painter in 2D.
//!
//! The lazy Three.js `UniverseExplorer` (the "3D" mode) is deferred: the
//! button is shown disabled with a note.

use crate::assets::{MapAssets, TileCache};
use crate::draw;
use crate::model::{self, pal, Point, Speck};
use crate::util::{enc, err_text, hex, is_offline, p, with_alpha, Load};
use egui::{Color32, Id, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use gc_model::ApiError;
use gc_screen::Remote;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{button, ButtonKind};
use serde_json::Value;
use std::sync::Arc;

/// Everything a layer needs to draw besides its own state.
pub struct MapCx<'a> {
    pub remote: &'a Remote,
    pub assets: &'a MapAssets,
    pub tiles: &'a mut TileCache,
    pub manifest: Option<&'a Value>,
}

/// Draws a loading line, an error line or nothing; returns true when the
/// layer has no data to draw.
fn status_line(ui: &mut Ui, load: &Load, what: &str) -> bool {
    if let Some(e) = load.error() {
        let text = if is_offline(e) {
            "Map data comes from the sidecar, which is not running.".to_string()
        } else {
            err_text(e)
        };
        ui.label(RichText::new(text).color(theme::hostile()));
        return true;
    }
    if load.value().is_none() {
        ui.label(RichText::new(format!("Loading {what}…")).color(theme::muted()));
        return true;
    }
    false
}

fn stage(ui: &mut Ui, height: f32, sense: Sense) -> (Rect, egui::Response) {
    let w = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), sense);
    let p = ui.painter();
    p.rect_filled(rect, theme::radius(), pal::CANVAS);
    (rect, resp)
}

fn frame_line(ui: &Ui, rect: Rect) {
    ui.painter().rect_stroke(
        rect,
        theme::radius(),
        Stroke::new(1.0, theme::line()),
        egui::StrokeKind::Inside,
    );
}

// ---------------------------------------------------------------- galaxy

/// Systems and jump lines from `GET P/locations/map?view=galaxy`.
#[derive(Default)]
pub struct GalaxyLayer {
    load: Load,
    specks: Vec<Speck>,
}

impl GalaxyLayer {
    pub fn path() -> String {
        p("/locations/map?view=galaxy")
    }

    pub fn error(&self) -> Option<&ApiError> {
        self.load.error()
    }

    pub fn reset(&mut self) {
        self.load.reset();
    }

    /// Returns the code of a system the user clicked.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        mc: &mut MapCx<'_>,
        selected: &str,
        h: f32,
    ) -> Option<String> {
        self.load.ensure(mc.remote, &Self::path());
        self.load.poll();
        if status_line(ui, &self.load, "galaxy") {
            return None;
        }
        let layout = self.load.value().cloned().unwrap_or(Value::Null);
        let systems = model::points(&layout, "systems");
        let edges = model::edges(&layout);
        if systems.is_empty() {
            ui.label(RichText::new("No systems in the catalog.").color(theme::muted()));
            return None;
        }
        if self.specks.is_empty() {
            self.specks = model::starfield("galaxy", 220);
        }
        let (rect, _) = stage(ui, h, Sense::hover());
        let sq = draw::fit_square(rect);
        let painter = ui.painter_at(rect);
        painter.rect_filled(sq, 0.0, pal::GALAXY_TINT);
        draw::starfield(
            &painter,
            sq,
            &self.specks,
            hex("#1a2040", pal::GALAXY_TINT),
            0.9,
        );
        if let Some(t) = mc.tiles.get(ui.ctx(), mc.assets, "tiles/starfield-02.png") {
            draw::image(&painter, sq, t.id, t.aspect, true, 0.4);
        }
        let u = draw::unit(sq);
        for e in &edges {
            let a = draw::at(sq, model::to_pct(e.x1), model::to_pct(e.y1));
            let b = draw::at(sq, model::to_pct(e.x2), model::to_pct(e.y2));
            painter.line_segment([a, b], Stroke::new((0.35 * u).max(1.0), pal::EDGE));
        }
        let want = selected.to_ascii_uppercase();
        let mut picked = None;
        for (i, s) in systems.iter().enumerate() {
            let code = s.code.clone().unwrap_or_default().to_ascii_uppercase();
            let sel = !code.is_empty() && code == want;
            let c = draw::at(sq, model::to_pct(s.nx), model::to_pct(s.ny));
            let r = if sel { 2.8 } else { 2.2 } * u;
            let (fill, ring, rw) = if sel {
                (pal::STAR, Color32::WHITE, 0.5)
            } else {
                (pal::SYSTEM, with_alpha(Color32::WHITE, 0.35), 0.25)
            };
            painter.circle(c, r, fill, Stroke::new((rw * u).max(1.0), ring));
            let name = s.title();
            draw::label(
                &painter,
                c + Vec2::new(0.0, 3.0 * u),
                &name,
                2.6 * u,
                pal::LABEL,
            );
            let resp = draw::hit(ui, Id::unique(("gc-map-galaxy", i, &code)), c, r, &name)
                .on_hover_text(&name);
            if resp.clicked() && !code.is_empty() {
                picked = Some(code);
            }
        }
        frame_line(ui, rect);
        picked
    }
}

// ---------------------------------------------------------------- system

/// A star system: bodies, catalog locations, hotspots and QT destination
/// marks (JS `StarMap`). Used in the Map tab and on location pages.
pub struct StarMap {
    load: Load,
    pub system: String,
    pub hotspots: bool,
    /// Slug, token, name or code of the point to ring in white.
    pub selected: Option<String>,
    /// `(token, count)` QT marks, matched against the layout like the JS.
    pub destinations: Vec<(String, f64)>,
    specks: (String, Vec<Speck>),
}

impl StarMap {
    pub fn new(system: &str) -> Self {
        StarMap {
            load: Load::default(),
            system: system.to_string(),
            hotspots: true,
            selected: None,
            destinations: Vec::new(),
            specks: (String::new(), Vec::new()),
        }
    }

    pub fn path(&self) -> String {
        p(&format!(
            "/locations/map?system={}&hotspots={}",
            enc(&self.system),
            if self.hotspots { 1 } else { 0 }
        ))
    }

    pub fn error(&self) -> Option<&ApiError> {
        self.load.error()
    }

    pub fn reset(&mut self) {
        self.load.reset();
    }

    /// The layout's own system list (for a picker), if loaded.
    pub fn systems(&self) -> Vec<Point> {
        self.load
            .value()
            .map(|v| model::points(v, "systems"))
            .unwrap_or_default()
    }

    fn is_selected(&self, pt: &Point) -> bool {
        let Some(want) = self.selected.as_deref().map(|s| s.trim().to_lowercase()) else {
            return false;
        };
        if want.is_empty() {
            return false;
        }
        [&pt.slug, &pt.token, &pt.name, &pt.code, &pt.label]
            .into_iter()
            .flatten()
            .any(|v| v.to_lowercase() == want)
    }

    /// Returns the point the user clicked, with `kind` set (`body` for
    /// stars, planets and moons; else `location`, `hotspot` or
    /// `destination`).
    pub fn show(&mut self, ui: &mut Ui, mc: &mut MapCx<'_>, h: f32) -> Option<Point> {
        let path = self.path();
        self.load.ensure(mc.remote, &path);
        self.load.poll();
        if status_line(ui, &self.load, "map") {
            return None;
        }
        let layout = self.load.value().cloned().unwrap_or(Value::Null);
        let bodies = model::points(&layout, "bodies");
        let locations = model::points(&layout, "locations");
        let hotspots = if self.hotspots {
            model::points(&layout, "hotspots")
        } else {
            Vec::new()
        };
        let mut lookup = Vec::new();
        for k in ["locations", "hotspots", "bodies", "destinations", "members"] {
            lookup.extend(model::points(&layout, k));
        }
        let dest_marks: Vec<Point> = self
            .destinations
            .iter()
            .filter_map(|(token, count)| {
                let hit = model::match_point(&lookup, token)?;
                let name = hit.name.clone().unwrap_or_else(|| token.clone());
                Some(Point {
                    nx: hit.nx,
                    ny: hit.ny,
                    slug: hit.slug.clone(),
                    name: Some(name.clone()),
                    label: Some(name),
                    token: Some(token.clone()),
                    count: Some(*count),
                    kind: Some("destination".into()),
                    ..Point::default()
                })
            })
            .collect();

        let sys_code = layout["system"]["code"]
            .as_str()
            .unwrap_or(&self.system)
            .to_string();
        let colours = model::colours_for_system(&sys_code, mc.manifest);
        if self.specks.0 != sys_code {
            self.specks = (sys_code.clone(), model::starfield(&sys_code, 180));
        }
        let (rect, _) = stage(ui, h, Sense::hover());
        let sq = draw::fit_square(rect);
        let painter = ui.painter_at(rect);
        painter.rect_filled(sq, 0.0, hex(&colours.tint, pal::CANVAS));
        draw::starfield(
            &painter,
            sq,
            &self.specks.1,
            hex(&colours.nebula, pal::CANVAS),
            0.95,
        );
        let ctx = ui.ctx().clone();
        if let Some(t) = colours
            .starfield
            .as_deref()
            .and_then(|r| mc.tiles.get(&ctx, mc.assets, r))
        {
            draw::image(&painter, sq, t.id, t.aspect, true, 0.55);
        }
        if let Some(t) = colours
            .nebula_path
            .as_deref()
            .and_then(|r| mc.tiles.get(&ctx, mc.assets, r))
        {
            draw::image(&painter, sq, t.id, t.aspect, true, 0.45);
        }

        let u = draw::unit(sq);
        let mut picked: Option<Point> = None;
        // Bodies.
        for (i, b) in bodies.iter().enumerate() {
            let orbital = model::is_orbital(b);
            let rr = b.r.unwrap_or(3.0) as f32;
            let r = if orbital {
                (rr / 1.9).clamp(1.6, 5.2)
            } else {
                (rr / 2.6).clamp(1.0, 2.4)
            } * u;
            let c = draw::at(sq, model::to_pct(b.nx), model::to_pct(b.ny));
            let tex = if orbital {
                b.surface_tile
                    .as_deref()
                    .and_then(|t| mc.tiles.get(&ctx, mc.assets, t))
            } else {
                None
            };
            let fill = model::fill_for_body(b);
            painter.circle_filled(
                c,
                r,
                with_alpha(fill, if tex.is_some() { 0.35 } else { 0.92 }),
            );
            if let Some(t) = tex {
                // Centre square of the equirectangular tile.
                let w = (1.0 / t.aspect).min(1.0);
                let uv = Rect::from_min_max(
                    Pos2::new(0.5 - w / 2.0, 0.0),
                    Pos2::new(0.5 + w / 2.0, 1.0),
                );
                draw::textured_disk(&painter, c, r, t.id, uv, 0.95);
            }
            let sel = self.is_selected(b);
            let (ring, rw) = if sel {
                (Color32::WHITE, 0.55)
            } else {
                (with_alpha(Color32::WHITE, 0.28), 0.25)
            };
            painter.circle_stroke(c, r, Stroke::new((rw * u).max(1.0), ring));
            let title = b.title();
            if b.token().is_some() {
                let resp = draw::hit(ui, Id::unique(("gc-map-body", i, &title)), c, r, &title)
                    .on_hover_text(&title);
                if resp.clicked() {
                    let mut pt = b.clone();
                    pt.kind = Some("body".into());
                    picked = Some(pt);
                }
            }
        }
        // Locations, hotspots, destinations (later ones sit on top).
        let mut marks: Vec<Mark<'_>> = Vec::new();
        for l in &locations {
            marks.push((
                l,
                0.9,
                with_alpha(pal::LOCATION, 0.55),
                None,
                "location",
                l.title(),
            ));
        }
        for hs in &hotspots {
            marks.push((
                hs,
                1.15,
                with_alpha(pal::HOTSPOT, 0.85),
                None,
                "hotspot",
                format!("{} (hotspot)", hs.title()),
            ));
        }
        for d in &dest_marks {
            let n = d.count.unwrap_or(1.0) as f32;
            marks.push((
                d,
                (1.3 + (n + 1.0).log2()).min(3.2),
                pal::QT,
                Some(Stroke::new((0.3 * u).max(1.0), pal::QT_RING)),
                "destination",
                format!("{} · {} QT", d.title(), n),
            ));
        }
        for (i, (pt, r, fill, stroke, kind, title)) in marks.into_iter().enumerate() {
            let c = draw::at(sq, model::to_pct(pt.nx), model::to_pct(pt.ny));
            let r = r * u;
            let stroke = if self.is_selected(pt) {
                Stroke::new((0.65 * u).max(1.0), Color32::WHITE)
            } else {
                stroke.unwrap_or(Stroke::NONE)
            };
            painter.circle(c, r, fill, stroke);
            if pt.token().is_none() {
                continue;
            }
            let resp = draw::hit(ui, Id::unique(("gc-map-mark", kind, i)), c, r, &pt.title())
                .on_hover_text(&title);
            if resp.clicked() {
                let mut sel = pt.clone();
                if model::is_orbital(pt) || model::is_body_type(pt.kind_type.as_deref()) {
                    if pt
                        .kind_type
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case("moon"))
                    {
                        sel.kind_type = Some("SATELLITE".into());
                    }
                    sel.kind = Some("body".into());
                } else {
                    sel.kind = Some(kind.to_string());
                }
                picked = Some(sel);
            }
        }
        frame_line(ui, rect);
        picked
    }
}

/// A small marker: point, radius (units), fill, ring, kind, tooltip.
type Mark<'a> = (&'a Point, f32, Color32, Option<Stroke>, &'a str, String);

/// The StarMap legend (shown outside the Map tab, like the JS).
pub fn star_legend(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        for (c, t) in [
            (pal::STAR, "star"),
            (pal::SYSTEM, "planet / moon (textured)"),
            (pal::QT, "QT visits"),
            (pal::HOTSPOT, "wiki hotspots"),
        ] {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, c);
            ui.label(RichText::new(t).small().color(theme::muted()));
        }
    });
}

// ---------------------------------------------------------------- body

/// What a click on a body map asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyPick {
    Poi(Point),
    Satellite(Point),
}

/// A body's surface: terrain tile, POIs, moons (JS `BodyMap`).
#[derive(Default)]
pub struct BodyLayer {
    load: Load,
    key: String,
    view_lon: f64,
    globe: bool,
}

impl BodyLayer {
    pub fn path(system: &str, body: &str) -> String {
        p(&format!(
            "/locations/map?view=body&system={}&body={}",
            enc(system),
            enc(body)
        ))
    }

    pub fn error(&self) -> Option<&ApiError> {
        self.load.error()
    }

    pub fn reset(&mut self) {
        self.load.reset();
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        mc: &mut MapCx<'_>,
        system: &str,
        body: Option<&str>,
        h: f32,
    ) -> Option<BodyPick> {
        let Some(body) = body.filter(|b| !b.is_empty()) else {
            ui.label(RichText::new("No body selected.").color(theme::muted()));
            return None;
        };
        let key = format!("{system}|{body}");
        if key != self.key {
            self.key = key;
            self.view_lon = 0.0;
        }
        self.load.ensure(mc.remote, &Self::path(system, body));
        self.load.poll();
        if status_line(ui, &self.load, "body") {
            return None;
        }
        let layout = self.load.value().cloned().unwrap_or(Value::Null);
        if !layout["body"].is_object() {
            ui.label(RichText::new(format!("{body} is not in the catalog.")).color(theme::muted()));
            return None;
        }
        ui.horizontal(|ui| {
            if button(
                ui,
                "Terrain map",
                if self.globe {
                    ButtonKind::Ghost
                } else {
                    ButtonKind::Secondary
                },
            )
            .clicked()
            {
                self.globe = false;
            }
            if button(
                ui,
                "Globe",
                if self.globe {
                    ButtonKind::Secondary
                } else {
                    ButtonKind::Ghost
                },
            )
            .clicked()
            {
                self.globe = true;
            }
            ui.label(RichText::new("Drag to turn").small().color(theme::faint()));
        });
        let body_info = &layout["body"];
        let fill =
            model::body_fill_fallback(body_info["type"].as_str(), layout["surfaceStyle"].as_str());
        let ctx = ui.ctx().clone();
        let tex = layout["surfaceTile"]
            .as_str()
            .and_then(|t| mc.tiles.get(&ctx, mc.assets, t));
        let pois = model::points(&layout, "pois");
        let (rect, resp) = stage(ui, h, Sense::drag());
        if resp.dragged() {
            let rate = if self.globe { 0.45 } else { 0.55 };
            self.view_lon = model::wrap_lon(self.view_lon - resp.drag_delta().x as f64 * rate);
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, theme::radius(), pal::DEEP);
        let mut picked = None;
        let name = body_info["name"].as_str().unwrap_or(body).to_string();
        if self.globe {
            let sq = draw::fit_square(rect);
            let u = draw::unit(sq);
            let c = draw::at(sq, 50.0, 50.0);
            let r = 42.0 * u;
            painter.circle_filled(c, r, fill);
            if let Some(t) = tex {
                // Half the equirectangular tile faces the viewer; the view
                // longitude scrolls it (the texture repeats).
                let u0 = (self.view_lon / 360.0) as f32 + 0.25;
                let uv = Rect::from_min_max(Pos2::new(u0, 0.0), Pos2::new(u0 + 0.5, 1.0));
                draw::textured_disk(&painter, c, r, t.id, uv, 0.95);
            }
            painter.circle_stroke(
                c,
                r,
                Stroke::new(
                    (0.5 * u).max(1.0),
                    Color32::from_rgba_unmultiplied(200, 220, 255, 90),
                ),
            );
            for (i, s) in model::points(&layout, "satellites").iter().enumerate() {
                let pc = draw::at(sq, model::to_pct(s.nx), model::to_pct(s.ny));
                painter.circle(
                    pc,
                    1.8 * u,
                    pal::LABEL,
                    Stroke::new((0.25 * u).max(1.0), Color32::WHITE),
                );
                let title = s.title();
                let r = draw::hit(
                    ui,
                    Id::unique(("gc-map-sat", i, &title)),
                    pc,
                    1.8 * u,
                    &title,
                )
                .on_hover_text(format!("{title} (moon, zoom)"));
                if r.clicked() {
                    picked = Some(BodyPick::Satellite(s.clone()));
                }
            }
            for (i, poi) in pois.iter().enumerate() {
                let (Some(lat), Some(lon)) = (poi.latitude, poi.longitude) else {
                    continue;
                };
                let (nx, ny, far) = model::project_globe(lat, lon, self.view_lon);
                if far {
                    continue;
                }
                let pc = draw::at(sq, model::to_pct(Some(nx)), model::to_pct(Some(ny)));
                let pr = if poi.hotspot {
                    1.35
                } else if poi.quantum {
                    1.2
                } else {
                    1.0
                } * u;
                if let Some(pick) = poi_mark(ui, &painter, poi, i, pc, pr, u) {
                    picked = Some(pick);
                }
            }
        } else {
            let map = draw::fit_ratio(rect, 2.0);
            let k = map.width() / 360.0;
            painter.rect_filled(map, 0.0, fill);
            if let Some(t) = tex {
                let shift = (self.view_lon.rem_euclid(360.0) / 360.0) as f32;
                let uv = Rect::from_min_max(Pos2::new(shift, 0.0), Pos2::new(shift + 1.0, 1.0));
                painter.image(t.id, map, uv, with_alpha(Color32::WHITE, 0.98));
            }
            let grid = Stroke::new((0.4 * k).max(1.0), with_alpha(Color32::WHITE, 0.08));
            for lon in [-120.0f32, -60.0, 0.0, 60.0, 120.0] {
                let x = map.left() + (lon + 180.0) * k;
                painter.line_segment([Pos2::new(x, map.top()), Pos2::new(x, map.bottom())], grid);
            }
            for lat in [-60.0f32, -30.0, 0.0, 30.0, 60.0] {
                let y = map.top() + (90.0 - lat) * k;
                painter.line_segment([Pos2::new(map.left(), y), Pos2::new(map.right(), y)], grid);
            }
            for (i, poi) in pois.iter().enumerate() {
                let (Some(lat), Some(lon)) = (poi.latitude, poi.longitude) else {
                    continue;
                };
                let (nx, ny) = model::project_equirect(lat, lon, self.view_lon);
                let pc = Pos2::new(
                    map.left() + nx as f32 * map.width(),
                    map.top() + ny as f32 * map.height(),
                );
                let pr = if poi.hotspot {
                    2.0
                } else if poi.quantum {
                    1.7
                } else {
                    1.4
                } * k;
                if let Some(pick) = poi_mark(ui, &painter, poi, i, pc, pr, k) {
                    picked = Some(pick);
                }
            }
        }
        frame_line(ui, rect);
        let pois_n = pois.len();
        let mut meta = vec![name];
        if let Some(d) = body_info["designation"].as_str() {
            meta.push(d.to_string());
        }
        if let Some(t) = layout["terrainSlug"]
            .as_str()
            .or(layout["surfaceStyle"].as_str())
        {
            meta.push(t.to_string());
        }
        if let Some(m) = body_info["radiusMeters"].as_f64() {
            meta.push(format!("r {} km", (m / 1000.0).round()));
        }
        meta.push(format!(
            "{pois_n} POI{}",
            if pois_n == 1 { "" } else { "s" }
        ));
        ui.label(
            RichText::new(meta.join(" · "))
                .small()
                .color(theme::muted()),
        );
        if let Some(credit) = layout["coordsCredit"].as_str() {
            ui.label(RichText::new(credit).small().color(theme::faint()));
        }
        picked
    }
}

fn poi_mark(
    ui: &mut Ui,
    painter: &egui::Painter,
    poi: &Point,
    i: usize,
    c: Pos2,
    r: f32,
    k: f32,
) -> Option<BodyPick> {
    let fill = if poi.hotspot {
        pal::HOTSPOT
    } else if poi.quantum {
        pal::LOCATION
    } else {
        pal::QT
    };
    painter.circle(c, r, fill, Stroke::new((0.3 * k).max(1.0), pal::CANVAS));
    let title = poi.title();
    let mut tip = format!("{title} · {}", poi.kind_type.as_deref().unwrap_or("POI"));
    if let (Some(la), Some(lo)) = (poi.latitude, poi.longitude) {
        tip.push_str(&format!(" · {la:.2}°, {lo:.2}°"));
    }
    let resp =
        draw::hit(ui, Id::unique(("gc-map-poi", i, &title)), c, r, &title).on_hover_text(tip);
    resp.clicked().then(|| BodyPick::Poi(poi.clone()))
}

// ---------------------------------------------------------------- browser

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    Galaxy,
    System,
    Body,
}

/// Where the map is looking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    pub scale: Scale,
    pub system: String,
    pub body: Option<String>,
    pub body_name: Option<String>,
}

impl Default for Focus {
    fn default() -> Self {
        Focus {
            scale: Scale::Galaxy,
            system: "STANTON".into(),
            body: None,
            body_name: None,
        }
    }
}

/// The map browser (JS `UniverseMap`): breadcrumb, zoom out, hotspots
/// toggle and the active layer. Owns its tile cache.
pub struct UniverseMap {
    pub focus: Focus,
    galaxy: GalaxyLayer,
    star: StarMap,
    body: BodyLayer,
    tiles: TileCache,
    assets: Arc<MapAssets>,
}

impl UniverseMap {
    pub fn new(assets: Arc<MapAssets>) -> Self {
        UniverseMap {
            focus: Focus::default(),
            galaxy: GalaxyLayer::default(),
            star: StarMap::new("STANTON"),
            body: BodyLayer::default(),
            tiles: TileCache::default(),
            assets,
        }
    }

    pub fn go_galaxy(&mut self) {
        self.focus.scale = Scale::Galaxy;
        self.focus.body = None;
        self.focus.body_name = None;
    }

    pub fn go_system(&mut self, code: &str) {
        let code = if code.trim().is_empty() {
            self.focus.system.clone()
        } else {
            code.trim().to_ascii_uppercase()
        };
        self.focus = Focus {
            scale: Scale::System,
            system: code,
            body: None,
            body_name: None,
        };
    }

    pub fn go_body(&mut self, code: &str, name: &str) {
        self.focus.scale = Scale::Body;
        self.focus.body = Some(code.to_string());
        self.focus.body_name = Some(name.to_string());
    }

    pub fn zoom_out(&mut self) {
        match self.focus.scale {
            Scale::Body => {
                let s = self.focus.system.clone();
                self.go_system(&s);
            }
            Scale::System => self.go_galaxy(),
            Scale::Galaxy => {}
        }
    }

    /// True when the active layer's last answer said "no sidecar".
    pub fn offline(&self) -> bool {
        let e = match self.focus.scale {
            Scale::Galaxy => self.galaxy.error(),
            Scale::System => self.star.error(),
            Scale::Body => self.body.error(),
        };
        e.is_some_and(is_offline)
    }

    /// Forget every layer's answer so the next frame fetches again.
    pub fn retry(&mut self) {
        self.galaxy.reset();
        self.star.reset();
        self.body.reset();
    }

    fn hint(&self) -> String {
        let (here, hint) = match self.focus.scale {
            Scale::Galaxy => ("Universe".to_string(), "Click a system to zoom into its star map."),
            Scale::Body => (
                self.focus
                    .body_name
                    .clone()
                    .or_else(|| self.focus.body.clone())
                    .unwrap_or_else(|| "Surface".into()),
                "Click a POI for its page · click a moon (Globe) to zoom · Zoom out returns to the system.",
            ),
            Scale::System => (
                self.focus.system.clone(),
                "Click a star, planet, or moon to zoom to its surface. Each body has its own terrain map for POIs.",
            ),
        };
        format!("{here} · {hint}")
    }

    /// Draw; returns a location token to open (`/locations/<token>`).
    pub fn show(&mut self, ui: &mut Ui, remote: &Remote, h: f32) -> Option<String> {
        let mut open = None;
        // Bar: breadcrumb and actions.
        ui.horizontal_wrapped(|ui| {
            let f = self.focus.clone();
            if f.scale == Scale::Galaxy {
                ui.label(RichText::new("Universe").strong().color(theme::ink()));
            } else if ui.link("Universe").clicked() {
                self.go_galaxy();
            }
            if f.scale != Scale::Galaxy {
                ui.label(RichText::new("›").color(theme::faint()));
                if f.scale == Scale::System {
                    ui.label(RichText::new(&f.system).strong().color(theme::ink()));
                } else if ui.link(&f.system).clicked() {
                    self.go_system(&f.system);
                }
            }
            if f.scale == Scale::Body {
                ui.label(RichText::new("›").color(theme::faint()));
                let n = f.body_name.or(f.body).unwrap_or_else(|| "Surface".into());
                ui.label(RichText::new(n).strong().color(theme::ink()));
            }
            ui.add_space(12.0);
            let can_out = f.scale != Scale::Galaxy;
            let out = ui.add_enabled_ui(can_out, |ui| button(ui, "Zoom out", ButtonKind::Ghost));
            if out.inner.clicked() {
                self.zoom_out();
            }
            button(ui, "2D", ButtonKind::Secondary);
            ui.add_enabled_ui(false, |ui| button(ui, "3D", ButtonKind::Ghost))
                .response
                .on_disabled_hover_text("The 3D explorer is not in the native app yet.");
            if f.scale == Scale::System {
                ui.checkbox(&mut self.star.hotspots, "Hotspots");
            }
        });
        let manifest = self.assets.manifest(remote);
        let mut mc = MapCx {
            remote,
            assets: &self.assets,
            tiles: &mut self.tiles,
            manifest: manifest.as_ref(),
        };
        match self.focus.scale {
            Scale::Galaxy => {
                let sel = self.focus.system.clone();
                if let Some(code) = self.galaxy.show(ui, &mut mc, &sel, h) {
                    self.go_system(&code);
                }
            }
            Scale::System => {
                self.star.system = self.focus.system.clone();
                if let Some(pt) = self.star.show(ui, &mut mc, h) {
                    if pt.kind.as_deref() == Some("body") || model::is_zoomable_body(&pt) {
                        let code = pt
                            .code
                            .clone()
                            .or_else(|| pt.token().map(str::to_string))
                            .unwrap_or_default();
                        let name = pt.name.clone().unwrap_or_else(|| code.clone());
                        self.go_body(&code, &name);
                    } else {
                        open = pt.token().map(str::to_string);
                    }
                }
            }
            Scale::Body => {
                let system = self.focus.system.clone();
                let body = self.focus.body.clone();
                match self.body.show(ui, &mut mc, &system, body.as_deref(), h) {
                    Some(BodyPick::Poi(pt)) => open = pt.token().map(str::to_string),
                    Some(BodyPick::Satellite(s)) => {
                        let code = s
                            .code
                            .clone()
                            .or_else(|| s.token().map(str::to_string))
                            .unwrap_or_default();
                        let name = s.name.clone().unwrap_or_else(|| code.clone());
                        self.go_body(&code, &name);
                    }
                    None => {}
                }
            }
        }
        ui.label(RichText::new(self.hint()).small().color(theme::muted()));
        open
    }
}
