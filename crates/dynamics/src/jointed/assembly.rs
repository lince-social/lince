//! A motion study read from the assembly people edit (Ailuros 08 "Map each occurrence to a body
//! and each mate to a constraint", and 05 "Hand 08 the same joint frames, limits and contact
//! pairs").
//!
//! ```text
//!  lince_scene Document ── placement ── occurrences (resolved poses) ─┐
//!                          └─ mates (paired local frames, kind, limits) ┤
//!  MassTable: derived (04 solid × 06 material) and measured overrides ──┤
//!  floor contacts chosen by the study ──────────────────────────────────┤
//!                                                                       ▼
//!                       from_assembly(..) ──► Assembly { bodies, constraints, contributions }
//!                                                      │ mass properties moved into the
//!                                                      │ reference frame once (study::to_frame)
//!                                                      ▼
//!                                   study::statics / study::to_fixture / jointed::Rig
//! ```
//!
//! Rules this module keeps, each refused by name rather than guessed:
//!
//! - **One occurrence, one body.** Every occurrence the mass table names is a body; an occurrence
//!   below it moves with it. A mate between two occurrences that resolve to the same body joins
//!   nothing and is refused ([`AssemblyError::WithinOneBody`]).
//! - **One mate, one constraint**, with the mate's own paired frames carried into the study's
//!   reference frame. A keyed mate is a fixed one: the key decides which way round it goes
//!   together, not how it moves.
//! - **A measured value overrides a derived one, with its source**, and a measured subassembly
//!   replaces the derived values of every part below it. Two values for the same mass — a
//!   subassembly and a part of it, both derived or both measured — are a double count and are
//!   refused ([`AssemblyError::DoubleCounted`]).
//! - **Every body's share is explained** ([`Contribution`]): its mass, its share of the total,
//!   its centre and its own and parallel-axis inertia about the assembly's centre, and where the
//!   numbers came from.

use std::collections::BTreeMap;
use std::fmt;

use lince_scene::doc::mount::MateKind as SceneMate;
use lince_scene::doc::{Document, Occurrence, Pose, SlotPath, rotate};
use lince_scene::ids::SlotId;

use super::study::{self, BodySpec, ConstraintSpec, Frame, MateKind, Transformed};

/// Where an occurrence's mass properties came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Provenance {
    /// Derived from a solid's revision (04) and a material's revision (06).
    Derived { solid: String, material: String },
    /// Measured on a real unit, with the source that measured it.
    Measured { source: String },
}

impl Provenance {
    /// In words, for the Inspector.
    pub fn describe(&self) -> String {
        match self {
            Provenance::Derived { solid, material } => {
                format!("derived from {solid} in {material}")
            }
            Provenance::Measured { source } => format!("measured: {source}"),
        }
    }
}

/// One occurrence's mass properties, in the occurrence's own frame: the centre of mass, and the
/// inertia about it along the occurrence's axes.
#[derive(Clone, Debug, PartialEq)]
pub struct MassProperties {
    pub mass_kg: f64,
    pub centre_m: [f64; 3],
    pub inertia_kg_m2: [[f64; 3]; 3],
    pub provenance: Provenance,
}

/// The mass table of an assembly: what 04 and 06 derive for each occurrence, and the measured
/// values that override them. Keyed by the occurrence's path below the assembly's placement.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MassTable {
    pub derived: BTreeMap<SlotPath, MassProperties>,
    pub measured: BTreeMap<SlotPath, MassProperties>,
}

/// A wheel's or a caster's contact with the study's floor: the occurrence that touches and the
/// point of contact in that occurrence's own frame. The floor is the reference frame's `z = 0`
/// plane and pushes along its `+z`.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorContact {
    pub occurrence: SlotPath,
    pub at_m: [f64; 3],
}

/// Where one constraint of an [`Assembly`] came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The mate at this index of the placement's mates.
    Mate(usize),
    /// The floor contact at this index of the study's contacts.
    Floor(usize),
}

/// How one body contributes to the assembly's mass properties, in the reference frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Contribution {
    pub occurrence: SlotPath,
    pub mass_kg: f64,
    /// Its share of the assembly's mass, from 0 to 1.
    pub share: f64,
    /// Its centre of mass in the reference frame.
    pub centre_m: [f64; 3],
    /// Its own inertia about its centre, along the reference axes.
    pub own_inertia_kg_m2: [[f64; 3]; 3],
    /// What its mass adds about the assembly's centre: `m (|d|² I − d dᵀ)`.
    pub parallel_axis_kg_m2: [[f64; 3]; 3],
    pub provenance: Provenance,
    /// The derived masses a measurement replaced, by occurrence: the occurrence itself, or the
    /// parts below a measured subassembly.
    pub replaced: Vec<(SlotPath, f64)>,
}

/// A motion study's bodies and constraints, read from an assembly.
#[derive(Clone, Debug, PartialEq)]
pub struct Assembly {
    /// Body 0 is the floor, when the study has floor contacts; every other body is an
    /// occurrence the mass table names, in path order.
    pub bodies: Vec<BodySpec>,
    pub constraints: Vec<ConstraintSpec>,
    /// Where each constraint came from, in the same order.
    pub sources: Vec<Source>,
    /// What moving the mass properties into the reference frame did.
    pub transformed: Transformed,
    /// One per occurrence body, in the order of `bodies`.
    pub contributions: Vec<Contribution>,
}

/// Why an assembly could not become a motion study.
#[derive(Clone, Debug, PartialEq)]
pub enum AssemblyError {
    /// The placement or an occurrence is not in the document.
    Missing(String),
    /// Two values for the same mass: a subassembly and a part below it.
    DoubleCounted {
        whole: SlotPath,
        part: SlotPath,
        table: &'static str,
    },
    /// A mate or contact names an occurrence that no body holds.
    Massless {
        source: Source,
        occurrence: SlotPath,
    },
    /// A mate whose two sides belong to the same body.
    WithinOneBody {
        mate: usize,
    },
    /// An occurrence posed with a scale: its mass properties would have to be rescaled.
    Scaled {
        occurrence: SlotPath,
    },
    /// No occurrence has a mass.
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

/// A pose of the document's root frame as a study [`Frame`] read in that root frame.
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

/// `frame`, read in the root frame, re-read in `reference`.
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

/// The table with every measured value in place of the derived ones it overrides: per body path,
/// the properties used and the derived masses they replaced.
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
        // A measured part below a derived subassembly: the subassembly's derived mass already
        // holds the part, so taking both would count it twice.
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

/// The body that holds `path`: the one whose occurrence is the longest prefix of it.
fn holder(paths: &[SlotPath], path: &[SlotId]) -> Option<usize> {
    paths
        .iter()
        .enumerate()
        .filter(|(_, p)| path.starts_with(p))
        .max_by_key(|(_, p)| p.len())
        .map(|(i, _)| i)
}

/// One potential contact, in the solved assembly frame. A conservative candidate
/// remains available to a study but cannot be interpreted as a measured penetration.
#[derive(Clone, Debug, PartialEq)]
pub struct ContactPair {
    pub paths: [SlotPath; 2],
    pub features: [String; 2],
    pub points_m: [[f64; 3]; 2],
    pub gap_m: f64,
    pub bound_m: f64,
    pub envelope: bool,
    /// The witness describes a preview whose distance has no physical error bound.
    pub preview: bool,
}

/// The geometric input to a study, before choosing masses or a floor.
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
        // The document states a revolute mate's travel in degrees and a slide's in metres; the
        // study reads radians and metres. A kind that travels along no coordinate states none.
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

/// The motion study of the assembly placed at `placement`, in `reference`.
///
/// Each occurrence the mass table names becomes a body, posed where the document resolves it,
/// with its mass properties moved from its own frame into `reference` once. Each of the
/// placement's mates becomes a constraint between the bodies holding its two sides, anchored at
/// its two paired frames, read in `reference`, with its travel converted to radians (a revolute
/// mate's degrees) or metres. Each floor contact becomes a planar contact with a floor body,
/// body 0, along `reference`'s `+z`.
pub fn from_assembly(
    doc: &Document,
    placement: SlotId,
    masses: &MassTable,
    floor: &[FloorContact],
    reference: &Frame,
) -> Result<Assembly, AssemblyError> {
    with_poses(doc, placement, masses, floor, reference, None)
}

/// Use the positions solved by the assembly editor. Descendants still use
/// their own frame and any per-occurrence override, exactly once.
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

/// What changed between two readings of an assembly, by index in the second: the bodies to
/// rebuild and the constraints that touch them or changed themselves (08 "Rebuild affected
/// bodies and joints before restarting").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Affected {
    pub bodies: Vec<usize>,
    pub constraints: Vec<usize>,
}

/// The bodies and constraints of `after` that differ from `before`. A body is matched by its
/// occurrence and must be identical to count as unaffected; a constraint is matched by the
/// occurrences it joins, its kind, its two anchors and its travel.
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
