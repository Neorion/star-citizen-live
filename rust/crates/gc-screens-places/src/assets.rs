//! Map backgrounds: `assets/map/manifest.json` and the PNG tiles.
//!
//! Where they come from:
//! - **Tiles** are read from the JS app folder on disk
//!   (`<app>/assets/map/tiles/...`) and decoded on one worker thread. They
//!   cannot come through [`gc_screen::Remote`]: it decodes every answer as
//!   JSON or lossy UTF-8 text, which would corrupt PNG bytes. Verified:
//!   tests decode this repo's real `assets/map` tiles into textures.
//! - **The manifest** is read from the same folder when it is there
//!   (verified by test), else fetched once from the sidecar at
//!   `/assets/map/manifest.json` (verified against a fake sidecar). That
//!   the real sidecar answers it is inferred from reading the JS: in
//!   `SC_MODE=sidecar` LiveRelay passes `sidecarGate` (loopback + token)
//!   and then `functions/mapStaticAssets.js` serves the file; not run here.
//!   When neither works the JS defaults apply (`coloursForSystem` with an
//!   empty manifest) and the procedural starfield is drawn without tiles.
//!
//! The folder is found like gc-bridge finds the sidecar's JS tree:
//! `GC_MAP_ASSETS_DIR` (the `assets/map` folder itself), then
//! `GC_SIDECAR_APP_DIR` + `assets/map`, then the nearest ancestor of the
//! executable or of the working directory that holds
//! `assets/map/manifest.json`, itself or in its `app` folder (the installed
//! layout: `<install>/app/assets/map`, unit-tested here; a real install is
//! exercised by the `windows-msi` CI job's self-check).

use crate::model::safe_tile;
use crate::util::Load;
use egui::{ColorImage, TextureHandle, TextureOptions};
use gc_screen::Remote;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// Route of the manifest on the sidecar.
pub const MANIFEST_ROUTE: &str = "/assets/map/manifest.json";
/// Longest side a decoded tile keeps (body tiles are equirectangular).
const MAX_TILE: u32 = 1024;

/// Where the map assets live; shared by every map widget.
pub struct MapAssets {
    root: Option<PathBuf>,
    manifest: Mutex<ManifestState>,
}

#[derive(Default)]
enum ManifestState {
    #[default]
    Unknown,
    Fetching(Box<Load>),
    Ready(Option<Value>),
}

impl MapAssets {
    /// Find the folder as described in the module docs.
    pub fn discover() -> Arc<Self> {
        Arc::new(MapAssets {
            root: find_root(),
            manifest: Mutex::new(ManifestState::Unknown),
        })
    }

    /// Use this `assets/map` folder (tests, or a shell that knows it).
    pub fn at(dir: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(MapAssets {
            root: Some(dir.into()),
            manifest: Mutex::new(ManifestState::Unknown),
        })
    }

    /// No local folder: tiles are skipped (flat colours and the procedural
    /// starfield are drawn instead) and the manifest comes from the sidecar.
    pub fn none() -> Arc<Self> {
        Arc::new(MapAssets {
            root: None,
            manifest: Mutex::new(ManifestState::Unknown),
        })
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The manifest once known (`None` while it loads or when it is
    /// missing; callers then use the JS defaults). Never blocks on the
    /// network; the local file is about 2 KB and read once.
    pub fn manifest(&self, remote: &Remote) -> Option<Value> {
        let mut st = self.manifest.lock().ok()?;
        if let ManifestState::Unknown = *st {
            let local = self
                .root
                .as_ref()
                .and_then(|r| std::fs::read(r.join("manifest.json")).ok())
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .filter(Value::is_object);
            *st = match local {
                Some(v) => ManifestState::Ready(Some(v)),
                None if remote.is_offline() => ManifestState::Ready(None),
                None => {
                    let mut l = Box::<Load>::default();
                    l.ensure(remote, MANIFEST_ROUTE);
                    ManifestState::Fetching(l)
                }
            };
        }
        if let ManifestState::Fetching(l) = &mut *st {
            if l.poll() {
                let v = l.value().filter(|v| v.is_object()).cloned();
                *st = ManifestState::Ready(v);
            }
        }
        match &*st {
            ManifestState::Ready(v) => v.clone(),
            _ => None,
        }
    }
}

fn has_manifest(dir: &Path) -> bool {
    dir.join("manifest.json").is_file()
}

fn find_root() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("GC_MAP_ASSETS_DIR").map(PathBuf::from) {
        if has_manifest(&d) {
            return Some(d);
        }
    }
    if let Some(d) = std::env::var_os("GC_SIDECAR_APP_DIR").map(PathBuf::from) {
        let m = d.join("assets").join("map");
        if has_manifest(&m) {
            return Some(m);
        }
    }
    let starts = [
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf)),
        std::env::current_dir().ok(),
    ];
    find_in_ancestors(starts.into_iter().flatten())
}

/// The nearest ancestor of each start holding `assets/map/manifest.json`,
/// itself or in its `app` folder (the installed layout, gc-bridge's
/// `BUNDLED_APP_DIR`: `<install>/app/assets/map`).
fn find_in_ancestors(starts: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    for start in starts {
        for dir in start.ancestors() {
            for base in [dir.to_path_buf(), dir.join("app")] {
                let m = base.join("assets").join("map");
                if has_manifest(&m) {
                    return Some(m);
                }
            }
        }
    }
    None
}

/// A loaded tile: its texture and width / height.
#[derive(Debug, Clone, Copy)]
pub struct TileTex {
    pub id: egui::TextureId,
    pub aspect: f32,
}

enum Tile {
    Loading,
    Ready(TextureHandle),
    Missing,
}

type Decoded = (String, Option<ColorImage>);

/// Decoded tiles for one widget (textures belong to one egui context).
/// The decoder thread starts on the first tile asked for and ends with the
/// cache.
#[derive(Default)]
pub struct TileCache {
    tiles: HashMap<String, Tile>,
    jobs: Option<Sender<(String, PathBuf)>>,
    done: Option<Receiver<Decoded>>,
}

impl TileCache {
    /// The texture for `rel` (a manifest or layout path such as
    /// `tiles/bodies/hurston.png`), queueing it when new. `None` while it
    /// loads, when it is missing, or with no assets folder.
    pub fn get(&mut self, ctx: &egui::Context, assets: &MapAssets, rel: &str) -> Option<TileTex> {
        self.collect(ctx);
        let rel = safe_tile(rel)?;
        if let Some(t) = self.tiles.get(rel) {
            return match t {
                Tile::Ready(h) => {
                    let sz = h.resolution_vec2();
                    Some(TileTex {
                        id: h.id(),
                        aspect: sz.x / sz.y.max(1.0),
                    })
                }
                _ => None,
            };
        }
        let root = assets.root()?;
        if self.jobs.is_none() {
            self.start(ctx);
        }
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|j| j.send((rel.to_string(), root.join(rel))).is_ok());
        self.tiles.insert(
            rel.to_string(),
            if sent { Tile::Loading } else { Tile::Missing },
        );
        None
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (tx, jobs) = mpsc::channel::<(String, PathBuf)>();
        let (done_tx, done) = mpsc::channel::<Decoded>();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("gc-map-tiles".into())
            .spawn(move || {
                while let Ok((key, path)) = jobs.recv() {
                    let img = decode_png(&path, MAX_TILE);
                    if done_tx.send((key, img)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        if spawned.is_ok() {
            self.jobs = Some(tx);
            self.done = Some(done);
        }
    }

    fn collect(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.done else { return };
        while let Ok((key, img)) = rx.try_recv() {
            let t = match img {
                Some(img) => Tile::Ready(ctx.load_texture(
                    format!("gc-map-{key}"),
                    img,
                    TextureOptions::LINEAR_REPEAT,
                )),
                None => Tile::Missing,
            };
            self.tiles.insert(key, t);
        }
    }

    /// True while any tile is still decoding (tests).
    pub fn busy(&self) -> bool {
        self.tiles.values().any(|t| matches!(t, Tile::Loading))
    }
}

/// Read and decode one PNG, shrinking it to `max` on its longest side.
pub fn decode_png(path: &Path, max: u32) -> Option<ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?;
    let img = if img.width() > max || img.height() > max {
        img.thumbnail(max, max)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("manifest.json"), b"{}").unwrap();
    }

    #[test]
    fn finds_map_assets_in_the_installed_layout() {
        // <install>/gc-app.exe and <install>/app/assets/map/manifest.json
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("GoonCitizen-rs");
        std::fs::create_dir_all(&install).unwrap();
        assert_eq!(find_in_ancestors([install.clone()]), None);
        let m = install.join("app").join("assets").join("map");
        manifest(&m);
        assert_eq!(find_in_ancestors([install]), Some(m));
    }

    #[test]
    fn finds_map_assets_above_the_exe_in_a_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let m = repo.join("assets").join("map");
        manifest(&m);
        let exe_dir = repo.join("rust").join("target").join("debug");
        std::fs::create_dir_all(&exe_dir).unwrap();
        assert_eq!(find_in_ancestors([exe_dir]), Some(m));
    }
}
