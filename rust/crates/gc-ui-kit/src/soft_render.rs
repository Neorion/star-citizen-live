//! A CPU renderer for egui_kittest, for looking at screens on machines with no GPU (CI
//! containers). It draws egui's triangles with premultiplied blending in gamma space, as the
//! glow renderer does. Slow and approximate (nearest-texel sampling): for eyeballing, not for
//! pixel baselines. Behind the `soft-render` feature.

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, Primitive, Vertex};
use egui::{Color32, TextureId, TexturesDelta};
use egui_kittest::TestRenderer;
use image::RgbaImage;

/// A [`TestRenderer`] that rasterizes on the CPU.
#[derive(Default)]
pub struct SoftRenderer {
    textures: HashMap<TextureId, (usize, usize, Vec<Color32>)>,
}

impl SoftRenderer {
    /// A renderer with no textures yet.
    pub fn new() -> Self {
        Self::default()
    }
}

impl TestRenderer for SoftRenderer {
    fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        for (id, deltas) in &delta.set {
            for d in deltas {
                let egui::ImageData::Color(img) = &d.image;
                let [w, h] = img.resolution();
                let pixels = img.pixels();
                match d.pos {
                    None => {
                        self.textures.insert(*id, (w, h, pixels.to_vec()));
                    }
                    Some([x0, y0]) => {
                        if let Some((tw, _, px)) = self.textures.get_mut(id) {
                            for y in 0..h {
                                for x in 0..w {
                                    px[(y0 + y) * *tw + x0 + x] = pixels[y * w + x];
                                }
                            }
                        }
                    }
                }
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
        delta.clear();
    }

    fn render(
        &mut self,
        ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<RgbaImage, String> {
        let ppp = output.pixels_per_point;
        let screen = ctx.viewport_rect();
        let (w, h) = (
            (screen.width() * ppp).round() as usize,
            (screen.height() * ppp).round() as usize,
        );
        let prims = ctx.tessellate(output.shapes.clone(), ppp);
        let mut buf = vec![[0.0_f32; 4]; w * h];
        for ClippedPrimitive {
            clip_rect,
            primitive,
        } in &prims
        {
            let Primitive::Mesh(mesh) = primitive else {
                continue;
            };
            let tex = self.textures.get(&mesh.texture_id);
            let clip = [
                (clip_rect.min.x * ppp).max(0.0) as i64,
                (clip_rect.min.y * ppp).max(0.0) as i64,
                ((clip_rect.max.x * ppp).ceil() as i64).min(w as i64),
                ((clip_rect.max.y * ppp).ceil() as i64).min(h as i64),
            ];
            for tri in mesh.indices.chunks_exact(3) {
                let v = [
                    &mesh.vertices[tri[0] as usize],
                    &mesh.vertices[tri[1] as usize],
                    &mesh.vertices[tri[2] as usize],
                ];
                raster(&mut buf, w, clip, ppp, v, tex);
            }
        }
        let mut img = RgbaImage::new(w as u32, h as u32);
        for (i, p) in buf.iter().enumerate() {
            // Premultiplied over black, like an opaque window.
            let px = [
                (p[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (p[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (p[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                255,
            ];
            img.put_pixel((i % w) as u32, (i / w) as u32, image::Rgba(px));
        }
        Ok(img)
    }
}

fn raster(
    buf: &mut [[f32; 4]],
    w: usize,
    clip: [i64; 4],
    ppp: f32,
    v: [&Vertex; 3],
    tex: Option<&(usize, usize, Vec<Color32>)>,
) {
    let p: Vec<(f32, f32)> = v.iter().map(|v| (v.pos.x * ppp, v.pos.y * ppp)).collect();
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
    if area.abs() < 1e-6 {
        return;
    }
    let minx = (p.iter().map(|q| q.0).fold(f32::MAX, f32::min).floor() as i64).max(clip[0]);
    let maxx = (p.iter().map(|q| q.0).fold(f32::MIN, f32::max).ceil() as i64).min(clip[2]);
    let miny = (p.iter().map(|q| q.1).fold(f32::MAX, f32::min).floor() as i64).max(clip[1]);
    let maxy = (p.iter().map(|q| q.1).fold(f32::MIN, f32::max).ceil() as i64).min(clip[3]);
    let col = |c: Color32| {
        [
            c.r() as f32 / 255.0,
            c.g() as f32 / 255.0,
            c.b() as f32 / 255.0,
            c.a() as f32 / 255.0,
        ]
    };
    let c = [col(v[0].color), col(v[1].color), col(v[2].color)];
    for y in miny..maxy {
        for x in minx..maxx {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let w0 = ((p[1].0 - px) * (p[2].1 - py) - (p[2].0 - px) * (p[1].1 - py)) / area;
            let w1 = ((p[2].0 - px) * (p[0].1 - py) - (p[0].0 - px) * (p[2].1 - py)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                continue;
            }
            let mut s = [0.0; 4];
            for k in 0..4 {
                s[k] = c[0][k] * w0 + c[1][k] * w1 + c[2][k] * w2;
            }
            if let Some((tw, th, texels)) = tex {
                let u = v[0].uv.x * w0 + v[1].uv.x * w1 + v[2].uv.x * w2;
                let vv = v[0].uv.y * w0 + v[1].uv.y * w1 + v[2].uv.y * w2;
                let tx = ((u * *tw as f32) as usize).min(tw - 1);
                let ty = ((vv * *th as f32) as usize).min(th - 1);
                let t = col(texels[ty * tw + tx]);
                for k in 0..4 {
                    s[k] *= t[k];
                }
            }
            let d = &mut buf[y as usize * w + x as usize];
            for k in 0..4 {
                d[k] = s[k] + d[k] * (1.0 - s[3]);
            }
        }
    }
}
