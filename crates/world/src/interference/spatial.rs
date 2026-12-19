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

pub type Point = [f64; 3];

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Geometry {
    #[default]
    Box,
    Envelope,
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
            return false;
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

pub struct Body {
    shape: ConvexPolyhedron,
    pub occurrence: Vec<SlotId>,
    pub name: String,
    pub error_mm: f64,
    pub envelope: bool,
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
        let (points, error_mm) = match geometry {
            Geometry::Profile { vertices, error_mm } => (
                vertices.iter().copied().map(transform).collect::<Vec<_>>(),
                *error_mm,
            ),
            _ => (
                (0..8)
                    .map(|bits| {
                        transform([0, 1, 2].map(|k| {
                            if bits & (1 << k) == 0 {
                                -half[k]
                            } else {
                                half[k]
                            }
                        }))
                    })
                    .collect(),
                0.,
            ),
        };
        if points.iter().any(|p| !p.is_finite()) || half.iter().any(|h| !h.is_finite() || *h <= 0.)
        {
            return Err(format!("{name} has invalid bounds"));
        }
        let shape = ConvexPolyhedron::from_convex_hull(&points)
            .ok_or_else(|| format!("Unresolved geometry for {name}"))?;
        let reach = points.iter().map(|p| p.length()).fold(0., f64::max);
        Ok(Self {
            shape,
            occurrence: path,
            name,
            error_mm: error_mm + 1e-8 + reach * 1e-12,
            envelope: matches!(geometry, Geometry::Envelope),
            reach,
        })
    }
}

fn at(a: &Body, b: &Body, d: Vector) -> Result<Clearance, String> {
    let c = query::contact(
        &Pose::translation(d.x, d.y, d.z),
        &a.shape,
        &Pose::translation(0., 0., 0.),
        &b.shape,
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
    at(a, b, Vector::ZERO)
}

/// For convex solids the signed distance along a translation is convex (a supremum
/// of affine support-plane separations). Bracket its minimum, then bisect the first
/// crossing on the descending side. A narrow collision between two clear poses counts.
pub fn along_path(
    a: &Body,
    b: &Body,
    points: &[Point],
    threshold: f64,
) -> Result<PathResult, String> {
    let mut best = at(
        a,
        b,
        Vector::from_array(*points.first().ok_or("Empty path")?),
    )?;
    let mut hit = None;
    let mut travel = None;
    let mut total = 0.;
    for (i, pair) in points.windows(2).enumerate() {
        let start = Vector::from_array(pair[0]);
        let delta = Vector::from_array(pair[1]) - start;
        let eval = |t: f64| at(a, b, start + delta * t);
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
    }
}
