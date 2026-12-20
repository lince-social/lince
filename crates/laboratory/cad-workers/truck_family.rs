//! The same millimetre geometry and measurements for the three Truck variants.
//! Only the kernel-specific sweep and difference functions live in each binary.
use super::{ID, extrude, revolve, subtract};
use lince_laboratory::bracket::{
    Sketch, TOL_MM,
    history::History,
    kernels::{
        KernelAdapter, METHOD, Operation, OperationResult, ResultKind, Trial, adapter_method,
    },
};
use mesh::prelude::{CalcVolume, MeshedShape, RobustMeshableShape};
use model::{Edge, Face, Point3, Shell, Solid, Vector3, builder};

pub(super) type Cut = Result<(Solid, Option<History>), String>;

fn rectangle(x: f64, z: f64, width: f64, depth: f64) -> Face {
    let v = builder::vertex(Point3::new(x - width / 2., -depth / 2., z));
    let edge: Edge = extrude(&v, Vector3::new(width, 0., 0.));
    extrude(&edge, Vector3::new(0., depth, 0.))
}

fn prism(face: &Face, height: f64) -> Solid {
    extrude(face, Vector3::new(0., 0., height))
}

fn bore(stock: &Solid, diameter: f64, height: f64) -> Cut {
    // Extruding the rational circle gives a NURBS wall. Its generic tessellator
    // refines both axes for a circumferential chord error, even along the
    // straight axis. Revolve a line so the kernel divides the axes separately.
    // Downward line × positive rotation gives the outward normal. Both caps
    // lie beyond the stock, with the same clearance as the extruded disk.
    let top = builder::vertex(Point3::new(diameter / 2., 0., height + 1.));
    let bottom = builder::vertex(Point3::new(diameter / 2., 0., -1.));
    let line: Edge = builder::line(&top, &bottom);
    let mut wall = revolve(&line);
    let ends = wall.extract_boundaries();
    if ends.len() != 2 {
        return Err(format!(
            "expected two cutter boundaries, got {}",
            ends.len()
        ));
    }
    for end in ends {
        let cap: Face =
            builder::try_attach_plane(&[end]).map_err(|e| format!("circular cap: {e:?}"))?;
        wall.push(cap.inverse());
    }
    let cutter = Solid::try_new(vec![wall]).map_err(|e| format!("cutter closure: {e:?}"))?;
    subtract(stock, cutter, TOL_MM)
}

/// Remove the two-loop lid, retaining the exact edges shared with its walls.
fn open_top(solid: &Solid, height: f64) -> Result<(Shell, Face), String> {
    let mut shell = Shell::new();
    let mut lid = None;
    for face in solid.face_iter() {
        if face.boundaries().len() == 2
            && face.vertex_iter().all(|v| (v.point().z - height).abs() <= TOL_MM)
        {
            if lid.replace(face.clone()).is_some() {
                return Err("more than one bored lid".into());
            }
        } else {
            shell.push(face.clone());
        }
    }
    Ok((shell, lid.ok_or("no bored lid at the top of the plate")?))
}

/// For the constant-wall shell trial, sew the offset pocket to the existing
/// bore and outside walls at the opening. Subtracting a second already-bored
/// solid instead makes the Boolean classifier pair two dense cylindrical
/// meshes across their entire depth, even though those walls never meet.
fn open_shell(stock: &Solid, s: Sketch, wall: f64) -> Result<Solid, String> {
    let width = s.width - 2. * wall;
    let depth = s.depth - 2. * wall;
    let diameter = s.bore + 2. * wall;
    if !(wall > 0. && wall < s.height && diameter < width.min(depth)) {
        return Err("the offset pocket does not fit inside the plate".into());
    }
    let inner = prism(&rectangle(0., wall, width, depth), s.height - wall);
    let (pocket, _) = bore(&inner, diameter, s.height)?;
    let (mut skin, top) = open_top(stock, s.height)?;
    let (inside, floor) = open_top(&pocket, s.height)?;
    for face in inside.iter() {
        skin.push(face.inverse());
    }
    // The outer loop reaches a corner. The other loop bounds the bore.
    // Keep the oriented wires, so all rim edges have an opposing half-edge.
    let rims = |lid: &Face, w: f64| {
        let mut loops = lid.boundaries();
        if !loops[0].vertex_iter().any(|v| (v.point().x.abs() - w / 2.).abs() <= TOL_MM) {
            loops.swap(0, 1);
        }
        loops
    };
    let outside = rims(&top, s.width);
    let opening = rims(&floor, width);
    for wires in [
        vec![outside[0].clone(), opening[0].inverse()],
        vec![opening[1].inverse(), outside[1].clone()],
    ] {
        let rim = Face::try_new(wires, top.oriented_surface())
            .map_err(|e| format!("shell rim: {e:?}"))?;
        skin.push(rim);
    }
    Solid::try_new(vec![skin]).map_err(|e| format!("shell closure: {e:?}"))
}

fn loft(s: Sketch, scale: f64) -> Cut {
    let base = rectangle(0., 0., s.width, s.depth);
    let top = rectangle(0., s.height, scale * s.width, scale * s.depth);
    let mut wall: Shell = builder::try_wire_homotopy(&base.boundaries()[0], &top.boundaries()[0])
        .map_err(|e| format!("loft sides: {e:?}"))?;
    wall.push(base.inverse());
    wall.push(top);
    let blank = Solid::try_new(vec![wall]).map_err(|e| format!("loft closure: {e:?}"))?;
    bore(&blank, s.bore, s.height)
}

fn volume(solid: &Solid, chord: f64) -> Result<f64, String> {
    let mesh = solid.robust_triangulation(chord);
    if mesh.face_iter().any(|f| f.surface().is_none()) {
        return Err("tessellation omitted a face".into());
    }
    let volume = mesh.to_polygon().volume();
    if !volume.is_finite() || volume <= 0. {
        return Err("nonpositive or invalid oriented volume".into());
    }
    Ok(volume)
}

#[derive(Default)]
struct Adapter {
    profile: Option<Face>,
    blank: Option<Solid>,
    bracket: Option<Solid>,
    wider: Option<Solid>,
}

fn result(outcome: ResultKind, detail: impl Into<String>) -> OperationResult {
    OperationResult {
        outcome,
        detail: detail.into(),
        mass: None,
        history: None,
        selected: None,
        rim: None,
    }
}

fn product(solid: &Solid, history: Option<History>) -> Result<OperationResult, String> {
    let faces = solid.face_iter().count();
    if faces == 0 {
        return Err("empty solid".into());
    }
    let mut answer = result(ResultKind::Supported, format!("{faces} faces"));
    answer.history = history;
    Ok(answer)
}

impl KernelAdapter for Adapter {
    fn identity(&self) -> (&'static str, &str) {
        ID
    }
    fn tolerance_mm(&self) -> f64 {
        TOL_MM
    }
    fn ifc_limits(&self) -> String {
        "Geometry only. No IFC import, entity mapping, units or property-set round trip.".into()
    }

    fn evaluate(
        &mut self,
        op: Operation,
        t: &Trial,
        step: &[u8],
    ) -> Result<OperationResult, String> {
        let s = t.bracket;
        let supported = |msg: &str| result(ResultKind::Supported, msg);
        let unavailable = |why: &str| result(ResultKind::Unavailable(why.into()), "");
        let bracket = || self.bracket.as_ref().ok_or("no successful bore result");
        match op {
            Operation::Sketch => {
                s.validate()?;
                let face = rectangle(0., 0., s.width, s.depth);
                if face.boundaries().len() != 1 || face.edge_iter().count() != 4 {
                    return Err("invalid rectangle".into());
                }
                self.profile = Some(face);
                Ok(supported(
                    "Dimensioned rectangular face. No constraint solver.",
                ))
            }
            Operation::Overconstraint => Ok(unavailable(
                "No dimensional constraint solver in this adapter",
            )),
            Operation::Extrusion => {
                let solid = prism(self.profile.as_ref().ok_or("no sketch")?, s.height);
                let answer = product(&solid, None)?;
                self.blank = Some(solid);
                Ok(answer)
            }
            Operation::BoreBoolean => {
                let (solid, history) =
                    bore(self.blank.as_ref().ok_or("no extrusion")?, s.bore, s.height)?;
                let mut answer = product(&solid, history)?;
                if solid.face_iter().count() <= 6 {
                    return Err("no generated bore wall".into());
                }
                // Two independent tessellations estimate discretization error.
                // No analytic bracket value is used to construct the evidence.
                match volume(&solid, 4. * TOL_MM).and_then(|coarse| {
                    volume(&solid, TOL_MM).map(|fine| (fine, (fine - coarse).abs()))
                }) {
                    Ok(mass) => {
                        answer.mass = Some(mass);
                        answer
                            .detail
                            .push_str(" · mesh volume, error estimated from chord refinement ×4");
                    }
                    Err(e) => answer.detail.push_str(&format!(" · no mass estimate: {e}")),
                }
                self.bracket = Some(solid);
                Ok(answer)
            }
            Operation::NearTolerance => {
                if t.near_bore_mm <= TOL_MM {
                    Ok(result(
                        ResultKind::Refused("diameter at or below comparison tolerance".into()),
                        "Adapter input guard before Boolean",
                    ))
                } else {
                    let (solid, history) = bore(
                        self.blank.as_ref().ok_or("no extrusion")?,
                        t.near_bore_mm,
                        s.height,
                    )?;
                    product(&solid, history)
                }
            }
            Operation::Section => {
                let z = t.section_z_mm;
                let tool = prism(&rectangle(0., z, s.width + 2., s.depth + 2.), s.height + 1.);
                let (lower, history) = subtract(bracket()?, tool, TOL_MM)?;
                let cap = lower
                    .face_iter()
                    .find(|face| {
                        face.boundaries().len() == 2
                            && face
                                .vertex_iter()
                                .all(|v| (v.point().z - z).abs() <= TOL_MM)
                    })
                    .ok_or("no section enclosing the bore")?;
                let mut answer = product(&lower, history)?;
                answer.detail.push_str(&format!(
                    " · z={z} mm, two loops, {} edges",
                    cap.edge_iter().count()
                ));
                Ok(answer)
            }
            Operation::Shell => {
                let hollow = open_shell(bracket()?, s, t.shell_mm)?;
                let mut answer = product(&hollow, None)?;
                answer
                    .detail
                    .push_str(" · offset pocket sewn at the open top, constant base and bore wall");
                Ok(answer)
            }
            Operation::Loft => {
                let (body, history) = loft(s, t.loft_scale)?;
                let mut answer = product(&body, history)?;
                answer
                    .detail
                    .push_str(" · ruled loft between scaled profiles, through-bore reapplied");
                Ok(answer)
            }
            Operation::Resize => {
                let wide = prism(&rectangle(0., 0., t.resize_mm, s.depth), s.height);
                let (body, _) = bore(&wide, s.bore, s.height)?;
                let mut answer = product(&body, None)?;
                answer
                    .detail
                    .push_str(" · rebuilt wider bracket, no cross-build face history");
                self.wider = Some(body);
                Ok(answer)
            }
            Operation::SplitTop => {
                let z = s.height - 1.;
                let slot = prism(&rectangle(t.resize_mm / 4., z, 1., s.depth + 2.), 2.);
                let (body, history) = subtract(
                    self.wider.as_ref().ok_or("no resized bracket")?,
                    slot,
                    TOL_MM,
                )?;
                let top = body
                    .face_iter()
                    .filter(|f| {
                        f.vertex_iter()
                            .all(|v| (v.point().z - s.height).abs() <= TOL_MM)
                    })
                    .count();
                if top != 2 {
                    return Err(format!("expected two top regions, found {top}"));
                }
                product(&body, history)
            }
            Operation::Fillet => Ok(unavailable("No edge-rounding adapter for the bored solid")),
            Operation::HealStep => Ok(result(ResultKind::Supported, super::heal(step)?)),
            Operation::HiddenLines => Ok(unavailable("No hidden-line extractor")),
            Operation::Cancellation | Operation::CrashRecovery => {
                Ok(unavailable("Requires an independent launcher trial"))
            }
        }
    }
}

pub(super) fn run() -> std::process::ExitCode {
    fn compare(step: &[u8], params: &[u8]) -> Result<Vec<u8>, String> {
        // Respect the admitted single-core job even on a large host.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .map_err(|e| e.to_string())?;
        pool.install(|| adapter_method(&mut Adapter::default(), step, params))
    }
    lince_worker::child::main_with(&[lince_worker::Method {
        name: METHOD,
        run: compare,
    }])
}
