//! Curves as strokes (`World::set_strokes`): a polyline whose joints stay closed at any zoom.
//!
//! A stroke is a straight segment with square ends, so two segments meeting at an angle leave a
//! wedge open on the outside of the turn, as wide as half the stroke times the angle. Each segment
//! is therefore lengthened at a joint by half its width times the tangent of half the turn (the
//! miter), which closes the wedge exactly; the overlap on the inside is hidden under opaque
//! colours. Curves are sampled finely enough that a turn between two segments stays small (at most
//! [`MAX_TURN`] radians), so the miter never reaches far past the curve.

use lince_content::world::Stroke;

/// The largest turn between two segments of a sampled curve, in radians (3°).
pub const MAX_TURN: f32 = 0.052;

/// Strokes along `points`, `width` wide, joined without gaps.
pub fn polyline(points: &[[f32; 2]], width: f32, colour: u32, out: &mut Vec<Stroke>) {
    if points.len() < 2 {
        return;
    }
    let dir = |a: [f32; 2], b: [f32; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt();
        if l > 0.0 { Some([dx / l, dy / l]) } else { None }
    };
    // How far to lengthen a segment at the joint between directions `u` and `v`.
    let miter = |u: [f32; 2], v: [f32; 2]| {
        let cos = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0);
        let half = cos.acos() * 0.5;
        // Never more than the width: a sharp turn would throw the miter far out.
        (width * 0.5 * half.tan()).min(width)
    };
    let n = points.len();
    for i in 0..n - 1 {
        let (a, b) = (points[i], points[i + 1]);
        let Some(d) = dir(a, b) else { continue };
        let before = if i > 0 { dir(points[i - 1], a).map_or(0.0, |p| miter(p, d)) } else { 0.0 };
        let after = if i + 2 < n { dir(b, points[i + 2]).map_or(0.0, |q| miter(d, q)) } else { 0.0 };
        out.push(Stroke { a: [a[0] - d[0] * before, a[1] - d[1] * before], b: [b[0] + d[0] * after, b[1] + d[1] * after], width, colour });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_line_is_not_lengthened_and_a_turn_is_mitred() {
        let mut out = Vec::new();
        polyline(&[[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]], 4.0, 1, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].a, out[0].b), ([0.0, 0.0], [10.0, 0.0]));
        assert_eq!((out[1].a, out[1].b), ([10.0, 0.0], [20.0, 0.0]));
        // A right angle: each segment reaches half the width past the corner (tan 45° = 1).
        out.clear();
        polyline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], 4.0, 1, &mut out);
        assert!((out[0].b[0] - 12.0).abs() < 1e-4, "{:?}", out[0]);
        assert!((out[1].a[1] + 2.0).abs() < 1e-4, "{:?}", out[1]);
    }

    #[test]
    fn repeated_points_are_skipped() {
        let mut out = Vec::new();
        polyline(&[[0.0, 0.0], [0.0, 0.0], [5.0, 0.0]], 2.0, 1, &mut out);
        assert_eq!(out.len(), 1);
    }
}
