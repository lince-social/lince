//! Optional confined brepkit comparison. Use GFA's explicit origins because
//! the higher-level evolution API can silently fall back to geometry matching.
use brepkit_algo::{bop::BooleanOp, gfa::boolean_with_face_origins};
use brepkit_math::{
    mat::Mat4,
    tolerance::Tolerance,
    vec::{Point3, Vec3},
};
use brepkit_operations::{
    self as ops, heal, measure, primitives,
    sketch::{Constraint, Sketch, SketchPoint},
};
use brepkit_topology::{
    Topology,
    builder::make_planar_face,
    explorer::{solid_edges, solid_faces},
    face::{FaceId, FaceSurface},
    solid::SolidId,
};
use lince_laboratory::bracket::{
    history::History,
    kernels::{
        KernelAdapter, METHOD, Operation, OperationResult, ResultKind, Trial, adapter_method,
    },
};
use lince_worker::child::{Method, main_with};
use std::{error::Error, process::ExitCode};

mod exchange;
mod hollow;
mod solids;

fn main() -> ExitCode {
    main_with(&[
        Method {
            name: METHOD,
            run: |step, args| {
                one_core()?;
                adapter_method(&mut Brepkit::default(), step, args)
            },
        },
        // Lince's released solid evaluator (Ailuros 04): a part's solid program, evaluated and
        // measured in this confined worker.
        Method {
            name: lince_laboratory::bracket::solids::METHOD,
            run: |program, parameters| {
                one_core()?;
                lince_laboratory::bracket::solids::solids_method(
                    &mut solids::Brepkit::default(),
                    program,
                    parameters,
                )
            },
        },
        // Exchange (Ailuros 04): a STEP file read as a foreign solid, and a part written as AP242
        // and as a 3MF build, each read back in this confined worker.
        Method {
            name: lince_laboratory::bracket::solids::IMPORT_METHOD,
            run: |step, request| {
                one_core()?;
                lince_laboratory::bracket::solids::import_method(
                    &mut solids::Brepkit::default(),
                    step,
                    request,
                )
            },
        },
        Method {
            name: lince_laboratory::bracket::solids::EXPORT_METHOD,
            run: |request, parameters| {
                one_core()?;
                lince_laboratory::bracket::solids::export_method(
                    &mut solids::Brepkit::default(),
                    request,
                    parameters,
                )
            },
        },
    ])
}

/// The CAD worker gets one core. Keep parallel iterators on that same thread instead of letting
/// the kernel create one thread per logical CPU.
fn one_core() -> Result<(), String> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .use_current_thread()
        .build_global()
        .map_err(|e| e.to_string())
}

const TOL: f64 = Tolerance::new().linear;
const Z: Vec3 = Vec3::new(0., 0., 1.);
type Attempt<T> = Result<T, Box<dyn Error>>;

#[derive(Default)]
struct Brepkit {
    topo: Topology,
    face: Option<FaceId>,
    stock: Option<SolidId>,
    bored: Option<SolidId>,
    wide: Option<SolidId>,
}

fn result(outcome: ResultKind, detail: impl Into<String>) -> OperationResult {
    OperationResult {
        outcome,
        detail: detail.into(),
        history: None,
        mass: None,
        selected: None,
        rim: None,
    }
}

fn sketch(width: f64, depth: f64, conflict: Option<f64>) -> Attempt<Option<Vec<Point3>>> {
    let mut sk = Sketch::new();
    let (x, y) = (width / 2., depth / 2.);
    let a = sk.add_point(SketchPoint::fixed(-x, -y));
    let b = sk.add_point(SketchPoint::new(x - 0.5, -y));
    let c = sk.add_point(SketchPoint::new(x, y));
    let d = sk.add_point(SketchPoint::new(-x, y));
    for constraint in [
        Constraint::Horizontal(a, b),
        Constraint::Vertical(b, c),
        Constraint::Horizontal(c, d),
        Constraint::Vertical(d, a),
        Constraint::Distance(a, b, width),
        Constraint::Distance(b, c, depth),
    ] {
        sk.add_constraint(constraint);
    }
    if let Some(bad) = conflict {
        sk.add_constraint(Constraint::Distance(a, b, bad));
    }
    if !sk.solve(200, TOL)?.converged {
        return Ok(None);
    }
    Ok(Some(
        sk.points
            .iter()
            .map(|p| Point3::new(p.x, p.y, 0.))
            .collect(),
    ))
}

fn validated(m: &Topology, body: SolidId) -> Attempt<()> {
    let report = ops::validate::validate_solid(m, body)?;
    if !report.is_valid() {
        let issue = report.issues.iter()
            .find(|i| i.severity == ops::validate::Severity::Error)
            .map(|i| i.description.as_str())
            .unwrap_or("unspecified issue");
        return Err(format!("Solid failed native topology validation: {issue}").into());
    }
    Ok(())
}

fn boolean(m: &mut Topology, op: BooleanOp, a: SolidId, b: SolidId) -> Attempt<(SolidId, History)> {
    let inputs = solid_faces(m, a)?.into_iter().chain(solid_faces(m, b)?);
    let (out, origins) = boolean_with_face_origins(m, op, a, b)?;
    heal::remove_degenerate_edges(m, out, TOL)?;
    heal::remove_wire_spurs(m, out)?;
    validated(m, out)?;
    let mut h = History::default();
    for (next, from) in origins {
        if let Some(id) = from {
            h.modified.entry(id as u64).or_default().insert(next as u64);
        } else {
            h.generated.insert(next as u64);
        }
    }
    h.map.clone_from(&h.modified);
    for face in inputs {
        let id = face.index() as u64;
        if h.map.entry(id).or_default().is_empty() {
            h.deleted.insert(id);
        }
    }
    Ok((out, h))
}

fn bore(
    m: &mut Topology,
    solid: SolidId,
    height: f64,
    diameter: f64,
) -> Attempt<(SolidId, History)> {
    let cutter = primitives::make_cylinder(m, diameter / 2., height + 2.)?;
    ops::transform::transform_solid(m, cutter, &Mat4::translation(0., 0., -1.))?;
    boolean(m, BooleanOp::Cut, solid, cutter)
}

// Identify the explicit top selection on the original bracket, or the one
// face bordering the bore after a split. History itself comes only from GFA.
fn rim(m: &Topology, solid: SolidId, height: f64) -> Attempt<FaceId> {
    let mut selected = None;
    for id in solid_faces(m, solid)? {
        let f = m.face(id)?;
        if let FaceSurface::Plane { normal, d } = f.surface()
            && normal.z().abs() > 0.99999
            && (d - normal.z() * height).abs() < TOL
            && !f.inner_wires().is_empty()
        {
            if selected.replace(id).is_some() {
                return Err("Multiple bore-side top faces".into());
            }
        }
    }
    selected.ok_or_else(|| "No bore-side top face".into())
}

impl Brepkit {
    fn run(&mut self, op: Operation, t: &Trial, step: &[u8]) -> Attempt<OperationResult> {
        let s = t.bracket;
        let m = &mut self.topo;
        let mut answer = result(ResultKind::Supported, "");
        let body = match op {
            Operation::Sketch | Operation::Overconstraint => {
                let conflict = (op == Operation::Overconstraint).then_some(t.conflict_width);
                let Some(points) = sketch(s.width, s.depth, conflict)? else {
                    return Ok(result(
                        ResultKind::Refused("Constraint solver did not converge".into()),
                        "200 iteration limit",
                    ));
                };
                if conflict.is_some() {
                    return Err("Solver accepted conflicting widths".into());
                }
                self.face = Some(make_planar_face(m, &points, TOL)?);
                answer.detail = "Horizontal, vertical and dimensional constraints solved and a planar face created".into();
                return Ok(answer);
            }
            Operation::Extrusion => {
                let stock =
                    ops::extrude::extrude(m, self.face.ok_or("No solved profile")?, Z, s.height)?;
                validated(m, stock)?;
                self.stock = Some(stock);
                stock
            }
            Operation::BoreBoolean | Operation::NearTolerance => {
                let d = if op == Operation::NearTolerance {
                    t.near_bore_mm
                } else {
                    s.bore
                };
                let (out, h) = bore(m, self.stock.ok_or("No stock")?, s.height, d)?;
                let v = measure::solid_volume(m, out, 0.001)?;
                let coarse = measure::solid_volume(m, out, 0.01)?;
                if !v.is_finite() || v <= 0. || !coarse.is_finite() {
                    return Err("Invalid volume".into());
                }
                if op == Operation::BoreBoolean {
                    self.bored = Some(out);
                    let error =
                        (v - coarse).abs() + TOL * measure::solid_surface_area(m, out, 0.001)?;
                    answer.mass = Some((v, error));
                }
                answer.history = Some(h);
                answer.detail = format!(
                    "GFA bore Ø{d} mm · {v} mm³ · estimate uses two deflections and area × tolerance"
                );
                if op == Operation::NearTolerance {
                    let tiny = TOL * 0.5;
                    let outcome = match bore(m, self.stock.ok_or("No stock")?, s.height, tiny) {
                        Ok(_) => "accepted".into(),
                        Err(e) => e.to_string(),
                    };
                    answer
                        .detail
                        .push_str(&format!(" · half native tolerance Ø{tiny} mm · {outcome}"));
                }
                out
            }
            Operation::HealStep => {
                let mut input = Topology::new();
                let bodies = brepkit_io::step::read_step(std::str::from_utf8(step)?, &mut input)?;
                if bodies.is_empty() {
                    return Ok(result(ResultKind::Refused("No STEP solids".into()), ""));
                }
                let mut repairs = 0;
                // The read-back solid's volume, with the same two-deflection and area × tolerance
                // estimate as the bored plate: what the STEP readback is qualified on.
                let (mut volume, mut coarse, mut area) = (0_f64, 0_f64, 0_f64);
                for &body in &bodies {
                    let report = heal::heal_solid(&mut input, body, TOL)?;
                    repairs += report.vertices_merged
                        + report.degenerate_edges_removed
                        + report.orientations_fixed
                        + report.wire_gaps_closed
                        + report.small_faces_removed
                        + report.duplicate_faces_removed;
                    validated(&input, body)?;
                    volume += measure::solid_volume(&mut input, body, 0.001)?;
                    coarse += measure::solid_volume(&mut input, body, 0.01)?;
                    area += measure::solid_surface_area(&mut input, body, 0.001)?;
                }
                if !volume.is_finite() || volume <= 0. || !coarse.is_finite() || !area.is_finite() {
                    return Err("Invalid read-back volume".into());
                }
                answer.mass = Some((volume, (volume - coarse).abs() + TOL * area));
                answer.detail = format!(
                    "{} imported solids · {repairs} repairs · {volume} mm³ read back",
                    bodies.len()
                );
                return Ok(answer);
            }
            Operation::Loft => {
                let base = self.face.ok_or("No solved profile")?;
                let (x, y) = (s.width * t.loft_scale / 2., s.depth * t.loft_scale / 2.);
                let pts =
                    [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(x, y)| Point3::new(x, y, s.height));
                let end = make_planar_face(m, &pts, TOL)?;
                let loft = ops::loft::loft(m, &[base, end])?;
                let (out, h) = bore(m, loft, s.height, s.bore)?;
                answer.detail =
                    "Ruled profiles and through-bore. History covers the final cut.".into();
                answer.history = Some(h);
                out
            }
            Operation::Cancellation | Operation::CrashRecovery => {
                return Ok(result(
                    ResultKind::Unavailable("Requires a separate launcher probe".into()),
                    "",
                ));
            }
            _ => {
                let body = self.bored.ok_or("No bored solid")?;
                match op {
                    Operation::Fillet => {
                        let mut corners = Vec::new();
                        for edge in solid_edges(m, body)? {
                            let e = m.edge(edge)?;
                            let a = m.vertex(e.start())?.point();
                            let b = m.vertex(e.end())?.point();
                            if (a.z() - b.z()).abs() > s.height * 0.9 && a.x().abs() > s.width * 0.4
                            {
                                corners.push(edge);
                            }
                        }
                        if corners.len() != 4 {
                            return Err("Expected four vertical corners".into());
                        }
                        let blend = ops::blend_ops::fillet_v2(m, body, &corners, t.fillet_mm)?;
                        if !blend.failed.is_empty() || blend.succeeded.len() != corners.len() {
                            return Err("Fillet did not round all four vertical corners".into());
                        }
                        blend.solid
                    }
                    Operation::Shell => {
                        let opening = rim(m, body, s.height)?;
                        let shell = hollow::shell(m, body, opening, t.shell_mm)?;
                        let volume = measure::solid_volume(m, shell, 0.001)?;
                        answer.detail = format!("{} mm wall · {volume:.6} mm³ ·", t.shell_mm);
                        shell
                    }
                    Operation::Section => {
                        let slice =
                            ops::section::section(m, body, Point3::new(0., 0., t.section_z_mm), Z)?;
                        if slice.faces.is_empty() {
                            return Err("Empty section".into());
                        }
                        answer.detail = format!("{} section faces", slice.faces.len());
                        return Ok(answer);
                    }
                    Operation::HiddenLines => {
                        let projection = ops::projection::project_edges(
                            m,
                            body,
                            Point3::new(0., 0., 0.),
                            Vec3::new(1., 1., -1.),
                            Vec3::new(1., 0., 0.),
                            true,
                            0.01,
                        )?;
                        answer.detail = format!(
                            "{} visible · {} hidden polylines",
                            projection.visible.len(),
                            projection.hidden.len()
                        );
                        return Ok(answer);
                    }
                    Operation::Resize => {
                        let mut walls = Vec::new();
                        for id in solid_faces(m, body)? {
                            if matches!(m.face(id)?.surface(), FaceSurface::Cylinder(_)) {
                                walls.push(id);
                            }
                        }
                        if walls.len() != 1 {
                            return Err("Bore has no unique cylindrical face".into());
                        }
                        answer.selected = Some((
                            walls[0].index() as u64,
                            rim(m, body, s.height)?.index() as u64,
                        ));
                        // Two extensions leave the bore centred. Compose the actual
                        // face histories through both unions, dropping tool inputs.
                        let width = (t.resize_mm - s.width) * 0.5;
                        let mut wide = body;
                        let mut h = History::default();
                        for f in solid_faces(m, body)? {
                            let id = f.index() as u64;
                            h.map.entry(id).or_default().insert(id);
                        }
                        for x in [-t.resize_mm / 2., s.width / 2. - 1.] {
                            let cap = primitives::make_box(m, width + 1., s.depth, s.height)?;
                            ops::transform::transform_solid(
                                m,
                                cap,
                                &Mat4::translation(x, -s.depth / 2., 0.),
                            )?;
                            let (out, step) = boolean(m, BooleanOp::Fuse, wide, cap)?;
                            for ids in h.map.values_mut() {
                                *ids = ids
                                    .iter()
                                    .filter_map(|id| step.map.get(id))
                                    .flatten()
                                    .copied()
                                    .collect();
                            }
                            wide = out;
                        }
                        for (&id, ids) in &h.map {
                            if ids.is_empty() {
                                h.deleted.insert(id);
                            } else {
                                h.modified.insert(id, ids.clone());
                            }
                        }
                        for f in solid_faces(m, wide)? {
                            let id = f.index() as u64;
                            if !h.map.values().any(|ids| ids.contains(&id)) {
                                h.generated.insert(id);
                            }
                        }
                        self.wide = Some(wide);
                        answer.history = Some(h);
                        answer.detail = "Two GFA end extensions".into();
                        wide
                    }
                    Operation::SplitTop => {
                        let wide = self.wide.ok_or("Resize unavailable")?;
                        // Retain the native history on both sides of the same plane.
                        let box_id =
                            primitives::make_box(m, t.resize_mm, s.depth + 2., s.height + 2.)?;
                        ops::transform::transform_solid(
                            m,
                            box_id,
                            &Mat4::translation(t.resize_mm * 0.25, -s.depth / 2. - 1., -1.),
                        )?;
                        let (left, mut h) = boolean(m, BooleanOp::Cut, wide, box_id)?;
                        let (_, other) = boolean(m, BooleanOp::Intersect, wide, box_id)?;
                        for (from, ids) in other.map {
                            h.map.entry(from).or_default().extend(ids);
                        }
                        h.generated.extend(other.generated);
                        h.modified.clear();
                        h.deleted.clear();
                        for (&id, ids) in &h.map {
                            if ids.is_empty() {
                                h.deleted.insert(id);
                            } else {
                                h.modified.insert(id, ids.clone());
                            }
                        }
                        answer.rim = Some(rim(m, left, s.height)?.index() as u64);
                        answer.history = Some(h);
                        answer.detail =
                            "Plane split into two solids. Rim candidate borders the bore.".into();
                        return Ok(answer);
                    }
                    _ => return Ok(result(ResultKind::Unavailable("No adapter".into()), "")),
                }
            }
        };
        validated(m, body)?;
        answer
            .detail
            .push_str(&format!(" {} faces", solid_faces(m, body)?.len()));
        Ok(answer)
    }
}

impl KernelAdapter for Brepkit {
    fn identity(&self) -> (&'static str, &str) {
        ("brepkit", "4.12.9")
    }
    fn tolerance_mm(&self) -> f64 {
        TOL
    }
    fn ifc_limits(&self) -> String {
        "Only STEP geometry is imported. No IFC entity or property exchange.".into()
    }
    fn evaluate(
        &mut self,
        op: Operation,
        t: &Trial,
        step: &[u8],
    ) -> Result<OperationResult, String> {
        match self.run(op, t, step) {
            Ok(r) => Ok(r),
            Err(e)
                if matches!(
                    e.downcast_ref::<ops::OperationsError>(),
                    Some(ops::OperationsError::InvalidInput { .. })
                ) =>
            {
                Ok(result(ResultKind::Refused(e.to_string()), ""))
            }
            Err(e) => Err(e.to_string()),
        }
    }
}
