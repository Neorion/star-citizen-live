//! The Cockpit's ship drawing: a generic vehicle over its shield ring.
//!
//! The shapes are this project's own, built from a few points below. They are
//! not models of any ship in the game, and the hover text says so. The nose
//! points away from you, so "Front" is at the top of the ring.
//!
//! It gets plain numbers from the Cockpit and never touches the game's
//! telemetry reader (`gc-telemetry/tests/boundaries.rs` checks that).

use egui::{vec2, Color32, Pos2, Rect, Sense, Shape, Stroke, Ui};
use gc_ui_kit::{theme, widgets};

use super::level_color;

/// x to the right, y forward, z up. About one unit from the middle to the nose.
type P3 = [f32; 3];
/// A flat, convex face.
type Face = Vec<P3>;

/// How far the camera looks down on the ship.
const PITCH: f32 = 0.6;
const RING_R: f32 = 1.22;
const RING_Z: f32 = -0.3;
/// Where the shield numbers sit, outside the ring.
const LABEL_R: f32 = RING_R * 1.3;
/// The vehicle is drawn a little smaller than the ring, so its nose stays off
/// the front number.
const BODY: f32 = 0.86;
/// The furthest the drawing turns while it sways, in radians.
const SWAY: f32 = 0.14;

/// Which generic shape stands for the vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape3 {
    Spacecraft,
    Ground,
    /// Hover vehicles and boats: a hull with no wings or wheels.
    Hull,
}

impl Shape3 {
    /// From the kind the game reports, such as "Spaceship" or "Ground".
    pub fn of(kind: Option<&str>) -> Shape3 {
        match kind {
            Some("Ground") => Shape3::Ground,
            Some("Gravlev" | "Boat") => Shape3::Hull,
            _ => Shape3::Spacecraft,
        }
    }

    fn faces(self) -> Vec<Face> {
        let mut out = Vec::new();
        match self {
            Shape3::Spacecraft => {
                hull(&mut out);
                for s in [-1.0, 1.0] {
                    wing(&mut out, s);
                    fin(&mut out, s);
                    tube(&mut out, 0.36 * s, 0.0, -0.3, -0.88, 0.1);
                }
            }
            Shape3::Hull => hull(&mut out),
            Shape3::Ground => {
                loft(
                    &mut out,
                    &[
                        block(0.85, 0.3, -0.12, 0.05),
                        block(0.45, 0.38, -0.12, 0.14),
                        block(-0.8, 0.38, -0.12, 0.14),
                    ],
                );
                loft(
                    &mut out,
                    &[
                        block(0.35, 0.28, 0.14, 0.2),
                        block(0.12, 0.28, 0.14, 0.38),
                        block(-0.6, 0.28, 0.14, 0.38),
                    ],
                );
                for s in [-1.0, 1.0] {
                    for y in [0.55, -0.05, -0.62] {
                        wheel(&mut out, 0.46 * s, y);
                    }
                }
            }
        }
        out
    }
}

/// A rectangle standing across the vehicle at `y`.
fn block(y: f32, half_w: f32, z0: f32, z1: f32) -> Vec<P3> {
    vec![
        [-half_w, y, z0],
        [half_w, y, z0],
        [half_w, y, z1],
        [-half_w, y, z1],
    ]
}

/// A six-sided slice across the hull at `y`.
fn slice(y: f32, half_w: f32, z0: f32, z1: f32) -> Vec<P3> {
    let mid = (z0 + z1) / 2.0;
    let top = half_w * 0.5;
    vec![
        [-half_w, y, mid],
        [-top, y, z0],
        [top, y, z0],
        [half_w, y, mid],
        [top, y, z1],
        [-top, y, z1],
    ]
}

/// Joins slices with the same number of corners and closes both ends.
fn loft(out: &mut Vec<Face>, slices: &[Vec<P3>]) {
    for pair in slices.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        for i in 0..a.len() {
            let j = (i + 1) % a.len();
            out.push(vec![a[i], a[j], b[j], b[i]]);
        }
    }
    out.extend(slices.first().cloned());
    out.extend(slices.last().cloned());
}

fn hull(out: &mut Vec<Face>) {
    loft(
        out,
        &[
            slice(1.0, 0.03, -0.05, -0.01),
            slice(0.5, 0.13, -0.08, 0.08),
            slice(-0.15, 0.22, -0.11, 0.16),
            slice(-0.78, 0.16, -0.08, 0.12),
        ],
    );
    // Canopy.
    loft(
        out,
        &[
            slice(0.52, 0.03, 0.06, 0.09),
            slice(0.3, 0.08, 0.1, 0.2),
            slice(0.0, 0.07, 0.14, 0.2),
        ],
    );
}

fn wing(out: &mut Vec<Face>, s: f32) {
    let at = |x: f32, y: f32, z: f32| [x * s, y, z];
    // Inner panel, then the outer one, drooping a little.
    out.push(vec![
        at(0.2, 0.2, 0.02),
        at(0.55, -0.12, 0.0),
        at(0.55, -0.62, 0.0),
        at(0.2, -0.62, 0.02),
    ]);
    out.push(vec![
        at(0.55, -0.12, 0.0),
        at(1.0, -0.5, -0.1),
        at(1.0, -0.74, -0.1),
        at(0.55, -0.62, 0.0),
    ]);
}

fn fin(out: &mut Vec<Face>, s: f32) {
    out.push(vec![
        [0.12 * s, -0.3, 0.13],
        [0.24 * s, -0.66, 0.42],
        [0.24 * s, -0.84, 0.42],
        [0.12 * s, -0.76, 0.11],
    ]);
}

/// An engine lying along the hull.
fn tube(out: &mut Vec<Face>, x: f32, z: f32, y0: f32, y1: f32, r: f32) {
    let ring = |y: f32, r: f32| -> Vec<P3> {
        (0..8)
            .map(|i| {
                let a = i as f32 / 8.0 * std::f32::consts::TAU;
                [x + r * a.cos(), y, z + r * a.sin()]
            })
            .collect()
    };
    loft(
        out,
        &[ring(y0, r * 0.7), ring(y0 - 0.12, r), ring(y1, r * 0.8)],
    );
}

fn wheel(out: &mut Vec<Face>, x: f32, y: f32) {
    let side = |dx: f32| -> Vec<P3> {
        (0..10)
            .map(|i| {
                let a = i as f32 / 10.0 * std::f32::consts::TAU;
                [x + dx, y + 0.17 * a.cos(), -0.14 + 0.17 * a.sin()]
            })
            .collect()
    };
    loft(out, &[side(-0.06), side(0.06)]);
}

/// Turns points of the drawing into points on screen.
#[derive(Clone, Copy)]
struct Camera {
    center: Pos2,
    scale: f32,
    yaw: f32,
}

impl Camera {
    /// The largest drawing whose shield numbers still fit in `rect`.
    fn fit(rect: Rect, yaw: f32) -> Camera {
        let unit = Camera {
            center: Pos2::ZERO,
            scale: 1.0,
            yaw: 0.0,
        };
        let mut seen = Rect::NOTHING;
        for i in 0..72 {
            seen.extend_with(unit.ring(LABEL_R, i as f32 * 5.0));
        }
        // Room for half a number on every side.
        let room = rect.shrink2(vec2(16.0, 9.0));
        let scale = (room.width() / seen.width())
            .min(room.height() / seen.height())
            .max(1.0);
        Camera {
            center: room.center() - seen.center().to_vec2() * scale,
            scale,
            yaw,
        }
    }

    /// The point on screen and how far away it is.
    fn see(&self, p: P3) -> (Pos2, f32) {
        let (sy, cy) = self.yaw.sin_cos();
        let (x, y, z) = (p[0] * cy - p[1] * sy, p[0] * sy + p[1] * cy, p[2]);
        let (sp, cp) = PITCH.sin_cos();
        let up = y * sp + z * cp;
        let depth = y * cp - z * sp;
        let near = 1.0 / (1.0 + depth * 0.14);
        (self.center + vec2(x, -up) * self.scale * near, depth)
    }

    /// A point on the shield ring: 0 degrees is the front, clockwise.
    fn ring(&self, r: f32, deg: f32) -> Pos2 {
        let (s, c) = deg.to_radians().sin_cos();
        self.see([r * s, r * c, RING_Z]).0
    }

    fn arc(&self, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
        let steps = ((a1 - a0).abs() / 4.0).ceil().max(2.0) as usize;
        (0..=steps)
            .map(|i| self.ring(r, a0 + (a1 - a0) * i as f32 / steps as f32))
            .collect()
    }
}

/// How much a face catches the light from above, 0 to 1.
fn light(f: &Face) -> f32 {
    let sub = |a: P3, b: P3| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let (u, v) = (sub(f[1], f[0]), sub(f[2], f[0]));
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
    (n[2] / len).abs()
}

/// The hull colour: the look's own accent, then amber and red as it drops.
fn hull_color(hull: Option<f32>) -> Color32 {
    match hull {
        Some(h) if h < 0.5 => level_color(h, 0.5, 0.3),
        _ => theme::accent_ink(),
    }
}

/// What the drawing shows.
pub struct Drawing {
    /// The vehicle kind the game reports.
    pub kind: Option<&'static str>,
    /// 0.0 to 1.0.
    pub hull: Option<f32>,
    /// Each shield face's name and level: one, two, or four in the order
    /// front, back, left, right. Empty when the game reports none.
    pub shields: Vec<(&'static str, f32)>,
}

/// Draws the vehicle and its shields into `size`.
pub fn draw(ui: &mut Ui, size: egui::Vec2, ship: &Drawing) {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    // A slow sway, only in the looks that already move (so it costs no extra
    // frames), and never with Reduce motion.
    let yaw = if widgets::fx::repaint_interval().is_some() {
        SWAY * (ui.input(|i| i.time) * 0.45).sin() as f32
    } else {
        0.0
    };
    let cam = Camera::fit(rect, yaw);
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));

    // The floor: two thin rings and a tick every 30 degrees.
    let floor = Stroke::new(1.0, theme::line());
    for r in [RING_R * 0.62, RING_R * 1.12] {
        p.add(Shape::line(cam.arc(r, 0.0, 360.0), floor));
    }
    for i in 0..12 {
        let a = i as f32 * 30.0;
        p.line_segment(
            [cam.ring(RING_R * 1.12, a), cam.ring(RING_R * 1.18, a)],
            floor,
        );
    }

    let info = shields(&p, &cam, &ship.shields);

    let col = hull_color(ship.hull);
    let mut faces: Vec<(f32, Vec<Pos2>, f32)> = Shape3::of(ship.kind)
        .faces()
        .iter()
        .map(|f| {
            let seen: Vec<(Pos2, f32)> = f.iter().map(|q| cam.see(q.map(|n| n * BODY))).collect();
            let depth = seen.iter().map(|s| s.1).sum::<f32>() / seen.len() as f32;
            (depth, seen.into_iter().map(|s| s.0).collect(), light(f))
        })
        .collect();
    // Far faces first, so near ones cover them.
    faces.sort_by(|a, b| b.0.total_cmp(&a.0));
    let edge = Stroke::new(1.0, theme::fade(col, 0.75));
    for (_, pts, lit) in faces {
        // A plain fan and separate edges: a face seen almost edge-on would
        // make a joined outline shoot out long spikes at its corners.
        let fill = theme::blend(theme::controls(), theme::fade(col, 0.1 + 0.32 * lit));
        let mut mesh = egui::Mesh::default();
        for q in &pts {
            mesh.colored_vertex(*q, fill);
        }
        for i in 2..pts.len() as u32 {
            mesh.add_triangle(0, i - 1, i);
        }
        p.add(Shape::mesh(mesh));
        for i in 0..pts.len() {
            p.line_segment([pts[i], pts[(i + 1) % pts.len()]], edge);
        }
    }

    let resp = resp.on_hover_text(format!(
        "{info}\nA simple shape, not a picture of your ship."
    ));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, info.clone()));
}

/// The shield ring: one ring for a bubble, halves for two faces, quarters
/// (front at the top) for four. Returns the reading in words.
fn shields(p: &egui::Painter, cam: &Camera, faces: &[(&str, f32)]) -> String {
    if faces.is_empty() {
        p.add(Shape::line(
            cam.arc(RING_R, 0.0, 360.0),
            Stroke::new(1.0, theme::line_strong()),
        ));
        return "Shields: not reported".to_string();
    }
    // Degrees, 0 = front, clockwise; gaps of 8 degrees between faces.
    let spans: &[(f32, f32)] = match faces.len() {
        1 => &[(0.0, 360.0)],
        2 => &[(-86.0, 86.0), (94.0, 266.0)],
        _ => &[(-41.0, 41.0), (139.0, 221.0), (229.0, 311.0), (49.0, 131.0)],
    };
    let mut info = Vec::new();
    for ((name, v), (a0, a1)) in faces.iter().zip(spans) {
        let v = v.clamp(0.0, 1.0);
        let col = level_color(v, 0.5, 0.1);
        let pts = cam.arc(RING_R, *a0, *a1);
        p.add(Shape::line(pts.clone(), Stroke::new(3.0, theme::line())));
        // Thicker the fuller the face.
        p.add(Shape::line(
            pts,
            Stroke::new(2.0 + 5.0 * v, theme::fade(col, 0.65 + 0.35 * v)),
        ));
        if faces.len() > 1 {
            p.text(
                cam.ring(LABEL_R, (a0 + a1) / 2.0),
                egui::Align2::CENTER_CENTER,
                format!("{:.0}", v * 100.0),
                egui::FontId::new(13.0, theme::mono_bold()),
                col,
            );
        }
        info.push(format!("{name} {:.0} %", v * 100.0));
    }
    format!("Shields: {}", info.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn cam() -> Camera {
        Camera::fit(Rect::from_min_size(pos2(0.0, 0.0), vec2(330.0, 225.0)), 0.0)
    }

    #[test]
    fn the_front_is_at_the_top_and_right_is_right() {
        let c = cam();
        assert!(c.ring(1.0, 0.0).y < c.ring(1.0, 180.0).y);
        assert!(c.ring(1.0, 90.0).x > c.ring(1.0, 270.0).x);
    }

    #[test]
    fn every_shape_stays_inside_its_box_while_it_sways() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(330.0, 225.0));
        for shape in [Shape3::Spacecraft, Shape3::Ground, Shape3::Hull] {
            for yaw in [-SWAY, 0.0, SWAY] {
                let c = Camera::fit(rect, yaw);
                for deg in [0.0, 90.0, 180.0, 270.0] {
                    assert!(rect.contains(c.ring(LABEL_R, deg)), "{yaw} {deg}");
                }
                for p in shape.faces().iter().flatten() {
                    assert!(rect.contains(c.see(*p).0), "{shape:?} {p:?}");
                }
            }
        }
    }

    #[test]
    fn the_shape_follows_the_kind_the_game_reports() {
        assert_eq!(Shape3::of(Some("Spaceship")), Shape3::Spacecraft);
        assert_eq!(Shape3::of(Some("Ground")), Shape3::Ground);
        assert_eq!(Shape3::of(Some("Boat")), Shape3::Hull);
        assert_eq!(Shape3::of(None), Shape3::Spacecraft);
    }

    #[test]
    fn the_hull_turns_amber_then_red() {
        assert_eq!(hull_color(Some(0.9)), theme::accent_ink());
        assert_eq!(hull_color(Some(0.4)), theme::warning());
        assert_eq!(hull_color(Some(0.2)), theme::hostile());
        assert_eq!(hull_color(None), theme::accent_ink());
    }
}
