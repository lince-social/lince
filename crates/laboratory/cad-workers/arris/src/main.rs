//! Optional confined Arris comparison worker. All dimensions are millimetres.
use arris::{
    Control,
    geom::{Profile, ProfileLoop, ProfileSegment, Surface},
    math::{Axis, Frame, Point2, Point3, Vec3},
    ops::{self, OpError},
    topo::{Body, Face, Model, Origin, Provenance, Shape},
};
use lince_laboratory::bracket::{
    Sketch,
    history::History,
    kernels::{
        KernelAdapter, METHOD, Operation, OperationResult, ResultKind, Trial, adapter_method,
    },
};
use lince_worker::child::{Method, main_with};
use std::{error::Error, process::ExitCode};

fn main() -> ExitCode {
    main_with(&[Method {
        name: METHOD,
        run: |step, args| adapter_method(&mut Arris::default(), step, args),
    }])
}

type Attempt<T> = Result<T, Box<dyn Error>>;

#[derive(Default)]
struct Arris {
    model: Model,
    stock: Option<Body>,
    bored: Option<Body>,
    wide: Option<Body>,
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

fn key(face: Face) -> u64 {
    u64::from(face.id.generation()) << 32 | u64::from(face.id.index())
}

fn face_id(s: Shape) -> Option<u64> {
    Face::try_from(s).ok().map(key)
}

// Use only native relations. A retained face keeps its identity when the
// same handle actually occurs in the result. Never rematch by distance.
fn history(p: &Provenance, inputs: &[Face], outputs: &[Face]) -> History {
    let mut h = History::default();
    for origin in p.origins_recorded() {
        h.generated
            .extend(p.generated_from(origin).iter().copied().filter_map(face_id));
        if let Origin::Entity(s) = origin
            && let Some(id) = face_id(s)
        {
            for next in p.modified_from(origin).iter().copied().filter_map(face_id) {
                h.modified.entry(id).or_default().insert(next);
            }
        }
    }
    h.deleted.extend(p.deleted().filter_map(face_id));
    h.map.clone_from(&h.modified);
    for &face in inputs {
        if h.deleted.contains(&key(face)) {
            h.map.entry(key(face)).or_default();
        } else if outputs.iter().any(|f| f.id == face.id) {
            h.map.entry(key(face)).or_default().insert(key(face));
        }
    }
    h
}

fn rectangle(s: Sketch, z: f64, scale: f64) -> Attempt<Profile> {
    let (x, y) = (s.width * scale / 2., s.depth * scale / 2.);
    let start = Point2::new(-x, -y);
    Ok(Profile {
        plane: Frame::new(Point3::new(0., 0., z), Vec3::z(), Vec3::x())?,
        outer: ProfileLoop::Path {
            start,
            segments: [
                Point2::new(x, -y),
                Point2::new(x, y),
                Point2::new(-x, y),
                start,
            ]
            .map(ProfileSegment::LineTo)
            .to_vec(),
        },
        holes: vec![],
    })
}

fn cut(m: &mut Model, body: Body, height: f64, bore: f64) -> Attempt<(Body, Provenance)> {
    let axis = Axis::z_at(Point3::new(0., 0., -1.));
    let tool = ops::primitive_cylinder(m, axis, bore / 2., height + 2., &Control::NONE)?.0;
    Ok(ops::cut(m, body, tool, &Control::NONE)?)
}

fn planar(m: &Model, body: Body, axis: Vec3) -> Attempt<Vec<Face>> {
    Ok(m.faces(body)?
        .into_iter()
        .filter(|&f| {
            ops::query::face_frame(m, f)
                .is_ok_and(|p| p.z().dot(&axis) > 1. - m.precision().angular_tolerance)
        })
        .collect())
}

fn top(m: &Model, body: Body) -> Attempt<Face> {
    match planar(m, body, Vec3::z())?.as_slice() {
        [only] => Ok(*only),
        _ => Err("Expected a single top face".into()),
    }
}

impl Arris {
    fn run(&mut self, op: Operation, t: &Trial, step: &[u8]) -> Attempt<OperationResult> {
        let s = t.bracket;
        let mut answer = result(ResultKind::Supported, "");
        let m = &mut self.model;
        let control = &Control::NONE;
        let mut inputs = Vec::new();
        let (body, provenance) = match op {
            Operation::Sketch => {
                answer.outcome =
                    ResultKind::Unavailable("No constraint solver in this adapter".into());
                answer.detail = "Created the dimensioned planar profile.".into();
                ops::planar_face(m, &rectangle(s, 0., 1.)?, control)?
            }
            Operation::Extrusion => {
                let out = ops::extrude(m, &rectangle(s, 0., 1.)?, Vec3::z(), s.height, control)?;
                self.stock = Some(out.0);
                out
            }
            Operation::BoreBoolean | Operation::NearTolerance => {
                let stock = self.stock.ok_or("Extrusion unavailable")?;
                inputs = m.faces(stock)?;
                let d = if op == Operation::BoreBoolean {
                    s.bore
                } else {
                    t.near_bore_mm
                };
                let out = cut(m, stock, s.height, d)?;
                let p = ops::measure::mass_properties(m, out.0, control)?;
                if !p.volume.is_finite() || p.volume <= 0. || !p.area.is_finite() || p.area <= 0. {
                    return Err("Invalid mass properties".into());
                }
                if op == Operation::BoreBoolean {
                    self.bored = Some(out.0);
                    // First-order geometric uncertainty, not a kernel error bound.
                    answer.mass = Some((p.volume, p.area * m.precision().default_tolerance));
                }
                answer.detail = format!(
                    "Bore Ø{d} mm · {} mm³ · estimate uses area × model tolerance",
                    p.volume
                );
                if op == Operation::NearTolerance {
                    let tiny = m.precision().default_tolerance * 0.5;
                    let outcome = match cut(m, stock, s.height, tiny) {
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
                let read = arris::io::step::read(
                    &mut Model::default(),
                    std::str::from_utf8(step)?,
                    &Default::default(),
                    control,
                )?;
                let (mut grown, mut turned) = (0, 0);
                if read.solids.is_empty() {
                    return Ok(result(
                        ResultKind::Refused("STEP has no supported solids".into()),
                        "",
                    ));
                }
                for solid in &read.solids {
                    let Ok(part) = &solid.result else {
                        return Ok(result(
                            ResultKind::Refused("STEP body refused".into()),
                            format!("{} entities", read.solids.len()),
                        ));
                    };
                    grown += part.healing.grown.len();
                    turned += part.healing.turned.len();
                }
                answer.detail = format!(
                    "{} bodies · {grown} tolerances grown · {turned} faces reoriented",
                    read.solids.len()
                );
                return Ok(answer);
            }
            Operation::Cancellation => {
                let cancel = || true;
                let profile = rectangle(s, 0., 1.)?;
                if !matches!(
                    ops::extrude(m, &profile, Vec3::z(), s.height, &Control::poll(&cancel)),
                    Err(OpError::Interrupted(_))
                ) {
                    return Err("Extrusion did not report interruption".into());
                }
                answer.detail =
                    "Kernel poll interrupted extrusion. A subsequent extrusion completed.".into();
                ops::extrude(m, &profile, Vec3::z(), s.height, control)?
            }
            Operation::Loft => {
                let sections = [rectangle(s, 0., 1.)?, rectangle(s, s.height, t.loft_scale)?];
                let loft = ops::loft(m, &sections, ops::LoftKind::Ruled, false, control)?.0;
                inputs = m.faces(loft)?;
                answer.detail =
                    "Ruled profiles and through-bore. History covers the final cut.".into();
                cut(m, loft, s.height, s.bore)?
            }
            Operation::SplitTop => {
                let wide = self.wide.ok_or("Resize unavailable")?;
                let before = top(m, wide)?;
                inputs = m.faces(wide)?;
                // The offset plane leaves the bore wholly inside one half.
                let plane = Frame::new(
                    Point3::new(t.resize_mm * 0.25, 0., 0.),
                    Vec3::x(),
                    Vec3::y(),
                )?;
                let split = ops::split(m, wide, &plane, control)?;
                let mut outputs = m.faces(split.positive)?;
                outputs.extend(m.faces(split.negative)?);
                let h = history(&split.provenance, &inputs, &outputs);
                let rim = top(m, split.negative)?;
                if !h
                    .map
                    .get(&key(before))
                    .is_some_and(|ids| ids.len() == 2 && ids.contains(&key(rim)))
                    || m.face(rim.id)?.loops().len() < 2
                {
                    return Err(
                        "No unambiguous bore-side repair candidate in the split history".into(),
                    );
                }
                answer.rim = Some(key(rim));
                answer.history = Some(h);
                answer.detail = "Plane split into two solids. The top containing the bore is the rim candidate.".into();
                return Ok(answer);
            }
            Operation::Overconstraint | Operation::HiddenLines | Operation::CrashRecovery => {
                return Ok(result(
                    ResultKind::Unavailable("No native measurement in this worker".into()),
                    "",
                ));
            }
            _ => {
                let body = self.bored.ok_or("Bored bracket unavailable")?;
                inputs = m.faces(body)?;
                match op {
                    Operation::Fillet => {
                        let mut edges = Vec::new();
                        for edge in m.edges(body)? {
                            let e = m.edge(edge.id)?;
                            let a = m.vertex(e.start())?.point();
                            let b = m.vertex(e.end())?.point();
                            if (a.z - b.z).abs() > s.height * 0.9 && a.x.abs() > s.width * 0.4 {
                                edges.push(edge);
                            }
                        }
                        if edges.len() != 4 {
                            return Err("Expected four outer vertical edges".into());
                        }
                        ops::fillet(m, body, &edges, t.fillet_mm, control)?
                    }
                    Operation::Shell => {
                        let hole = top(m, body)?;
                        ops::shell(
                            m,
                            body,
                            &[hole],
                            t.shell_mm,
                            ops::ShellSide::Inward,
                            control,
                        )?
                    }
                    Operation::Section => {
                        let plane = rectangle(s, t.section_z_mm, 1.)?.plane;
                        let section =
                            ops::section(m, body, &plane, control)?.ok_or("Empty section")?;
                        answer.detail = format!("Section area {} mm²", section.area);
                        (section.sheet, section.provenance)
                    }
                    Operation::Resize => {
                        let mut sides = planar(m, body, Vec3::x())?;
                        sides.extend(planar(m, body, -Vec3::x())?);
                        let mut bore = Vec::new();
                        for &f in &inputs {
                            if matches!(
                                m.surface(m.face(f.id)?.surface())?,
                                Surface::Cylinder { .. }
                            ) {
                                bore.push(f);
                            }
                        }
                        if sides.len() != 2 || bore.len() != 1 {
                            return Err("Expected two ends and one cylindrical bore".into());
                        }
                        answer.selected = Some((key(bore[0]), key(top(m, body)?)));
                        let out = ops::offset_faces(
                            m,
                            body,
                            &sides,
                            (t.resize_mm - s.width) * 0.5,
                            control,
                        )?;
                        self.wide = Some(out.0);
                        out
                    }
                    _ => return Ok(result(ResultKind::Unavailable("No adapter".into()), "")),
                }
            }
        };
        let faces = m.faces(body)?;
        answer.history = Some(history(&provenance, &inputs, &faces));
        answer.detail.push_str(&format!(" {} faces", faces.len()));
        Ok(answer)
    }
}

impl KernelAdapter for Arris {
    fn identity(&self) -> (&'static str, &str) {
        ("arris", "0.14.0")
    }
    fn tolerance_mm(&self) -> f64 {
        self.model.precision().default_tolerance
    }
    fn ifc_limits(&self) -> String {
        "STEP geometry only. IFC entities, placements and properties unavailable.".into()
    }
    fn evaluate(
        &mut self,
        op: Operation,
        t: &Trial,
        step: &[u8],
    ) -> Result<OperationResult, String> {
        match self.run(op, t, step) {
            Ok(r) => Ok(r),
            Err(e) => match e.downcast_ref::<OpError>() {
                Some(
                    OpError::Degenerate { .. } | OpError::Tolerance { .. } | OpError::Profile(_),
                ) => Ok(result(ResultKind::Refused(e.to_string()), "")),
                Some(OpError::Unsupported { .. }) => {
                    Ok(result(ResultKind::Unavailable(e.to_string()), ""))
                }
                _ => Err(e.to_string()),
            },
        }
    }
}
