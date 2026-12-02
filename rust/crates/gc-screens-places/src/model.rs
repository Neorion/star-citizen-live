//! Payload shapes of the sidecar's catalog routes and the pure helpers the
//! JS map components use (projection, point matching, colours, the
//! procedural starfield). Ported from `components/{StarMap,BodyMap,
//! UniverseMap,MapPage}.js` and `functions/proceduralStarfield.js`.

use egui::Color32;
use serde::Deserialize;
use serde_json::Value;

/// One catalog location (`GET P/locations` rows, `LocationRecord.location`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Location {
    pub slug: String,
    pub name: Option<String>,
    pub system: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub parent: Option<String>,
    pub classification: Option<String>,
    pub tag: Option<String>,
    pub hotspot: bool,
    pub quantum: bool,
}

impl Location {
    pub fn label(&self) -> &str {
        self.name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.slug)
    }
}

/// A plotted point on any of the three maps (bodies, locations, hotspots,
/// destinations, galaxy systems, POIs, satellites). Every field is
/// optional; the JS reads them loosely.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Point {
    pub slug: Option<String>,
    pub name: Option<String>,
    pub code: Option<String>,
    pub token: Option<String>,
    pub label: Option<String>,
    #[serde(rename = "type")]
    pub kind_type: Option<String>,
    pub kind: Option<String>,
    pub nx: Option<f64>,
    pub ny: Option<f64>,
    pub r: Option<f64>,
    pub surface_style: Option<String>,
    pub surface_tile: Option<String>,
    pub aliases: Vec<String>,
    pub hotspot: bool,
    pub quantum: bool,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub count: Option<f64>,
    pub system: Option<String>,
    pub parent: Option<String>,
}

impl Point {
    /// What the JS shows in a `<title>`: name, else code/slug/token.
    pub fn title(&self) -> String {
        first(&[&self.name, &self.label, &self.code, &self.slug, &self.token])
            .unwrap_or("?")
            .to_string()
    }
    /// The token a selection navigates with (`slug || token || name || code`).
    pub fn token(&self) -> Option<&str> {
        first(&[&self.slug, &self.token, &self.name, &self.code])
    }
    pub fn type_upper(&self) -> String {
        self.kind_type.as_deref().unwrap_or("").to_ascii_uppercase()
    }
}

fn first<'a>(opts: &[&'a Option<String>]) -> Option<&'a str> {
    opts.iter()
        .filter_map(|o| o.as_deref())
        .map(str::trim)
        .find(|s| !s.is_empty())
}

/// The points under `key`, skipping rows that do not parse.
pub fn points(v: &Value, key: &str) -> Vec<Point> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| serde_json::from_value(p.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Rows of `GET P/locations` (`data` already unwrapped).
pub fn locations(v: &Value) -> Vec<Location> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| serde_json::from_value::<Location>(p.clone()).ok())
                .filter(|l| !l.slug.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Galaxy jump edge.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Edge {
    pub from: Option<String>,
    pub to: Option<String>,
    pub label: Option<String>,
    pub x1: Option<f64>,
    pub y1: Option<f64>,
    pub x2: Option<f64>,
    pub y2: Option<f64>,
}

pub fn edges(v: &Value) -> Vec<Edge> {
    v.get("edges")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| serde_json::from_value(p.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// JS `toPct`: a 0..1 coordinate to 4..96 percent; 50 when missing.
pub fn to_pct(n: Option<f64>) -> f32 {
    match n {
        Some(v) if v.is_finite() => (v * 100.0).clamp(4.0, 96.0) as f32,
        _ => 50.0,
    }
}

/// Longitude into (-180, 180].
pub fn wrap_lon(lon: f64) -> f64 {
    let mut v = if lon.is_finite() { lon } else { 0.0 };
    v = (v + 180.0).rem_euclid(360.0) - 180.0;
    if v <= -180.0 {
        v += 360.0;
    }
    v
}

/// Equirectangular: lon -180..180 to x 0..1, lat -90..90 to y 1..0.
pub fn project_equirect(lat: f64, lon: f64, view_lon: f64) -> (f64, f64) {
    let lon_v = wrap_lon(lon - view_lon);
    let lat_v = lat.clamp(-90.0, 90.0);
    ((lon_v + 180.0) / 360.0, (90.0 - lat_v) / 180.0)
}

/// Orthographic globe of radius 0.42 centred at (0.5, 0.5). Returns
/// `(nx, ny, far_side)`; far-side points are mirrored like the JS.
pub fn project_globe(lat: f64, lon: f64, view_lon: f64) -> (f64, f64, bool) {
    let lat_r = lat.to_radians();
    let lon_r = (lon - view_lon).to_radians();
    let x = lat_r.cos() * lon_r.sin();
    let y = lat_r.sin();
    let z = lat_r.cos() * lon_r.cos();
    let scale = 0.42;
    if z >= -0.05 {
        return (0.5 + x * scale, 0.5 - y * scale, false);
    }
    let lon_r2 = (lon + 180.0 - view_lon).to_radians();
    (
        0.5 + lat_r.cos() * lon_r2.sin() * scale,
        0.5 - y * scale,
        true,
    )
}

/// MapPage `systemCodeFromLoc`: STANTON, PYRO or NYX from a location's
/// system, else the fallback.
pub fn system_code_from_loc(system: Option<&str>, fallback: &str) -> String {
    let raw = system.unwrap_or(fallback).trim();
    let lower = raw.to_ascii_lowercase();
    let base = lower
        .strip_suffix("system")
        .map(str::trim)
        .unwrap_or(&lower);
    let code = base.to_ascii_uppercase();
    match code.as_str() {
        "STANTON" | "PYRO" | "NYX" => code,
        _ => fallback.to_string(),
    }
}

/// UniverseMap `isZoomableBody`.
pub fn is_zoomable_body(p: &Point) -> bool {
    let t = p
        .kind_type
        .as_deref()
        .or(p.kind.as_deref())
        .unwrap_or("")
        .to_ascii_uppercase();
    matches!(
        t.as_str(),
        "STAR" | "PLANET" | "SATELLITE" | "MOON" | "BODY"
    )
}

/// StarMap `isOrbital`.
pub fn is_orbital(p: &Point) -> bool {
    matches!(
        p.type_upper().as_str(),
        "STAR" | "PLANET" | "SATELLITE" | "MOON"
    )
}

/// True for catalog types the Map tab zooms into (`/Planet|Moon|Star/i`).
pub fn is_body_type(t: Option<&str>) -> bool {
    let t = t.unwrap_or("").to_ascii_lowercase();
    t.contains("planet") || t.contains("moon") || t.contains("star")
}

/// JS `slugish`.
pub fn slugish(v: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in v.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    out
}

/// StarMap `tokenKeys`.
pub fn token_keys(token: &str) -> Vec<String> {
    let raw = token.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let mut out = vec![raw.to_lowercase(), slugish(raw)];
    // rs_ext_<code>-leo<n> / rs_ext_<code>_leo<n>
    let lower = raw.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("rs_ext_") {
        for sep in ["-leo", "_leo"] {
            if let Some((code, n)) = rest.split_once(sep) {
                let ok_code = !code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric());
                let ok_n = !n.is_empty() && n.chars().all(|c| c.is_ascii_digit());
                if ok_code && ok_n {
                    out.push(format!("{code}-l{n}"));
                    out.push(format!("{code}_l{n}"));
                    out.push(format!("{code} l{n}"));
                    break;
                }
            }
        }
    }
    out.dedup();
    out
}

fn point_keys(p: &Point) -> Vec<String> {
    let mut out = Vec::new();
    let vals = [&p.slug, &p.name, &p.code, &p.token, &p.label];
    for v in vals.into_iter().flatten().chain(p.aliases.iter()) {
        if !v.is_empty() {
            out.push(v.to_lowercase());
            out.push(slugish(v));
        }
    }
    out
}

/// StarMap `matchPoint`: the first point any of whose keys equals any key
/// of `token`.
pub fn match_point<'a>(lookup: &'a [Point], token: &str) -> Option<&'a Point> {
    let keys = token_keys(token);
    if keys.is_empty() {
        return None;
    }
    lookup.iter().find(|p| {
        let have = point_keys(p);
        keys.iter().any(|k| have.contains(k))
    })
}

/// StarMap `fillForBody`.
pub fn fill_for_body(p: &Point) -> Color32 {
    let style = p.surface_style.as_deref().unwrap_or("").to_lowercase();
    let t = p.type_upper();
    if t == "STAR" || style == "star" {
        return Color32::from_rgb(0xf5, 0xd7, 0x6e);
    }
    match style.as_str() {
        "ice" => Color32::from_rgb(0xa8, 0xc4, 0xd8),
        "gas" => Color32::from_rgb(0xc8, 0x78, 0x40),
        "volcanic" => Color32::from_rgb(0x5a, 0x20, 0x18),
        "industrial" => Color32::from_rgb(0x6a, 0x70, 0x80),
        "arid" => Color32::from_rgb(0xc4, 0xa4, 0x6a),
        _ if t == "PLANET" => Color32::from_rgb(0x6e, 0xa8, 0xfe),
        _ => Color32::from_rgb(0x9a, 0xa3, 0xb2),
    }
}

/// BodyMap terrain fill when the tile is missing.
pub fn body_fill_fallback(body_type: Option<&str>, style: Option<&str>) -> Color32 {
    if body_type.unwrap_or("").eq_ignore_ascii_case("STAR") {
        return Color32::from_rgb(0xf5, 0xd7, 0x6e);
    }
    match style.unwrap_or("") {
        "ice" => Color32::from_rgb(0xa8, 0xc4, 0xd8),
        "gas" => Color32::from_rgb(0xc8, 0x78, 0x40),
        "volcanic" => Color32::from_rgb(0x5a, 0x20, 0x18),
        "industrial" => Color32::from_rgb(0x6a, 0x70, 0x80),
        _ => Color32::from_rgb(0x6a, 0x4a, 0x32),
    }
}

/// Map palette (hex values from the JS components).
pub mod pal {
    use egui::Color32;
    pub const CANVAS: Color32 = Color32::from_rgb(0x0b, 0x0e, 0x14);
    pub const DEEP: Color32 = Color32::from_rgb(0x05, 0x07, 0x0c);
    pub const GALAXY_TINT: Color32 = Color32::from_rgb(0x08, 0x0a, 0x12);
    pub const STAR: Color32 = Color32::from_rgb(0xf5, 0xd7, 0x6e);
    pub const SYSTEM: Color32 = Color32::from_rgb(0x6e, 0xa8, 0xfe);
    pub const LOCATION: Color32 = Color32::from_rgb(0x58, 0xa6, 0xff);
    pub const HOTSPOT: Color32 = Color32::from_rgb(0xd2, 0x99, 0x22);
    pub const QT: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
    pub const QT_RING: Color32 = Color32::from_rgb(0x1a, 0x7f, 0x37);
    pub const MEMBER: Color32 = Color32::from_rgb(0xf7, 0x81, 0x66);
    pub const LABEL: Color32 = Color32::from_rgb(0xc8, 0xd0, 0xe0);
    pub const EDGE: Color32 = Color32::from_rgba_premultiplied(54, 72, 99, 115);
    pub const STARDUST: Color32 = Color32::from_rgb(0xe8, 0xee, 0xf8);
}

/// Background colours and tile paths for a system (JS `coloursForSystem`).
#[derive(Debug, Clone, PartialEq)]
pub struct SystemColours {
    pub tint: String,
    pub nebula: String,
    pub starfield: Option<String>,
    pub nebula_path: Option<String>,
}

pub fn colours_for_system(code: &str, manifest: Option<&Value>) -> SystemColours {
    let code = code.to_ascii_uppercase();
    let empty = Value::Null;
    let m = manifest.unwrap_or(&empty);
    let defaults = &m["defaults"];
    let sys = &m["systems"][code.as_str()];
    let get = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    SystemColours {
        tint: get(sys, "tint")
            .or_else(|| get(defaults, "tint"))
            .unwrap_or_else(|| "#0b0e14".into()),
        nebula: get(sys, "nebulaTint").unwrap_or_else(|| {
            match code.as_str() {
                "PYRO" => "#5a2040",
                "NYX" => "#204030",
                _ => "#1a3050",
            }
            .into()
        }),
        starfield: get(sys, "starfield").or_else(|| get(defaults, "starfield")),
        nebula_path: get(sys, "nebula").or_else(|| get(defaults, "nebula")),
    }
}

/// JS `hashSeed` (FNV-1a over UTF-16 code units).
pub fn hash_seed(s: &str) -> u32 {
    let s = if s.is_empty() { "space" } else { s };
    let mut h: u32 = 2_166_136_261;
    for c in s.encode_utf16() {
        h ^= c as u32;
        h = h.wrapping_mul(16_777_619);
    }
    h
}

/// JS `mulberry32`.
pub struct Mulberry32(u32);

impl Mulberry32 {
    pub fn new(seed: u32) -> Self {
        Mulberry32(if seed == 0 { 1 } else { seed })
    }
    pub fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let t = self.0;
        let mut r = (t ^ (t >> 15)).wrapping_mul(1 | t);
        r ^= r.wrapping_add((r ^ (r >> 7)).wrapping_mul(61 | r));
        ((r ^ (r >> 14)) as f64 / 4_294_967_296.0) as f32
    }
}

/// One procedural backdrop element in 0..1 space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speck {
    /// Soft nebula ellipse: centre, radii, opacity.
    Blob {
        x: f32,
        y: f32,
        rx: f32,
        ry: f32,
        a: f32,
    },
    /// Star: centre, radius (fraction of a 480 px tile), opacity.
    Star { x: f32, y: f32, r: f32, a: f32 },
}

/// The same backdrop as JS `buildStarfieldDataUrl` at 480x480, in 0..1
/// coordinates: four nebula blobs then `stars` stars.
pub fn starfield(seed: &str, stars: usize) -> Vec<Speck> {
    let w = 480.0f32;
    let mut rand = Mulberry32::new(hash_seed(seed));
    let mut out = Vec::with_capacity(stars + 4);
    for _ in 0..4 {
        let x = (rand.next_f32() * w).round() / w;
        let y = (rand.next_f32() * w).round() / w;
        let rx = (40.0 + rand.next_f32() * (w * 0.35)).round() / w;
        let ry = (30.0 + rand.next_f32() * (w * 0.3)).round() / w;
        let a = 0.18 + rand.next_f32() * 0.28;
        out.push(Speck::Blob { x, y, rx, ry, a });
    }
    for _ in 0..stars.clamp(40, 400) {
        let x = rand.next_f32();
        let y = rand.next_f32();
        let r = (0.3 + rand.next_f32() * 1.4) / w;
        let a = 0.35 + rand.next_f32() * 0.65;
        out.push(Speck::Star { x, y, r, a });
    }
    out
}

/// A tile path from a layout or the manifest, if it is one the sidecar
/// would serve (mirror of `functions/mapStaticAssets.js` allowlist): no
/// `..`, no absolute or backslash paths, only the known tiles and
/// `tiles/bodies/<slug>.png`.
pub fn safe_tile(rel: &str) -> Option<&str> {
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') || rel.contains(':') {
        return None;
    }
    const FIXED: &[&str] = &[
        "tiles/starfield-01.png",
        "tiles/starfield-02.png",
        "tiles/nebula-blue-01.png",
        "tiles/nebula-purple-01.png",
        "tiles/nebula-green-01.png",
        "tiles/surface-rocky.png",
        "tiles/surface-ice.png",
        "tiles/surface-gas.png",
        "tiles/surface-arid.png",
        "tiles/surface-volcanic.png",
        "tiles/surface-industrial.png",
        "tiles/surface-star.png",
    ];
    if FIXED.contains(&rel) {
        return Some(rel);
    }
    let slug = rel.strip_prefix("tiles/bodies/")?.strip_suffix(".png")?;
    let mut chars = slug.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    (first_ok && rest_ok).then_some(rel)
}
