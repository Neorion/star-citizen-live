//! The On Foot page's armour figure, drawn by the graphics card.
//!
//! The model is this project's own (`tools/figure/make_figure.py`), not taken
//! from the game: it shows which slots are filled and how heavy they are, not
//! the exact item. `assets/figure.bin` holds the meshes of each [`Part`], so another
//! model with the same parts can replace it.
//!
//! How it is drawn: the parts go into an off-screen picture at twice the size,
//! then light, edges and soft shadows are worked out from that picture, then a
//! blurred copy is added as glow. That picture is kept and only redrawn when
//! something in it changed, and nothing at all runs while the page is hidden.

use eframe::egui_glow::CallbackFn;
use eframe::glow::{self, HasContext};
use egui::{vec2, Color32, Rect, Response, Sense, Ui};
use gc_ui_kit::{theme, widgets};
use std::sync::{Arc, Mutex};

static MODEL: &[u8] = include_bytes!("../assets/figure.bin");

/// The parts of the model file; the numbers are its part ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Undersuit = 0,
    Helmet = 1,
    Visor = 2,
    Torso = 3,
    Arms = 4,
    Legs = 5,
    Backpack = 6,
    LongGun1 = 7,
    LongGun2 = 8,
    Sidearm = 9,
    Tool = 10,
    Head = 11,
}

pub const PARTS: usize = 12;

/// How one part looks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub shown: bool,
    /// How far the plates stand out, in metres: more for heavier armour.
    pub bulk: f32,
    /// How far the part is moved towards the front, in metres.
    pub forward: f32,
    /// Lit up, because the player points at its row.
    pub lit: bool,
}

/// What to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub parts: [Look; PARTS],
    pub color: Color32,
    pub lit_color: Color32,
}

impl Default for Figure {
    fn default() -> Self {
        Figure {
            parts: [Look::default(); PARTS],
            color: theme::accent_ink(),
            lit_color: theme::warning(),
        }
    }
}

/// Where the player looks from. Kept by the page between frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        View {
            yaw: 0.5,
            pitch: 0.1,
            zoom: 1.0,
        }
    }
}

impl View {
    /// Dragging turns, the wheel zooms, a double click starts over.
    fn steer(&mut self, ui: &Ui, resp: &Response) {
        if resp.dragged() {
            let d = resp.drag_delta();
            self.yaw = (self.yaw + d.x * 0.01).rem_euclid(std::f32::consts::TAU);
            self.pitch = (self.pitch + d.y * 0.01).clamp(-1.2, 1.2);
        }
        if resp.double_clicked() {
            *self = View::default();
        }
        if resp.hovered() {
            let by = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta).y);
            self.zoom = (self.zoom * (by * 0.002).exp()).clamp(0.8, 4.0);
        }
    }
}

/// One mesh of the model file.
struct Mesh<'a> {
    part: usize,
    vertices: &'a [u8],
    indices: &'a [u8],
}

/// Bytes per vertex and per index in the file.
const VERTEX: usize = 12;
const INDEX: usize = 2;

/// Splits the model file; `None` if it is not what the shaders expect.
fn meshes(mut b: &[u8]) -> Option<Vec<Mesh<'_>>> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, rest) = b.split_at_checked(n)?;
        *b = rest;
        Some(a)
    }
    fn number(b: &mut &[u8]) -> Option<usize> {
        Some(u32::from_le_bytes(take(b, 4)?.try_into().ok()?) as usize)
    }
    if take(&mut b, 4)? != b"GCF1" {
        return None;
    }
    let count = number(&mut b)?;
    take(&mut b, 16)?; // Centre and scale: the picture is fitted anyway.
    let mut out = Vec::new();
    for _ in 0..count {
        let (part, v, i) = (number(&mut b)?, number(&mut b)?, number(&mut b)?);
        out.push(Mesh {
            part: (part < PARTS).then_some(part)?,
            vertices: take(&mut b, v.checked_mul(VERTEX)?)?,
            indices: take(&mut b, i.checked_mul(INDEX)?)?,
        });
    }
    b.is_empty().then_some(out)
}

/// The figure and its state on the graphics card. Cheap to clone.
#[derive(Clone, Default)]
pub struct Stage(Arc<Mutex<Card>>);

#[derive(Default)]
enum Card {
    #[default]
    New,
    Ready(Box<Gpu>),
    Failed(String),
}

impl Stage {
    /// Why the figure can't be drawn on this PC, once that is known.
    pub fn error(&self) -> Option<String> {
        match &*self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            Card::Failed(e) => Some(e.clone()),
            _ => None,
        }
    }

    /// Draws the figure into `rect`. `label` says in words what it shows.
    pub fn show(&self, ui: &mut Ui, rect: Rect, fig: &Figure, view: &mut View, label: &str) {
        let resp = ui.interact(
            rect,
            ui.scope_id().with("gc-figure"),
            Sense::click_and_drag(),
        );
        view.steer(ui, &resp);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
        let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
        resp.on_hover_text_at_pointer(
            "Our own model, not your exact armour. Drag to turn, scroll to zoom, \
             double-click to reset.",
        );
        let mut seen = *view;
        // The same slow sway as the ship drawing, only in looks that move.
        if widgets::fx::repaint_interval().is_some() {
            seen.yaw += 0.12 * (ui.input(|i| i.time) * 0.45).sin() as f32;
        }
        let (card, fig) = (self.0.clone(), fig.clone());
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(CallbackFn::new(move |info, painter| {
                let mut card = card.lock().unwrap_or_else(|e| e.into_inner());
                let gl = painter.gl();
                if matches!(*card, Card::New) {
                    // SAFETY: egui calls this with its context current.
                    *card = match unsafe { Gpu::new(gl) } {
                        Ok(g) => Card::Ready(Box::new(g)),
                        Err(e) => Card::Failed(e),
                    };
                }
                let v = info.viewport_in_pixels();
                let c = info.clip_rect_in_pixels();
                let place = Place {
                    view: [v.left_px, v.from_bottom_px, v.width_px, v.height_px],
                    clip: [c.left_px, c.from_bottom_px, c.width_px, c.height_px],
                };
                if let Card::Ready(g) = &mut *card {
                    // SAFETY: as above; `Gpu` made every object it uses.
                    if let Err(e) = unsafe { g.paint(gl, &fig, seen, place) } {
                        *card = Card::Failed(e);
                    }
                }
            })),
        });
    }
}

/// Where on the window the picture goes, in pixels from the bottom left.
struct Place {
    view: [i32; 4],
    clip: [i32; 4],
}

/// The off-screen pictures for one size.
struct Targets {
    size: [i32; 2],
    fbo: [glow::Framebuffer; 4],
    /// Normals, places, lit picture, two small ones for the glow.
    tex: [glow::Texture; 5],
    depth: glow::Renderbuffer,
}

struct Gpu {
    solid: glow::Program,
    light: glow::Program,
    blur: glow::Program,
    out: glow::Program,
    empty: glow::VertexArray,
    parts: Vec<(usize, glow::VertexArray, i32)>,
    targets: Option<Targets>,
    drawn: Option<(Figure, View)>,
}

/// The largest side of the off-screen picture.
const MAX_SIDE: i32 = 2400;

impl Gpu {
    /// # Safety
    /// `gl` must be the current context.
    unsafe fn new(gl: &glow::Context) -> Result<Gpu, String> {
        let model = meshes(MODEL).ok_or("the model file is damaged")?;
        let v = gl.version().clone();
        let head = if v.is_embedded {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else if (v.major, v.minor) >= (3, 3) {
            "#version 330\n"
        } else {
            return Err(format!(
                "it needs OpenGL 3.3, this PC offers {}.{}",
                v.major, v.minor
            ));
        };
        let flat = include_str!("figure3d/flat.vert");
        let make = |vs: &str, fs: &str| program(gl, head, vs, fs);
        let mut g = Gpu {
            solid: make(
                include_str!("figure3d/solid.vert"),
                include_str!("figure3d/solid.frag"),
            )?,
            light: make(flat, include_str!("figure3d/light.frag"))?,
            blur: make(flat, include_str!("figure3d/blur.frag"))?,
            out: make(flat, include_str!("figure3d/out.frag"))?,
            empty: gl.create_vertex_array()?,
            parts: Vec::new(),
            targets: None,
            drawn: None,
        };
        for m in model {
            let vao = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vao));
            let vertices = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertices));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, m.vertices, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::SHORT, true, VERTEX as i32, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::BYTE, true, VERTEX as i32, 8);
            let indices = gl.create_buffer()?;
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(indices));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, m.indices, glow::STATIC_DRAW);
            gl.bind_vertex_array(None);
            g.parts
                .push((m.part, vao, (m.indices.len() / INDEX) as i32));
        }
        Ok(g)
    }

    /// Redraws the kept picture if needed, then puts it on the window.
    ///
    /// # Safety
    /// `gl` must be the context this was made with, and current.
    unsafe fn paint(
        &mut self,
        gl: &glow::Context,
        fig: &Figure,
        view: View,
        at: Place,
    ) -> Result<(), String> {
        let [x, y, w, h] = at.view;
        if w < 8 || h < 8 {
            return Ok(());
        }
        // Twice the size, for smooth edges, unless that gets too large.
        let k = (MAX_SIDE as f32 / w.max(h) as f32).min(2.0);
        let size = [(w as f32 * k) as i32, (h as f32 * k) as i32];
        let window = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
        let mut result = Ok(());
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            if let Some(t) = self.targets.take() {
                t.delete(gl);
            }
            self.drawn = None;
            match Targets::new(gl, size) {
                Ok(t) => self.targets = Some(t),
                Err(e) => result = Err(e),
            }
        }
        gl.disable(glow::BLEND);
        gl.disable(glow::SCISSOR_TEST);
        if let Some(t) = &self.targets {
            let now = (fig.clone(), view);
            if self.drawn.as_ref() != Some(&now) {
                self.draw(gl, t, fig, view);
                self.drawn = Some(now);
            }
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER, window);
        gl.enable(glow::BLEND);
        gl.enable(glow::SCISSOR_TEST);
        let [cx, cy, cw, ch] = at.clip;
        gl.scissor(cx, cy, cw, ch);
        gl.viewport(x, y, w, h);
        if let Some(t) = &self.targets {
            gl.use_program(Some(self.out));
            texture(gl, self.out, "lit", 0, t.tex[2]);
            texture(gl, self.out, "glow", 1, t.tex[4]);
            self.fill(gl);
        }
        result
    }

    /// One triangle over the whole picture.
    unsafe fn fill(&self, gl: &glow::Context) {
        gl.bind_vertex_array(Some(self.empty));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
        gl.active_texture(glow::TEXTURE0);
    }

    unsafe fn draw(&self, gl: &glow::Context, t: &Targets, fig: &Figure, view: View) {
        let [w, h] = t.size;
        let at = |p, n: &str| gl.get_uniform_location(p, n);
        let rgb = |c: Color32| {
            let [r, g, b, _] = c.to_normalized_gamma_f32();
            [r, g, b]
        };

        gl.viewport(0, 0, w, h);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo[0]));
        gl.enable(glow::DEPTH_TEST);
        gl.depth_mask(true);
        gl.depth_func(glow::LESS);
        gl.clear_buffer_f32_slice(glow::COLOR, 0, &[0.0; 4]);
        gl.clear_buffer_f32_slice(glow::COLOR, 1, &[0.0; 4]);
        gl.clear_buffer_f32_slice(glow::DEPTH, 0, &[1.0]);
        let p = self.solid;
        gl.use_program(Some(p));
        let (sy, cy) = view.yaw.sin_cos();
        let (sp, cp) = view.pitch.sin_cos();
        #[rustfmt::skip]
        let turn = [cy, sp * sy, -cp * sy,  0.0, cp, sp,  sy, -sp * cy, cp * cy];
        gl.uniform_matrix_3_f32_slice(at(p, "turn").as_ref(), false, &turn);
        let (fw, fh) = (w as f32, h as f32);
        // The whole figure fits; a narrow box shows it smaller.
        let fit = 3.2 * (fw / fh * 1.72).min(1.0);
        let zoom = fit * view.zoom;
        // The feet stand on the floor that `floor_ring` paints.
        let lift = fit / 3.6 - 0.87;
        gl.uniform_1_f32(at(p, "lift").as_ref(), lift);
        gl.uniform_2_f32(at(p, "zoom").as_ref(), zoom * fh / fw, zoom);
        for (part, vao, count) in &self.parts {
            let look = fig.parts[*part];
            if !look.shown {
                continue;
            }
            // Undersuit and head are drawn darker, the visor as glass.
            let kind = match *part {
                x if x == Part::Undersuit as usize || x == Part::Head as usize => 1.0,
                x if x == Part::Visor as usize => 2.0,
                _ => 0.0,
            };
            let id = 1.0 + *part as f32 + 16.0 * kind + if look.lit { 64.0 } else { 0.0 };
            gl.uniform_1_f32(at(p, "id").as_ref(), id);
            gl.uniform_1_f32(at(p, "bulk").as_ref(), look.bulk);
            gl.uniform_1_f32(at(p, "forward").as_ref(), look.forward);
            gl.bind_vertex_array(Some(*vao));
            gl.draw_elements(glow::TRIANGLES, *count, glow::UNSIGNED_SHORT, 0);
        }
        gl.disable(glow::DEPTH_TEST);

        let p = self.light;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo[1]));
        gl.use_program(Some(p));
        texture(gl, p, "normals", 0, t.tex[0]);
        texture(gl, p, "places", 1, t.tex[1]);
        gl.uniform_2_f32(at(p, "px").as_ref(), 1.0 / fw, 1.0 / fh);
        gl.uniform_3_f32_slice(at(p, "color").as_ref(), &rgb(fig.color));
        gl.uniform_3_f32_slice(at(p, "lit_color").as_ref(), &rgb(fig.lit_color));
        self.fill(gl);

        gl.viewport(0, 0, w / 4, h / 4);
        let p = self.blur;
        gl.use_program(Some(p));
        for (to, from, step) in [(2, 2, [4.0 / fw, 0.0]), (3, 3, [0.0, 4.0 / fh])] {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(t.fbo[to]));
            texture(gl, p, "from", 0, t.tex[from]);
            gl.uniform_2_f32(at(p, "step_by").as_ref(), step[0], step[1]);
            self.fill(gl);
        }
    }
}

unsafe fn texture(gl: &glow::Context, p: glow::Program, name: &str, unit: u32, t: glow::Texture) {
    gl.active_texture(glow::TEXTURE0 + unit);
    gl.bind_texture(glow::TEXTURE_2D, Some(t));
    gl.uniform_1_i32(gl.get_uniform_location(p, name).as_ref(), unit as i32);
}

unsafe fn program(
    gl: &glow::Context,
    head: &str,
    vs: &str,
    fs: &str,
) -> Result<glow::Program, String> {
    let p = gl.create_program()?;
    for (kind, text) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
        let s = gl.create_shader(kind)?;
        gl.shader_source(s, &format!("{head}{text}"));
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) {
            return Err(format!("shader: {}", gl.get_shader_info_log(s)));
        }
        gl.attach_shader(p, s);
        // Freed with the program.
        gl.delete_shader(s);
    }
    gl.link_program(p);
    if !gl.get_program_link_status(p) {
        return Err(format!("shader: {}", gl.get_program_info_log(p)));
    }
    Ok(p)
}

impl Targets {
    unsafe fn new(gl: &glow::Context, size: [i32; 2]) -> Result<Targets, String> {
        let [w, h] = size;
        let (qw, qh) = ((w / 4).max(1), (h / 4).max(1));
        let tex = |w, h, filter: u32| -> Result<glow::Texture, String> {
            let t = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA16F as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::HALF_FLOAT,
                glow::PixelUnpackData::Slice(None),
            );
            let edge = glow::CLAMP_TO_EDGE;
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, filter),
                (glow::TEXTURE_MAG_FILTER, filter),
                (glow::TEXTURE_WRAP_S, edge),
                (glow::TEXTURE_WRAP_T, edge),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            Ok(t)
        };
        let t = [
            tex(w, h, glow::NEAREST)?,
            tex(w, h, glow::NEAREST)?,
            tex(w, h, glow::LINEAR)?,
            tex(qw, qh, glow::LINEAR)?,
            tex(qw, qh, glow::LINEAR)?,
        ];
        let depth = gl.create_renderbuffer()?;
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, w, h);
        let fbo = |onto: &[glow::Texture], deep: bool| -> Result<glow::Framebuffer, String> {
            let f = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
            let mut on = Vec::new();
            for (i, t) in onto.iter().enumerate() {
                let slot = glow::COLOR_ATTACHMENT0 + i as u32;
                let two = glow::TEXTURE_2D;
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, slot, two, Some(*t), 0);
                on.push(slot);
            }
            if deep {
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(depth),
                );
            }
            gl.draw_buffers(&on);
            match gl.check_framebuffer_status(glow::FRAMEBUFFER) {
                glow::FRAMEBUFFER_COMPLETE => Ok(f),
                e => Err(format!("the graphics card refused the picture ({e:#x})")),
            }
        };
        Ok(Targets {
            size,
            fbo: [
                fbo(&t[..2], true)?,
                fbo(&t[2..3], false)?,
                fbo(&t[3..4], false)?,
                fbo(&t[4..5], false)?,
            ],
            tex: t,
            depth,
        })
    }

    unsafe fn delete(self, gl: &glow::Context) {
        for f in self.fbo {
            gl.delete_framebuffer(f);
        }
        for t in self.tex {
            gl.delete_texture(t);
        }
        gl.delete_renderbuffer(self.depth);
    }
}

/// The light the figure stands in: a disc on the floor with its scale, a beam
/// and drifting specks. The bright arc is filled to `level` clockwise. Painted
/// by egui, so it also shows where the figure can't. `time` moves the specks.
pub fn floor_ring(
    p: &egui::Painter,
    rect: Rect,
    view: &View,
    level: Option<f32>,
    color: Color32,
    time: f64,
) {
    use std::f32::consts::TAU;
    // Light added to what is behind it.
    let shine = |c: Color32, a: f32| {
        let k = |v: u8| (f32::from(v) * a.clamp(0.0, 1.0)) as u8;
        Color32::from_rgba_premultiplied(k(c.r()), k(c.g()), k(c.b()), 0)
    };
    let accent = theme::accent();
    let center = rect.center_bottom() - vec2(0.0, rect.height() * 0.085);
    let rx = (rect.width() * 0.47).min(rect.height() * 0.27);
    let ry = rx * view.pitch.sin().abs().clamp(0.16, 1.0);
    let on = |k: f32, turn: f32| {
        let (s, c) = (turn * TAU).sin_cos();
        center + vec2(rx * k * s, -ry * k * c)
    };
    let arc = |k: f32, to: f32| -> Vec<egui::Pos2> {
        let n = (to * 96.0).ceil().max(2.0) as usize;
        (0..=n).map(|i| on(k, to * i as f32 / n as f32)).collect()
    };
    let line = |pts, w, c| p.add(egui::Shape::line(pts, egui::Stroke::new(w, c)));

    // A pool of light on the floor.
    let mut pool = egui::Mesh::default();
    pool.colored_vertex(center, shine(accent, 0.42));
    for i in 0..=48 {
        pool.colored_vertex(on(1.0, i as f32 / 48.0), shine(accent, 0.02));
    }
    for i in 1..=48 {
        pool.add_triangle(0, i, i + 1);
    }
    p.add(egui::Shape::mesh(pool));

    // The beam: brightest at the floor, gone at the top, soft at the sides.
    let top = rect.top() + rect.height() * 0.04;
    let side = [(-1.0, 0.0), (-0.45, 0.13), (0.45, 0.13), (1.0, 0.0)];
    let mut beam = egui::Mesh::default();
    for (k, a) in side {
        let (foot, head) = (center.x + rx * 0.62 * k, center.x + rx * 0.80 * k);
        beam.colored_vertex(egui::pos2(foot, center.y), shine(accent, a));
        let mid = egui::pos2((foot + head) / 2.0, (center.y + top) / 2.0);
        beam.colored_vertex(mid, shine(accent, a * 0.45));
        beam.colored_vertex(egui::pos2(head, top), Color32::TRANSPARENT);
    }
    for i in 0..3u32 {
        for a in [i * 3, i * 3 + 1] {
            beam.add_triangle(a, a + 1, a + 3);
            beam.add_triangle(a + 1, a + 4, a + 3);
        }
    }
    p.add(egui::Shape::mesh(beam));

    // Rings, and a scale that turns with the figure.
    for (k, a) in [(1.0, 0.55), (0.80, 0.22), (0.55, 0.35)] {
        line(arc(k, 1.0), 1.0, shine(accent, a));
    }
    for i in 0..72 {
        let turn = i as f32 / 72.0 - view.yaw / TAU;
        let (from, a) = if i % 6 == 0 {
            (0.91, 0.75)
        } else {
            (0.955, 0.35)
        };
        let c = shine(accent, a);
        p.line_segment([on(from, turn), on(0.99, turn)], egui::Stroke::new(1.0, c));
    }
    if let Some(v) = level.map(|v| v.clamp(0.0, 1.0)).filter(|v| *v > 0.0) {
        line(arc(0.68, v), 7.0, shine(color, 0.20));
        line(arc(0.68, v), 2.0, color);
    }

    // Specks that rise in the beam.
    for i in 0..26u32 {
        let random = |k: u32| {
            let v = ((i * 7 + k) as f32 * 12.9898).sin() * 437.585;
            v - v.floor()
        };
        let up = (random(1) + time as f32 * (0.012 + 0.02 * random(2))).fract();
        let x = center.x + (random(3) * 2.0 - 1.0) * rx * 0.85;
        let y = center.y - up * (center.y - top);
        let a = (up * 8.0).min(1.0) * (1.0 - up) * (0.35 + 0.5 * random(4));
        p.circle_filled(egui::pos2(x, y), 0.6 + 0.8 * random(5), shine(accent, a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_file_has_every_part() {
        let m = meshes(MODEL).expect("a readable model");
        let mut ids: Vec<usize> = m.iter().map(|m| m.part).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids, (0..PARTS).collect::<Vec<_>>());
        for m in &m {
            let last = m.vertices.len() / VERTEX;
            assert_eq!(m.indices.len() % 6, 0, "whole triangles");
            let (all, _) = m.indices.as_chunks::<INDEX>();
            assert!(all
                .iter()
                .all(|i| usize::from(u16::from_le_bytes(*i)) < last));
        }
    }

    #[test]
    fn a_damaged_model_file_is_refused() {
        assert!(meshes(b"nope").is_none());
        assert!(meshes(&MODEL[..MODEL.len() - 1]).is_none());
        assert!(meshes(&[]).is_none());
    }
}
