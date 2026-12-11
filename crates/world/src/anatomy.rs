//! An anatomical reference over a rig (stage 040; D11.5; task 11.T09): a versioned pack of named
//! structures with declared coverage, sources and rights, loaded on demand, found in two views,
//! and annotated with source- and pose-linked notes that outlast hiding the detail and a reopen.
//!
//! **The pack** is a text ([`PACK_HEAD`], one record a line). Its header names the pack and its
//! version, its rights and its naming source, its limitations, the regions it covers or does not
//! (each a capsule in a joint's frame), and its structures: an id, a kind, the rig controls each
//! maps to (an explicit, partial, many-to-many relation: a structure may map to several joints,
//! and a joint may move several structures or none) and a name. Its detail is one capsule a
//! structure, in the frame of the joint it moves with. [`Reference::open`] reads the header and
//! the revision of the detail; [`Reference::show`] reads the detail when it is asked for, and
//! [`Reference::hide`] drops it again.
//!
//! **The fixture pack** ([`pack_text`]) is a small reference region generated in code for the
//! fixture arm of stage 038: humerus, biceps and triceps on the upper arm, radius and ulna on the
//! forearm, the hand declared as not covered. It is not a real anatomical dataset: no atlas was
//! downloaded, and its shapes are coarse capsules, not measured anatomy. Its names are English
//! anatomical terms; its identifiers are local to the pack. D11.5's candidates (BodyParts3D,
//! Z-Anatomy) are not verified here.
//!
//! **Views** ([`View`]): two orthographic views of the posed rig, from the side (looking along
//! −Z) and from above (looking along −Y). [`Reference::locate`] finds a structure's box in a view
//! and whether it is in front there; [`Reference::pick`] gives the structure in front at a point
//! of a view, and the ones behind it.
//!
//! **Correspondence** ([`Reference::correspond`]): a point of the posed rig belongs to one
//! structure, to several equally near ones ([`Correspondence::Ambiguous`]), to a covered region
//! with no structure there ([`Correspondence::Outside`]), or to a region the pack does not cover
//! ([`Correspondence::Missing`]): unknown, not observed absent.
//!
//! **Annotations** ([`Annotation`]) keep the pack, its version and detail revision (the source),
//! the structure if there is one, the joint frame and the point in it they are anchored at, the
//! pose and rig revision they were made under, the coverage, and a private note. They follow the
//! pose through their joint, without the detail; [`annotations_text`] and [`read_annotations`]
//! keep them across a reopen, and [`Reference::recover`] tells whether each still corresponds.

use std::fmt::{self, Write};

use crate::math::{Quat, Vec3};
use crate::skin::{Pose, Revision, Rig, Xform};

/// The first line of a pack.
pub const PACK_HEAD: &str = "lince-anatomy 1";
/// The first line of an annotations text.
pub const NOTES_HEAD: &str = "lince-annotations 1";
/// The most structures, regions and annotations, and the longest text read, in bytes.
pub const MAX_STRUCTURES: usize = 1024;
pub const MAX_REGIONS: usize = 64;
pub const MAX_ANNOTATIONS: usize = 4096;
pub const MAX_TEXT: usize = 4 << 20;
/// The longest note, in bytes.
pub const MAX_NOTE: usize = 2048;
/// How far outside a structure's surface a point still belongs to it, and how much nearer one
/// structure must be than the next for the point not to be ambiguous, in metres.
pub const NEAR: f32 = 0.005;
pub const TIE: f32 = 0.001;

/// What a structure is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bone,
    Muscle,
    Vessel,
    Nerve,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Bone => "bone",
            Kind::Muscle => "muscle",
            Kind::Vessel => "vessel",
            Kind::Nerve => "nerve",
        }
    }

    fn parse(word: &str) -> Option<Kind> {
        Some(match word {
            "bone" => Kind::Bone,
            "muscle" => Kind::Muscle,
            "vessel" => Kind::Vessel,
            "nerve" => Kind::Nerve,
            _ => return None,
        })
    }
}

/// A capsule: the segment `a` to `b` in a joint's frame, and a radius.
#[derive(Clone, Debug, PartialEq)]
pub struct Capsule {
    pub joint: String,
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
}

/// A region of the body the pack covers, or declares it does not.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub name: String,
    pub covered: bool,
    pub shape: Capsule,
}

/// A named structure of the header.
#[derive(Clone, Debug, PartialEq)]
pub struct Structure {
    pub id: String,
    pub kind: Kind,
    /// The rig controls it maps to; empty: none.
    pub controls: Vec<String>,
    pub name: String,
}

/// The pack's header: always read.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub id: String,
    pub version: u32,
    pub rights: String,
    pub names: String,
    pub limits: Vec<String>,
    pub regions: Vec<Region>,
    pub structures: Vec<Structure>,
    /// The revision of the detail's lines.
    pub detail: Revision,
}

/// Why a pack, an annotation text or a request was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// A text's line (from 1) and why.
    Text { line: usize, why: &'static str },
    /// The detail is not loaded.
    Hidden,
    /// The detail read does not match the header's revision.
    Detail,
    /// No structure of that name or id.
    Unknown(String),
    /// The point is as near several structures: choose one.
    Ambiguous(Vec<String>),
    /// The structure's or region's joint is not in the rig.
    Joint(String),
    /// The note is not plain text of at most [`MAX_NOTE`] bytes.
    Note,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Text { line, why } => write!(f, "line {line}: {why}"),
            Refused::Hidden => f.write_str("the reference detail is hidden"),
            Refused::Detail => f.write_str("the detail does not match the pack's revision"),
            Refused::Unknown(what) => write!(f, "the pack names no structure {what}"),
            Refused::Ambiguous(ids) => {
                write!(f, "the point is as near {}: choose one", ids.join(" and "))
            }
            Refused::Joint(joint) => write!(f, "the rig has no joint {joint}"),
            Refused::Note => write!(f, "a note is plain text of at most {MAX_NOTE} bytes"),
        }
    }
}

impl std::error::Error for Refused {}

fn text_error(line: usize, why: &'static str) -> Refused {
    Refused::Text { line, why }
}

fn floats<const N: usize>(words: &[&str], line: usize) -> Result<[f32; N], Refused> {
    if words.len() != N {
        return Err(text_error(line, "the wrong count of numbers"));
    }
    let mut out = [0.0; N];
    for (o, w) in out.iter_mut().zip(words) {
        *o = w
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| text_error(line, "not a finite number"))?;
    }
    Ok(out)
}

fn capsule(joint: &str, numbers: &[&str], line: usize) -> Result<Capsule, Refused> {
    let [ax, ay, az, bx, by, bz, radius] = floats::<7>(numbers, line)?;
    if radius <= 0.0 {
        return Err(text_error(line, "a radius is positive"));
    }
    Ok(Capsule {
        joint: joint.to_string(),
        a: Vec3::new(ax, ay, az),
        b: Vec3::new(bx, by, bz),
        radius,
    })
}

fn put_capsule(out: &mut String, c: &Capsule) {
    let _ = write!(
        out,
        " {} {} {} {} {} {} {} {}",
        c.joint, c.a.x, c.a.y, c.a.z, c.b.x, c.b.y, c.b.z, c.radius
    );
}

/// Splits a pack into its header (with the detail revision it declares) and the text of its
/// detail lines.
fn read_header(text: &str) -> Result<(Header, String), Refused> {
    if text.len() > MAX_TEXT {
        return Err(text_error(0, "the pack is too long"));
    }
    let mut lines = text.lines();
    if lines.next() != Some(PACK_HEAD) {
        return Err(text_error(1, "not an anatomy pack"));
    }
    let mut header = Header {
        id: String::new(),
        version: 0,
        rights: String::new(),
        names: String::new(),
        limits: Vec::new(),
        regions: Vec::new(),
        structures: Vec::new(),
        detail: Revision::default(),
    };
    let mut detail = String::new();
    let mut declared = None;
    for (i, text) in lines.enumerate() {
        let line = i.saturating_add(2);
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some((&tag, rest)) = words.split_first() else {
            continue;
        };
        let after = |n: usize| -> String {
            text.split_whitespace()
                .skip(n)
                .collect::<Vec<_>>()
                .join(" ")
        };
        match tag {
            "pack" => {
                let [id, version] = rest else {
                    return Err(text_error(line, "pack ID VERSION"));
                };
                header.id = (*id).to_string();
                header.version = version
                    .parse()
                    .map_err(|_| text_error(line, "a version is a whole number"))?;
            }
            "rights" => header.rights = after(1),
            "names" => header.names = after(1),
            "limit" => header.limits.push(after(1)),
            "detail" => {
                let [revision] = rest else {
                    return Err(text_error(line, "detail REVISION"));
                };
                declared = Some(
                    Revision::parse(revision).ok_or_else(|| text_error(line, "not a revision"))?,
                );
            }
            "region" => {
                let [name, state, joint, numbers @ ..] = rest else {
                    return Err(text_error(
                        line,
                        "region NAME covered|missing JOINT capsule",
                    ));
                };
                let covered = match *state {
                    "covered" => true,
                    "missing" => false,
                    _ => return Err(text_error(line, "a region is covered or missing")),
                };
                if header.regions.len() >= MAX_REGIONS {
                    return Err(text_error(line, "too many regions"));
                }
                header.regions.push(Region {
                    name: (*name).to_string(),
                    covered,
                    shape: capsule(joint, numbers, line)?,
                });
            }
            "structure" => {
                let [id, kind, controls, _, ..] = rest else {
                    return Err(text_error(line, "structure ID KIND CONTROLS NAME"));
                };
                let kind = Kind::parse(kind).ok_or_else(|| text_error(line, "an unknown kind"))?;
                if header.structures.len() >= MAX_STRUCTURES {
                    return Err(text_error(line, "too many structures"));
                }
                if header.structures.iter().any(|s| s.id == *id) {
                    return Err(text_error(line, "a structure id is used twice"));
                }
                header.structures.push(Structure {
                    id: (*id).to_string(),
                    kind,
                    controls: if *controls == "-" {
                        Vec::new()
                    } else {
                        controls.split(',').map(str::to_string).collect()
                    },
                    name: after(4),
                });
            }
            "shape" => {
                detail.push_str(text.trim());
                detail.push('\n');
            }
            _ => return Err(text_error(line, "an unknown record")),
        }
    }
    if header.id.is_empty() {
        return Err(text_error(0, "the pack names no id"));
    }
    header.detail =
        declared.ok_or_else(|| text_error(0, "the pack declares no detail revision"))?;
    Ok((header, detail))
}

/// One structure's detail: its capsule.
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    pub shapes: Vec<(String, Capsule)>,
}

fn read_detail(header: &Header, detail: &str) -> Result<Detail, Refused> {
    if Revision::of(detail.as_bytes()) != header.detail {
        return Err(Refused::Detail);
    }
    let mut shapes = Vec::new();
    for (i, text) in detail.lines().enumerate() {
        let line = i.saturating_add(1);
        let words: Vec<&str> = text.split_whitespace().collect();
        let ["shape", id, joint, numbers @ ..] = words.as_slice() else {
            return Err(text_error(line, "shape ID JOINT capsule"));
        };
        if !header.structures.iter().any(|s| s.id == *id) {
            return Err(text_error(line, "a shape of no structure"));
        }
        shapes.push(((*id).to_string(), capsule(joint, numbers, line)?));
    }
    Ok(Detail { shapes })
}

/// A view of the posed rig.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// From +Z looking along −Z: the screen's X and Y are the rig's X and Y.
    Side,
    /// From +Y looking along −Y: the screen's X and Y are the rig's X and Z.
    Top,
}

impl View {
    pub fn name(self) -> &'static str {
        match self {
            View::Side => "side",
            View::Top => "top",
        }
    }

    /// A point on the screen, and its depth towards the viewer.
    fn project(self, p: Vec3) -> ([f32; 2], f32) {
        match self {
            View::Side => ([p.x, p.y], p.z),
            View::Top => ([p.x, p.z], p.y),
        }
    }
}

/// A structure found in a view: its box on the screen, its middle, and whether it is in front
/// there or behind which structure.
#[derive(Clone, Debug, PartialEq)]
pub struct Located {
    pub lo: [f32; 2],
    pub hi: [f32; 2],
    pub middle: [f32; 2],
    pub behind: Option<String>,
}

/// What is at a point of a view: the structure in front, and those behind it, front to back.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pub front: String,
    pub behind: Vec<String>,
}

/// What a point of the posed rig corresponds to.
#[derive(Clone, Debug, PartialEq)]
pub enum Correspondence {
    Structure(String),
    /// As near several structures, nearest first.
    Ambiguous(Vec<String>),
    /// A covered region, with no structure at the point.
    Outside(String),
    /// A region the pack does not cover (`None`: outside every declared region): unknown.
    Missing(Option<String>),
}

/// Whether an annotation's place is covered by the pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    Covered,
    Missing,
}

/// A source- and pose-linked annotation.
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub id: u32,
    pub pack: String,
    pub version: u32,
    pub detail: Revision,
    pub structure: Option<String>,
    /// The joint whose frame it is anchored in, and the point in that frame.
    pub joint: String,
    pub anchor: Vec3,
    /// The rig revision and the pose it was made under.
    pub rig: Revision,
    pub pose: Vec<Quat>,
    pub coverage: Coverage,
    pub private: bool,
    pub note: String,
}

/// What a reopened annotation finds.
#[derive(Clone, Debug, PartialEq)]
pub enum Recovery {
    /// Its pack, detail and structure are the same.
    Recovered,
    /// The pack or its detail changed: the structure is still named, its shape may differ.
    PackChanged,
    /// Its structure is no longer in the pack.
    StructureMissing,
    /// The rig changed since it was made: it is anchored to a joint of another revision.
    RigChanged,
}

/// What is aimed at when annotating.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A structure by id or name.
    Structure(String),
    /// A point of the posed rig, in its space.
    Point(Vec3),
}

/// The closest point of segment `a`–`b` to `p`, and its parameter.
fn closest(a: Vec3, b: Vec3, p: Vec3) -> (Vec3, f32) {
    let ab = b - a;
    let len = ab.length_squared();
    let t = if len > 0.0 {
        ((p - a).dot(ab) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t, t)
}

/// The same in two dimensions.
fn closest_2d(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> (f32, f32) {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len > 0.0 {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let c = [a[0] + ab[0] * t, a[1] + ab[1] * t];
    (((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt(), t)
}

/// A reference pack opened over a rig: its header, its source text, and its detail when shown.
#[derive(Clone, Debug)]
pub struct Reference {
    pub header: Header,
    source: String,
    detail: Option<Detail>,
    annotations: Vec<Annotation>,
    next: u32,
}

impl Reference {
    /// Reads the pack's header; the detail stays unread until [`Reference::show`].
    pub fn open(text: &str) -> Result<Reference, Refused> {
        let (header, source) = read_header(text)?;
        Ok(Reference {
            header,
            source,
            detail: None,
            annotations: Vec::new(),
            next: 1,
        })
    }

    /// Reads the detail, checked against the header's revision.
    pub fn show(&mut self) -> Result<(), Refused> {
        if self.detail.is_none() {
            self.detail = Some(read_detail(&self.header, &self.source)?);
        }
        Ok(())
    }

    /// Drops the detail; the header and the annotations stay.
    pub fn hide(&mut self) {
        self.detail = None;
    }

    pub fn shown(&self) -> bool {
        self.detail.is_some()
    }

    /// The bytes of the detail's source lines: what showing it reads (stage 042).
    pub fn detail_bytes(&self) -> usize {
        self.source.len()
    }

    pub fn annotations(&self) -> &[Annotation] {
        &self.annotations
    }

    /// Keeps `annotations` read back from a reopen, numbering new ones after them.
    pub fn restore(&mut self, annotations: Vec<Annotation>) {
        self.next = annotations
            .iter()
            .map(|a| a.id)
            .max()
            .map_or(1, |m| m.saturating_add(1));
        self.annotations = annotations;
    }

    /// The structure of id or name `what`.
    pub fn find(&self, what: &str) -> Option<&Structure> {
        self.header
            .structures
            .iter()
            .find(|s| s.id == what || s.name.eq_ignore_ascii_case(what))
    }

    /// The structures the rig control `joint` moves.
    pub fn moved_by(&self, joint: &str) -> Vec<&Structure> {
        self.header
            .structures
            .iter()
            .filter(|s| s.controls.iter().any(|c| c == joint))
            .collect()
    }

    fn frame(rig: &Rig, world: &[Xform], joint: &str) -> Result<Xform, Refused> {
        rig.find(joint)
            .and_then(|j| world.get(usize::from(j)).copied())
            .ok_or_else(|| Refused::Joint(joint.to_string()))
    }

    /// The structures' capsules posed in the rig's space: id, ends and radius.
    pub fn posed(&self, rig: &Rig, pose: &Pose) -> Result<Vec<(String, Vec3, Vec3, f32)>, Refused> {
        let detail = self.detail.as_ref().ok_or(Refused::Hidden)?;
        let world = rig.world(pose);
        detail
            .shapes
            .iter()
            .map(|(id, c)| -> Result<(String, Vec3, Vec3, f32), Refused> {
                let f = Self::frame(rig, &world, &c.joint)?;
                Ok((id.clone(), f.apply(c.a), f.apply(c.b), c.radius))
            })
            .collect()
    }

    /// Structure `what`'s box in `view` under `pose`, and what is in front of its middle.
    pub fn locate(
        &self,
        rig: &Rig,
        pose: &Pose,
        view: View,
        what: &str,
    ) -> Result<Located, Refused> {
        let id = self
            .find(what)
            .map(|s| s.id.clone())
            .ok_or_else(|| Refused::Unknown(what.to_string()))?;
        let posed = self.posed(rig, pose)?;
        let (_, a, b, r) = posed
            .iter()
            .find(|(i, ..)| *i == id)
            .ok_or_else(|| Refused::Unknown(what.to_string()))?;
        let (pa, _) = view.project(*a);
        let (pb, _) = view.project(*b);
        let lo = [pa[0].min(pb[0]) - r, pa[1].min(pb[1]) - r];
        let hi = [pa[0].max(pb[0]) + r, pa[1].max(pb[1]) + r];
        let middle = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
        let behind = self
            .pick(rig, pose, view, middle)?
            .map(|p| p.front)
            .filter(|front| *front != id);
        Ok(Located {
            lo,
            hi,
            middle,
            behind,
        })
    }

    /// The structures at `point` of `view` under `pose`, front to back.
    pub fn pick(
        &self,
        rig: &Rig,
        pose: &Pose,
        view: View,
        point: [f32; 2],
    ) -> Result<Option<Picked>, Refused> {
        let mut hits: Vec<(f32, String)> = Vec::new();
        for (id, a, b, r) in self.posed(rig, pose)? {
            let (pa, da) = view.project(a);
            let (pb, db) = view.project(b);
            let (distance, t) = closest_2d(pa, pb, point);
            if distance <= r {
                hits.push((da + (db - da) * t, id));
            }
        }
        hits.sort_by(|x, y| y.0.total_cmp(&x.0).then_with(|| x.1.cmp(&y.1)));
        let mut ids = hits.into_iter().map(|(_, id)| id);
        Ok(ids.next().map(|front| Picked {
            front,
            behind: ids.collect(),
        }))
    }

    /// What the point `p` of the posed rig corresponds to.
    pub fn correspond(&self, rig: &Rig, pose: &Pose, p: Vec3) -> Result<Correspondence, Refused> {
        let world = rig.world(pose);
        let mut region: Option<(f32, &Region)> = None;
        for r in &self.header.regions {
            let f = Self::frame(rig, &world, &r.shape.joint)?;
            let (c, _) = closest(f.apply(r.shape.a), f.apply(r.shape.b), p);
            let gap = (p - c).length() - r.shape.radius;
            if gap <= 0.0 && region.is_none_or(|(g, _)| gap < g) {
                region = Some((gap, r));
            }
        }
        let Some((_, region)) = region else {
            return Ok(Correspondence::Missing(None));
        };
        if !region.covered {
            return Ok(Correspondence::Missing(Some(region.name.clone())));
        }
        let mut near: Vec<(f32, String)> = self
            .posed(rig, pose)?
            .into_iter()
            .filter_map(|(id, a, b, r)| {
                let (c, _) = closest(a, b, p);
                let gap = (p - c).length() - r;
                (gap <= NEAR).then_some((gap, id))
            })
            .collect();
        near.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.cmp(&y.1)));
        Ok(match near.as_slice() {
            [] => Correspondence::Outside(region.name.clone()),
            [(_, one)] => Correspondence::Structure(one.clone()),
            [(g0, first), (g1, _), ..] if *g1 - *g0 > TIE => {
                Correspondence::Structure(first.clone())
            }
            _ => {
                let mut tied: Vec<String> = near
                    .iter()
                    .take_while(|(g, _)| *g - near[0].0 <= TIE)
                    .map(|(_, id)| id.clone())
                    .collect();
                tied.sort();
                Correspondence::Ambiguous(tied)
            }
        })
    }

    /// Attaches an annotation to `target` under `pose`: to a structure (anchored at its middle,
    /// in the frame of its joint) or to a point (anchored where it is, in the frame of the
    /// structure or region it corresponds to). An ambiguous point needs `choice`, one of its
    /// candidates; a point the pack does not cover is annotated with its coverage missing.
    pub fn annotate(
        &mut self,
        rig: &Rig,
        pose: &Pose,
        target: &Target,
        choice: Option<&str>,
        note: &str,
        private: bool,
    ) -> Result<&Annotation, Refused> {
        if note.len() > MAX_NOTE || note.chars().any(|c| c.is_control() && c != '\n') {
            return Err(Refused::Note);
        }
        let detail = self.detail.as_ref().ok_or(Refused::Hidden)?;
        let world = rig.world(pose);
        let shape_of = |id: &str| {
            detail
                .shapes
                .iter()
                .find(|(s, _)| s.as_str() == id)
                .map(|(_, c)| c)
        };
        let (structure, joint, local, coverage) = match target {
            Target::Structure(what) => {
                let s = self
                    .find(what)
                    .ok_or_else(|| Refused::Unknown(what.clone()))?;
                let c = shape_of(&s.id).ok_or_else(|| Refused::Unknown(what.clone()))?;
                (
                    Some(s.id.clone()),
                    c.joint.clone(),
                    (c.a + c.b) * 0.5,
                    Coverage::Covered,
                )
            }
            Target::Point(p) => {
                let (structure, joint, coverage) = match self.correspond(rig, pose, *p)? {
                    Correspondence::Structure(id) => (Some(id), None, Coverage::Covered),
                    Correspondence::Ambiguous(ids) => match choice {
                        Some(c) if ids.iter().any(|i| i == c) => {
                            (Some(c.to_string()), None, Coverage::Covered)
                        }
                        _ => return Err(Refused::Ambiguous(ids)),
                    },
                    Correspondence::Outside(region) => (None, Some(region), Coverage::Covered),
                    Correspondence::Missing(region) => (None, region, Coverage::Missing),
                };
                let joint = match (&structure, joint) {
                    (Some(id), _) => shape_of(id)
                        .map(|c| c.joint.clone())
                        .ok_or_else(|| Refused::Unknown(id.clone()))?,
                    (None, Some(region)) => self
                        .header
                        .regions
                        .iter()
                        .find(|r| r.name == region)
                        .map(|r| r.shape.joint.clone())
                        .ok_or(Refused::Unknown(region))?,
                    (None, None) => rig
                        .joints
                        .first()
                        .map(|j| j.name.clone())
                        .ok_or_else(|| Refused::Joint(String::new()))?,
                };
                let f = Self::frame(rig, &world, &joint)?;
                (structure, joint, f.inverse().apply(*p), coverage)
            }
        };
        Self::frame(rig, &world, &joint)?;
        let annotation = Annotation {
            id: self.next,
            pack: self.header.id.clone(),
            version: self.header.version,
            detail: self.header.detail,
            structure,
            joint,
            anchor: local,
            rig: rig.revision(),
            pose: pose.rotations.clone(),
            coverage,
            private,
            note: note.to_string(),
        };
        if self.annotations.len() >= MAX_ANNOTATIONS {
            return Err(Refused::Note);
        }
        self.next = self.next.saturating_add(1);
        self.annotations.push(annotation);
        self.annotations.last().ok_or(Refused::Note)
    }

    /// Where annotation `a` stands in the rig's space under `pose`: through its joint, with or
    /// without the detail.
    pub fn place(&self, rig: &Rig, pose: &Pose, a: &Annotation) -> Result<Vec3, Refused> {
        let world = rig.world(pose);
        Ok(Self::frame(rig, &world, &a.joint)?.apply(a.anchor))
    }

    /// Whether annotation `a`, reopened, still corresponds to this pack and `rig`.
    pub fn recover(&self, rig: &Rig, a: &Annotation) -> Recovery {
        if let Some(id) = &a.structure
            && !self.header.structures.iter().any(|s| &s.id == id)
        {
            return Recovery::StructureMissing;
        }
        if a.pack != self.header.id
            || a.version != self.header.version
            || a.detail != self.header.detail
        {
            return Recovery::PackChanged;
        }
        if a.rig != rig.revision() {
            return Recovery::RigChanged;
        }
        Recovery::Recovered
    }

    /// The pack as Fiote's context gives it: every structure with its id, kind, controls and
    /// name, the coverage, and the annotations, whose notes only when `disclose` (private notes
    /// are otherwise withheld).
    pub fn context(&self, disclose: bool) -> Vec<String> {
        let mut out = vec![format!(
            "pack {} {} · units m · {}",
            self.header.id, self.header.version, self.header.rights
        )];
        for r in &self.header.regions {
            out.push(format!(
                "region {} · {}",
                r.name,
                if r.covered { "covered" } else { "not covered" }
            ));
        }
        for s in &self.header.structures {
            out.push(format!(
                "{} {} · {} · controls {}",
                s.id,
                s.name,
                s.kind.word(),
                if s.controls.is_empty() {
                    "none".to_string()
                } else {
                    s.controls.join(", ")
                }
            ));
        }
        for a in &self.annotations {
            let note = if a.private && !disclose {
                "private note withheld".to_string()
            } else {
                a.note.clone()
            };
            out.push(format!(
                "annotation {} on {} · {}",
                a.id,
                a.structure.as_deref().unwrap_or(&a.joint),
                note
            ));
        }
        out
    }
}

fn put_floats(out: &mut String, xs: &[f32]) {
    for x in xs {
        let _ = write!(out, " {x}");
    }
}

/// The annotations' text form: one record each, the note last, numbers in their shortest exact
/// form so a reread gives the same bits.
pub fn annotations_text(annotations: &[Annotation]) -> String {
    let mut out = String::from(NOTES_HEAD);
    out.push('\n');
    for a in annotations {
        let _ = write!(
            out,
            "note {} {} {} {} {} {} {} {} {} {}",
            a.id,
            a.pack,
            a.version,
            a.detail,
            a.structure.as_deref().unwrap_or("-"),
            a.joint,
            a.rig,
            match a.coverage {
                Coverage::Covered => "covered",
                Coverage::Missing => "missing",
            },
            if a.private { "private" } else { "shared" },
            a.pose.len()
        );
        put_floats(&mut out, &a.anchor.to_array());
        for q in &a.pose {
            put_floats(&mut out, &q.to_array());
        }
        let _ = writeln!(
            out,
            " | {}",
            a.note.replace('\\', "\\\\").replace('\n', "\\n")
        );
    }
    out
}

/// Reads an annotations text back.
pub fn read_annotations(text: &str) -> Result<Vec<Annotation>, Refused> {
    if text.len() > MAX_TEXT {
        return Err(text_error(0, "the text is too long"));
    }
    let mut lines = text.lines();
    if lines.next() != Some(NOTES_HEAD) {
        return Err(text_error(1, "not an annotations text"));
    }
    let mut out = Vec::new();
    for (i, text) in lines.enumerate() {
        let line = i.saturating_add(2);
        if text.trim().is_empty() {
            continue;
        }
        let (record, note) = text
            .split_once(" | ")
            .ok_or_else(|| text_error(line, "a note record ends with | NOTE"))?;
        let words: Vec<&str> = record.split_whitespace().collect();
        let [
            "note",
            id,
            pack,
            version,
            detail,
            structure,
            joint,
            rig,
            coverage,
            private,
            joints,
            numbers @ ..,
        ] = words.as_slice()
        else {
            return Err(text_error(line, "a note record has too few fields"));
        };
        let whole = |w: &str| {
            w.parse::<u32>()
                .map_err(|_| text_error(line, "not a whole number"))
        };
        let joints = usize::try_from(whole(*joints)?).map_err(|_| text_error(line, "too many"))?;
        if numbers.len() != 3usize.saturating_add(joints.saturating_mul(4)) {
            return Err(text_error(line, "the wrong count of numbers"));
        }
        let anchor = floats::<3>(&numbers[..3], line)?;
        let mut pose = Vec::with_capacity(joints);
        for chunk in numbers[3..].chunks(4) {
            pose.push(Quat::from_array(floats::<4>(chunk, line)?));
        }
        if out.len() >= MAX_ANNOTATIONS {
            return Err(text_error(line, "too many annotations"));
        }
        out.push(Annotation {
            id: whole(*id)?,
            pack: (*pack).to_string(),
            version: whole(*version)?,
            detail: Revision::parse(detail).ok_or_else(|| text_error(line, "not a revision"))?,
            structure: (*structure != "-").then(|| (*structure).to_string()),
            joint: (*joint).to_string(),
            anchor: Vec3::from_array(anchor),
            rig: Revision::parse(rig).ok_or_else(|| text_error(line, "not a revision"))?,
            pose,
            coverage: match *coverage {
                "covered" => Coverage::Covered,
                "missing" => Coverage::Missing,
                _ => return Err(text_error(line, "coverage is covered or missing")),
            },
            private: match *private {
                "private" => true,
                "shared" => false,
                _ => return Err(text_error(line, "a note is private or shared")),
            },
            note: note.replace("\\n", "\n").replace("\\\\", "\\"),
        });
    }
    Ok(out)
}

/// The fixture pack's id and version.
pub const FIXTURE_PACK: &str = "lince-upper-limb-reference";
pub const FIXTURE_VERSION: u32 = 1;

/// The fixture pack: a small reference region for stage 038's fixture arm, generated in code.
pub fn pack_text() -> String {
    let mut out = String::from(PACK_HEAD);
    out.push('\n');
    let _ = writeln!(out, "pack {FIXTURE_PACK} {FIXTURE_VERSION}");
    out.push_str("rights CC0-1.0 · generated in code for Lince · no third-party anatomical data\n");
    out.push_str("names English anatomical terms · identifiers local to this pack\n");
    out.push_str("limit coarse capsules, not measured anatomy\n");
    out.push_str("limit the hand is not covered\n");
    let regions = [
        (
            "upper-arm",
            true,
            "Shoulder",
            [0.0, 0.0, 0.0, 0.30, 0.0, 0.0, 0.05],
        ),
        (
            "forearm",
            true,
            "Elbow",
            [0.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.05],
        ),
        (
            "hand",
            false,
            "Wrist",
            [0.0, 0.0, 0.0, 0.20, 0.0, 0.0, 0.05],
        ),
    ];
    for (name, covered, joint, n) in regions {
        let c = Capsule {
            joint: joint.to_string(),
            a: Vec3::new(n[0], n[1], n[2]),
            b: Vec3::new(n[3], n[4], n[5]),
            radius: n[6],
        };
        let _ = write!(
            out,
            "region {name} {}",
            if covered { "covered" } else { "missing" }
        );
        put_capsule(&mut out, &c);
        out.push('\n');
    }
    let structures: [(&str, &str, &str, &str, &str, [f32; 7]); 5] = [
        (
            "S01",
            "bone",
            "Shoulder,Elbow",
            "Humerus",
            "Shoulder",
            [0.02, 0.0, 0.0, 0.28, 0.0, 0.0, 0.012],
        ),
        (
            "S02",
            "muscle",
            "Shoulder,Elbow",
            "Biceps brachii",
            "Shoulder",
            [0.05, 0.022, 0.0, 0.27, 0.022, 0.0, 0.012],
        ),
        (
            "S03",
            "muscle",
            "Shoulder,Elbow",
            "Triceps brachii",
            "Shoulder",
            [0.05, -0.022, 0.0, 0.27, -0.022, 0.0, 0.012],
        ),
        (
            "S04",
            "bone",
            "Elbow,Wrist",
            "Radius",
            "Elbow",
            [0.02, 0.0, 0.012, 0.23, 0.0, 0.012, 0.008],
        ),
        (
            "S05",
            "bone",
            "Elbow",
            "Ulna",
            "Elbow",
            [0.02, 0.0, -0.012, 0.23, 0.0, -0.012, 0.008],
        ),
    ];
    for (id, kind, controls, name, ..) in &structures {
        let _ = writeln!(out, "structure {id} {kind} {controls} {name}");
    }
    let mut shapes = String::new();
    for (id, _, _, _, joint, n) in &structures {
        let c = Capsule {
            joint: (*joint).to_string(),
            a: Vec3::new(n[0], n[1], n[2]),
            b: Vec3::new(n[3], n[4], n[5]),
            radius: n[6],
        };
        let _ = write!(shapes, "shape {id}");
        put_capsule(&mut shapes, &c);
        shapes.push('\n');
    }
    let _ = writeln!(out, "detail {}", Revision::of(shapes.as_bytes()));
    out.push_str(&shapes);
    out
}

#[cfg(test)]
mod tests;
