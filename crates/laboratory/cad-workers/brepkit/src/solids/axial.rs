//! A plane parallel to the generators of a prismatic or bored part.
//! Intersect each *trimmed cap* with the plane. Between adjacent wall
//! positions, parity along a generator gives the occupied height. This
//! also handles a boss, several bores and a blind pocket on the same cut.
use super::{
    Attempt, EdgeCurve, FaceSurface, SolidId, TOL, Topology, array, cross, dot, solid_faces,
};
use std::f64::consts::PI;

type V = [f64; 3];

fn project(p: V, origin: V, direction: V) -> f64 {
    dot(std::array::from_fn(|i| p[i] - origin[i]), direction)
}

/// Return None for a cut that needs the general section operator.
pub(super) fn area(m: &Topology, solid: SolidId, origin: V, normal: V) -> Attempt<Option<f64>> {
    let length = dot(normal, normal).sqrt();
    if !length.is_finite() || length == 0. {
        return Err("invalid section normal".into());
    }
    let n = normal.map(|x| x / length);
    let faces = solid_faces(m, solid)?;
    let mut vertical = None;
    for &id in &faces {
        match m.face(id)?.surface() {
            FaceSurface::Plane { .. } => {}
            FaceSurface::Cylinder(c) => {
                let v = c.axis();
                let axis = [v.x(), v.y(), v.z()];
                if dot(axis, n).abs() > 1e-10
                    || vertical.is_some_and(|up| dot(axis, up).abs() < 1. - 1e-12)
                {
                    return Ok(None);
                }
                vertical = Some(axis);
            }
            _ => return Ok(None),
        }
    }
    let Some(up) = vertical else { return Ok(None) };
    let across = cross(up, n);
    let mut spans = Vec::new();
    for id in faces {
        let face = m.face(id)?;
        let FaceSurface::Plane { normal, d } = face.surface() else {
            continue;
        };
        let wall = [normal.x(), normal.y(), normal.z()];
        let along = dot(up, wall);
        if along.abs() < 1e-10 {
            continue;
        }
        if (along.abs() - 1.).abs() > 1e-12 {
            return Ok(None);
        }
        let z = (d - dot(origin, wall)) / along;
        let mut xs = Vec::new();
        for wire in std::iter::once(face.outer_wire()).chain(face.inner_wires().iter().copied()) {
            for oe in m.wire(wire)?.edges() {
                let e = m.edge(oe.edge())?;
                let a = m.vertex(e.start())?.point();
                let b = m.vertex(e.end())?.point();
                let (start, end) = e.curve().domain_with_endpoints(a, b);
                let point = |t| array(e.curve().evaluate_with_endpoints(t, a, b));
                let distance = |t| {
                    let v = project(point(t), origin, n);
                    if v.abs() <= TOL { 0. } else { v }
                };
                // Subdivide a circle only at extrema of signed distance.
                // Each resulting interval has at most one crossing.
                let mut terms = vec![start];
                match e.curve() {
                    EdgeCurve::Line => {}
                    EdgeCurve::Circle(c) => {
                        let u = c.u_axis();
                        let v = c.v_axis();
                        let angle =
                            dot([v.x(), v.y(), v.z()], n).atan2(dot([u.x(), u.y(), u.z()], n));
                        let mut t = start + (angle - start).rem_euclid(PI);
                        if t <= start {
                            t += PI;
                        }
                        while t < end {
                            terms.push(t);
                            t += PI;
                        }
                    }
                    _ => return Ok(None),
                }
                terms.push(end);
                for interval in terms.windows(2) {
                    let (mut lo, mut hi) = (interval[0], interval[1]);
                    let (left, right) = (distance(lo), distance(hi));
                    // Half open at vertices, including a periodic circle seam.
                    if (left > 0.) == (right > 0.) {
                        continue;
                    }
                    let t = if left == 0. {
                        lo
                    } else if right == 0. {
                        hi
                    } else {
                        for _ in 0..52 {
                            let mid = (lo + hi) / 2.;
                            if (project(point(mid), origin, n) > 0.) == (left > 0.) {
                                lo = mid;
                            } else {
                                hi = mid;
                            }
                        }
                        (lo + hi) / 2.
                    };
                    xs.push(project(point(t), origin, across));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        if !xs.len().is_multiple_of(2) {
            return Ok(None);
        }
        for pair in xs.chunks_exact(2) {
            spans.push((pair[0], pair[1], z));
        }
    }
    // A cap clipped by a hole contributes two spans. Include all caps
    // regardless of their wire orientation or face reversal.
    let mut stops: Vec<_> = spans.iter().flat_map(|&(a, b, _)| [a, b]).collect();
    stops.sort_by(f64::total_cmp);
    let mut area = 0.;
    for pair in stops.windows(2) {
        let width = pair[1] - pair[0];
        if width <= TOL {
            continue;
        }
        let x = (pair[0] + pair[1]) / 2.;
        let mut heights: Vec<_> = spans
            .iter()
            .filter_map(|&(a, b, z)| (a < x && x < b).then_some(z))
            .collect();
        heights.sort_by(f64::total_cmp);
        if !heights.len().is_multiple_of(2) {
            return Ok(None);
        }
        for z in heights.chunks_exact(2) {
            area += width * (z[1] - z[0]);
        }
    }
    Ok(Some(area))
}
