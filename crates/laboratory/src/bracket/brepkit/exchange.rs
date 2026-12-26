use std::collections::BTreeMap;

use brepkit_io::{
    IoError,
    step::{read_step, write_step},
    threemf::read_threemf,
};
use brepkit_operations::{heal, measure, tessellate::{TriangleMesh, tessellate_solid}};
use brepkit_topology::{
    Topology,
    edge::EdgeCurve,
    explorer::{solid_edges, solid_faces},
    face::{Face, FaceSurface},
    solid::SolidId,
    wire::WireId,
};
use crate::bracket::solids::{ExchangeKernel, ImportFailure};
use crate::bracket::three_mf;
use lince_world::cad::exchange::{
    self as x, BuildExport, BuildSettings, ExportAnswer, ExportRequest,
    ImportRequest, Imported, ImportedCylinder, ImportedEdge, ImportedFace, Mesh, SCHEMA, StepExport,
};
use lince_world::cad::solid::{BodyMeasure, Frame, Loop, Region, Segment};

use super::solids::{
    Attempt, Brepkit, FINE, NAME, TOL, VERSION, array, cross, dot, edge_samples, interior,
    measured, ring, section_area, validated,
};

const ON_PLANE_MM: f64 = 0.001;

pub(super) fn read_one(m: &mut Topology, text: &str) -> Result<SolidId, ImportFailure> {
    use ImportFailure::{Missing, Unsupported};

    let solids = read_step(text, m).map_err(|error| match error {
        IoError::UnsupportedEntity { entity } => {
            Unsupported(format!("{entity} (refused by brepkit's STEP reader)"))
        }
        e => Missing(format!("geometry brepkit's STEP reader needs: {e}")),
    })?;
    let solid = match solids.as_slice() {
        [one] => *one,
        [] => return Err(Missing("a closed solid: brepkit read no solid from the file".into())),
        more => return Err(Unsupported(format!(
            "{} solids in one file: an import reads one solid", more.len()
        ))),
    };
    heal::heal_solid(m, solid, TOL)
        .map_err(|e| e.to_string())
        .and_then(|_| validated(m, solid).map_err(|e| e.to_string()))
        .map_err(|e| Missing(format!("a closed, valid shell (brepkit's topology check: {e})")))?;
    Ok(solid)
}

impl ExchangeKernel for Brepkit {
    fn identity(&self) -> (String, String) {
        (NAME.into(), VERSION.into())
    }

    fn import(&mut self, request: &ImportRequest, text: &str) -> Result<Imported, ImportFailure> {
        let solid = read_one(&mut self.topo, text)?;
        analyse(&mut self.topo, solid, request)
            .map_err(|e| ImportFailure::Missing(format!("measurable geometry: {e}")))
    }

    fn export(&mut self, request: &ExportRequest) -> Result<ExportAnswer, String> {
        let (bodies, measures) = self.build_measured(&request.program)?;
        let m = &mut self.topo;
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

fn unit(v: brepkit_math::vec::Vec3) -> Attempt<[f64; 3]> {
    let a = [v.x(), v.y(), v.z()];
    let l = dot(a, a).sqrt();
    if !(l.is_finite() && l > 0.) {
        return Err("a direction of zero length".into());
    }
    Ok(a.map(|c| c / l))
}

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


fn mesh_of(name: String, mesh: TriangleMesh) -> Mesh {
    Mesh {
        name,
        vertices: mesh.positions.into_iter().map(array).collect(),
        triangles: mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
    }
}

fn build_export(
    m: &mut Topology,
    bodies: &BTreeMap<String, SolidId>,
    measures: &[BodyMeasure],
    request: &ExportRequest,
    settings: &BuildSettings,
) -> Attempt<BuildExport> {
    let mut meshes = Vec::with_capacity(bodies.len());
    for (key, &solid) in bodies {
        let mesh = tessellate_solid(m, solid, settings.tolerance_mm)?;
        meshes.push(mesh_of(format!("body {key}"), mesh));
    }
    three_mf::build(
        request,
        settings,
        measures,
        meshes,
        FINE,
        |bytes| {
            Ok(read_threemf(bytes)?
                .into_iter()
                .map(|mesh| mesh_of(String::new(), mesh))
                .collect())
        },
        |origin, up| {
            let mut area = 0.;
            for &solid in bodies.values() {
                area += section_area(m, solid, origin, up)?;
            }
            Ok(area)
        },
    )
}
