//! brepkit behind `cad.import/1` and `cad.exchange/1` (Ailuros 04, "Exchange accepted solids as
//! STEP AP242 files (`.step`) with precise boundary representation. Import a foreign solid as a
//! versioned base feature… Report missing or unsupported geometry… For additive jobs derive a 3MF
//! build… Recheck the sliced dimensions.").
//!
//! - **Import.** The file is first read as text ([`lince_world::cad::exchange::survey`]): each
//!   unsupported surface or curve and each missing reference is reported by name and nothing is
//!   imported. A file that passes is read by brepkit, healed and checked as one closed solid,
//!   measured, and every planar face (with its frame and exact outline), cylinder and edge is
//!   published, ordered by position so the tags do not follow brepkit's own order.
//! - **STEP.** brepkit writes its precise boundary representation (planes, cylinders, circles,
//!   B-splines); [`lince_world::cad::exchange::ap242`] restates it as AP242 of the part's
//!   revision, and brepkit reads the result back and measures it, so a file that does not carry
//!   the solid is caught here.
//! - **3MF.** Each body is tessellated at the requested tolerance, placed by the build transform,
//!   packed, then read back from the package bytes alone: its unit and transforms from the model,
//!   its triangles by brepkit's 3MF reader. Extent, volume and three slices are compared with the
//!   precise solid cut at the same heights.
use std::collections::BTreeMap;
use std::io::{Cursor, Read as _, Write as _};

use brepkit_io::{
    IoError,
    step::{read_step, write_step},
    threemf::read_threemf,
};
use brepkit_operations::{self as ops, heal, measure, tessellate::tessellate_solid};
use brepkit_topology::{
    Topology,
    edge::EdgeCurve,
    explorer::{solid_edges, solid_faces},
    face::{Face, FaceSurface},
    solid::SolidId,
    wire::WireId,
};
use lince_laboratory::bracket::solids::ExchangeKernel;
use lince_world::cad::exchange::{
    self as x, BuildExport, BuildSettings, ExportAnswer, ExportRequest, ImportReport,
    ImportRequest, Imported, ImportedCylinder, ImportedEdge, ImportedFace, Layer, Measured, Mesh,
    Recheck, SCHEMA, StepExport,
};
use lince_world::cad::solid::{BodyMeasure, Frame, Loop, Region, Segment};

use crate::solids::{
    Attempt, Brepkit, FINE, NAME, TOL, VERSION, array, cross, dot, edge_samples, interior,
    measured, point, ring, validated, vector,
};

/// How far an arc's centre may stand off its face's plane, mm, for its outline to be exact.
const ON_PLANE_MM: f64 = 0.001;

/// The one solid of a STEP text, healed and checked: what an import reads and what a program's
/// import step builds on.
pub(crate) fn read_one(m: &mut Topology, text: &str) -> Attempt<SolidId> {
    let solids = read_step(text, m)?;
    let [solid] = solids.as_slice() else {
        return Err(format!(
            "the file holds {} solids; an import reads exactly one",
            solids.len()
        )
        .into());
    };
    heal::heal_solid(m, *solid, TOL)?;
    validated(m, *solid)?;
    Ok(*solid)
}

impl ExchangeKernel for Brepkit {
    fn identity(&self) -> (String, String) {
        (NAME.into(), VERSION.into())
    }

    fn import(&mut self, request: &ImportRequest, text: &str) -> Result<ImportReport, String> {
        let mut report = ImportReport {
            schema: SCHEMA.into(),
            kernel: NAME.into(),
            version: VERSION.into(),
            file_schema: x::file_schema(text),
            solids: 0,
            unsupported: Vec::new(),
            missing: Vec::new(),
            ignored: Vec::new(),
            imported: None,
        };
        let survey = match x::survey(text) {
            Ok(survey) => survey,
            Err(e) => {
                report.missing.push(format!("readable STEP instances: {e}"));
                return Ok(report);
            }
        };
        report.solids = survey.solids;
        report.unsupported = survey.unsupported_list();
        report.missing = survey.missing_list();
        report.ignored = survey.ignored_list();
        if survey.solids > 1 {
            report.unsupported.push(format!(
                "{} solids in one file: an import reads one solid, so export each alone",
                survey.solids
            ));
        }
        if !report.unsupported.is_empty() || !report.missing.is_empty() {
            return Ok(report);
        }
        let m = &mut self.topo;
        let solids = match read_step(text, m) {
            Ok(solids) => solids,
            Err(IoError::UnsupportedEntity { entity }) => {
                report
                    .unsupported
                    .push(format!("{entity} (refused by brepkit's STEP reader)"));
                return Ok(report);
            }
            Err(e) => {
                report
                    .missing
                    .push(format!("geometry brepkit's STEP reader needs: {e}"));
                return Ok(report);
            }
        };
        let solid = match solids.as_slice() {
            [one] => *one,
            [] => {
                report
                    .missing
                    .push("a closed solid: brepkit read no solid from the file".into());
                return Ok(report);
            }
            more => {
                report.unsupported.push(format!(
                    "{} solids in one file: an import reads one solid",
                    more.len()
                ));
                return Ok(report);
            }
        };
        let checked = heal::heal_solid(m, solid, TOL)
            .map_err(|e| e.to_string())
            .and_then(|_| validated(m, solid).map_err(|e| e.to_string()));
        if let Err(e) = checked {
            report
                .missing
                .push(format!("a closed, valid shell (brepkit's topology check: {e})"));
            return Ok(report);
        }
        match analyse(m, solid, request) {
            Ok(imported) => report.imported = Some(imported),
            Err(e) => report.missing.push(format!("measurable geometry: {e}")),
        }
        Ok(report)
    }

    fn export(&mut self, request: &ExportRequest) -> Result<ExportAnswer, String> {
        let bodies = self.build(&request.program)?;
        let m = &mut self.topo;
        let mut measures = Vec::with_capacity(bodies.len());
        for (key, &solid) in &bodies {
            measures.push(measured(m, key, solid).map_err(|e| format!("body {key}: {e}"))?);
        }
        let step = if request.step {
            Some(step_export(m, &bodies, request).map_err(|e| format!("STEP export: {e}"))?)
        } else {
            None
        };
        let build = match &request.build {
            Some(settings) => Some(
                build_export(m, &bodies, &measures, request, settings)
                    .map_err(|e| format!("3MF build: {e}"))?,
            ),
            None => None,
        };
        Ok(ExportAnswer {
            schema: SCHEMA.into(),
            kernel: NAME.into(),
            version: VERSION.into(),
            part: request.part.clone(),
            revision: request.revision.clone(),
            model_precision_mm: TOL,
            bodies: measures,
            step,
            build,
        })
    }
}

/// A unit vector of brepkit's as an array.
fn unit(v: brepkit_math::vec::Vec3) -> Attempt<[f64; 3]> {
    let a = [v.x(), v.y(), v.z()];
    let l = dot(a, a).sqrt();
    if !(l.is_finite() && l > 0.) {
        return Err("a direction of zero length".into());
    }
    Ok(a.map(|c| c / l))
}

/// The frame a planar face publishes: its origin where the part's origin falls on the plane, its
/// x axis the part's x axis laid on the plane (its y axis when x is across it), its normal out of
/// the solid.
fn face_frame(normal: [f64; 3], origin: [f64; 3]) -> Frame {
    let laid = |a: [f64; 3]| {
        let k = dot(a, normal);
        [a[0] - k * normal[0], a[1] - k * normal[1], a[2] - k * normal[2]]
    };
    let mut x = laid([1., 0., 0.]);
    if dot(x, x) < 0.01 {
        x = laid([0., 1., 0.]);
    }
    let l = dot(x, x).sqrt();
    let x = x.map(|v| v / l);
    Frame {
        origin,
        x,
        y: cross(normal, x),
        normal,
    }
}

/// What an imported solid measures and publishes.
fn analyse(m: &mut Topology, solid: SolidId, request: &ImportRequest) -> Attempt<Imported> {
    let body = measured(m, "import", solid)?;
    let m: &Topology = m;
    let mut planes: Vec<ImportedFace> = Vec::new();
    let mut cylinders: Vec<ImportedCylinder> = Vec::new();
    for id in solid_faces(m, solid)? {
        let face = m.face(id)?;
        match face.surface() {
            FaceSurface::Plane { normal, d } => {
                let n = [normal.x(), normal.y(), normal.z()];
                let l = dot(n, n).sqrt();
                if !(l.is_finite() && l > 0.) {
                    return Err("a plane with no normal".into());
                }
                let n = n.map(|v| v / l);
                let sign = if face.is_reversed() { -1. } else { 1. };
                let origin = n.map(|v| v * (*d / l));
                let frame = face_frame(n.map(|v| v * sign), origin);
                let flat = |p: brepkit_math::vec::Point3| {
                    let q = frame.local(array(p));
                    [q[0], q[1]]
                };
                let outer: Vec<[f64; 2]> =
                    ring(m, face.outer_wire())?.into_iter().map(flat).collect();
                let mut inner = Vec::new();
                for &hole in face.inner_wires() {
                    inner.push(ring(m, hole)?.into_iter().map(flat).collect::<Vec<_>>());
                }
                let Some(inside) = interior(&outer, &inner) else {
                    return Err("a planar face with no interior".into());
                };
                planes.push(ImportedFace {
                    tag: String::new(),
                    frame,
                    point_mm: frame.point(inside),
                    area_mm2: measure::face_area(m, id, FINE)?,
                    outline: outline(m, face, &frame),
                });
            }
            FaceSurface::Cylinder(c) => {
                let axis = unit(c.axis())?;
                let origin = array(c.origin());
                let radius = c.radius();
                // A point on the face: the middle of its boundary, put back on the surface.
                let boundary = ring(m, face.outer_wire())?;
                let count = boundary.len().max(1) as f64;
                let mean: [f64; 3] = std::array::from_fn(|k| {
                    boundary.iter().map(|p| array(*p)[k]).sum::<f64>() / count
                });
                let along = dot([0, 1, 2].map(|k| mean[k] - origin[k]), axis);
                let foot: [f64; 3] = std::array::from_fn(|k| origin[k] + along * axis[k]);
                let out: [f64; 3] = std::array::from_fn(|k| mean[k] - foot[k]);
                let r = dot(out, out).sqrt();
                let point_mm = if r > 1e-9 {
                    std::array::from_fn(|k| foot[k] + out[k] * radius / r)
                } else {
                    boundary.first().map_or(foot, |p| array(*p))
                };
                cylinders.push(ImportedCylinder {
                    tag: String::new(),
                    origin_mm: origin,
                    direction: axis,
                    radius_mm: radius,
                    point_mm,
                });
            }
            _ => {}
        }
    }
    let mut edges = Vec::new();
    for edge in solid_edges(m, solid)? {
        let samples = edge_samples(m, edge, 2)?;
        let middle = samples.get(1).ok_or("an edge with no points")?;
        edges.push(ImportedEdge {
            tag: String::new(),
            point_mm: array(*middle),
        });
    }
    // Ordered on a micrometre grid, so read-back noise in the last digits never reorders two
    // faces that stand at the same x (the top and the side faces of a centred plate).
    let grid = |p: &[f64; 3]| p.map(|v| (v * 1e3).round());
    let by = |a: &[f64; 3], b: &[f64; 3]| {
        grid(a)
            .partial_cmp(&grid(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    planes.sort_by(|a, b| by(&a.point_mm, &b.point_mm));
    cylinders.sort_by(|a, b| by(&a.point_mm, &b.point_mm));
    edges.sort_by(|a, b| by(&a.point_mm, &b.point_mm));
    for (k, f) in planes.iter_mut().enumerate() {
        f.tag = format!("f{}", k + 1);
    }
    for (k, c) in cylinders.iter_mut().enumerate() {
        c.tag = format!("c{}", k + 1);
    }
    for (k, e) in edges.iter_mut().enumerate() {
        e.tag = format!("e{}", k + 1);
    }
    let imported = Imported {
        file: request.file.clone(),
        sha256: request.sha256.clone(),
        kernel: NAME.into(),
        version: VERSION.into(),
        volume_mm3: body.volume_mm3,
        volume_error_mm3: body.volume_error_mm3,
        area_mm2: body.area_mm2,
        centroid_mm: body.centroid_mm,
        extent_mm: body.extent_mm,
        faces: planes,
        cylinders,
        edges,
    };
    imported.check()?;
    Ok(imported)
}

/// A planar face's outline in its frame, exact for lines and arcs: `None` when an edge is
/// another curve or the loops make no profile.
fn outline(m: &Topology, face: &Face, frame: &Frame) -> Option<Region> {
    let mut outer = loop_of(m, face.outer_wire(), frame).ok()??;
    if outer.area() < 0. {
        outer = outer.reversed();
    }
    let mut holes = Vec::new();
    for &wire in face.inner_wires() {
        let mut hole = loop_of(m, wire, frame).ok()??;
        if hole.area() > 0. {
            hole = hole.reversed();
        }
        holes.push(hole);
    }
    let region = Region { outer, holes };
    region.check().ok()?;
    Some(region)
}

/// One wire as a loop in `frame`'s coordinates: lines as lines, circle edges as arcs, run as the
/// wire runs. brepkit runs an arc counter-clockwise about its circle's normal from its start.
fn loop_of(m: &Topology, wire: WireId, frame: &Frame) -> Attempt<Option<Loop>> {
    let flat = |p: [f64; 3]| {
        let q = frame.local(p);
        [q[0], q[1]]
    };
    let mut segments = Vec::new();
    for oe in m.wire(wire)?.edges() {
        let e = m.edge(oe.edge())?;
        let a = flat(array(m.vertex(e.start())?.point()));
        let b = flat(array(m.vertex(e.end())?.point()));
        let segment = match e.curve() {
            EdgeCurve::Line => Segment::Line { from: a, to: b },
            EdgeCurve::Circle(c) => {
                let centre = frame.local(array(c.center()));
                let facing = dot(unit(c.normal())?, frame.normal);
                if centre[2].abs() > ON_PLANE_MM || (facing.abs() - 1.).abs() > 1e-9 {
                    return Ok(None);
                }
                let centre = [centre[0], centre[1]];
                let start = (a[1] - centre[1]).atan2(a[0] - centre[0]);
                let end = (b[1] - centre[1]).atan2(b[0] - centre[0]);
                let tau = std::f64::consts::TAU;
                let turn = |d: f64| if d <= 1e-12 { tau } else { d };
                let sweep = match (e.start() == e.end(), facing > 0.) {
                    (true, true) => tau,
                    (true, false) => -tau,
                    (false, true) => turn((end - start).rem_euclid(tau)),
                    (false, false) => -turn((start - end).rem_euclid(tau)),
                };
                Segment::Arc {
                    centre,
                    radius: c.radius(),
                    start_rad: start,
                    sweep_rad: sweep,
                }
            }
            _ => return Ok(None),
        };
        segments.push(if oe.is_forward() {
            segment
        } else {
            segment.reversed()
        });
    }
    Ok(Some(Loop { segments }))
}

/// The AP242 export of the bodies, read back by brepkit and measured.
fn step_export(
    m: &Topology,
    bodies: &BTreeMap<String, SolidId>,
    request: &ExportRequest,
) -> Attempt<StepExport> {
    let solids: Vec<SolidId> = bodies.values().copied().collect();
    let kernel_text = write_step(m, &solids)?;
    let text = x::ap242(
        &kernel_text,
        &request.part,
        &request.revision,
        &format!("Lince {NAME} {VERSION}"),
    )?;
    let mut back = Topology::new();
    let read = read_step(&text, &mut back)?;
    let mut readback = Vec::with_capacity(read.len());
    for (k, solid) in read.iter().enumerate() {
        validated(&back, *solid)?;
        readback.push(measured(&mut back, &(k + 1).to_string(), *solid)?);
    }
    Ok(StepExport {
        surfaces: x::surfaces(&text)?,
        text,
        readback,
    })
}

/// A 3MF package of `model`: its content types, its relationship and the model, deflated, with
/// no time stamp, so the same build writes the same bytes.
fn package(model: &str) -> Attempt<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = || {
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default())
    };
    for (name, text) in [
        ("[Content_Types].xml", x::CONTENT_TYPES),
        ("_rels/.rels", x::RELATIONSHIPS),
        ("3D/3dmodel.model", model),
    ] {
        zip.start_file(name, options())?;
        zip.write_all(text.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

/// The model part of a 3MF package, read from its bytes.
fn model_of(bytes: &[u8]) -> Attempt<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut file = archive.by_name("3D/3dmodel.model")?;
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

/// The 3MF build of the bodies, read back from its bytes and rechecked against the precise
/// solid.
fn build_export(
    m: &mut Topology,
    bodies: &BTreeMap<String, SolidId>,
    measures: &[BodyMeasure],
    request: &ExportRequest,
    settings: &BuildSettings,
) -> Attempt<BuildExport> {
    let mut extent = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for b in measures {
        for k in 0..3 {
            extent[k][0] = extent[k][0].min(b.extent_mm[k][0]);
            extent[k][1] = extent[k][1].max(b.extent_mm[k][1]);
        }
    }
    let transform = x::placement(settings.orientation, extent);
    let mut meshes = Vec::with_capacity(bodies.len());
    for (key, &solid) in bodies {
        let mesh = tessellate_solid(m, solid, settings.tolerance_mm)?;
        let vertices: Vec<[f64; 3]> = mesh.positions.iter().map(|p| array(*p)).collect();
        let mut triangles: Vec<[u32; 3]> = mesh
            .indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        // Wound outward: a mesh enclosing negative volume is turned inside out.
        if x::mesh_volume(&vertices, &triangles) < 0. {
            for t in &mut triangles {
                t.swap(1, 2);
            }
        }
        meshes.push(Mesh {
            name: format!("body {key}"),
            vertices,
            triangles,
        });
    }
    let model = x::model_xml(&request.part, &request.revision, settings, &transform, &meshes);
    let bytes = package(&model)?;

    // Read back from the bytes alone: the model's facts, and brepkit's own 3MF reader for the
    // triangles, each placed by the transform its build item states.
    let facts = x::model_facts(&model_of(&bytes)?)?;
    let read = read_threemf(&bytes)?;
    if read.len() != meshes.len() || facts.items.len() != read.len() {
        return Err(format!(
            "the build reads back {} object(s) and {} item(s) for {} body(ies)",
            read.len(),
            facts.items.len(),
            meshes.len()
        )
        .into());
    }
    let mut placed: Vec<(Vec<[f64; 3]>, Vec<[u32; 3]>)> = Vec::with_capacity(read.len());
    for (k, mesh) in read.iter().enumerate() {
        let (object, t) = facts.items[k];
        if object as usize != k + 1 {
            return Err(format!("build item {} places object {object}", k + 1).into());
        }
        let vertices: Vec<[f64; 3]> = mesh
            .positions
            .iter()
            .map(|p| x::apply(&t, array(*p)))
            .collect();
        let triangles: Vec<[u32; 3]> = mesh
            .indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        placed.push((vertices, triangles));
    }
    let all: Vec<[f64; 3]> = placed.iter().flat_map(|(v, _)| v.iter().copied()).collect();
    let volume: f64 = placed.iter().map(|(v, t)| x::mesh_volume(v, t)).sum();
    let expected_extent = x::placed_extent(&transform, extent);
    let expected_volume: f64 = measures.iter().map(|b| b.volume_mm3).sum();
    let volume_bound: f64 = measures
        .iter()
        .map(|b| b.area_mm2 * settings.tolerance_mm + b.volume_error_mm3)
        .sum::<f64>()
        + 1e-6;

    // Three slices of the build against the precise solid cut by the same planes.
    let up = x::unturn(&transform, [0., 0., 1.]);
    let floor = expected_extent[2][0];
    let mut layers = Vec::with_capacity(3);
    for z in x::layer_heights(expected_extent[2][1] - floor) {
        let z = floor + z;
        let (mut mesh_area, mut length) = (0., 0.);
        for (v, t) in &placed {
            let (a, l) = x::mesh_section(v, t, z);
            mesh_area += a;
            length += l;
        }
        let origin = x::unapply(&transform, [0., 0., z]);
        let mut exact = 0.;
        for &solid in bodies.values() {
            let cut = ops::section::section(m, solid, point(origin), vector(up))?;
            for face in cut.faces {
                exact += measure::face_area(m, face, FINE)?;
            }
        }
        layers.push(Layer {
            z_mm: z,
            mesh_area_mm2: mesh_area,
            exact_area_mm2: exact,
            bound_mm2: length * (settings.tolerance_mm + FINE) + 1e-6,
        });
    }
    let recheck = Recheck::compare(
        Measured {
            unit: facts.unit,
            extent_mm: x::mesh_extent(&all),
            expected_extent_mm: expected_extent,
            volume_mm3: volume,
            expected_volume_mm3: expected_volume,
            volume_bound_mm3: volume_bound,
            layers,
        },
        settings.tolerance_mm,
    );
    Ok(BuildExport {
        hex: x::hex(&bytes),
        settings: settings.clone(),
        extensions: settings.used(),
        transform,
        triangles: meshes.iter().map(|m| m.triangles.len()).sum(),
        recheck,
    })
}
