//! Zoom and pan of the enlarged picture: the maths only, no drawing.
//!
//! Everything is in screen points relative to the top left of the
//! viewport the picture is shown in. `scale` is screen points per pixel of
//! the picture as held (its texture); `offset` is where the picture's top
//! left corner sits in the viewport.

use egui::{vec2, Rect, Vec2};

/// The most a picture is enlarged: 400% of its original pixels.
pub const MAX_ZOOM: f32 = 4.0;

/// One button press or key press zooms in or out by this much.
pub const STEP: f32 = 1.25;

/// The scale at which the whole `image` fits in `view`.
pub fn fit_scale(image: Vec2, view: Vec2) -> f32 {
    if image.x <= 0.0 || image.y <= 0.0 {
        return 1.0;
    }
    (view.x / image.x)
        .min(view.y / image.y)
        .max(f32::MIN_POSITIVE)
}

/// The smallest and largest scale: no smaller than fitting the whole
/// picture, and up to [`MAX_ZOOM`] times `full` (the scale that shows one
/// original pixel per screen point). A picture so small that it fits only
/// above that is shown fitted.
pub fn limits(fit: f32, full: f32) -> (f32, f32) {
    (fit, (MAX_ZOOM * full).max(fit))
}

/// Where the picture sits when `image` (in picture pixels) is shown at
/// `scale` in the middle of `view`.
pub fn centred(image: Vec2, scale: f32, view: Vec2) -> Vec2 {
    (view - image * scale) / 2.0
}

/// The offset after zooming from `scale` to `to`, so that the picture
/// point under `anchor` (a point in the viewport, such as the pointer)
/// stays under it.
pub fn zoom_about(offset: Vec2, scale: f32, to: f32, anchor: Vec2) -> Vec2 {
    anchor - (anchor - offset) * (to / scale)
}

/// Keeps the picture in view: along an axis where it is smaller than the
/// viewport it is centred, and where it is larger its edges cannot come
/// inside the viewport, so it can never be dragged out of view.
pub fn clamp_offset(offset: Vec2, shown: Vec2, view: Vec2) -> Vec2 {
    let axis = |o: f32, s: f32, v: f32| {
        if s <= v {
            (v - s) / 2.0
        } else {
            o.clamp(v - s, 0.0)
        }
    };
    vec2(
        axis(offset.x, shown.x, view.x),
        axis(offset.y, shown.y, view.y),
    )
}

/// The scale and offset that fit `part` of the picture (in picture
/// pixels) in `view`, within `limits`, centred on it and kept in view.
pub fn fit_part(part: Rect, image: Vec2, view: Vec2, limits: (f32, f32)) -> (f32, Vec2) {
    let scale = fit_scale(part.size(), view).clamp(limits.0, limits.1);
    let offset = view / 2.0 - part.center().to_vec2() * scale;
    (scale, clamp_offset(offset, image * scale, view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_wide_screenshot_fits_by_its_width_and_is_centred() {
        let image = vec2(2560.0, 720.0);
        let view = vec2(1200.0, 800.0);
        let s = fit_scale(image, view);
        assert!(near(s, 1200.0 / 2560.0), "{s}");
        let o = centred(image, s, view);
        assert!(near(o.x, 0.0), "{o:?}");
        assert!(near(o.y, (800.0 - 720.0 * s) / 2.0), "{o:?}");
        // Already in view: the clamp leaves it as it is.
        let c = clamp_offset(o, image * s, view);
        assert!(near(c.x, o.x) && near(c.y, o.y), "{c:?}");
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let offset = vec2(-300.0, 40.0);
        let (from, to) = (0.5, 1.7);
        let pointer = vec2(410.0, 222.0);
        let before = (pointer - offset) / from;
        let o = zoom_about(offset, from, to, pointer);
        let after = (pointer - o) / to;
        assert!(near(before.x, after.x) && near(before.y, after.y));
        // And back out again.
        let o2 = zoom_about(o, to, from, pointer);
        assert!(near(o2.x, offset.x) && near(o2.y, offset.y), "{o2:?}");
    }

    #[test]
    fn the_picture_cannot_be_dragged_out_of_view() {
        let view = vec2(1200.0, 800.0);
        let shown = vec2(5120.0, 1440.0);
        // Dragged far to the right and down: its top left edge stops at
        // the viewport's.
        let c = clamp_offset(vec2(9000.0, 9000.0), shown, view);
        assert_eq!(c, vec2(0.0, 0.0));
        // Far to the left and up: its bottom right edge stops at the
        // viewport's.
        let c = clamp_offset(vec2(-9000.0, -9000.0), shown, view);
        assert_eq!(c, vec2(1200.0 - 5120.0, 800.0 - 1440.0));
        // Narrower than the viewport: centred whatever the drag.
        let c = clamp_offset(vec2(-500.0, 0.0), vec2(600.0, 1440.0), view);
        assert!(near(c.x, 300.0), "{c:?}");
        // Some of it is always in view.
        let r = Rect::from_min_size(c.to_pos2(), vec2(600.0, 1440.0));
        assert!(r.intersects(Rect::from_min_size(pos2(0.0, 0.0), view)));
    }

    #[test]
    fn zoom_stays_between_fit_and_four_times_the_original_pixels() {
        // A 5120 wide screenshot held at 2560: one original pixel per
        // point is two points per held pixel.
        let (lo, hi) = limits(0.47, 2.0);
        assert_eq!(lo, 0.47);
        assert_eq!(hi, 8.0);
        // A picture that only fits when enlarged past that is fitted.
        let (lo, hi) = limits(12.0, 1.0);
        assert_eq!((lo, hi), (12.0, 12.0));
    }

    #[test]
    fn a_part_of_the_picture_fills_the_view() {
        let image = vec2(2560.0, 720.0);
        let view = vec2(1200.0, 800.0);
        let part = Rect::from_min_size(pos2(1000.0, 100.0), vec2(600.0, 500.0));
        let lim = limits(fit_scale(image, view), 2.0);
        let (s, o) = fit_part(part, image, view, lim);
        assert!(near(s, 1.6), "{s}");
        // The part's middle is in the middle of the view.
        let mid = o + part.center().to_vec2() * s;
        assert!(near(mid.x, 600.0) && near(mid.y, 400.0), "{mid:?}");
        // Tiny parts stop at the largest zoom.
        let tiny = Rect::from_min_size(pos2(10.0, 10.0), vec2(2.0, 2.0));
        let (s, _) = fit_part(tiny, image, view, lim);
        assert!(near(s, 8.0), "{s}");
    }
}
