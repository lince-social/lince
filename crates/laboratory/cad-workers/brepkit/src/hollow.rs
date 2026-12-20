//! A rectangular plate with a round through-bore has two rims when the
//! builder opens its cap. The generic shell operator in brepkit 4.12 drops
//! inner wires on the retained cap. Keep the actual outer faces and build
//! the offset cavity with the kernel's own extrusion and bore Boolean.
use super::{
    Attempt, FaceId, FaceSurface, SolidId, TOL, Topology, Z, boolean, measure, ops, primitives,
    solid_faces, validated,
};
use brepkit_algo::bop::BooleanOp;
use brepkit_math::mat::Mat4;
use brepkit_topology::{
    OrientedEdge,
    face::Face,
    shell::Shell,
    solid::Solid,
    wire::{Wire, WireId},
};

struct Plate {
    low: [f64; 3],
    high: [f64; 3],
    bore: [f64; 3], // x, y and radius
    top: bool,
}

fn plate(m: &Topology, body: SolidId, open: FaceId) -> Attempt<Option<Plate>> {
    let cap = m.face(open)?;
    if cap.inner_wires().len() != 1 || !m.solid(body)?.inner_shells().is_empty() {
        return Ok(None);
    }
    let Some(normal) = cap.effective_plane_normal() else {
        return Ok(None);
    };
    if normal.z().abs() < 1. - 1e-12 {
        return Ok(None);
    }
    let mut bounds = [[None; 2]; 3];
    let mut bore: Option<[f64; 3]> = None;
    for id in solid_faces(m, body)? {
        let f = m.face(id)?;
        match f.surface() {
            FaceSurface::Plane { normal, d } => {
                let a = [normal.x(), normal.y(), normal.z()];
                let Some(axis) = a.iter().position(|v| v.abs() > 1. - 1e-12) else {
                    return Ok(None);
                };
                let high = (a[axis] > 0.) != f.is_reversed();
                if bounds[axis][usize::from(high)]
                    .replace(d / a[axis])
                    .is_some()
                    || f.inner_wires().len() != usize::from(axis == 2)
                    || m.wire(f.outer_wire())?.edges().len() != 4
                {
                    return Ok(None);
                }
            }
            FaceSurface::Cylinder(c) if c.axis().z().abs() > 1. - 1e-12 => {
                let p = c.origin();
                let current = [p.x(), p.y(), c.radius()];
                if bore.is_some_and(|b| (0..3).any(|i| (b[i] - current[i]).abs() > TOL)) {
                    return Ok(None);
                }
                bore = Some(current);
            }
            _ => return Ok(None),
        }
    }
    let Some(bore) = bore else { return Ok(None) };
    if bounds.iter().flatten().any(Option::is_none) {
        return Ok(None);
    }
    Ok(Some(Plate {
        low: bounds.map(|b| b[0].unwrap()),
        high: bounds.map(|b| b[1].unwrap()),
        bore,
        top: normal.z() > 0.,
    }))
}

/// Reverse winding without duplicating the edges shared with the wall.
fn oriented(m: &mut Topology, wire: WireId, reverse: bool) -> Attempt<WireId> {
    if !reverse {
        return Ok(wire);
    }
    let edges = m
        .wire(wire)?
        .edges()
        .iter()
        .rev()
        .map(|e| OrientedEdge::new(e.edge(), !e.is_forward()))
        .collect();
    Ok(m.add_wire(Wire::new(edges, true)?))
}

pub(super) fn shell(m: &mut Topology, body: SolidId, open: FaceId, wall: f64) -> Attempt<SolidId> {
    let Some(Plate {
        low,
        high,
        bore: [x, y, radius],
        top,
    }) = plate(m, body, open)?
    else {
        let result = ops::shell_op::shell(m, body, wall, &[open])?;
        validated(m, result)?;
        return Ok(result);
    };
    let [width, depth, height]: [f64; 3] = std::array::from_fn(|i| high[i] - low[i]);
    let (w, d, h) = (width - 2. * wall, depth - 2. * wall, height - wall);
    let r = radius + wall;
    let clearance = (x - low[0])
        .min(high[0] - x)
        .min(y - low[1])
        .min(high[1] - y);
    if !wall.is_finite() || wall <= TOL || h <= TOL || clearance <= r + wall + TOL {
        return Err("The shell would close the cavity or merge its two rims".into());
    }
    let bottom = if top { low[2] + wall } else { low[2] };
    let block = primitives::make_box(m, w, d, h)?;
    ops::transform::transform_solid(
        m,
        block,
        &Mat4::translation(low[0] + wall, low[1] + wall, bottom),
    )?;
    let cutter = primitives::make_cylinder(m, r, h + 2.)?;
    ops::transform::transform_solid(m, cutter, &Mat4::translation(x, y, bottom - 1.))?;
    let (inside, _) = boolean(m, BooleanOp::Cut, block, cutter)?;

    // Only the two planar rims connect the old outside and the reversed
    // cavity. Each rim shares both its original wires with the adjoining walls.
    let mut faces: Vec<_> = solid_faces(m, body)?
        .into_iter()
        .filter(|&id| id != open)
        .collect();
    let mut cap = None;
    for id in solid_faces(m, inside)? {
        let f = m.face(id)?;
        if f.effective_plane_normal()
            .is_some_and(|v| v.z().abs() > 1. - 1e-12 && (v.z() > 0.) == top)
        {
            if cap.replace(f.clone()).is_some() {
                return Err("Multiple faces would open on the cavity".into());
            }
        } else {
            let mut inside_face = f.clone();
            inside_face.compose_orientation(true);
            faces.push(m.add_face(inside_face));
        }
    }
    let cap = cap.ok_or("No parallel cavity opening")?;
    let &[hole] = cap.inner_wires() else {
        return Err("The cavity opening lost the circular bore".into());
    };
    let outside = m.face(open)?.clone();
    let perimeter = oriented(m, outside.outer_wire(), outside.is_reversed())?;
    let bore = oriented(m, outside.inner_wires()[0], outside.is_reversed())?;
    let inset = oriented(m, cap.outer_wire(), !cap.is_reversed())?;
    let collar = oriented(m, hole, !cap.is_reversed())?;
    let plane = if top {
        FaceSurface::Plane {
            normal: Z,
            d: high[2],
        }
    } else {
        FaceSurface::Plane {
            normal: -Z,
            d: -low[2],
        }
    };
    faces.push(m.add_face(Face::new(perimeter, vec![inset], plane.clone())));
    faces.push(m.add_face(Face::new(collar, vec![bore], plane)));
    let shell = m.add_shell(Shell::new(faces)?);
    let out = m.add_solid(Solid::new(shell, vec![]));
    validated(m, out)?;

    // A closed but inverted or filled-in collar must also fail qualification.
    let disc = |r: f64| std::f64::consts::PI * r * r;
    let expected = (width * depth - disc(radius)) * height - (w * d - disc(r)) * h;
    let measured = measure::solid_volume(m, out, 0.001)?;
    if !measured.is_finite() || (measured - expected).abs() > 0.01 {
        return Err(
            format!("Shelled plate measured {measured} mm³, expected {expected} mm³").into(),
        );
    }
    Ok(out)
}
