//! Signed 3D clearance in millimetres. A convex extrusion is refined from its enclosing
//! box to its accepted profile. Unsupported cuts retain the enclosure as an outer bound.
//! A positive box gap proves separation, an overlap alone cannot prove contact on a cut.
use super::{Clearance, PathResult, Witness};
use crate::cad::solid::{Program, Segment, Step};
use lince_scene::ids::SlotId;
use parry3d_f64::{
    math::{Pose, Vector},
    query,
    shape::ConvexPolyhedron,
};
use std::sync::Arc;

mod section;

pub type Point = [f64; 3];

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Geometry {
    #[default]
    Box,
    /// A verified outer bound. Separation proves clearance, overlap needs refinement.
    Envelope,
    /// An illustrative shape with unknown extent. Neither result proves clearance.
    Preview,
    Cells {
        parts: Arc<[Vec<Point>]>,
        error_mm: f64,
    },
    Profile {
        vertices: Arc<[Point]>,
        error_mm: f64,
    },
}

impl Geometry {
    /// The fast rectangular sweep is exact only when all eight corners of the
    /// enclosure are present in the convex profile. Tapers need the spatial sweep.
    pub fn needs_profile_sweep(&self, half: Point) -> bool {
        let Self::Profile { vertices, .. } = self else {
            return matches!(self, Self::Cells { .. });
        };
        !(0..8).all(|bits| {
            vertices.iter().any(|p| {
                (0..3).all(|k| {
                    let corner = if bits & (1 << k) == 0 {
                        -half[k]
                    } else {
                        half[k]
                    };
                    (p[k] - corner).abs() <= 1e-10
                })
            })
        })
    }

    /// Points are relative to the block centre before any occurrence transforms.
    pub fn from_program(program: &Program, centre: Point) -> Self {
        match Self::convex(program, centre) {
            Self::Envelope => section::decompose(program, centre).unwrap_or(Self::Envelope),
            shape => shape,
        }
    }

    fn convex(program: &Program, centre: Point) -> Self {
        let [
            Step::Extrude {
                frame,
                region,
                height_mm,
                top_scale,
                ..
            },
        ] = program.steps.as_slice()
        else {
            return Self::Envelope;
        };
        if !region.holes.is_empty() || *top_scale <= 0. {
            return Self::Envelope;
        }
        let mut ring = Vec::new();
        let mut error: f64 = 0.;
        let orientation = region.outer.moments()[0].signum();
        for segment in &region.outer.segments {
            match *segment {
                Segment::Line { from, .. } => ring.push(from),
                Segment::Arc {
                    centre,
                    radius,
                    start_rad,
                    sweep_rad,
                } => {
                    if sweep_rad * orientation < 0. {
                        return Self::Envelope;
                    }
                    let n = ((sweep_rad.abs() * (radius / 0.008).sqrt()).ceil() as usize)
                        .clamp(4, 1024);
                    let step = sweep_rad / n as f64;
                    error = error.max(radius * (1. - (step * 0.5).cos()) * top_scale.max(1.));
                    for i in 0..n {
                        let (s, c) = (start_rad + step * i as f64).sin_cos();
                        ring.push([centre[0] + radius * c, centre[1] + radius * s]);
                    }
                }
            }
            if ring.len() > 4096 {
                return Self::Envelope;
            }
        }
        if ring.len() < 3 {
            return Self::Envelope;
        }
        let mut vertices = Vec::new();
        for i in 0..ring.len() {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            let c = ring[(i + 2) % ring.len()];
            if ((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])) * orientation < 0. {
                return Self::Envelope;
            }
            for (factor, z) in [(1., 0.), (*top_scale, *height_mm)] {
                let p = frame.point(a.map(|x| x * factor));
                vertices.push([0, 1, 2].map(|k| p[k] + frame.normal[k] * z - centre[k]));
            }
        }
        Self::Profile {
            vertices: vertices.into(),
            error_mm: error + program.tolerance_mm,
        }
    }
}

/// Earliest possible meeting of a fixed cable span and a translating oriented box.
/// Inflate each slab by the cable radius plus any manufacturing and chord errors.
/// A hit near a rounded corner is conservative. With zero padding this is an exact
/// centreline intersection, even for a span or a stroke parallel to a face.
pub fn span_sweep(
    span: [Point; 2],
    centre: Point,
    axes: [Point; 3],
    half: Point,
    shift: Point,
    padding: f64,
) -> Option<(f64, Point)> {
    let dot = |u: Point, v: Point| (0..3).map(|i| u[i] * v[i]).sum::<f64>();
    let origin = [0, 1, 2].map(|k| span[0][k] - centre[k]);
    let delta = [0, 1, 2].map(|k| span[1][k] - span[0][k]);
    // Clip the unit square in (distance fraction along span, fraction of stroke)
    // against the six slab inequalities. The remaining vertices bound every hit.
    let mut uv = vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
    for (axis, extent) in axes.into_iter().zip(half) {
        let a = dot(origin, axis);
        let b = dot(delta, axis);
        let c = dot(shift, axis);
        for sign in [-1., 1.] {
            let gap = |[s, t]: [f64; 2]| sign * (a + b * s - c * t) - extent - padding;
            let mut before = *uv.last()?;
            let mut next = Vec::with_capacity(uv.len() + 2);
            for after in uv {
                let (p, q) = (gap(before), gap(after));
                if (p <= 0.) != (q <= 0.) {
                    next.push([0, 1].map(|i| before[i] + (after[i] - before[i]) * (p / (p - q))));
                }
                if q <= 0. {
                    next.push(after);
                }
                before = after;
            }
            uv = next;
        }
    }
    let [s, t] = uv.into_iter().min_by(|x, y| x[1].total_cmp(&y[1]))?;
    Some((t, [0, 1, 2].map(|i| span[0][i] + s * delta[i])))
}

struct Cell {
    shape: ConvexPolyhedron,
    min: Point,
    max: Point,
}

pub struct Body {
    cells: Vec<Cell>,
    pub occurrence: Vec<SlotId>,
    pub name: String,
    pub error_mm: f64,
    pub envelope: bool,
    pub preview: bool,
    reach: f64,
}

impl Body {
    pub fn placed(
        path: Vec<SlotId>,
        name: String,
        centre: Point,
        axes: [Point; 3],
        half: Point,
        geometry: &Geometry,
    ) -> Result<Self, String> {
        let transform = |p: Point| {
            Vector::from_array(
                [0, 1, 2].map(|i| centre[i] + (0..3).map(|k| axes[k][i] * p[k]).sum::<f64>()),
            )
        };
        let (groups, error_mm) = match geometry {
            Geometry::Cells { parts, error_mm } => (
                parts.iter().map(|part| part.iter().copied().map(transform).collect::<Vec<_>>()).collect(),
                *error_mm,
            ),
            Geometry::Profile { vertices, error_mm } => (
                vec![vertices.iter().copied().map(transform).collect::<Vec<_>>()],
                *error_mm,
            ),
            _ => (
                vec![(0..8)
                    .map(|bits| transform([0, 1, 2].map(|k| {
                        if bits & (1 << k) == 0 { -half[k] } else { half[k] }
                    }))).collect()],
                0.,
            ),
        };
        if groups.is_empty() || half.iter().any(|h| !h.is_finite() || *h <= 0.)
            || !(error_mm >= 0. && error_mm.is_finite())
            || axes.iter().enumerate().any(|(i, u)| {
                axes.iter().enumerate().any(|(j, v)| {
                    let dot = (0..3).map(|k| u[k] * v[k]).sum::<f64>();
                    (dot - if i == j {1.} else {0.}).abs() > 1e-8
                })
            })
        {
            return Err(format!("{name} has invalid bounds or axes"));
        }
        let mut cells = Vec::with_capacity(groups.len());
        let mut reach: f64 = 0.;
        for points in groups {
            let mut min = [f64::INFINITY;3];
            let mut max = [f64::NEG_INFINITY;3];
            for p in &points {
                if !p.is_finite() { return Err(format!("{name} has nonfinite vertices")); }
                reach = reach.max(p.length());
                for (k, v) in p.to_array().into_iter().enumerate() {
                    min[k] = min[k].min(v);
                    max[k] = max[k].max(v);
                }
            }
            let shape = ConvexPolyhedron::from_convex_hull(&points)
                .ok_or_else(|| format!("Unresolved geometry for {name}"))?;
            cells.push(Cell { shape, min, max });
        }
        Ok(Self {
            cells,
            occurrence: path,
            name,
            error_mm: error_mm + 1e-8 + reach * 1e-12,
            envelope: matches!(geometry, Geometry::Envelope),
            preview: matches!(geometry, Geometry::Preview),
            reach,
        })
    }
}

fn at(a: &Body, b: &Body, x: &Cell, y: &Cell, d: Vector) -> Result<Clearance, String> {
    let c = query::contact(
        &Pose::translation(d.x, d.y, d.z),
        &x.shape,
        &Pose::translation(0., 0., 0.),
        &y.shape,
        a.reach + b.reach + d.length() + 1.,
    )
    .map_err(|_| "Unsupported contact geometry")?
    .ok_or("Unresolved nearest features")?;
    if !c.dist.is_finite() || !c.point1.is_finite() || !c.point2.is_finite() {
        return Err("Unresolved numerical contact".into());
    }
    let witness = |body: &Body, p: Vector| Witness {
        occurrence: body.occurrence.clone(),
        feature: Some(body.name.clone()),
        point_mm: p.to_array(),
    };
    Ok(Clearance {
        gap_mm: c.dist,
        bound_mm: a.error_mm + b.error_mm,
        witness: [witness(a, c.point1), witness(b, c.point2)],
    })
}

pub fn clearance(a: &Body, b: &Body) -> Result<Clearance, String> {
    Ok(along_path(a, b, &[[0.; 3]], 0.)?.minimum)
}

/// The minimum of convex distances need not itself be convex. Search each candidate
/// pair separately. For an interference we report the deepest local overlap of
/// material cells, not the translation needed to separate the whole assembly.
pub fn along_path(a: &Body, b: &Body, points: &[Point], threshold: f64) -> Result<PathResult, String> {
    if points.is_empty() || !threshold.is_finite() || points.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Give a finite clearance and motion path".into());
    }
    let lo = [0,1,2].map(|k| points.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min));
    let hi = [0,1,2].map(|k| points.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max));
    let mut best: Option<PathResult> = None;
    let mut budget = 200_000usize;
    let cost = 1usize.saturating_add(210usize.saturating_mul(points.len() - 1));
    for x in &a.cells {
        for y in &b.cells {
            if let Some(r) = &best {
                let margin = r.minimum.gap_mm.max(threshold).max(0.) + a.error_mm + b.error_mm;
                if (0..3).any(|i| x.min[i] + lo[i] > y.max[i] + margin
                    || x.max[i] + hi[i] < y.min[i] - margin) { continue; }
            }
            budget = budget.checked_sub(cost)
                .ok_or("Unresolved contact. Reduce the number of path segments or profile details")?;
            let result = convex_path(a,b,x,y,points,threshold)?;
            if let Some(r) = &mut best {
                let bound = result.minimum.bound_mm.max(r.minimum.bound_mm);
                if result.minimum.gap_mm < r.minimum.gap_mm { r.minimum = result.minimum; }
                r.minimum.bound_mm = bound;
                if result.travel_mm.is_some_and(|d| r.travel_mm.is_none_or(|t| d < t)) {
                    r.first_collision = result.first_collision;
                    r.travel_mm = result.travel_mm;
                }
            } else {
                best = Some(result);
            }
        }
    }
    best.ok_or_else(|| "Unresolved contact. No solid cells".into())
}

/// For convex solids the signed distance along a translation is convex (a supremum
/// of affine support-plane separations). Bracket its minimum, then bisect the first
/// crossing on the descending side. A narrow collision between two clear poses counts.
fn convex_path(
    a: &Body,
    b: &Body,
    x: &Cell,
    y: &Cell,
    points: &[Point],
    threshold: f64,
) -> Result<PathResult, String> {
    let mut best = at(
        a,
        b,
        x,
        y,
        Vector::from_array(*points.first().ok_or("Empty path")?),
    )?;
    let mut floor = best.gap_mm - best.bound_mm;
    let mut hit = (best.gap_mm <= threshold).then(|| (0, best.clone()));
    let mut travel = hit.as_ref().map(|_| 0.);
    let mut total = 0.;
    for (i, pair) in points.windows(2).enumerate() {
        let start = Vector::from_array(pair[0]);
        let delta = Vector::from_array(pair[1]) - start;
        let eval = |t: f64| at(a, b, x, y, start + delta * t);
        let (mut l, mut h) = (0., 1.);
        for _ in 0..72 {
            let u = (2. * l + h) / 3.;
            let v = (l + 2. * h) / 3.;
            if eval(u)?.gap_mm < eval(v)?.gap_mm {
                h = v
            } else {
                l = u
            }
        }
        let mut t = (l + h) / 2.;
        let mut c = eval(t)?;
        for x in [0., 1.] {
            let end = eval(x)?;
            if end.gap_mm < c.gap_mm {
                c = end;
                t = x;
            }
        }
        c.bound_mm += (h - l) * delta.length();
        floor = floor.min(c.gap_mm - c.bound_mm);
        if c.gap_mm < best.gap_mm {
            best = c.clone()
        }
        if hit.is_none() && c.gap_mm <= threshold {
            let mut before = 0.;
            for _ in 0..52 {
                let m = (before + t) / 2.;
                if eval(m)?.gap_mm <= threshold {
                    t = m
                } else {
                    before = m
                }
            }
            travel = Some(total + t * delta.length());
            hit = Some((i, eval(t)?));
        }
        total += delta.length();
    }
    best.bound_mm = best.bound_mm.max(best.gap_mm - floor);
    Ok(PathResult {
        first_collision: hit,
        minimum: best,
        travel_mm: travel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepted_taper_refines_a_box_overlap() {
        use crate::cad::solid::{Frame, Region, SCHEMA};
        // A 10 by 10 base shrinks to 2 by 2 over 10 mm. At z >= 9, x <= 1.4.
        // The probe's nearest corner at (3,0,9) lies 1.6/sqrt(1+0.4²) from the flank.
        let program = Program {
            schema: SCHEMA.into(),
            tolerance_mm: 0.001,
            steps: vec![Step::Extrude {
                body: "head".into(),
                frame: Frame::BASE,
                region: Region::rectangle(10., 10.),
                height_mm: 10.,
                top_scale: 0.2,
            }],
            sections: vec![],
            faces: vec![],
        };
        let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let head = |g| {
            Body::placed(
                vec![SlotId::generate(), SlotId::generate()],
                "head".into(),
                [0., 0., 5.],
                axes,
                [5.; 3],
                g,
            )
            .unwrap()
        };
        let probe = Body::placed(
            vec![SlotId::generate()],
            "probe".into(),
            [3.5, 0., 9.5],
            axes,
            [0.5; 3],
            &Geometry::Box,
        )
        .unwrap();
        assert!(
            clearance(&head(&Geometry::Box), &probe)
                .unwrap()
                .interfering()
        );
        let actual = Geometry::from_program(&program, [0., 0., 5.]);
        let c = clearance(&head(&actual), &probe).unwrap();
        assert!((c.gap_mm - 1.6 / 1.16_f64.sqrt()).abs() < 0.001);
        assert!(c.bound_mm >= 0.001 && c.clear());
        assert_eq!(c.witness[0].occurrence.len(), 2);
    }

    #[test]
    fn cable_caught_between_clear_poses() {
        let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let sweep = |height, padding| span_sweep(
            [[5., -20., height], [5., 20., height]],
            [0.; 3], axes, [1.; 3], [10., 0., 0.], padding,
        );
        let (t, at) = sweep(0., 0.5).unwrap();
        assert!((t - 0.35).abs() < 1e-12);
        assert_eq!(at[0], 5.);
        assert!(at[1].abs() <= 1.5 + 1e-10);
        assert!((sweep(0., 0.).unwrap().0 - 0.4).abs() < 1e-12);
        assert_eq!(sweep(1.51, 0.5), None);
    }

    #[test]
    fn tilted_removal_path() {
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let axes = [[1., 0., 0.], [0., q, q], [0., -q, q]];
        let cube = |x| {
            Body::placed(
                vec![SlotId::generate()],
                "pod".into(),
                [x, 0., 0.],
                axes,
                [1.; 3],
                &Geometry::Box,
            )
            .unwrap()
        };
        let (a, b) = (cube(0.), cube(5.));
        let gap = clearance(&a, &b).unwrap();
        assert!((gap.gap_mm - 3.).abs() < 1e-6);
        assert_ne!(gap.witness[0].occurrence, gap.witness[1].occurrence);
        let r = along_path(&a, &b, &[[0.; 3], [10., 0., 0.]], -1e-6).unwrap();
        assert!((r.travel_mm.unwrap() - 3.).abs() < 0.001);
        assert!(r.minimum.interfering());
        assert!(gap.with_limits(3.).needs_refinement());
        let start = [4., 0., 0.];
        for points in [vec![start], vec![start, [10., 0., 0.]]] {
            let r = along_path(&a, &b, &points, -1e-6).unwrap();
            assert_eq!(r.travel_mm, Some(0.));
            assert_eq!(r.first_collision.unwrap().0, 0);
        }
    }
}
