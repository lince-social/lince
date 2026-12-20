//! brepkit behind `cad.solids/1` (Ailuros 04): the released kernel evaluating a part's solid
//! program ([`lince_world::cad::solid::Program`]) step by step, then measuring every live body and
//! every section, all in this confined worker.
//!
//! - **Exact profiles.** A region becomes one planar face. Its lines are line edges, and its arcs
//!   and circles are circle edges on the frame's own axes, never polygons. Holes become inner
//!   wires, and the face's plane is the frame's `x × y`. brepkit rewinds the wires to suit the
//!   sweep direction.
//! - **Faces and edges by geometry.** A fillet's or chamfer's edge is the edge passing nearest its
//!   point (within 0.01 mm). A shell's open face is the planar face that holds its point and
//!   faces along its normal. Neither is chosen by a brepkit index.
//! - **Measures.** Volume, area and centroid are taken at a 0.001 mm deflection. The error bound
//!   is the volume's change from 0.001 to 0.01 mm plus area × the model precision, as the
//!   comparison trials report it. Sections use cut faces, or the oriented intersections of
//!   trimmed triangles when the kernel cannot join the analytic intersection curves.
//!
//! - **Imports.** An imported solid is read from the STEP text its program carries, healed and
//!   checked as one closed solid ([`crate::exchange::read_one`]).
//!
//! A step brepkit cannot do is refused by its number and kind; nothing is skipped or guessed.
use std::collections::BTreeMap;
use std::error::Error;

use brepkit_algo::{bop::BooleanOp as Bop, gfa::boolean_with_face_origins};
use brepkit_math::{
    curves::Circle3D,
    mat::Mat4,
    vec::{Point3, Vec3},
};
use brepkit_operations::{self as ops, heal, measure, primitives};
use brepkit_topology::{
    OrientedEdge, Topology,
    edge::{Edge, EdgeCurve, EdgeId},
    explorer::{solid_edges, solid_faces},
    face::{Face, FaceId, FaceSurface},
    solid::SolidId,
    vertex::Vertex,
    wire::Wire,
};
use lince_laboratory::bracket::solids::SolidKernel;
use lince_world::cad::solid::{
    BodyMeasure, BooleanOp, Descendant, Evaluation, FaceMatch, FaceWatch, Frame, Loop, Program,
    Region, SCHEMA, SectionMeasure, Segment, Step,
};

pub(crate) type Attempt<T> = Result<T, Box<dyn Error>>;

/// brepkit's own model precision, mm.
pub(crate) const TOL: f64 = brepkit_math::tolerance::Tolerance::new().linear;
/// The fine and coarse deflections a volume is measured at, mm.
pub(crate) const FINE: f64 = 0.001;
const COARSE: f64 = 0.01;
/// How far a named edge or face point may stand from the geometry it names, mm.
const PICK_MM: f64 = 0.01;
/// How long a hole's cutter starts before its origin, mm, so its cap never lies on the face.
const LEAD_MM: f64 = 1.;

/// The kernel's identity in an [`Evaluation`]: the released driver's name
/// (`kernels::RELEASED_DRIVER`) and the pinned crate version.
pub const NAME: &str = "brepkit";
pub const VERSION: &str = "4.12.9";

#[derive(Default)]
pub struct Brepkit {
    pub(crate) topo: Topology,
}

impl SolidKernel for Brepkit {
    fn identity(&self) -> (String, String) {
        (NAME.into(), VERSION.into())
    }

    fn run(&mut self, program: &Program) -> Result<Evaluation, String> {
        let bodies = self.build(program)?;
        let m = &mut self.topo;
        let mut measures = Vec::with_capacity(bodies.len());
        for (key, &solid) in &bodies {
            measures.push(measured(m, key, solid).map_err(|e| format!("body {key}: {e}"))?);
        }
        let mut sections = Vec::new();
        for plane in &program.sections {
            for (key, &solid) in &bodies {
                let area = section_area(m, solid, plane.origin, plane.normal)
                    .map_err(|e| format!("section {} of body {key}: {e}", plane.section))?;
                sections.push(SectionMeasure {
                    section: plane.section.clone(),
                    body: key.clone(),
                    area_mm2: area,
                });
            }
        }
        // Each watched face: the faces of its final body that descend from it.
        let mut faces = Vec::with_capacity(program.faces.len());
        for w in &program.faces {
            let at = |e: String| format!("watched face {}: {e}", w.reference);
            let solid = live(&bodies, &w.body).map_err(at)?;
            faces.push(descendants(m, solid, w).map_err(|e| at(e.to_string()))?);
        }
        Ok(Evaluation {
            schema: SCHEMA.into(),
            kernel: NAME.into(),
            version: VERSION.into(),
            bodies: measures,
            sections,
            faces,
        })
    }
}

impl Brepkit {
    /// Every step of `program` in order: the bodies it leaves, by key.
    pub(crate) fn build(&mut self, program: &Program) -> Result<BTreeMap<String, SolidId>, String> {
        let mut bodies: BTreeMap<String, SolidId> = BTreeMap::new();
        for (i, step) in program.steps.iter().enumerate() {
            self.step(step, &mut bodies)
                .map_err(|e| format!("step {} ({}): {e}", i + 1, step.word()))?;
        }
        Ok(bodies)
    }

    fn step(&mut self, step: &Step, bodies: &mut BTreeMap<String, SolidId>) -> Attempt<()> {
        let m = &mut self.topo;
        match step {
            Step::Extrude {
                body,
                frame,
                region,
                height_mm,
                top_scale,
            } => {
                let base = face_of(m, frame, region)?;
                let solid = if (top_scale - 1.).abs() <= 1e-12 {
                    ops::extrude::extrude(m, base, vector(frame.normal), *height_mm)?
                } else {
                    if !region.holes.is_empty() {
                        return Err("a tapered extrusion of a profile with holes is not supported \
                                    by brepkit's loft"
                            .into());
                    }
                    let top = face_of(m, &frame.offset(*height_mm), &region.scaled(*top_scale))?;
                    ops::loft::loft(m, &[base, top])?
                };
                validated(m, solid)?;
                bodies.insert(body.clone(), solid);
            }
            Step::Revolve {
                body,
                frame,
                region,
                axis_origin,
                axis_direction,
                angle_deg,
            } => {
                let face = face_of(m, frame, region)?;
                let origin = frame.point(*axis_origin);
                let direction: [f64; 3] = std::array::from_fn(|i| {
                    axis_direction[0] * frame.x[i] + axis_direction[1] * frame.y[i]
                });
                let solid = ops::revolve::revolve(
                    m,
                    face,
                    point(origin),
                    vector(direction),
                    angle_deg.to_radians(),
                )?;
                validated(m, solid)?;
                bodies.insert(body.clone(), solid);
            }
            Step::Boolean {
                body,
                operation,
                target,
                tool,
            } => {
                let a = live(bodies, target)?;
                let b = live(bodies, tool)?;
                let op = match operation {
                    BooleanOp::Union => Bop::Fuse,
                    BooleanOp::Subtract => Bop::Cut,
                    BooleanOp::Intersect => Bop::Intersect,
                };
                let out = boolean(m, op, a, b)?;
                bodies.remove(target);
                bodies.remove(tool);
                bodies.insert(body.clone(), out);
            }
            Step::Hole {
                body,
                origin,
                direction,
                diameter_mm,
                depth_mm,
            } => {
                let solid = live(bodies, body)?;
                let length = match depth_mm {
                    Some(depth) => depth + LEAD_MM,
                    // Through every material: past the far side of the body's box from wherever
                    // the hole starts.
                    None => {
                        let b = measure::solid_bounding_box(m, solid)?;
                        let (lo, hi) = (b.min, b.max);
                        let diagonal = (hi - lo).length();
                        let centre = [
                            (lo.x() + hi.x()) / 2.,
                            (lo.y() + hi.y()) / 2.,
                            (lo.z() + hi.z()) / 2.,
                        ];
                        LEAD_MM + 2. * (diagonal + distance(*origin, centre)) + 1.
                    }
                };
                let cutter = primitives::make_cylinder(m, diameter_mm / 2., length)?;
                let start: [f64; 3] = std::array::from_fn(|i| origin[i] - LEAD_MM * direction[i]);
                ops::transform::transform_solid(m, cutter, &placing(start, *direction))?;
                let out = boolean(m, Bop::Cut, solid, cutter)?;
                bodies.insert(body.clone(), out);
            }
            Step::Fillet {
                body,
                edge_point,
                radius_mm,
            } => {
                let solid = live(bodies, body)?;
                let edge = edge_through(m, solid, *edge_point)?;
                let blend = ops::blend_ops::fillet_v2(m, solid, &[edge], *radius_mm)?;
                if !blend.failed.is_empty() || blend.succeeded.len() != 1 {
                    return Err("brepkit did not round the edge".into());
                }
                validated(m, blend.solid)?;
                bodies.insert(body.clone(), blend.solid);
            }
            Step::Chamfer {
                body,
                edge_point,
                distance_mm,
            } => {
                let solid = live(bodies, body)?;
                let edge = edge_through(m, solid, *edge_point)?;
                let out = ops::chamfer::chamfer(m, solid, &[edge], *distance_mm)?;
                validated(m, out)?;
                bodies.insert(body.clone(), out);
            }
            Step::Shell {
                body,
                face_point,
                face_normal,
                thickness_mm,
            } => {
                let solid = live(bodies, body)?;
                let open = face_at(m, solid, *face_point, *face_normal)?;
                let out = ops::shell_op::shell(m, solid, *thickness_mm, &[open])?;
                validated(m, out)?;
                bodies.insert(body.clone(), out);
            }
            Step::Import {
                body, file, step, ..
            } => {
                let text = step
                    .as_deref()
                    .ok_or_else(|| format!("{file} is not attached to the program"))?;
                let solid = crate::exchange::read_one(m, text).map_err(|e| format!("{file}: {e}"))?;
                bodies.insert(body.clone(), solid);
            }
        }
        Ok(())
    }
}

mod axial;

/// Trimmed axial sections need the inner walls as well as the outside
/// loop. The general intersector may report success for just the latter.
pub(crate) fn section_area(
    m: &mut Topology,
    solid: SolidId,
    origin: [f64; 3],
    normal: [f64; 3],
) -> Attempt<f64> {
    // A plane through another body can still intersect a supporting cylinder
    // or plane outside this body's trims. Test the whole placed solid first.
    let length = dot(normal, normal).sqrt();
    if !length.is_finite() || length == 0. || origin.iter().any(|x| !x.is_finite()) {
        return Err("invalid section plane".into());
    }
    let n = normal.map(|x| x / length);
    let bounds = measure::solid_bounding_box(m, solid)?;
    let lo = array(bounds.min);
    let hi = array(bounds.max);
    let centre = std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5 - origin[i]);
    let half = std::array::from_fn(|i| (hi[i] - lo[i]) * 0.5);
    if dot(centre, n).abs() > dot(half, n.map(f64::abs)) + TOL {
        return Ok(0.);
    }
    if let Some(area) = axial::area(m, solid, origin, n)? {
        return Ok(area);
    }
    match ops::section::section(m, solid, point(origin), vector(n)) {
        Ok(cut) => {
            let mut area = 0.;
            for face in cut.faces {
                area += measure::face_area(m, face, FINE)?;
            }
            Ok(area)
        }
        Err(ops::OperationsError::InvalidInput { reason })
            if reason == "no closed cross-section could be assembled" =>
        {
            // An axial cut of a bored or shelled cylinder meets two trimmed
            // generators per wall. The analytic intersector returns the
            // generators of the supporting surfaces, which may extend past
            // both caps. The solid tessellator respects each face's trims.
            let mesh = ops::tessellate::tessellate_solid(m, solid, 0.00001)?;
            trimmed_section(&mesh, origin, n)
        }
        Err(e) => Err(e.into()),
    }
}

/// Sum oriented triangle/plane intersections using the planar area integral.
/// The end-to-start vectors must close. Inner contours run backwards and
/// subtract; several disjoint contours add. Translate before multiplying to
/// retain precision on parts placed far from the origin.
fn trimmed_section(
    mesh: &ops::tessellate::TriangleMesh,
    origin: [f64; 3],
    normal: [f64; 3],
) -> Attempt<f64> {
    let length = dot(normal, normal).sqrt();
    if !(length > 0. && length.is_finite()) {
        return Err("invalid section normal".into());
    }
    let n = normal.map(|x| x / length);
    let mut total = 0.;
    let mut balance = [0.; 3];
    let mut segments = 0;
    for triangle in mesh.indices.chunks_exact(3) {
        let p: [[f64; 3]; 3] = std::array::from_fn(|i| {
            let v = array(mesh.positions[triangle[i] as usize]);
            std::array::from_fn(|k| v[k] - origin[k])
        });
        // A plane through a seam or vertex belongs to just one side.
        let d = p.map(|v| dot(v, n)).map(|x| if x.abs() <= TOL { 0. } else { x });
        let mut hits = [None, None];
        for i in 0..3 {
            let j = (i + 1) % 3;
            if (d[i] > 0.) == (d[j] > 0.) {
                continue;
            }
            let t = d[i] / (d[i] - d[j]);
            hits[usize::from(d[i] > 0.)] = Some(std::array::from_fn(|k| {
                p[i][k] + t * (p[j][k] - p[i][k])
            }));
        }
        if let [Some(a), Some(b)] = hits {
            total += dot(cross(a, b), n);
            for k in 0..3 {
                balance[k] += b[k] - a[k];
            }
            segments += 1;
        }
    }
    if segments == 0 || !total.is_finite() || dot(balance, balance).sqrt() > 10. * TOL {
        return Err("the trimmed section did not close".into());
    }
    Ok(total.abs() * 0.5)
}

/// The live body `key`.
fn live(bodies: &BTreeMap<String, SolidId>, key: &str) -> Result<SolidId, String> {
    bodies
        .get(key)
        .copied()
        .ok_or_else(|| format!("body {key} does not exist here"))
}

pub(crate) fn point(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

pub(crate) fn vector(v: [f64; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

pub(crate) fn array(p: Point3) -> [f64; 3] {
    [p.x(), p.y(), p.z()]
}

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn validated(m: &Topology, body: SolidId) -> Attempt<()> {
    if !ops::validate::validate_solid(m, body)?.is_valid() {
        return Err("the solid failed brepkit's topology validation".into());
    }
    Ok(())
}

/// A Boolean with the explicit face origins the comparison trials qualified, healed and checked.
fn boolean(m: &mut Topology, op: Bop, a: SolidId, b: SolidId) -> Attempt<SolidId> {
    let (out, _) = boolean_with_face_origins(m, op, a, b)?;
    heal::remove_degenerate_edges(m, out, TOL)?;
    heal::remove_wire_spurs(m, out)?;
    validated(m, out)?;
    Ok(out)
}

/// The affine map taking a cutter built along +z from the origin to start at `start` along the
/// unit `direction`: its columns are two axes across the direction and the direction itself.
fn placing(start: [f64; 3], direction: [f64; 3]) -> Mat4 {
    let w = direction;
    let helper = if w[0].abs() < 0.9 { [1., 0., 0.] } else { [0., 1., 0.] };
    let u = {
        let c = cross(helper, w);
        let n = dot(c, c).sqrt();
        c.map(|v| v / n)
    };
    let v = cross(w, u);
    Mat4([
        [u[0], v[0], w[0], start[0]],
        [u[1], v[1], w[1], start[1]],
        [u[2], v[2], w[2], start[2]],
        [0., 0., 0., 1.],
    ])
}

/// One planar face of `region` on `frame`: line and circle edges on the frame's axes, the outline
/// as the outer wire and each hole an inner wire, on the plane `x × y`.
fn face_of(m: &mut Topology, frame: &Frame, region: &Region) -> Attempt<FaceId> {
    let normal = cross(frame.x, frame.y);
    let outer = wire_of(m, frame, normal, &region.outer)?;
    let mut inner = Vec::with_capacity(region.holes.len());
    for hole in &region.holes {
        inner.push(wire_of(m, frame, normal, hole)?);
    }
    Ok(m.add_face(Face::new(
        outer,
        inner,
        FaceSurface::Plane {
            normal: vector(normal),
            d: dot(normal, frame.origin),
        },
    )))
}

/// One closed wire of `outline`: a vertex where each segment starts, shared with the segment
/// before it; a line between two vertices; an arc as the counter-clockwise piece of its circle
/// about `normal`, run backwards when the arc turns clockwise; a whole circle as one closed edge.
fn wire_of(
    m: &mut Topology,
    frame: &Frame,
    normal: [f64; 3],
    outline: &Loop,
) -> Attempt<brepkit_topology::WireId> {
    let n = outline.segments.len();
    if let [
        Segment::Arc {
            centre,
            radius,
            sweep_rad,
            ..
        },
    ] = outline.segments.as_slice()
    {
        if (sweep_rad.abs() - std::f64::consts::TAU).abs() > 1e-9 {
            return Err("a loop of one arc must be a whole circle".into());
        }
        let circle = Circle3D::new_with_ref(
            point(frame.point(*centre)),
            vector(normal),
            *radius,
            vector(frame.x),
        )?;
        let seam = circle.evaluate(0.);
        let v = m.add_vertex(Vertex::new(seam, TOL));
        let edge = m.add_edge(Edge::new(v, v, EdgeCurve::Circle(circle)));
        let wire = Wire::new(vec![OrientedEdge::new(edge, *sweep_rad > 0.)], true)?;
        return Ok(m.add_wire(wire));
    }
    // A vertex where each segment starts; its tolerance covers the gap to where the segment
    // before it ends (at most the drawing's 0.001 mm snap).
    let mut vertices = Vec::with_capacity(n);
    for i in 0..n {
        let at = outline.segments[i].start();
        let previous = outline.segments[(i + n - 1) % n].end();
        let gap = (at[0] - previous[0]).hypot(at[1] - previous[1]);
        vertices.push(m.add_vertex(Vertex::new(
            point(frame.point(at)),
            TOL.max(gap * 1.5),
        )));
    }
    let mut edges = Vec::with_capacity(n);
    for (i, segment) in outline.segments.iter().enumerate() {
        let (from, to) = (vertices[i], vertices[(i + 1) % n]);
        let oriented = match *segment {
            Segment::Line { .. } => {
                OrientedEdge::new(m.add_edge(Edge::new(from, to, EdgeCurve::Line)), true)
            }
            Segment::Arc {
                centre,
                radius,
                sweep_rad,
                ..
            } => {
                let circle = Circle3D::new_with_ref(
                    point(frame.point(centre)),
                    vector(normal),
                    radius,
                    vector(frame.x),
                )?;
                // brepkit runs an open arc counter-clockwise about its circle's normal.
                if sweep_rad > 0. {
                    let e = m.add_edge(Edge::new(from, to, EdgeCurve::Circle(circle)));
                    OrientedEdge::new(e, true)
                } else {
                    let e = m.add_edge(Edge::new(to, from, EdgeCurve::Circle(circle)));
                    OrientedEdge::new(e, false)
                }
            }
        };
        edges.push(oriented);
    }
    let wire = Wire::new(edges, true)?;
    Ok(m.add_wire(wire))
}

/// Points along an edge from its start to its end.
pub(crate) fn edge_samples(m: &Topology, edge: EdgeId, count: usize) -> Attempt<Vec<Point3>> {
    let e = m.edge(edge)?;
    let a = m.vertex(e.start())?.point();
    let b = m.vertex(e.end())?.point();
    let (t0, t1) = e.curve().domain_with_endpoints(a, b);
    Ok((0..=count)
        .map(|k| {
            let t = t0 + (t1 - t0) * k as f64 / count as f64;
            e.curve().evaluate_with_endpoints(t, a, b)
        })
        .collect())
}

/// The distance from `p` to the polyline through `points`.
fn polyline_distance(points: &[Point3], p: [f64; 3]) -> f64 {
    points
        .windows(2)
        .map(|w| {
            let (a, b) = (array(w[0]), array(w[1]));
            let ab: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let ap: [f64; 3] = std::array::from_fn(|i| p[i] - a[i]);
            let len = dot(ab, ab);
            let t = if len > 0. { (dot(ap, ab) / len).clamp(0., 1.) } else { 0. };
            let q: [f64; 3] = std::array::from_fn(|i| a[i] + t * ab[i]);
            distance(p, q)
        })
        .fold(f64::INFINITY, f64::min)
}

/// The one edge of `solid` passing within [`PICK_MM`] of `p`: the nearest, sampled finely enough
/// that a chord of a round edge stands well inside that distance.
fn edge_through(m: &Topology, solid: SolidId, p: [f64; 3]) -> Attempt<EdgeId> {
    let mut best: Option<(f64, EdgeId)> = None;
    for edge in solid_edges(m, solid)? {
        let d = polyline_distance(&edge_samples(m, edge, 512)?, p);
        if best.is_none_or(|(b, _)| d < b) {
            best = Some((d, edge));
        }
    }
    match best {
        Some((d, edge)) if d <= PICK_MM => Ok(edge),
        Some((d, _)) => Err(format!(
            "no edge passes through ({}, {}, {}): the nearest is {d} mm away",
            p[0], p[1], p[2]
        )
        .into()),
        None => Err("the body has no edges".into()),
    }
}

/// The planar face of `solid` facing along `normal` whose plane holds `p` and whose outline
/// encloses it.
fn face_at(m: &Topology, solid: SolidId, p: [f64; 3], normal: [f64; 3]) -> Attempt<FaceId> {
    let mut found = Vec::new();
    for id in solid_faces(m, solid)? {
        let face = m.face(id)?;
        let FaceSurface::Plane { normal: n, d } = face.surface() else {
            continue;
        };
        // The plane's own normal, turned outward when the face runs against it.
        let plane = [n.x(), n.y(), n.z()];
        let sign = if face.is_reversed() { -1. } else { 1. };
        let outward = plane.map(|v| v * sign);
        if dot(outward, normal) < 1. - 1e-9 || (dot(plane, p) - d).abs() > PICK_MM {
            continue;
        }
        // The outline projected on two axes across the normal, and a crossing count.
        let mut outline = Vec::new();
        for oe in m.wire(face.outer_wire())?.edges() {
            let mut s = edge_samples(m, oe.edge(), 64)?;
            if !oe.is_forward() {
                s.reverse();
            }
            outline.extend(s);
        }
        if encloses(&outline, p, normal) {
            found.push(id);
        }
    }
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!(
            "no face facing ({}, {}, {}) holds ({}, {}, {})",
            normal[0], normal[1], normal[2], p[0], p[1], p[2]
        )
        .into()),
        _ => Err("more than one face holds the open face's point".into()),
    }
}

/// Whether `p`, projected along `normal`, falls inside the closed polyline `outline`.
fn encloses(outline: &[Point3], p: [f64; 3], normal: [f64; 3]) -> bool {
    let helper = if normal[0].abs() < 0.9 { [1., 0., 0.] } else { [0., 1., 0.] };
    let u = cross(normal, helper);
    let v = cross(normal, u);
    let flat = |q: [f64; 3]| [dot(q, u), dot(q, v)];
    let at = flat(p);
    let ring: Vec<[f64; 2]> = outline.iter().map(|q| flat(array(*q))).collect();
    let mut inside = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a[1] > at[1]) != (b[1] > at[1]) {
            let x = a[0] + (at[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if at[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// The faces of `solid` that descend from the watched face `w`: planar, on its plane within
/// [`PICK_MM`], facing the same way, with a point inside them that lies inside its outline as
/// made. Sorted by that point, so the answer does not depend on brepkit's face order; the chosen
/// descendant is the one whose outline holds the watch's chosen point.
fn descendants(m: &mut Topology, solid: SolidId, w: &FaceWatch) -> Attempt<FaceMatch> {
    let f = &w.frame;
    let flat = |q: [f64; 3]| {
        let d = [q[0] - f.origin[0], q[1] - f.origin[1], q[2] - f.origin[2]];
        [dot(d, f.x), dot(d, f.y)]
    };
    let mut found: Vec<(Descendant, Vec<Vec<[f64; 2]>>)> = Vec::new();
    for id in solid_faces(m, solid)? {
        let face = m.face(id)?;
        let FaceSurface::Plane { normal: n, d } = face.surface() else {
            continue;
        };
        let plane = [n.x(), n.y(), n.z()];
        let sign = if face.is_reversed() { -1. } else { 1. };
        if dot(plane.map(|v| v * sign), f.normal) < 1. - 1e-9
            || (dot(plane, f.origin) - d).abs() > PICK_MM
        {
            continue;
        }
        let outer: Vec<[f64; 2]> = ring(m, face.outer_wire())?
            .into_iter()
            .map(|p| flat(array(p)))
            .collect();
        let mut inner = Vec::new();
        for &hole in face.inner_wires() {
            inner.push(ring(m, hole)?.into_iter().map(|p| flat(array(p))).collect::<Vec<_>>());
        }
        let Some(inside) = interior(&outer, &inner) else {
            continue;
        };
        if !w.region.contains(inside) {
            continue;
        }
        let area = measure::face_area(m, id, FINE)?;
        found.push((
            Descendant {
                point_mm: f.point(inside),
                area_mm2: area,
                outline: outer,
            },
            inner,
        ));
    }
    found.sort_by(|a, b| {
        a.0.point_mm
            .partial_cmp(&b.0.point_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let chosen = w.chosen.and_then(|p| {
        let q = flat(p);
        found.iter().position(|(d, holes)| {
            within(&d.outline, q) && !holes.iter().any(|h| within(h, q))
        })
    });
    Ok(FaceMatch {
        reference: w.reference.clone(),
        descendants: found.into_iter().map(|(d, _)| d).collect(),
        chosen,
    })
}

/// One wire as a closed polyline, its edges in the wire's own direction.
pub(crate) fn ring(m: &Topology, wire: brepkit_topology::wire::WireId) -> Attempt<Vec<Point3>> {
    let mut points: Vec<Point3> = Vec::new();
    for oe in m.wire(wire)?.edges() {
        let mut s = edge_samples(m, oe.edge(), 64)?;
        if !oe.is_forward() {
            s.reverse();
        }
        // Each edge starts where the last ended.
        let skip = usize::from(!points.is_empty());
        points.extend(s.into_iter().skip(skip));
    }
    Ok(points)
}

/// Whether `p` lies inside the closed polyline `ring` (even–odd rule).
fn within(ring: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// A point inside the face bounded by `outer` with holes `inner`: on a horizontal line part way
/// up its extent, the middle of the widest span between crossings, counted even–odd. Several
/// heights are tried so a line through a vertex or a sliver is not the only answer.
pub(crate) fn interior(outer: &[[f64; 2]], inner: &[Vec<[f64; 2]>]) -> Option<[f64; 2]> {
    let low = outer.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let high = outer.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    if !(high - low > 1e-9) {
        return None;
    }
    let mut best: Option<(f64, [f64; 2])> = None;
    for t in [0.5137, 0.3011, 0.7123, 0.1543, 0.8677] {
        let y = low + t * (high - low);
        let mut xs = Vec::new();
        for r in std::iter::once(outer).chain(inner.iter().map(Vec::as_slice)) {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                if (a[1] > y) != (b[1] > y) {
                    xs.push(a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for pair in xs.chunks_exact(2) {
            let width = pair[1] - pair[0];
            if width > 1e-9 && best.is_none_or(|(w, _)| width > w) {
                best = Some((width, [(pair[0] + pair[1]) / 2., y]));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// What brepkit measures of one live body.
pub(crate) fn measured(m: &mut Topology, key: &str, solid: SolidId) -> Attempt<BodyMeasure> {
    let volume = measure::solid_volume(m, solid, FINE)?;
    let coarse = measure::solid_volume(m, solid, COARSE)?;
    let area = measure::solid_surface_area(m, solid, FINE)?;
    let centroid = measure::solid_center_of_mass(m, solid, FINE)?;
    let b = measure::solid_bounding_box(m, solid)?;
    if !(volume.is_finite() && volume > 0. && coarse.is_finite() && area.is_finite()) {
        return Err("brepkit measured no positive finite volume".into());
    }
    Ok(BodyMeasure {
        body: key.to_owned(),
        volume_mm3: volume,
        volume_error_mm3: (volume - coarse).abs() + TOL * area,
        area_mm2: area,
        centroid_mm: array(centroid),
        extent_mm: [
            [b.min.x(), b.max.x()],
            [b.min.y(), b.max.y()],
            [b.min.z(), b.max.z()],
        ],
    })
}
