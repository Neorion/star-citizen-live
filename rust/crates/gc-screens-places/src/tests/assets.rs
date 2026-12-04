//! Map assets: the repo's real manifest and tiles, a temp folder, the
//! sidecar fallback for the manifest.

use super::*;
use crate::assets::{decode_png, MapAssets, TileCache};
use std::path::PathBuf;

/// `assets/map` of the JS app in this repo (the sidecar's tree).
fn repo_map_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../assets/map")
}

fn wait_tile(ctx: &egui::Context, cache: &mut TileCache, assets: &MapAssets, rel: &str) -> bool {
    for _ in 0..300 {
        if cache.get(ctx, assets, rel).is_some() {
            return true;
        }
        if !cache.busy() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn repo_manifest_and_tiles_load_from_the_app_folder() {
    let dir = repo_map_dir();
    if !dir.join("manifest.json").is_file() {
        eprintln!("skipped: no assets/map in this checkout");
        return;
    }
    let assets = MapAssets::at(&dir);
    let m = assets.manifest(&Remote::offline()).expect("local manifest");
    assert_eq!(m["projection"], "equirectangular");
    let rel = m["systems"]["STANTON"]["starfield"].as_str().unwrap();
    let ctx = egui::Context::default();
    let mut cache = TileCache::default();
    assert!(wait_tile(&ctx, &mut cache, &assets, rel), "starfield tile");
    assert!(wait_tile(
        &ctx,
        &mut cache,
        &assets,
        "tiles/bodies/hurston.png"
    ));
    let img = decode_png(&dir.join("tiles/bodies/hurston.png"), 1024).unwrap();
    assert_eq!(
        img.resolution()[0],
        img.resolution()[1] * 2,
        "equirectangular"
    );
}

#[test]
fn tiles_from_a_folder_and_missing_tiles() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("tiles/bodies")).unwrap();
    image::RgbaImage::from_pixel(8, 4, image::Rgba([10, 20, 30, 255]))
        .save(dir.path().join("tiles/bodies/testbody.png"))
        .unwrap();
    std::fs::write(
        dir.path().join("manifest.json"),
        br##"{"defaults":{"tint":"#101010"}}"##,
    )
    .unwrap();
    let assets = MapAssets::at(dir.path());
    let ctx = egui::Context::default();
    let mut cache = TileCache::default();
    assert!(wait_tile(
        &ctx,
        &mut cache,
        &assets,
        "tiles/bodies/testbody.png"
    ));
    let t = cache
        .get(&ctx, &assets, "tiles/bodies/testbody.png")
        .unwrap();
    assert!((t.aspect - 2.0).abs() < 1e-3);
    assert!(!wait_tile(
        &ctx,
        &mut cache,
        &assets,
        "tiles/bodies/absent.png"
    ));
    // Paths outside the allowlist are never read.
    assert!(cache.get(&ctx, &assets, "../secret.png").is_none());
    assert!(cache.get(&ctx, &assets, "tiles/other.png").is_none());
    assert_eq!(
        assets.manifest(&Remote::offline()).unwrap()["defaults"]["tint"],
        "#101010"
    );
}

#[test]
fn no_folder_means_no_tiles_and_the_manifest_from_the_sidecar() {
    let assets = MapAssets::none();
    let ctx = egui::Context::default();
    let mut cache = TileCache::default();
    assert!(cache.get(&ctx, &assets, "tiles/starfield-01.png").is_none());
    assert!(!cache.busy());
    assert!(assets.manifest(&Remote::offline()).is_none());

    let fake = FakeTransport::new();
    fake.on(
        "GET /assets/map/manifest.json",
        200,
        json!({"systems": {"PYRO": {"tint": "#3a1020"}}}),
    );
    let remote = fake.remote();
    let assets = MapAssets::none();
    let mut got = None;
    for _ in 0..300 {
        got = assets.manifest(&remote);
        if got.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(got.unwrap()["systems"]["PYRO"]["tint"], "#3a1020");
    assert_eq!(fake.requests().len(), 1, "fetched once");
    let _ = assets.manifest(&remote);
    assert_eq!(fake.requests().len(), 1);
}
