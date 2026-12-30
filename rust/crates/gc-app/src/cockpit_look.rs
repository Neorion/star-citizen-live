//! The Cockpit's drawing kit: near-black panels with one cut corner, narrow
//! type, line icons and small gauges. It only draws what it is given.
//!
//! Colours come from the active look, so every look keeps its own accent.

use std::cell::Cell;

use egui::epaint::{Mesh, PathShape, PathStroke, Vertex, WHITE_UV};
use egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, Ui};
use gc_ui_kit::theme;

thread_local! {
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// How much larger things are drawn than they were designed.
pub fn scale() -> f32 {
    SCALE.get()
}

/// A designed size, at the size the window has room for.
pub fn px(v: f32) -> f32 {
    v * SCALE.get()
}

/// Draws at `k` until dropped, so nothing else in the window grows.
pub struct Scaled(f32);

impl Scaled {
    pub fn new(k: f32) -> Scaled {
        Scaled(SCALE.replace(k))
    }
}

impl Drop for Scaled {
    fn drop(&mut self) {
        SCALE.set(self.0);
    }
}

/// How much a page designed for `design` grows in `room`. Never below its
/// designed size: a small window scrolls or stacks instead. It moves in steps,
/// so dragging the window's edge doesn't draw every letter anew each frame.
pub fn growth(room: egui::Vec2, design: egui::Vec2) -> f32 {
    let k = (room.x / design.x).min(room.y / design.y);
    ((k * 20.0 + 0.01).floor() / 20.0).clamp(1.0, 3.0)
}

/// A button in the kit's type.
pub fn button(ui: &mut Ui, words: &str) -> egui::Response {
    let t = caps(12.0, theme::accent_ink());
    let g = ui.painter().layout_job(t.job(&words.to_uppercase()));
    let size = g.size() + vec2(px(28.0), px(14.0));
    let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let (back, ink) = if resp.hovered() {
        (theme::accent_ink(), opaque(theme::bg()))
    } else {
        (inset(), t.color)
    };
    let p = ui.painter();
    let line = Stroke::new(px(1.0), theme::accent());
    p.rect(r, 0.0, back, line, egui::StrokeKind::Inside);
    if resp.has_focus() {
        gc_ui_kit::widgets::focus_ring(p, r);
    }
    let at = r.center() - g.size() / 2.0;
    p.galley_with_override_text_color(at, g, ink);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, words));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The cut corner of a panel.
const CUT: f32 = 12.0;

/// A panel's opaque fill: the page colour with a breath of the accent.
pub fn fill() -> Color32 {
    theme::lerp(opaque(theme::bg()), opaque(theme::accent()), 0.035)
}

/// A box inside a panel.
pub fn inset() -> Color32 {
    theme::lerp(opaque(theme::bg()), opaque(theme::accent()), 0.075)
}

/// The quiet line around panels and boxes.
pub fn edge() -> Color32 {
    theme::lerp(opaque(theme::bg()), opaque(theme::accent()), 0.27)
}

fn opaque(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgb(r, g, b)
}

/// `c` as light added to what is behind it.
pub fn light(c: Color32, a: f32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    let k = |v: u8| (f32::from(v) * a.clamp(0.0, 1.0)) as u8;
    Color32::from_rgba_premultiplied(k(r), k(g), k(b), 0)
}

/// A panel: flat fill, a faint light from the top, one cut corner.
pub fn panel(p: &Painter, r: Rect) {
    let s = r.shrink(0.5);
    let points = vec![
        s.left_top(),
        pos2(s.right() - px(CUT), s.top()),
        pos2(s.right(), s.top() + px(CUT)),
        s.right_bottom(),
        s.left_bottom(),
    ];
    p.add(Shape::Path(PathShape {
        points,
        closed: true,
        fill: fill(),
        stroke: PathStroke::new(px(1.0), edge()),
    }));
    let mut top = r.shrink(px(1.0));
    top.set_right(r.right() - px(CUT));
    top.set_height(r.height().min(px(70.0)));
    let glow = light(theme::accent(), 0.045);
    shade(
        p,
        top,
        [glow, glow, Color32::TRANSPARENT, Color32::TRANSPARENT],
    );
    // The cut corner catches the light.
    let bright = Stroke::new(px(1.5), theme::accent_ink());
    p.line_segment(
        [
            pos2(s.right() - px(CUT), s.top()),
            pos2(s.right(), s.top() + px(CUT)),
        ],
        bright,
    );
}

/// A rectangle with its own colour in each corner: top left, top right,
/// bottom right, bottom left.
pub fn shade(p: &Painter, r: Rect, c: [Color32; 4]) {
    quad(
        p,
        [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ],
        c,
    );
}

pub fn quad(p: &Painter, at: [Pos2; 4], c: [Color32; 4]) {
    let mut m = Mesh::default();
    for (pos, color) in at.into_iter().zip(c) {
        m.vertices.push(Vertex {
            pos,
            uv: WHITE_UV,
            color,
        });
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
}

/// How a piece of text looks.
#[derive(Clone, Copy)]
pub struct Type {
    pub size: f32,
    pub bold: bool,
    /// Points between letters.
    pub spacing: f32,
    pub color: Color32,
}

/// Names and sentences.
pub fn plain(size: f32, color: Color32) -> Type {
    Type {
        size: px(size),
        bold: false,
        spacing: px(0.1),
        color,
    }
}

/// Values and headings.
pub fn strong(size: f32, color: Color32) -> Type {
    Type {
        bold: true,
        ..plain(size, color)
    }
}

/// Small spaced capitals; write the text in capitals.
pub fn caps(size: f32, color: Color32) -> Type {
    Type {
        size: px(size),
        bold: true,
        spacing: px(size) * 0.09,
        color,
    }
}

impl Type {
    pub fn font(self) -> FontId {
        let family = if self.bold {
            theme::cond_bold()
        } else {
            theme::cond()
        };
        FontId::new(self.size, family)
    }

    /// `s` in this type. The narrow face has narrow spaces, so words get a
    /// little more room between them.
    pub fn job(self, s: &str) -> egui::text::LayoutJob {
        let format = |spacing| egui::TextFormat {
            font_id: self.font(),
            color: self.color,
            extra_letter_spacing: spacing,
            ..Default::default()
        };
        let mut job = egui::text::LayoutJob::default();
        for part in s.split_inclusive(' ') {
            let word = part.trim_end_matches(' ');
            job.append(word, 0.0, format(self.spacing));
            let gap = self.spacing + self.size * 0.07;
            job.append(&part[word.len()..], 0.0, format(gap));
        }
        job
    }
}

/// Text at `at`, cut with "…" at `width`, on at most `rows` lines. Returns
/// where it went.
pub fn text_in(
    p: &Painter,
    at: Pos2,
    align: Align2,
    text: &str,
    t: Type,
    (width, rows): (f32, usize),
) -> Rect {
    let mut job = t.job(text);
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(8.0),
        max_rows: rows,
        break_anywhere: rows == 1,
        ..Default::default()
    };
    let g = p.layout_job(job);
    let r = align.anchor_size(at, g.size());
    p.galley(r.min, g, t.color);
    r
}

/// One line of text at `at`.
pub fn text(p: &Painter, at: Pos2, align: Align2, s: &str, t: Type) -> Rect {
    text_in(p, at, align, s, t, (f32::INFINITY, 1))
}

/// Line icons, drawn on a 24-point square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Person,
    Pin,
    Air,
    Thermometer,
    Drop,
    Food,
    Leaf,
    Gauge,
    Down,
    Rays,
    Shield,
    List,
    Clipboard,
    Target,
    Clock,
    Ship,
}

pub fn icon(p: &Painter, which: Icon, center: Pos2, size: f32, color: Color32) {
    let k = size / 24.0;
    let s = Stroke::new((size / 13.0).max(1.2), color);
    let at = |x: f32, y: f32| center + vec2(x - 12.0, y - 12.0) * k;
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(
            pts.iter().map(|(x, y)| at(*x, *y)).collect(),
            s,
        ));
    };
    let ring = |x, y, r: f32| {
        p.circle_stroke(at(x, y), r * k, s);
    };
    let dot = |x, y, r: f32| {
        p.circle_filled(at(x, y), r * k, color);
    };
    // Part of a circle, in turns clockwise from the right.
    let arc = |x: f32, y: f32, r: f32, from: f32, to: f32| {
        let pts = (0..=20).map(|i| {
            let a = (from + (to - from) * i as f32 / 20.0) * std::f32::consts::TAU;
            at(x + r * a.cos(), y + r * a.sin())
        });
        p.add(Shape::line(pts.collect(), s));
    };
    match which {
        Icon::Person => {
            ring(12.0, 5.5, 3.0);
            line(&[(7.5, 15.0), (7.5, 11.0), (16.5, 11.0), (16.5, 15.0)]);
            line(&[(9.8, 11.0), (9.8, 21.5)]);
            line(&[(14.2, 11.0), (14.2, 21.5)]);
        }
        Icon::Pin => {
            arc(12.0, 9.5, 6.5, 0.43, 1.07);
            line(&[(6.1, 12.2), (12.0, 21.5), (17.9, 12.2)]);
            ring(12.0, 9.5, 2.2);
        }
        Icon::Air => {
            line(&[(3.0, 9.0), (14.0, 9.0)]);
            arc(14.0, 6.0, 3.0, 0.25, -0.35);
            line(&[(3.0, 13.0), (18.0, 13.0)]);
            arc(18.0, 10.4, 2.6, 0.25, -0.35);
            line(&[(3.0, 17.0), (12.0, 17.0)]);
            arc(12.0, 19.2, 2.2, -0.25, 0.35);
        }
        Icon::Thermometer => {
            line(&[(9.8, 14.2), (9.8, 5.0)]);
            line(&[(14.2, 14.2), (14.2, 5.0)]);
            arc(12.0, 5.0, 2.2, 0.5, 1.0);
            arc(12.0, 17.5, 4.0, -0.16, 0.66);
            dot(12.0, 17.5, 1.9);
            line(&[(12.0, 17.0), (12.0, 9.0)]);
        }
        Icon::Drop => {
            arc(12.0, 14.5, 6.0, -0.05, 0.55);
            line(&[(17.7, 12.6), (12.0, 3.0), (6.3, 12.6)]);
        }
        Icon::Food => {
            line(&[(6.0, 3.0), (6.0, 9.0), (10.0, 9.0), (10.0, 3.0)]);
            line(&[(8.0, 3.0), (8.0, 21.0)]);
            line(&[
                (16.0, 21.0),
                (16.0, 3.0),
                (18.5, 7.0),
                (18.5, 13.0),
                (16.0, 13.0),
            ]);
        }
        Icon::Leaf => {
            arc(17.0, 17.0, 12.5, 0.5, 0.75);
            arc(7.0, 7.0, 12.5, 0.0, 0.25);
            line(&[(17.0, 4.5), (19.5, 4.5), (19.5, 7.0)]);
            line(&[(3.5, 20.5), (14.0, 10.0)]);
        }
        Icon::Gauge => {
            arc(12.0, 14.0, 8.5, 0.44, 1.06);
            line(&[(12.0, 14.0), (16.0, 8.5)]);
            dot(12.0, 14.0, 1.6);
        }
        Icon::Down => {
            line(&[(12.0, 3.0), (12.0, 16.0)]);
            line(&[(7.0, 11.0), (12.0, 16.0), (17.0, 11.0)]);
            line(&[(5.0, 20.5), (19.0, 20.5)]);
        }
        Icon::Rays => {
            dot(12.0, 12.0, 2.0);
            for i in 0..3 {
                let a = i as f32 / 3.0 + 0.167;
                arc(12.0, 12.0, 9.0, a, a + 0.166);
                arc(12.0, 12.0, 4.6, a, a + 0.166);
                for b in [a, a + 0.166] {
                    let (y, x) = (b * std::f32::consts::TAU).sin_cos();
                    line(&[
                        (12.0 + 4.6 * x, 12.0 + 4.6 * y),
                        (12.0 + 9.0 * x, 12.0 + 9.0 * y),
                    ]);
                }
            }
        }
        Icon::Shield => line(&[
            (12.0, 2.5),
            (19.5, 5.5),
            (19.5, 12.0),
            (16.5, 17.5),
            (12.0, 21.5),
            (7.5, 17.5),
            (4.5, 12.0),
            (4.5, 5.5),
            (12.0, 2.5),
        ]),
        Icon::List => {
            for y in [6.0, 12.0, 18.0] {
                dot(5.0, y, 1.5);
                line(&[(9.5, y), (20.5, y)]);
            }
        }
        Icon::Clipboard => {
            line(&[
                (9.0, 4.5),
                (5.0, 4.5),
                (5.0, 21.0),
                (19.0, 21.0),
                (19.0, 4.5),
                (15.0, 4.5),
            ]);
            line(&[(9.0, 6.5), (9.0, 2.5), (15.0, 2.5), (15.0, 6.5), (9.0, 6.5)]);
            line(&[(8.5, 11.5), (15.5, 11.5)]);
            line(&[(8.5, 16.0), (13.0, 16.0)]);
        }
        Icon::Target => {
            ring(12.0, 12.0, 7.5);
            dot(12.0, 12.0, 2.0);
            for (x, y) in [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)] {
                line(&[
                    (12.0 + 5.0 * x, 12.0 + 5.0 * y),
                    (12.0 + 10.5 * x, 12.0 + 10.5 * y),
                ]);
            }
        }
        Icon::Ship => line(&[
            (12.0, 2.5),
            (14.5, 11.0),
            (21.5, 17.0),
            (14.5, 16.5),
            (12.0, 20.5),
            (9.5, 16.5),
            (2.5, 17.0),
            (9.5, 11.0),
            (12.0, 2.5),
        ]),
        Icon::Clock => {
            ring(12.0, 12.0, 9.0);
            line(&[(12.0, 6.5), (12.0, 12.0), (16.0, 14.0)]);
        }
    }
}

/// A panel's title line: icon and name on the left, `right` on the other
/// side. Returns what is left of the panel below it.
pub fn title(ui: &mut Ui, r: Rect, i: Icon, name: &str, right: &str, color: Color32) -> Rect {
    let y = r.top() + px(22.0);
    let p = ui.painter();
    icon(p, i, pos2(r.left() + px(22.0), y), px(17.0), color);
    let t = text(
        p,
        pos2(r.left() + px(38.0), y),
        Align2::LEFT_CENTER,
        &name.to_uppercase(),
        caps(17.0, theme::ink_strong()),
    );
    let room = r.right() - px(16.0) - t.right() - px(14.0);
    if !right.is_empty() && room > px(30.0) {
        text_in(
            p,
            pos2(r.right() - px(16.0), y),
            Align2::RIGHT_CENTER,
            &right.to_uppercase(),
            caps(12.0, theme::dim()),
            (room, 1),
        );
    }
    label(ui, t, name);
    Rect::from_min_max(
        pos2(r.left() + px(14.0), r.top() + px(40.0)),
        r.max - vec2(px(14.0), px(12.0)),
    )
}

/// Tells screen readers what was painted in `r`.
pub fn label(ui: &mut Ui, r: Rect, said: &str) -> egui::Response {
    let id = ui
        .scope_id()
        .with(("gc-look", said, r.min.x as i32, r.min.y as i32));
    let resp = ui.interact(r, id, egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said));
    resp
}

/// The small picture under a tile's number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dial {
    /// Filled from the left, 0 to 1.
    Level(f32),
    /// A mark on a scale, 0 to 1, with the comfortable stretch lit.
    Scale { at: f32, good: (f32, f32) },
    /// A mark on a scale from cold to hot.
    Heat(f32),
}

pub fn dial(p: &Painter, r: Rect, d: Option<Dial>, color: Color32) {
    let off = theme::lerp(fill(), opaque(theme::accent()), 0.12);
    let mark = |at: f32| {
        let x = r.left() + at.clamp(0.0, 1.0) * r.width();
        let c = theme::ink_strong();
        let top = r.top() - px(3.0);
        p.add(Shape::convex_polygon(
            vec![
                pos2(x - px(4.0), top - px(4.0)),
                pos2(x + px(4.0), top - px(4.0)),
                pos2(x, top + px(1.0)),
            ],
            c,
            Stroke::NONE,
        ));
        p.vline(
            x,
            (r.top() - px(1.0))..=(r.bottom() + px(1.0)),
            Stroke::new(px(2.0), c),
        );
    };
    match d {
        None | Some(Dial::Level(_)) => {
            let v = match d {
                Some(Dial::Level(v)) => v.clamp(0.0, 1.0),
                _ => 0.0,
            };
            // Ten steps; the last lit one fills in part.
            let (n, gap) = (10, px(2.0));
            let w = (r.width() - gap * (n - 1) as f32) / n as f32;
            for i in 0..n {
                let x = r.left() + i as f32 * (w + gap);
                let step = Rect::from_min_size(pos2(x, r.top()), vec2(w, r.height()));
                p.rect_filled(step, 0.0, off);
                let lit = (v * n as f32 - i as f32).clamp(0.0, 1.0);
                if lit > 0.0 {
                    let part = Rect::from_min_size(step.min, vec2(w * lit, r.height()));
                    p.rect_filled(part, 0.0, color);
                }
            }
        }
        Some(Dial::Scale { at, good }) => {
            p.rect_filled(r, 0.0, off);
            let x = |v: f32| r.left() + v * r.width();
            let g = Rect::from_min_max(pos2(x(good.0), r.top()), pos2(x(good.1), r.bottom()));
            p.rect_filled(g, 0.0, theme::fade(theme::success(), 0.45));
            mark(at);
        }
        Some(Dial::Heat(at)) => {
            let stops = [
                Color32::from_rgb(0x3b, 0x82, 0xf6),
                theme::success(),
                Color32::from_rgb(0xf0, 0x4a, 0x3a),
            ];
            let mid = r.center().x;
            let left = Rect::from_min_max(r.min, pos2(mid, r.bottom()));
            let right = Rect::from_min_max(pos2(mid, r.top()), r.max);
            shade(p, left, [stops[0], stops[1], stops[1], stops[0]]);
            shade(p, right, [stops[1], stops[2], stops[2], stops[1]]);
            mark(at);
        }
    }
}

/// One reading.
pub struct Tile<'a> {
    pub icon: Icon,
    pub name: &'a str,
    /// The number, or a short word; `None` when the game sends none.
    pub value: Option<String>,
    pub unit: &'a str,
    pub dial: Option<Dial>,
    /// Replaces the dial with a line of words.
    pub words: Option<&'a str>,
    pub color: Option<Color32>,
}

pub fn tile(ui: &mut Ui, r: Rect, t: &Tile<'_>) {
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    panel(&p, r);
    let inner = r.shrink2(vec2(px(11.0), px(9.0)));
    let head = pos2(inner.left() + px(7.0), inner.top() + px(7.0));
    icon(&p, t.icon, head, px(14.0), theme::accent_ink());
    text_in(
        &p,
        head + vec2(px(13.0), 0.0),
        Align2::LEFT_CENTER,
        &t.name.to_uppercase(),
        caps(11.5, theme::muted()),
        (inner.width() - px(22.0), 1),
    );
    let mid = pos2(
        inner.left(),
        (inner.top() + px(14.0) + inner.bottom() - px(9.0)) / 2.0,
    );
    let known = t.value.is_some();
    let value = t.value.as_deref().unwrap_or("—");
    let words = t.words.is_some();
    let c = if known {
        t.color.unwrap_or(theme::ink_strong())
    } else {
        theme::faint()
    };
    let size = if words {
        19.0
    } else {
        (r.height() / px(1.0) * 0.32).clamp(24.0, 34.0)
    };
    let v = text_in(
        &p,
        mid,
        Align2::LEFT_CENTER,
        value,
        strong(size, c),
        (inner.width(), 1),
    );
    if known && !t.unit.is_empty() {
        text(
            &p,
            pos2(v.right() + px(4.0), v.bottom() - px(size) * 0.24),
            Align2::LEFT_BOTTOM,
            t.unit,
            plain(12.5, theme::dim()),
        );
    }
    if let Some(w) = t.words {
        text_in(
            &p,
            inner.left_bottom(),
            Align2::LEFT_BOTTOM,
            w,
            plain(12.5, theme::muted()),
            (inner.width(), 1),
        );
    } else {
        let bar = Rect::from_min_max(
            pos2(inner.left(), inner.bottom() - px(5.0)),
            inner.right_bottom(),
        );
        dial(&p, bar, t.dial, t.color.unwrap_or(theme::success()));
    }
    let said = match (&t.value, t.words) {
        (None, _) => format!("{}: not reported", t.name),
        (Some(v), Some(w)) => format!("{}: {v}, {w}", t.name),
        (Some(v), None) => format!("{}: {v} {}", t.name, t.unit).trim_end().to_string(),
    };
    label(ui, r, &said);
}

/// A ring filled clockwise from the top, with its number inside.
pub fn ring(p: &Painter, center: Pos2, radius: f32, value: Option<f32>, color: Color32) {
    let arc = |to: f32| -> Vec<Pos2> {
        let n = (to * 64.0).ceil().max(2.0) as usize;
        (0..=n)
            .map(|i| {
                let a = to * i as f32 / n as f32 * std::f32::consts::TAU;
                center + vec2(a.sin(), -a.cos()) * radius
            })
            .collect()
    };
    p.circle_stroke(center, radius, Stroke::new(px(5.0), inset()));
    if let Some(v) = value.map(|v| v.clamp(0.0, 1.0)).filter(|v| *v > 0.0) {
        p.add(Shape::line(
            arc(v),
            Stroke::new(px(10.0), light(color, 0.12)),
        ));
        p.add(Shape::line(arc(v), Stroke::new(px(5.0), color)));
    }
}

/// How far the heart trace is off its line at `t`, 0 to 1 through one beat.
fn beat(t: f32) -> f32 {
    let bump = |at: f32, wide: f32, high: f32| high * (-((t - at) / wide).powi(2)).exp();
    bump(0.20, 0.035, 0.14) - bump(0.345, 0.012, 0.16) + bump(0.38, 0.013, 1.0)
        - bump(0.415, 0.014, 0.30)
        + bump(0.62, 0.055, 0.22)
}

/// A heart trace at `bpm`, made from the rate: the game sends no trace.
/// `time` in seconds moves it.
pub fn heart_line(p: &Painter, r: Rect, bpm: f32, time: f64, color: Color32) {
    let base = r.center().y + r.height() * 0.18;
    if bpm <= 0.0 {
        p.hline(r.x_range(), base, Stroke::new(px(1.5), theme::faint()));
        return;
    }
    // The newest moment is on the right; 2.6 seconds are in view.
    let per_px = 2.6 / f64::from(r.width().max(1.0));
    let n = r.width() as usize;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let ago = (n - i) as f64 * per_px;
            let t = ((time - ago) * f64::from(bpm) / 60.0).rem_euclid(1.0) as f32;
            pos2(r.left() + i as f32, base - beat(t) * r.height() * 0.62)
        })
        .collect();
    // Fades in from the left.
    let fade = |a: f32| {
        let (left, w, c) = (r.left(), r.width(), color);
        PathStroke::new_uv(px(if a < 1.0 { 5.0 } else { 1.6 }), move |_, at: Pos2| {
            let k = ((at.x - left) / w).clamp(0.0, 1.0);
            light(c, a * (0.1 + 0.9 * k))
        })
    };
    p.add(Shape::Path(PathShape::line(pts.clone(), fade(0.18))));
    p.add(Shape::Path(PathShape::line(pts, fade(1.0))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_ui_kit::theme::{Look, Profile, BRIDGE_ACCENTS};

    #[test]
    fn panels_are_dark_and_opaque_in_every_look() {
        for l in Profile::ALL {
            theme::set_look(Look::new(l, BRIDGE_ACCENTS[0].1));
            for c in [fill(), inset(), edge()] {
                assert!(c.is_opaque(), "{l:?}");
            }
            let [r, g, b, _] = fill().to_array();
            assert!(r < 32 && g < 32 && b < 32, "{l:?} {:?}", fill());
        }
        theme::set_look(Look::default());
    }

    #[test]
    fn a_heart_beat_has_one_tall_spike_and_joins_up() {
        let top = (0..1000).map(|i| beat(i as f32 / 1000.0));
        assert!(top.clone().fold(0.0, f32::max) > 0.8);
        assert!(top.filter(|v| *v > 0.5).count() < 60);
        assert!((beat(0.0) - beat(1.0)).abs() < 0.01);
    }

    #[test]
    fn it_grows_with_the_window_but_never_shrinks() {
        let design = vec2(1216.0, 700.0);
        assert_eq!(growth(vec2(700.0, 400.0), design), 1.0);
        assert_eq!(growth(design, design), 1.0);
        assert_eq!(growth(design * 2.0, design), 2.0);
        // The tighter side decides, so nothing gets cut off.
        assert_eq!(growth(vec2(4000.0, 700.0), design), 1.0);
        {
            let _k = Scaled::new(1.5);
            assert_eq!((px(10.0), plain(12.0, Color32::WHITE).size), (15.0, 18.0));
        }
        assert_eq!(px(10.0), 10.0);
    }
}
