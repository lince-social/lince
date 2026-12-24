use std::collections::BTreeMap;
use std::fmt;

use lince_scene::doc::mount::MateKind as SceneMate;
use lince_scene::doc::{Document, Occurrence, Pose, SlotPath, rotate};
use lince_scene::ids::SlotId;

use super::study::{self, BodySpec, ConstraintSpec, Frame, MateKind, Transformed};

#[derive(Clone, Debug, PartialEq)]
pub enum Provenance {
    Derived { solid: String, material: String },
    Measured { source: String },
}

impl Provenance {
    pub fn describe(&self) -> String {
        match self {
            Provenance::Derived { solid, material } => {
                format!("derived from {solid} in {material}")
            }
            Provenance::Measured { source } => format!("measured: {source}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MassProperties {
    pub mass_kg: f64,
    pub centre_m: [f64; 3],
    pub inertia_kg_m2: [[f64; 3]; 3],
    pub provenance: Provenance,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MassTable {
    pub derived: BTreeMap<SlotPath, MassProperties>,
    pub measured: BTreeMap<SlotPath, MassProperties>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FloorContact {
    pub occurrence: SlotPath,
    pub at_m: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Mate(usize),
    Floor(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Contribution {
    pub occurrence: SlotPath,
    pub mass_kg: f64,
    pub share: f64,
    pub centre_m: [f64; 3],
    pub own_inertia_kg_m2: [[f64; 3]; 3],
    pub parallel_axis_kg_m2: [[f64; 3]; 3],
    pub provenance: Provenance,
    pub replaced: Vec<(SlotPath, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Assembly {
    pub bodies: Vec<BodySpec>,
    pub constraints: Vec<ConstraintSpec>,
    pub sources: Vec<Source>,
    pub transformed: Transformed,
    pub contributions: Vec<Contribution>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AssemblyError {
    Missing(String),
    DoubleCounted {
        whole: SlotPath,
        part: SlotPath,
        table: &'static str,
    },
    Massless {
        source: Source,
        occurrence: SlotPath,
    },
    WithinOneBody {
        mate: usize,
    },
    Scaled {
        occurrence: SlotPath,
    },
    Empty,
    Study(study::Error),
}

impl fmt::Display for AssemblyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssemblyError::Missing(what) => write!(f, "{what} is not in the document"),
            AssemblyError::DoubleCounted { whole, part, table } => write!(
                f,
                "the {table} mass of {} already holds {}: a subassembly and its part are counted \
                 twice",
                path_text(whole),
                path_text(part)
            ),
            AssemblyError::Massless { source, occurrence } => write!(
                f,
                "{} names {}, which no body with a mass holds",
                match source {
                    Source::Mate(i) => format!("mate {i}"),
                    Source::Floor(i) => format!("floor contact {i}"),
                },
                path_text(occurrence)
            ),
            AssemblyError::WithinOneBody { mate } => write!(
                f,
                "mate {mate} joins two occurrences of the same body, so it constrains nothing"
            ),
            AssemblyError::Scaled { occurrence } => write!(
                f,
                "{} is posed with a scale: its mass properties are not rescaled",
                path_text(occurrence)
            ),
            AssemblyError::Empty => f.write_str("no occurrence of the assembly has a mass"),
            AssemblyError::Study(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for AssemblyError {}

impl From<study::Error> for AssemblyError {
    fn from(e: study::Error) -> AssemblyError {
        AssemblyError::Study(e)
    }
}

fn path_text(path: &[SlotId]) -> String {
    if path.is_empty() {
        return "the assembly itself".into();
    }
    let parts: Vec<String> = path.iter().map(ToString::to_string).collect();
    format!("occurrence {}", parts.join("/"))
}

fn frame_of(name: String, pose: &Pose) -> Frame {
    Frame {
        name,
        origin_m: pose.metres(),
        basis: [
            rotate(pose.rotation, [1.0, 0.0, 0.0]),
            rotate(pose.rotation, [0.0, 1.0, 0.0]),
            rotate(pose.rotation, [0.0, 0.0, 1.0]),
        ],
    }
}

fn into_reference(name: &str, frame: &Frame, reference: &Frame) -> Frame {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    Frame {
        name: name.into(),
        origin_m: reference.from_common(frame.origin_m),
        basis: frame
            .basis
            .map(|axis| std::array::from_fn(|j| dot(reference.basis[j], axis))),
    }
}

#[allow(
    clippy::type_complexity,
    reason = "a private intermediate, named by its use"
)]
fn resolve_table(
    table: &MassTable,
) -> Result<BTreeMap<SlotPath, (MassProperties, Vec<(SlotPath, f64)>)>, AssemblyError> {
    for (name, entries) in [("derived", &table.derived), ("measured", &table.measured)] {
        for whole in entries.keys() {
            if let Some(part) = entries
                .keys()
                .find(|p| p.len() > whole.len() && p.starts_with(whole))
            {
                return Err(AssemblyError::DoubleCounted {
                    whole: whole.clone(),
                    part: part.clone(),
                    table: name,
                });
            }
        }
    }
    let mut out = BTreeMap::new();
    for (path, measured) in &table.measured {
        if let Some(whole) = table
            .derived
            .keys()
            .find(|w| w.len() < path.len() && path.starts_with(w))
        {
            return Err(AssemblyError::DoubleCounted {
                whole: whole.clone(),
                part: path.clone(),
                table: "derived",
            });
        }
        let replaced: Vec<(SlotPath, f64)> = table
            .derived
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, m)| (p.clone(), m.mass_kg))
            .collect();
        out.insert(path.clone(), (measured.clone(), replaced));
    }
    for (path, derived) in &table.derived {
        let overridden = table.measured.keys().any(|m| path.starts_with(m));
        if !overridden {
            out.insert(path.clone(), (derived.clone(), Vec::new()));
        }
    }
    Ok(out)
}

fn holder(paths: &[SlotPath], path: &[SlotId]) -> Option<usize> {
    paths
        .iter()
        .enumerate()
        .filter(|(_, p)| path.starts_with(p))
        .max_by_key(|(_, p)| p.len())
        .map(|(i, _)| i)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContactPair {
    pub paths: [SlotPath; 2],
    pub features: [String; 2],
    pub points_m: [[f64; 3]; 2],
    pub gap_m: f64,
    pub bound_m: f64,
    pub envelope: bool,
    pub preview: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Kinematics {
    pub paths: Vec<SlotPath>,
    pub constraints: Vec<ConstraintSpec>,
    pub contacts: Vec<ContactPair>,
}

pub fn kinematics(
    doc: &Document,
    placement: SlotId,
    poses: &BTreeMap<SlotId, Pose>,
    contacts: Vec<ContactPair>,
) -> Result<Kinematics, AssemblyError> {
    if !doc.placements.contains_key(&placement) {
        return Err(AssemblyError::Missing(placement.to_string()));
    }
    let paths: Vec<_> = poses.keys().map(|k| vec![*k]).collect();
    for c in &contacts {
        for path in &c.paths {
            if holder(&paths, path).is_none()
                || doc
                    .resolve(&Occurrence {
                        placement,
                        path: path.clone(),
                    })
                    .is_err()
            {
                return Err(AssemblyError::Missing(path_text(path)));
            }
        }
    }
    let constraints = mate_constraints(
        doc,
        placement,
        &paths,
        0,
        &Frame::common("assembly"),
        |path| {
            let Some((root, tail)) = path.split_first() else {
                return Err(AssemblyError::Missing(path_text(path)));
            };
            let mut pose = *poses
                .get(root)
                .ok_or_else(|| AssemblyError::Missing(path_text(path)))?;
            let mut prefix = vec![*root];
            for child in tail {
                prefix.push(*child);
                let nested = doc
                    .resolve(&Occurrence {
                        placement,
                        path: prefix.clone(),
                    })
                    .map_err(|_| AssemblyError::Missing(path_text(path)))?;
                pose = pose.compose(&nested.own);
            }
            Ok(pose)
        },
    )?;
    Ok(Kinematics {
        paths,
        constraints,
        contacts,
    })
}

fn mate_constraints(
    doc: &Document,
    placement: SlotId,
    paths: &[SlotPath],
    offset: usize,
    reference: &Frame,
    resolve: impl Fn(&SlotPath) -> Result<Pose, AssemblyError>,
) -> Result<Vec<ConstraintSpec>, AssemblyError> {
    let mut constraints = Vec::new();
    let mates = &doc.placements[&placement].mates;
    for (i, mate) in mates.iter().enumerate() {
        let mut ends = [0usize; 2];
        let mut anchors = Vec::with_capacity(2);
        for (k, side) in [&mate.a, &mate.b].into_iter().enumerate() {
            let body = holder(paths, &side.path).ok_or_else(|| AssemblyError::Massless {
                source: Source::Mate(i),
                occurrence: side.path.clone(),
            })?;
            ends[k] = body + offset;
            let at = resolve(&side.path)?.compose(&side.frame.pose);
            anchors.push(into_reference(
                side.frame.name.as_ref(),
                &frame_of(String::new(), &at),
                reference,
            ));
        }
        if ends[0] == ends[1] {
            return Err(AssemblyError::WithinOneBody { mate: i });
        }
        let kind = match mate.kind {
            SceneMate::Fixed | SceneMate::Keyed => MateKind::Fixed,
            SceneMate::Revolute => MateKind::Revolute,
            SceneMate::Prismatic => MateKind::Prismatic,
            SceneMate::Cylindrical => MateKind::Cylindrical,
            SceneMate::Planar => MateKind::Planar,
            SceneMate::Spherical => MateKind::Spherical,
        };
        let limits = mate.kind.travels().then(|| {
            let scale = if mate.kind == SceneMate::Revolute {
                std::f64::consts::PI / 180.0
            } else {
                1.0
            };
            (
                mate.limits.lower.to_f64() * scale,
                mate.limits.upper.to_f64() * scale,
            )
        });
        let anchor_b = anchors.pop().expect("two sides");
        let anchor_a = anchors.pop().expect("two sides");
        constraints.push(ConstraintSpec {
            a: ends[0],
            b: ends[1],
            kind,
            anchor_a,
            anchor_b,
            limits,
        });
    }
    Ok(constraints)
}

pub fn from_assembly(
    doc: &Document,
    placement: SlotId,
    masses: &MassTable,
    floor: &[FloorContact],
    reference: &Frame,
) -> Result<Assembly, AssemblyError> {
    with_poses(doc, placement, masses, floor, reference, None)
}

pub fn from_solved(
    doc:&Document, placement:SlotId, poses:&BTreeMap<SlotId,Pose>,
    masses:&MassTable, floor:&[FloorContact], reference:&Frame,
)->Result<Assembly,AssemblyError>{
    with_poses(doc,placement,masses,floor,reference,Some(poses))
}

fn with_poses(
    doc:&Document, placement:SlotId,masses:&MassTable, floor:&[FloorContact], reference:&Frame,
    solved:Option<&BTreeMap<SlotId,Pose>>,
)->Result<Assembly,AssemblyError>{
    if !doc.placements.contains_key(&placement) {
        return Err(AssemblyError::Missing(format!("placement {placement}")));
    }
    let table = resolve_table(masses)?;
    if table.is_empty() {
        return Err(AssemblyError::Empty);
    }
    let resolve = |path: &SlotPath| -> Result<Pose, AssemblyError> {
        let occurrence = Occurrence {
            placement,
            path: path.clone(),
        };
        let resolved = doc
            .resolve(&occurrence)
            .map_err(|_| AssemblyError::Missing(path_text(path)))?;
        let pose=if let Some(poses)=solved{
            let (root,tail)=path.split_first().ok_or_else(||AssemblyError::Missing(path_text(path)))?;
            let mut pose=*poses.get(root).ok_or_else(||AssemblyError::Missing(path_text(path)))?;
            let mut child=Occurrence{placement,path:vec![*root]};
            for slot in tail{
                child.path.push(*slot);
                pose=pose.compose(&doc.resolve(&child).map_err(|_|AssemblyError::Missing(path_text(&child.path)))?.own);
            }
            pose
        }else{resolved.pose};
        if (pose.scale - 1.0).abs() > 1e-12 {
            return Err(AssemblyError::Scaled {
                occurrence: path.clone(),
            });
        }
        Ok(pose)
    };

    let mut bodies = Vec::new();
    let offset = usize::from(!floor.is_empty());
    if offset == 1 {
        bodies.push(BodySpec::ground(Vec::new(), Frame::common("document root")));
    }
    let paths: Vec<SlotPath> = table.keys().cloned().collect();
    for (path, (mass, _)) in &table {
        let pose = resolve(path)?;
        let mut occurrence = vec![placement];
        occurrence.extend_from_slice(path);
        bodies.push(BodySpec {
            occurrence,
            mass_kg: mass.mass_kg,
            inertia_kg_m2: mass.inertia_kg_m2,
            centre_m: mass.centre_m,
            frame: frame_of(path_text(path), &pose),
        });
    }
    let transformed = study::to_frame(&mut bodies, reference)?;

    let mut constraints = mate_constraints(doc, placement, &paths, offset, reference, &resolve)?;
    let mut sources: Vec<_> = (0..constraints.len()).map(Source::Mate).collect();
    for (i, contact) in floor.iter().enumerate() {
        let body = holder(&paths, &contact.occurrence).ok_or_else(|| AssemblyError::Massless {
            source: Source::Floor(i),
            occurrence: contact.occurrence.clone(),
        })?;
        let at_common = resolve(&contact.occurrence)?.apply(contact.at_m);
        let at = reference.from_common(at_common);
        let mut planar = ConstraintSpec::at(0, body + offset, MateKind::Planar, at);
        planar.anchor_a.name = "floor".into();
        planar.anchor_b.name = format!("contact {i}");
        constraints.push(planar);
        sources.push(Source::Floor(i));
    }

    let total = transformed.total_mass_kg;
    let centre = transformed.centre_m;
    let contributions = table
        .into_iter()
        .zip(bodies.iter().skip(offset))
        .map(|((path, (mass, replaced)), body)| {
            let d: [f64; 3] = std::array::from_fn(|k| body.centre_m[k] - centre[k]);
            let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            let parallel = std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let delta = if i == j { 1.0 } else { 0.0 };
                    body.mass_kg * (delta * dd - d[i] * d[j])
                })
            });
            Contribution {
                occurrence: path,
                mass_kg: body.mass_kg,
                share: if total > 0.0 {
                    body.mass_kg / total
                } else {
                    0.0
                },
                centre_m: body.centre_m,
                own_inertia_kg_m2: body.inertia_kg_m2,
                parallel_axis_kg_m2: parallel,
                provenance: mass.provenance,
                replaced,
            }
        })
        .collect();
    Ok(Assembly {
        bodies,
        constraints,
        sources,
        transformed,
        contributions,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Affected {
    pub bodies: Vec<usize>,
    pub constraints: Vec<usize>,
}

pub fn affected(before: &Assembly, after: &Assembly) -> Affected {
    let bodies: Vec<usize> = after
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| !before.bodies.contains(b))
        .map(|(i, _)| i)
        .collect();
    let key = |a: &Assembly, c: &ConstraintSpec| {
        (
            a.bodies[c.a].occurrence.clone(),
            a.bodies[c.b].occurrence.clone(),
            c.kind,
            format!("{:?} {:?} {:?}", c.anchor_a, c.anchor_b, c.limits),
        )
    };
    let earlier: Vec<_> = before.constraints.iter().map(|c| key(before, c)).collect();
    let constraints = after
        .constraints
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            bodies.contains(&c.a) || bodies.contains(&c.b) || !earlier.contains(&key(after, c))
        })
        .map(|(i, _)| i)
        .collect();
    Affected {
        bodies,
        constraints,
    }
}
