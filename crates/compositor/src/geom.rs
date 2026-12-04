//! Pure geometry of surface content: sizes, and damage mapped between buffer pixels and
//! surface-local logical units through buffer scale, buffer transform and viewport.
//!
//! The chain, buffer to surface: the buffer (size `B`) is turned back by the inverse of the
//! buffer transform and divided by the buffer scale, giving the *content* space (size `L`); the
//! viewport crops `src` out of it and stretches that to `dst`, giving the surface. Conversions
//! of damage round outwards, so a converted rectangle always covers the original.

use crate::types::{Damage, Rect, RectF, Transform};

/// Content parameters of one surface state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentGeometry {
    pub buffer: [i32; 2],
    pub scale: i32,
    pub transform: Transform,
    pub src: Option<RectF>,
    pub dst: Option<[i32; 2]>,
}

impl ContentGeometry {
    /// Size of the content space `L`: the buffer turned back and divided by the scale.
    pub fn content_size(&self) -> [i32; 2] {
        let s = self.scale.max(1);
        let [w, h] = if self.transform.swaps_axes() {
            [self.buffer[1], self.buffer[0]]
        } else {
            self.buffer
        };
        [w / s, h / s]
    }

    /// Size of the surface in logical units.
    pub fn surface_size(&self) -> [i32; 2] {
        if let Some(d) = self.dst {
            return d;
        }
        if let Some(src) = self.src {
            return [src.w.round() as i32, src.h.round() as i32];
        }
        self.content_size()
    }

    fn src_rect(&self) -> RectF {
        self.src.unwrap_or_else(|| {
            let [w, h] = self.content_size();
            RectF {
                x: 0.0,
                y: 0.0,
                w: f64::from(w),
                h: f64::from(h),
            }
        })
    }

    /// A rectangle of buffer pixels as surface-local logical units, clipped to the surface.
    pub fn buffer_to_surface(&self, r: Rect) -> Option<Rect> {
        let r = r.intersection(&Rect::new(0, 0, self.buffer[0], self.buffer[1]))?;
        let t = inverse(self.transform);
        let rb = transform_rect_in(t, r, self.buffer);
        let s = f64::from(self.scale.max(1));
        let c = [
            f64::from(rb.x) / s,
            f64::from(rb.y) / s,
            f64::from(rb.x + rb.w) / s,
            f64::from(rb.y + rb.h) / s,
        ];
        let src = self.src_rect();
        let [sw, sh] = self.surface_size();
        if src.w <= 0.0 || src.h <= 0.0 {
            return None;
        }
        let kx = f64::from(sw) / src.w;
        let ky = f64::from(sh) / src.h;
        let x0 = (c[0] - src.x) * kx;
        let y0 = (c[1] - src.y) * ky;
        let x1 = (c[2] - src.x) * kx;
        let y1 = (c[3] - src.y) * ky;
        covering(x0, y0, x1, y1).intersection(&Rect::new(0, 0, sw, sh))
    }

    /// A rectangle of surface-local logical units as buffer pixels, clipped to the buffer.
    pub fn surface_to_buffer(&self, r: Rect) -> Option<Rect> {
        let [sw, sh] = self.surface_size();
        let r = r.intersection(&Rect::new(0, 0, sw, sh))?;
        let src = self.src_rect();
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let kx = src.w / f64::from(sw);
        let ky = src.h / f64::from(sh);
        let s = f64::from(self.scale.max(1));
        let x0 = (src.x + f64::from(r.x) * kx) * s;
        let y0 = (src.y + f64::from(r.y) * ky) * s;
        let x1 = (src.x + f64::from(r.x + r.w) * kx) * s;
        let y1 = (src.y + f64::from(r.y + r.h) * ky) * s;
        let scaled = covering(x0, y0, x1, y1);
        let [cw, ch] = self.content_size();
        let area = [cw * self.scale.max(1), ch * self.scale.max(1)];
        let rb = transform_rect_in(self.transform, scaled, area);
        rb.intersection(&Rect::new(0, 0, self.buffer[0], self.buffer[1]))
    }
}

impl ContentGeometry {
    /// The part of the buffer the surface shows, `[x, y, width, height]` in buffer pixels
    /// (fractional under a viewport source), where the buffer lies as the client drew it, before
    /// its transform is undone. `None` when the whole buffer is shown — no viewport source, or
    /// one covering the content exactly. What the Stage samples: texture coordinates are this
    /// divided by the buffer size, oriented by [`ContentGeometry::transform`].
    pub fn buffer_source(&self) -> Option<[f64; 4]> {
        let src = self.src?;
        let [cw, ch] = self.content_size();
        if src.x == 0.0 && src.y == 0.0 && src.w == f64::from(cw) && src.h == f64::from(ch) {
            return None;
        }
        let s = f64::from(self.scale.max(1));
        let scaled = [src.x * s, src.y * s, src.w * s, src.h * s];
        let area = [f64::from(cw) * s, f64::from(ch) * s];
        Some(transform_rectf_in(self.transform, scaled, area))
    }
}

/// [`transform_rect_in`] for fractional rectangles `[x, y, w, h]`.
pub fn transform_rectf_in(t: Transform, r: [f64; 4], area: [f64; 2]) -> [f64; 4] {
    let [aw, ah] = area;
    let [rx, ry, rw, rh] = r;
    let (w, h) = if t.swaps_axes() { (rh, rw) } else { (rw, rh) };
    let (x, y) = match t {
        Transform::Normal => (rx, ry),
        Transform::Rotate90 => (ah - ry - rh, rx),
        Transform::Rotate180 => (aw - rx - rw, ah - ry - rh),
        Transform::Rotate270 => (ry, aw - rx - rw),
        Transform::Flipped => (aw - rx - rw, ry),
        Transform::Flipped90 => (ah - ry - rh, aw - rx - rw),
        Transform::Flipped180 => (rx, ah - ry - rh),
        Transform::Flipped270 => (ry, rx),
    };
    [x, y, w, h]
}

fn covering(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    let (xa, xb) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
    let (ya, yb) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
    let x = xa.floor() as i32;
    let y = ya.floor() as i32;
    Rect::new(x, y, xb.ceil() as i32 - x, yb.ceil() as i32 - y)
}

/// The transform that undoes `t` (rotations reverse, flips are their own inverse).
pub fn inverse(t: Transform) -> Transform {
    match t {
        Transform::Rotate90 => Transform::Rotate270,
        Transform::Rotate270 => Transform::Rotate90,
        other => other,
    }
}

/// Applies `t` to a rectangle inside an area of size `area` (before the transform), as
/// `wl_output.transform` defines it. The result lives in the transformed area.
pub fn transform_rect_in(t: Transform, r: Rect, area: [i32; 2]) -> Rect {
    let [aw, ah] = area;
    let (w, h) = if t.swaps_axes() {
        (r.h, r.w)
    } else {
        (r.w, r.h)
    };
    let (x, y) = match t {
        Transform::Normal => (r.x, r.y),
        Transform::Rotate90 => (ah - r.y - r.h, r.x),
        Transform::Rotate180 => (aw - r.x - r.w, ah - r.y - r.h),
        Transform::Rotate270 => (r.y, aw - r.x - r.w),
        Transform::Flipped => (aw - r.x - r.w, r.y),
        Transform::Flipped90 => (ah - r.y - r.h, aw - r.x - r.w),
        Transform::Flipped180 => (r.x, ah - r.y - r.h),
        Transform::Flipped270 => (r.y, r.x),
    };
    Rect::new(x, y, w, h)
}

/// Collects rectangles into a damage, clipped to `extent`; more than [`Damage::MAX_RECTS`] or
/// one covering the extent makes it full.
pub fn collect_damage(rects: impl IntoIterator<Item = Rect>, extent: Rect) -> Damage {
    let mut out: Vec<Rect> = Vec::new();
    for r in rects {
        let Some(r) = r.intersection(&extent) else {
            continue;
        };
        if r == extent {
            return Damage::Full;
        }
        if out.iter().any(|o| o.intersection(&r) == Some(r)) {
            continue;
        }
        out.retain(|o| r.intersection(o) != Some(*o));
        out.push(r);
        if out.len() > Damage::MAX_RECTS {
            return Damage::Full;
        }
    }
    if out.is_empty() {
        Damage::None
    } else {
        Damage::Rects(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(buffer: [i32; 2], scale: i32, transform: Transform) -> ContentGeometry {
        ContentGeometry {
            buffer,
            scale,
            transform,
            src: None,
            dst: None,
        }
    }

    #[test]
    fn surface_size_follows_scale_transform_and_viewport() {
        assert_eq!(
            plain([200, 100], 1, Transform::Normal).surface_size(),
            [200, 100]
        );
        assert_eq!(
            plain([200, 100], 2, Transform::Normal).surface_size(),
            [100, 50]
        );
        assert_eq!(
            plain([200, 100], 1, Transform::Rotate90).surface_size(),
            [100, 200]
        );
        let mut g = plain([200, 100], 1, Transform::Normal);
        g.src = Some(RectF {
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 40.0,
        });
        assert_eq!(g.surface_size(), [50, 40]);
        g.dst = Some([500, 400]);
        assert_eq!(g.surface_size(), [500, 400]);
    }

    #[test]
    fn identity_maps_damage_unchanged() {
        let g = plain([100, 80], 1, Transform::Normal);
        let r = Rect::new(10, 20, 30, 40);
        assert_eq!(g.buffer_to_surface(r), Some(r));
        assert_eq!(g.surface_to_buffer(r), Some(r));
    }

    #[test]
    fn scale_rounds_outwards() {
        let g = plain([100, 80], 2, Transform::Normal);
        assert_eq!(
            g.buffer_to_surface(Rect::new(1, 1, 1, 1)),
            Some(Rect::new(0, 0, 1, 1))
        );
        assert_eq!(
            g.surface_to_buffer(Rect::new(3, 4, 5, 6)),
            Some(Rect::new(6, 8, 10, 12))
        );
    }

    #[test]
    fn rotation_round_trips() {
        for t in [
            Transform::Normal,
            Transform::Rotate90,
            Transform::Rotate180,
            Transform::Rotate270,
            Transform::Flipped,
            Transform::Flipped90,
            Transform::Flipped180,
            Transform::Flipped270,
        ] {
            let g = plain([120, 60], 1, t);
            let s = Rect::new(5, 7, 11, 13);
            let b = g.surface_to_buffer(s).expect("inside");
            assert_eq!(g.buffer_to_surface(b), Some(s), "transform {t:?}");
        }
    }

    #[test]
    fn rotate90_puts_the_surface_origin_at_the_buffer_top_right() {
        let g = plain([60, 120], 1, Transform::Rotate90);
        assert_eq!(g.surface_size(), [120, 60]);
        assert_eq!(
            g.surface_to_buffer(Rect::new(0, 0, 1, 1)),
            Some(Rect::new(59, 0, 1, 1))
        );
    }

    #[test]
    fn viewport_crop_and_stretch() {
        let mut g = plain([200, 200], 1, Transform::Normal);
        g.src = Some(RectF {
            x: 100.0,
            y: 100.0,
            w: 100.0,
            h: 100.0,
        });
        g.dst = Some([50, 50]);
        assert_eq!(g.buffer_to_surface(Rect::new(0, 0, 100, 100)), None);
        assert_eq!(
            g.buffer_to_surface(Rect::new(100, 100, 2, 2)),
            Some(Rect::new(0, 0, 1, 1))
        );
        assert_eq!(
            g.surface_to_buffer(Rect::new(0, 0, 50, 50)),
            Some(Rect::new(100, 100, 100, 100))
        );
    }

    #[test]
    fn the_source_rectangle_is_given_in_buffer_pixels() {
        assert_eq!(
            plain([1920, 1088], 1, Transform::Normal).buffer_source(),
            None
        );
        let mut g = plain([200, 100], 2, Transform::Normal);
        g.src = Some(RectF {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 50.0,
        });
        assert_eq!(g.buffer_source(), None);
        let mut v = plain([1920, 1088], 1, Transform::Normal);
        v.src = Some(RectF {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        });
        v.dst = Some([1280, 720]);
        assert_eq!(v.buffer_source(), Some([0.0, 0.0, 1920.0, 1080.0]));
        g.src = Some(RectF {
            x: 10.0,
            y: 5.0,
            w: 20.5,
            h: 10.0,
        });
        assert_eq!(g.buffer_source(), Some([20.0, 10.0, 41.0, 20.0]));
        let mut r = plain([60, 120], 1, Transform::Rotate90);
        r.src = Some(RectF {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 20.0,
        });
        assert_eq!(r.buffer_source(), Some([40.0, 0.0, 20.0, 10.0]));
        let whole = r
            .surface_to_buffer(Rect::new(0, 0, 10, 20))
            .map(|b| [b.x, b.y, b.w, b.h].map(f64::from));
        assert_eq!(
            r.buffer_source().map(|s| s.map(f64::round)),
            whole.map(|w| w.map(f64::round)),
            "agrees with the damage mapping"
        );
    }

    #[test]
    fn a_region_becomes_rectangles_covering_exactly_it() {
        use crate::types::{Region, RegionOp};
        let area = |v: &[Rect]| {
            v.iter()
                .map(|r| i64::from(r.w) * i64::from(r.h))
                .sum::<i64>()
        };
        let r = Region {
            ops: vec![
                RegionOp::Add(Rect::new(0, 0, 900, 600)),
                RegionOp::Subtract(Rect::new(0, 0, 8, 8)),
                RegionOp::Subtract(Rect::new(892, 0, 8, 8)),
            ],
        };
        let rects = r.rects();
        assert_eq!(area(&rects), 900 * 600 - 2 * 64);
        for (x, y) in [(0, 0), (7, 7), (895, 3)] {
            assert!(
                !rects.iter().any(|q| q.contains(f64::from(x), f64::from(y))),
                "({x}, {y}) is cut away"
            );
        }
        assert!(rects.iter().any(|q| q.contains(450.0, 300.0)));
        let r = Region {
            ops: vec![
                RegionOp::Add(Rect::new(10, 10, 5, 5)),
                RegionOp::Subtract(Rect::new(100, 100, 5, 5)),
            ],
        };
        assert_eq!(r.rects(), vec![Rect::new(10, 10, 5, 5)]);
        assert!(Region::default().rects().is_empty());
        let mut ops = vec![RegionOp::Add(Rect::new(0, 0, 1000, 1000))];
        ops.extend((0..40).map(|i| RegionOp::Subtract(Rect::new(i * 24 + 2, i * 24 + 2, 3, 3))));
        let rects = Region { ops }.rects();
        assert!(rects.len() <= Region::MAX_RECTS);
        assert!(area(&rects) <= 1000 * 1000 - 40 * 9);
    }

    #[test]
    fn damage_collapses_to_full() {
        let extent = Rect::new(0, 0, 100, 100);
        assert_eq!(collect_damage([], extent), Damage::None);
        assert_eq!(
            collect_damage([Rect::new(-10, -10, 200, 200)], extent),
            Damage::Full
        );
        let many = (0..20).map(|i| Rect::new(i * 4, 0, 2, 2));
        assert_eq!(collect_damage(many, extent), Damage::Full);
        let d = collect_damage(
            [
                Rect::new(0, 0, 10, 10),
                Rect::new(2, 2, 3, 3),
                Rect::new(50, 50, 5, 5),
            ],
            extent,
        );
        assert_eq!(
            d,
            Damage::Rects(vec![Rect::new(0, 0, 10, 10), Rect::new(50, 50, 5, 5)])
        );
    }
}
