//! Convex cells of an extrusion. Cut at every change of section and every vertex
//! abscissa. Between two cuts the sides are linear and their ordering is fixed.
//! This keeps empty material (slots, bores and reentrant corners) out of the hull.

use super::{Geometry, Point};
use crate::cad::solid::{Loop, Program, Region, Segment, Step};

type XY = [f64; 2];
const MAX_POINTS: usize = 4096;
const MAX_CELLS: usize = 1024;
const EPS: f64 = 1e-8;

fn contour(path: &Loop, error: &mut f64) -> Option<Vec<XY>> {
    let mut out = Vec::new();
    for segment in &path.segments {
        match *segment {
            Segment::Line { from, .. } => out.push(from),
            Segment::Arc {
                centre,
                radius,
                start_rad,
                sweep_rad,
            } => {
                let count =
                    ((sweep_rad.abs() * (radius / 0.004).sqrt()).ceil() as usize).clamp(8, 1024);
                let step = sweep_rad / count as f64;
                *error = error.max(radius * (1. - (0.5 * step).cos()));
                for i in 0..count {
                    let (s, c) = (start_rad + step * i as f64).sin_cos();
                    out.push([centre[0] + radius * c, centre[1] + radius * s]);
                }
            }
        }
        if out.len() > MAX_POINTS {
            return None;
        }
    }
    Some(out)
}

fn cells(
    loops: &[Vec<XY>],
    place: impl Fn(XY, bool) -> Point,
    into: &mut Vec<Vec<Point>>,
) -> Option<()> {
    if loops.is_empty()
        || loops.iter().any(|l| l.len() < 3)
        || loops.iter().map(Vec::len).sum::<usize>() > MAX_POINTS
    {
        return None;
    }
    let mut cuts: Vec<_> = loops.iter().flatten().map(|v| v[0]).collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < EPS);
    let mut edges = Vec::new();
    for channel in loops {
        for (i, &a) in channel.iter().enumerate() {
            let b = channel[(i + 1) % channel.len()];
            if (b[0] - a[0]).abs() >= EPS {
                edges.push(if a[0] < b[0] { (a, b) } else { (b, a) });
            }
        }
    }
    for band in cuts.windows(2) {
        let (l, r) = (band[0], band[1]);
        let x = (l + r) * 0.5;
        let mut sides = Vec::new();
        for &(a, b) in &edges {
            if a[0] <= x && x < b[0] {
                let y = |at| a[1] + (b[1] - a[1]) * ((at - a[0]) / (b[0] - a[0]));
                sides.push([y(l), y(x), y(r)]);
            }
        }
        sides.sort_by(|a, b| a[1].total_cmp(&b[1]));
        if sides.len() % 2 != 0
            || sides
                .windows(2)
                .any(|p| p[0][0] > p[1][0] + EPS || p[0][2] > p[1][2] + EPS)
        {
            return None;
        }
        for pair in sides.chunks_exact(2) {
            if into.len() >= MAX_CELLS || pair[1][1] - pair[0][1] < EPS {
                return None;
            }
            let quad = [
                [l, pair[0][0]],
                [r, pair[0][2]],
                [r, pair[1][2]],
                [l, pair[1][0]],
            ];
            let mut points = Vec::new();
            for top in [false, true] {
                for p in quad {
                    let p = place(p, top);
                    if !points.contains(&p) {
                        points.push(p);
                    }
                }
            }
            into.push(points);
        }
    }
    (!into.is_empty()).then_some(())
}

pub(super) fn decompose(program: &Program, centre: Point) -> Option<Geometry> {
    let (
        Step::Extrude {
            frame,
            region,
            height_mm,
            top_scale,
            body,
        },
        rest,
    ) = program.steps.split_first()?
    else {
        return None;
    };
    let (h, scale) = (*height_mm, *top_scale);
    if h <= 0. || scale <= 0. || (!rest.is_empty() && scale != 1.) {
        return None;
    }
    let mut cuts = vec![0., h];
    let mut drills = Vec::new();
    for step in rest {
        let Step::Hole {
            origin,
            direction,
            diameter_mm,
            depth_mm,
            body: drilled,
        } = step
        else {
            return None;
        };
        let [x, y, z] = frame.local(*origin);
        let [u, v, w] = frame.local_direction(*direction);
        if drilled != body || u.hypot(v) > 1e-12 || w.abs() < 1. - 1e-12 {
            return None;
        }
        let end = z + w * depth_mm.unwrap_or(h + z.abs() + 1.);
        let a = z.min(end).max(0.);
        let b = z.max(end).min(h);
        if b <= a {
            return None;
        }
        cuts.extend([a, b]);
        drills.push((
            a,
            b,
            Loop {
                segments: vec![Segment::Arc {
                    centre: [x, y],
                    radius: diameter_mm / 2.,
                    start_rad: 0.,
                    sweep_rad: -std::f64::consts::TAU,
                }],
            },
        ));
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < EPS);
    if cuts.len() > 66 {
        return None;
    }
    let mut parts = Vec::new();
    let mut error = 0.;
    for layer in cuts.windows(2) {
        let z = (layer[0] + layer[1]) / 2.;
        let mut section: Region = region.clone();
        section.holes.extend(
            drills
                .iter()
                .filter(|(a, b, _)| *a < z && z < *b)
                .map(|(_, _, ring)| ring.clone()),
        );
        section.check().ok()?;
        let loops = std::iter::once(&section.outer)
            .chain(&section.holes)
            .map(|ring| contour(ring, &mut error))
            .collect::<Option<Vec<_>>>()?;
        let place = |p: XY, top: bool| {
            let at = layer[usize::from(top)];
            let q = frame.point(p.map(|k| k * (1. + (scale - 1.) * at / h)));
            [0, 1, 2].map(|k| q[k] + frame.normal[k] * at - centre[k])
        };
        cells(&loops, place, &mut parts)?;
    }
    Some(Geometry::Cells {
        parts: parts.into(),
        error_mm: program.tolerance_mm + (error + EPS) * scale.max(1.),
    })
}

impl Geometry {
    /// A planar board with accepted contours, all in its own centred, y-up frame.
    /// Cutouts and through-holes must be strictly inside, disjoint and closed.
    /// Failure to establish this leaves the outer box available for separation.
    pub fn board(rings: &[Vec<XY>], half_z: f64, error_mm: f64) -> Self {
        if !(half_z > 0. && error_mm >= 0.)
            || rings.is_empty()
            || rings.iter().map(Vec::len).sum::<usize>() > MAX_POINTS
        {
            return Self::Envelope;
        }
        let mut paths = Vec::new();
        for (k, ring) in rings.iter().enumerate() {
            let mut path = Loop {
                segments: ring
                    .iter()
                    .enumerate()
                    .map(|(i, &from)| Segment::Line {
                        from,
                        to: ring[(i + 1) % ring.len()],
                    })
                    .collect(),
            };
            if (k == 0) != (path.area() > 0.) {
                path = path.reversed();
            }
            paths.push(path);
        }
        let region = Region {
            outer: paths.remove(0),
            holes: paths,
        };
        if region.check().is_err() {
            return Self::Envelope;
        }
        let mut parts = Vec::new();
        let place = |p: XY, top: bool| [p[0], p[1], if top { half_z } else { -half_z }];
        if cells(rings, place, &mut parts).is_none() {
            return Self::Envelope;
        }
        Self::Cells {
            parts: parts.into(),
            error_mm: error_mm + EPS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::solid::{Frame, SCHEMA};
    use crate::interference::spatial::{Body, along_path, clearance};
    use lince_scene::ids::SlotId;

    #[test]
    fn nested_drilled_plate_refines_the_contact_interval() {
        let mut program = Program {
            schema: SCHEMA.into(),
            tolerance_mm: 0.001,
            sections: vec![],
            faces: vec![],
            steps: vec![
                Step::Extrude {
                    body: "cap".into(),
                    frame: Frame::BASE,
                    region: Region::rectangle(20., 20.),
                    height_mm: 6.,
                    top_scale: 1.,
                },
                Step::Hole {
                    body: "cap".into(),
                    origin: [0., 0., 6.],
                    direction: [0., 0., -1.],
                    diameter_mm: 6.,
                    depth_mm: None,
                },
            ],
        };
        let axes = [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]];
        let path = vec![SlotId::generate(), SlotId::generate()];
        let make = |p: &Program| {
            Body::placed(
                path.clone(),
                "cap".into(),
                [0.; 3],
                axes,
                [10., 10., 3.],
                &Geometry::from_program(p, [0., 0., 3.]),
            )
            .unwrap()
        };
        let pin = Body::placed(
            vec![SlotId::generate()],
            "pin".into(),
            [0.; 3],
            axes,
            [1., 1., 0.5],
            &Geometry::Box,
        )
        .unwrap();
        let cap = make(&program);
        let gap = clearance(&cap, &pin).unwrap();
        let expected = 3. - 2f64.sqrt();
        assert!(gap.clear() && (gap.gap_mm - expected).abs() <= gap.bound_mm);
        assert_eq!(gap.witness[0].occurrence, path);
        let r = along_path(&pin, &cap, &[[0.; 3], [0., 5., 0.]], 0.).unwrap();
        assert!((r.travel_mm.unwrap() - (8f64.sqrt() - 1.)).abs() < 0.002);
        if let Step::Hole { depth_mm, .. } = &mut program.steps[1] {
            *depth_mm = Some(1.);
        }
        assert!(clearance(&make(&program), &pin).unwrap().interfering());
    }
}
