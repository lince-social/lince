//! The assembly's model, apart from the Castle: what each design is made of in the assembly, the
//! scene ops that add an occurrence and mate two picked faces, where every occurrence stands,
//! which face a ray meets, a joint's travel within its limits, and the first collision along a
//! removal path.
//!
//! **The assembly is the scene's own.** It is the one placement of the design named
//! [`ASSEMBLY`]; each occurrence is a slot of that design, an occurrence of a design named by
//! where its geometry comes from ([`BENCH`], `mechanical/<name>.json`, `electronics/<name>.kicad_pcb`);
//! each mate is a [`Mate`] of that placement, so [`lince_scene::doc::solve::solve`] places the
//! mated occurrences and the journal keeps every change as one guarded edit.
//!
//! **Geometry is read each time, from the source.** The bench envelope is the workbench's own
//! board and part bodies ([`super::super::bench::assembly::assembly_of`]); a part is its feature
//! history's closed-form extent; a board is its `Edge.Cuts` outline and its placements' pads.
//! Every dimension no source states is listed in [`Design::assumed`].
//!
//! **Removal is solved, not sampled.** [`removal`] carries each block of the moving occurrence
//! along a straight path past every block of every other occurrence with
//! [`lince_world::interference::along_path`], in the obstacle's own turned frame so a block
//! turned about z is checked exactly, and reports the first overlap with its witnesses keyed to
//! both occurrences. Touching is not a collision; overlapping by more than [`OVERLAP_MM`] is.

use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::session::Session;
use lince_ecad::kicad::Side;
use lince_ecad::kicad::board::BoardFile;
use lince_scene::doc::mount::{Attachment, Frame, Limits, Mate, MateKind, Tolerance};
use lince_scene::doc::solve::{self, MateKey};
use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, MAX_SCALE, Occurrence,
    Placement, Pose, Rotation, Slot, multiply, normalized, rotate,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_world::cad::history as cad;
use lince_world::interference::{self, Body, Transform};

/// A point or a direction, millimetres where it is a point.
pub(crate) type V3 = [f64; 3];

/// The design the assembly itself is: its slots are the occurrences.
pub(crate) const ASSEMBLY: &str = "assembly";
/// The design that is the workbench's envelope: its board and the bodies seated on it.
pub(crate) const BENCH: &str = "bench";
const MECHANICAL: &str = "mechanical/";
const ELECTRONICS: &str = "electronics/";
/// A board's thickness, assumed: a board file states its outline, not its laminate.
const BOARD_MM: f64 = 1.6;
/// A component body's height above its face, assumed: a footprint states no body height.
const BODY_MM: f64 = 2.5;
/// The most occurrences one assembly holds.
pub(crate) const MAX_OCCURRENCES: usize = 256;
/// The farthest a coordinate or a removal may reach, millimetres.
const MAX_MM: f64 = 1e5;
/// How deep two blocks must overlap to collide, millimetres: touching is not a collision.
pub(crate) const OVERLAP_MM: f64 = 1e-6;

/// One box of a design, in the occurrence's own frame, millimetres.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Block {
    /// What it is: `board`, a part reference, `body`.
    pub(crate) name: String,
    pub(crate) centre: V3,
    pub(crate) half: V3,
    /// Its turn about the occurrence's z axis, radians.
    pub(crate) yaw: f64,
}

impl Block {
    /// Its three axes in the occurrence's frame.
    fn axes(&self) -> [V3; 3] {
        let (s, c) = self.yaw.sin_cos();
        [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]
    }
}

/// What a design is made of in the assembly.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Design {
    pub(crate) key: String,
    pub(crate) blocks: Vec<Block>,
    /// Every dimension of it that no source states.
    pub(crate) assumed: Vec<String>,
}

/// The design `key` of the open project: [`BENCH`], a part or a board, or why it is none.
pub(crate) fn design(
    project: &str,
    turn: u64,
    session: &Session,
    key: &str,
) -> Result<Design, String> {
    let key = key.trim();
    if key == BENCH {
        return bench_design(project, turn, session);
    }
    let what = || {
        format!(
            "{key:?} is no design: a design is {BENCH} (the workbench's envelope), a part \
             mechanical/<name>.json or a board electronics/<name>.kicad_pcb"
        )
    };
    let part = key.starts_with(MECHANICAL) && key.ends_with(".json");
    let board = key.starts_with(ELECTRONICS) && key.ends_with(".kicad_pcb");
    if !part && !board {
        return Err(what());
    }
    let bytes = session
        .sources()
        .get(key)
        .map(|staged| staged.bytes.clone())
        .ok_or_else(|| format!("the project holds no {key}"))?;
    if part {
        part_design(key, &bytes)
    } else {
        board_design(key, &bytes)
    }
}

/// Every design of the open project an occurrence can be made of, with what it is or why not.
pub(crate) fn designs(
    project: &str,
    turn: u64,
    session: &Session,
) -> Vec<(String, Result<Design, String>)> {
    let mut keys = vec![BENCH.to_owned()];
    keys.extend(
        session
            .sources()
            .keys()
            .filter(|p| {
                (p.starts_with(MECHANICAL) && p.ends_with(".json"))
                    || (p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pcb"))
            })
            .cloned(),
    );
    keys.into_iter()
        .map(|key| {
            let found = design(project, turn, session, &key);
            (key, found)
        })
        .collect()
}

/// The workbench's board and the bodies seated on it, as the workbench sizes them.
fn bench_design(project: &str, turn: u64, session: &Session) -> Result<Design, String> {
    let bench = super::super::bench::assembly::assembly_of(project, turn, session)?;
    let mut blocks = Vec::new();
    let mut assumed = Vec::new();
    if let Some(slab) = &bench.slab {
        blocks.push(Block {
            name: "board".to_owned(),
            centre: slab.cuboid.center,
            half: slab.cuboid.half,
            yaw: slab.cuboid.yaw,
        });
        assumed.push(format!("board: {}", slab.assumed));
    }
    for body in &bench.bodies {
        blocks.push(Block {
            name: body.part.clone(),
            centre: body.cuboid.center,
            half: body.cuboid.half,
            yaw: body.cuboid.yaw,
        });
        assumed.extend(body.assumed.iter().map(|a| format!("{}: {a}", body.part)));
    }
    if blocks.is_empty() {
        return Err("the workbench has no board yet: add a protoboard first".to_owned());
    }
    Ok(Design {
        key: BENCH.to_owned(),
        blocks,
        assumed,
    })
}

/// A part, by the extent of its closed form, in its assembly frame.
pub(crate) fn part_design(key: &str, bytes: &[u8]) -> Result<Design, String> {
    let history =
        cad::from_json(bytes).map_err(|e| format!("{key} is not a part's feature history: {e}"))?;
    let built = cad::rebuild(&history)
        .map_err(|failures| format!("{key} does not rebuild: {}", cad::describe(&failures)))?;
    if built.solid.volume_mm3.is_nan() || built.solid.volume_mm3 <= 0.0 {
        return Err(format!(
            "{key} has no closed form here: only a plain plate is measured without the solid \
             kernel (04)"
        ));
    }
    // In the part's assembly frame: its datum placement applied, as every other view places it.
    let e = built.solid.extent_mm;
    let centre = [0, 1, 2].map(|k| (e[k][0] + e[k][1]) / 2.0 + built.offset_mm[k]);
    let half = [0, 1, 2].map(|k| (e[k][1] - e[k][0]) / 2.0);
    let mut assumed = Vec::new();
    // Anything past a plane, a profile and its extrusion takes material away inside the extent.
    let finished = history.features.iter().any(|f| {
        !f.suppressed
            && !matches!(
                f.kind,
                cad::FeatureKind::Plane
                    | cad::FeatureKind::DatumPlane
                    | cad::FeatureKind::DatumAxis
                    | cad::FeatureKind::Sketch
                    | cad::FeatureKind::Drawing
                    | cad::FeatureKind::Extrude
            )
    }) || built.solid.taper.is_some_and(|t| t != 1.0);
    if finished {
        assumed.push(format!(
            "{key}: boxed by its extent; its holes, finishes, pocket and taper are not subtracted"
        ));
    }
    Ok(Design {
        key: key.to_owned(),
        blocks: vec![Block {
            name: "body".to_owned(),
            centre,
            half,
            yaw: 0.0,
        }],
        assumed,
    })
}

/// A board: its outline over its `Edge.Cuts` points and a body over each placement's pads, in
/// the board's assembly frame: x right, y up the page (the file's y turned), z out of the top
/// face.
pub(crate) fn board_design(key: &str, bytes: &[u8]) -> Result<Design, String> {
    let name = key.strip_prefix(ELECTRONICS).unwrap_or(key);
    let board = BoardFile::parse(name, bytes).map_err(|e| format!("{key} does not read: {e}"))?;
    let at = |p: [i64; 2]| [p[0] as f64 / 1e6, -(p[1] as f64) / 1e6];
    let outline: Vec<[f64; 2]> = board
        .edge_cuts()
        .iter()
        .flat_map(|g| g.points.iter().copied().map(at))
        .collect();
    let Some((lo, hi)) = extent(&outline) else {
        return Err(format!("{key} has no outline on Edge.Cuts"));
    };
    let mut blocks = vec![Block {
        name: "board".to_owned(),
        centre: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, -BOARD_MM / 2.0],
        half: [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0, BOARD_MM / 2.0],
        yaw: 0.0,
    }];
    let mut assumed = vec![format!(
        "board: {BOARD_MM} mm thick; its outline is boxed over its Edge.Cuts points"
    )];
    for placement in board.placements() {
        let mut corners = Vec::new();
        for pad in &placement.footprint.pads {
            let c = at(placement.pad_at(pad));
            let r = pad.size[0].max(pad.size[1]) as f64 / 2e6;
            corners.push([c[0] - r, c[1] - r]);
            corners.push([c[0] + r, c[1] + r]);
        }
        let Some((lo, hi)) = extent(&corners) else {
            continue;
        };
        let label = placement
            .reference()
            .map_or_else(|| placement.uuid.clone(), str::to_owned);
        let z = match placement.side {
            Side::Back => -BOARD_MM - BODY_MM / 2.0,
            Side::Front => BODY_MM / 2.0,
        };
        blocks.push(Block {
            name: label.clone(),
            centre: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, z],
            half: [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0, BODY_MM / 2.0],
            yaw: 0.0,
        });
        assumed.push(format!("{label}: {BODY_MM} mm high, sized over its pads"));
    }
    Ok(Design {
        key: key.to_owned(),
        blocks,
        assumed,
    })
}

fn extent(points: &[[f64; 2]]) -> Option<([f64; 2], [f64; 2])> {
    let first = points.first()?;
    let mut lo = *first;
    let mut hi = *first;
    for p in points {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (hi[0] > lo[0] && hi[1] > lo[1]).then_some((lo, hi))
}

/// The project's assembly: the one placement of the design named [`ASSEMBLY`], if it has one.
pub(crate) fn assembly(doc: &Document) -> Result<Option<SlotId>, String> {
    let found: Vec<SlotId> = doc
        .placements
        .iter()
        .filter(|(_, p)| {
            doc.definitions
                .get(&p.definition)
                .is_some_and(|d| &*d.name == ASSEMBLY)
        })
        .map(|(slot, _)| *slot)
        .collect();
    match found.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(*one)),
        many => Err(format!(
            "{} placements are of the design named {ASSEMBLY}; the project's assembly is one",
            many.len()
        )),
    }
}

/// One occurrence of the assembly: its number counted from 1 in the order it was added, its
/// slot and the design it is an occurrence of.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Member {
    pub(crate) number: usize,
    pub(crate) slot: SlotId,
    pub(crate) design: String,
}

/// The assembly's occurrences, in the order they were added (slot ids are made in time order).
pub(crate) fn members(doc: &Document, placement: SlotId) -> Vec<Member> {
    let Some(definition) = doc
        .placements
        .get(&placement)
        .and_then(|p| doc.definitions.get(&p.definition))
    else {
        return Vec::new();
    };
    definition
        .slots
        .iter()
        .enumerate()
        .map(|(i, (slot, s))| Member {
            number: i + 1,
            slot: *slot,
            design: doc
                .definitions
                .get(&s.definition)
                .map_or_else(|| "?".to_owned(), |d| d.name.to_string()),
        })
        .collect()
}

/// `mm` millimetres as an exact decimal of metres.
pub(crate) fn in_metres(mm: Decimal) -> Result<Decimal, String> {
    if u16::from(mm.scale) + 3 > u16::from(MAX_SCALE) {
        return Err(format!("{mm} mm has more digits than a coordinate keeps"));
    }
    Ok(Decimal {
        mantissa: mm.mantissa,
        scale: mm.scale + 3,
    })
}

/// `mm` millimetres as an exactly typed coordinate in metres.
pub(crate) fn metres(mm: Decimal) -> Result<Coordinate, String> {
    in_metres(mm).map(Coordinate::typed)
}

/// A turn of `degrees` about z.
fn about_z(degrees: f64) -> Rotation {
    let half = degrees.to_radians() / 2.0;
    [0.0, 0.0, half.sin(), half.cos()]
}

fn part_definition(name: &str, slots: BTreeMap<SlotId, Slot>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots,
    }
}

/// `Add occurrence`: an occurrence of `design` at `at_mm`, turned `turn_deg` about z, as the ops
/// of one guarded scene edit, and its slot. The assembly's design gains the slot as a new
/// revision and its one placement moves to it, keeping its mates and overrides; the first
/// occurrence makes the assembly.
pub(crate) fn add_occurrence(
    doc: &Document,
    design: &str,
    at_mm: [Decimal; 3],
    turn_deg: Decimal,
) -> Result<(Vec<DocOp>, SlotId), String> {
    let [x, y, z] = at_mm.map(metres);
    let at = [x?, y?, z?];
    if at.iter().any(|c| !c.metres.is_finite() || c.metres.abs() * 1e3 > MAX_MM) {
        return Err(format!("an occurrence stands within {MAX_MM} mm of the assembly's origin"));
    }
    let turn = turn_deg.to_f64();
    if !turn.is_finite() || turn.abs() > 360.0 {
        return Err("an occurrence turns at most 360° about z".to_owned());
    }
    let mut ops = Vec::new();
    let existing = doc
        .definitions
        .iter()
        .find(|(_, d)| &*d.name == design && d.slots.is_empty() && d.kind == DefinitionKind::Part)
        .map(|(key, _)| *key);
    let design_key = match existing {
        Some(key) => key,
        None => {
            let key = RevisionId::generate();
            ops.push(DocOp::Define {
                key,
                definition: part_definition(design, BTreeMap::new()),
            });
            key
        }
    };
    let slot = SlotId::generate();
    let added = Slot {
        definition: design_key,
        pose: Pose::at(at).turned_to(about_z(turn)),
        parent: None,
    };
    let revision = RevisionId::generate();
    match assembly(doc)? {
        Some(placement) => {
            let placed = doc
                .placements
                .get(&placement)
                .ok_or("the assembly's placement is gone")?;
            let old = doc
                .definitions
                .get(&placed.definition)
                .ok_or("the assembly's design is gone")?;
            if old.slots.len() >= MAX_OCCURRENCES {
                return Err(format!("an assembly holds at most {MAX_OCCURRENCES} occurrences"));
            }
            let mut slots = old.slots.clone();
            slots.insert(slot, added);
            ops.push(DocOp::Define {
                key: revision,
                definition: Definition {
                    slots,
                    ..old.clone()
                },
            });
            let mut moved = placed.clone();
            moved.definition = revision;
            ops.push(DocOp::Remove {
                slot: placement,
                was: placed.clone(),
            });
            ops.push(DocOp::Place {
                slot: placement,
                placement: moved,
            });
            let shared = doc
                .placements
                .iter()
                .any(|(s, p)| *s != placement && p.definition == placed.definition)
                || doc
                    .definitions
                    .values()
                    .any(|d| d.slots.values().any(|s| s.definition == placed.definition));
            if !shared {
                ops.push(DocOp::Undefine {
                    key: placed.definition,
                    was: old.clone(),
                });
            }
        }
        None => {
            ops.push(DocOp::Define {
                key: revision,
                definition: part_definition(ASSEMBLY, BTreeMap::from([(slot, added)])),
            });
            ops.push(DocOp::Place {
                slot: SlotId::generate(),
                placement: Placement::new(revision, Pose::IDENTITY),
            });
        }
    }
    // Refused here exactly as the journal would refuse it.
    let mut probe = doc.clone();
    for op in &ops {
        op.apply(&mut probe).map_err(|e| e.to_string())?;
    }
    Ok((ops, slot))
}

/// What a joint's travel is in: the solver's metres or degrees, shown in millimetres or degrees.
pub(crate) fn shown_unit(kind: MateKind) -> &'static str {
    match kind {
        MateKind::Revolute => "°",
        _ => "mm",
    }
}

/// A shown travel (mm or degrees) in the solver's quantity.
pub(crate) fn solver_value(kind: MateKind, shown: f64) -> f64 {
    match kind {
        MateKind::Revolute => shown,
        _ => shown / 1e3,
    }
}

/// A solver travel (metres or degrees) as shown.
pub(crate) fn shown_value(kind: MateKind, value: f64) -> f64 {
    match kind {
        MateKind::Revolute => value,
        _ => value * 1e3,
    }
}

/// A face of a block, by the axis it is normal to and the side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) axis: usize,
    pub(crate) positive: bool,
}

impl Face {
    pub(crate) fn word(self) -> &'static str {
        match (self.axis, self.positive) {
            (0, false) => "-x",
            (0, true) => "+x",
            (1, false) => "-y",
            (1, true) => "+y",
            (_, false) => "bottom",
            (_, true) => "top",
        }
    }

    fn sign(self) -> f64 {
        if self.positive { 1.0 } else { -1.0 }
    }
}

/// A face picked in the view: the occurrence, the block, the face and where the ray met it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub(crate) slot: SlotId,
    pub(crate) number: usize,
    pub(crate) design: String,
    pub(crate) block: usize,
    pub(crate) block_name: String,
    pub(crate) face: Face,
    pub(crate) point_mm: V3,
}

impl Pick {
    pub(crate) fn text(&self) -> String {
        format!(
            "occurrence {} ({}) {} {} at ({}, {}, {}) mm",
            self.number,
            self.design,
            self.block_name,
            self.face.word(),
            mm(self.point_mm[0]),
            mm(self.point_mm[1]),
            mm(self.point_mm[2])
        )
    }
}

/// A length as shown, to the micrometre.
pub(crate) fn mm(value: f64) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The rotation whose columns are the right-handed unit axes `x`, `y`, `z`.
fn rotation_of(x: V3, y: V3, z: V3) -> Rotation {
    let (m00, m11, m22) = (x[0], y[1], z[2]);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(y[2] - z[1]) / s, (z[0] - x[2]) / s, (x[1] - y[0]) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [0.25 * s, (y[0] + x[1]) / s, (z[0] + x[2]) / s, (y[2] - z[1]) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(y[0] + x[1]) / s, 0.25 * s, (z[1] + y[2]) / s, (z[0] - x[2]) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(z[0] + x[2]) / s, (z[1] + y[2]) / s, 0.25 * s, (x[1] - y[0]) / s]
    };
    normalized(q)
}

/// The frame a picked face gives its side of a mate, in the occurrence's own frame (metres): at
/// the face's centre, its z axis the face's outward normal (`outward`) or pointing into the
/// block. The first face picked keeps its outward normal and the second turns inward, so the two
/// faces meet face to face and a slide along z parts them.
pub(crate) fn face_frame(pick: &Pick, block: &Block, outward: bool) -> Frame {
    let axes = block.axes();
    let normal = scale(axes[pick.face.axis], pick.face.sign());
    let z = if outward { normal } else { scale(normal, -1.0) };
    // In the face's plane: the block's x on a top or bottom face, the occurrence's up on a side.
    let x = if pick.face.axis == 2 { axes[0] } else { axes[2] };
    let y = cross(z, x);
    let centre = add(block.centre, scale(normal, block.half[pick.face.axis]));
    Frame {
        name: Text::from(format!("{} {}", pick.block_name, pick.face.word()).as_str()),
        pose: Pose::at(centre.map(|v| Coordinate::binary(v / 1e3))).turned_to(rotation_of(x, y, z)),
    }
}

/// What `Mate` makes of the two picks: its kind, the joint's limits as typed (millimetres or
/// degrees) and the play across it (millimetres).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MateSpec {
    pub(crate) kind: MateKind,
    pub(crate) limits: Option<(Decimal, Decimal)>,
    pub(crate) play_mm: Decimal,
}

/// A kind by its word.
pub(crate) fn kind(word: &str) -> Result<MateKind, String> {
    let word = word.trim().to_ascii_lowercase();
    MateKind::ALL
        .into_iter()
        .find(|k| k.word() == word)
        .ok_or_else(|| {
            format!(
                "{word:?} is no mate kind: {}",
                MateKind::ALL.map(MateKind::word).join(", ")
            )
        })
}

/// A shown limit (millimetres or degrees) in the solver's quantity, exactly.
fn decimal_in(kind: MateKind, shown: Decimal) -> Result<Decimal, String> {
    match kind {
        MateKind::Revolute => Ok(shown),
        _ => in_metres(shown),
    }
}

/// `Mate`: the two picked faces mated as `spec` says, with the poses the mate solves to, as the
/// ops of one guarded scene edit. A mate already between the two occurrences is replaced.
#[allow(clippy::too_many_arguments)]
pub(crate) fn mate(
    doc: &Document,
    placement: SlotId,
    a: &Pick,
    a_block: &Block,
    b: &Pick,
    b_block: &Block,
    spec: &MateSpec,
) -> Result<Vec<DocOp>, String> {
    if a.slot == b.slot {
        return Err(format!(
            "both faces are on occurrence {}: a mate joins two occurrences",
            a.number
        ));
    }
    let limits = match (spec.kind.travels(), spec.limits) {
        (true, Some((lower, upper))) => {
            if lower.to_f64() > 0.0 || upper.to_f64() < 0.0 || lower.to_f64() > upper.to_f64() {
                return Err(format!(
                    "a {} joint stands at 0 when it is mated: its limits run from at most 0 to at \
                     least 0, lower first, not {lower} to {upper} {}",
                    spec.kind.word(),
                    shown_unit(spec.kind)
                ));
            }
            Limits {
                lower: decimal_in(spec.kind, lower)?,
                upper: decimal_in(spec.kind, upper)?,
            }
        }
        (true, None) => {
            return Err(format!(
                "a {} joint {}: give its lower and upper limits in {}",
                spec.kind.word(),
                spec.kind.permits(),
                shown_unit(spec.kind)
            ));
        }
        (false, Some(_)) => {
            return Err(format!(
                "a {} mate permits {}: leave the joint limits empty",
                spec.kind.word(),
                spec.kind.permits()
            ));
        }
        (false, None) => Limits::NONE,
    };
    if spec.play_mm.to_f64() < 0.0 {
        return Err("the play across a mate is not negative".to_owned());
    }
    let made = Mate {
        a: Attachment {
            path: vec![a.slot],
            frame: face_frame(a, a_block, true),
            envelope: None,
        },
        b: Attachment {
            path: vec![b.slot],
            frame: face_frame(b, b_block, false),
            envelope: None,
        },
        kind: spec.kind,
        tolerance: Tolerance {
            linear: in_metres(spec.play_mm)?,
            angular: Decimal {
                mantissa: 0,
                scale: 0,
            },
        },
        limits,
        ratings: Vec::new(),
    };
    let held = doc
        .placements
        .get(&placement)
        .ok_or("the assembly's placement is gone")?;
    let mut ops = Vec::new();
    let same = held
        .mates
        .iter()
        .find(|m| m.a.path == made.a.path && m.b.path == made.b.path);
    let reversed = held
        .mates
        .iter()
        .find(|m| m.a.path == made.b.path && m.b.path == made.a.path);
    if let Some(old) = reversed {
        ops.push(DocOp::Mate {
            slot: placement,
            from: Some(old.clone()),
            to: None,
        });
    }
    ops.push(DocOp::Mate {
        slot: placement,
        from: same.cloned(),
        to: Some(made),
    });
    let mut probe = doc.clone();
    for op in &ops {
        op.apply(&mut probe).map_err(|e| e.to_string())?;
    }
    // The poses the mates solve to, written beside them so every view and a reopen place the
    // occurrences there.
    let solved = poses(&probe, placement, &Travel::new())?;
    let frame = probe
        .resolve(&Occurrence {
            placement,
            path: Vec::new(),
        })
        .map_err(|e| e.to_string())?
        .pose;
    for m in members(&probe, placement) {
        let here = probe
            .resolve(&Occurrence {
                placement,
                path: vec![m.slot],
            })
            .map_err(|e| e.to_string())?
            .pose;
        let Some(there) = solved.get(&m.slot) else {
            continue;
        };
        if apart(&here, there) <= 1e-12 {
            continue;
        }
        let from = probe.placements.get(&placement).and_then(|p| {
            p.overrides
                .iter()
                .find(|o| o.path == [m.slot])
                .map(|o| o.pose)
        });
        let op = DocOp::Override {
            slot: placement,
            path: vec![m.slot],
            from,
            to: Some(inverse(&frame).compose(there)),
        };
        op.apply(&mut probe).map_err(|e| e.to_string())?;
        ops.push(op);
    }
    Ok(ops)
}

/// How far apart two poses stand: millimetres between origins plus the turn between them.
fn apart(a: &Pose, b: &Pose) -> f64 {
    let (pa, pb) = (a.metres(), b.metres());
    let distance = (0..3).map(|k| (pa[k] - pb[k]).powi(2)).sum::<f64>().sqrt();
    let q = multiply(
        [-a.rotation[0], -a.rotation[1], -a.rotation[2], a.rotation[3]],
        b.rotation,
    );
    distance + (1.0 - q[3].abs()).abs()
}

/// The inverse of a rigid pose.
fn inverse(pose: &Pose) -> Pose {
    let q = pose.rotation;
    let back: Rotation = [-q[0], -q[1], -q[2], q[3]];
    let t = rotate(back, pose.metres());
    Pose::at([-t[0], -t[1], -t[2]].map(Coordinate::binary)).turned_to(normalized(back))
}

/// Each joint's travel, by its mate, in the solver's quantity (metres or degrees).
pub(crate) type Travel = BTreeMap<MateKey, f64>;

/// Where every occurrence stands in the root frame, millimetres and a rotation: solved across the
/// mates from the first occurrence of each mated group, which stays where it is authored, and as
/// authored for an occurrence no mate names. A loop that does not close is refused with its mates.
pub(crate) fn poses(
    doc: &Document,
    placement: SlotId,
    travel: &Travel,
) -> Result<BTreeMap<SlotId, Pose>, String> {
    let all = members(doc, placement);
    let mut out = BTreeMap::new();
    for m in &all {
        let pose = doc
            .resolve(&Occurrence {
                placement,
                path: vec![m.slot],
            })
            .map_err(|e| format!("occurrence {} does not resolve: {e}", m.number))?
            .pose;
        out.insert(m.slot, pose);
    }
    let mates = doc
        .placements
        .get(&placement)
        .map(|p| p.mates.clone())
        .unwrap_or_default();
    let mut solved: BTreeSet<SlotId> = BTreeSet::new();
    for m in &all {
        let named = mates
            .iter()
            .any(|x| x.a.path == [m.slot] || x.b.path == [m.slot]);
        if !named || solved.contains(&m.slot) {
            continue;
        }
        let found = solve::solve(doc, placement, &vec![m.slot], travel).map_err(|e| {
            format!("the mates do not place the assembly: {}", described(doc, placement, &e))
        })?;
        for (path, pose) in found.poses {
            if let [slot] = path.as_slice()
                && solved.insert(*slot)
            {
                out.insert(*slot, pose);
            }
        }
    }
    Ok(out)
}

/// A solve's refusal, its occurrences by number.
fn described(doc: &Document, placement: SlotId, e: &solve::SolveError) -> String {
    let numbers: BTreeMap<SlotId, usize> = members(doc, placement)
        .into_iter()
        .map(|m| (m.slot, m.number))
        .collect();
    let name = |path: &[SlotId]| match path {
        [slot] => numbers
            .get(slot)
            .map_or_else(|| format!("{slot:?}"), |n| format!("occurrence {n}")),
        _ => format!("{path:?}"),
    };
    match e {
        solve::SolveError::Conflict(c) => format!(
            "the mates {} place {} {} mm and {:.4}° apart",
            c.mates
                .iter()
                .map(|(a, b)| format!("{}–{}", name(a.as_slice()), name(b.as_slice())))
                .collect::<Vec<_>>()
                .join(", "),
            name(c.occurrence.as_slice()),
            mm(c.distance_m * 1e3),
            c.angle_deg
        ),
        solve::SolveError::Travel { mate, value } => format!(
            "the joint {}–{} cannot travel to {value}",
            name(mate.0.as_slice()),
            name(mate.1.as_slice())
        ),
        other => other.to_string(),
    }
}

/// A travelling mate: its number among the assembly's mates, its key, kind and limits in the
/// solver's quantity.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Joint {
    pub(crate) number: usize,
    pub(crate) key: MateKey,
    pub(crate) kind: MateKind,
    pub(crate) lower: f64,
    pub(crate) upper: f64,
}

impl Joint {
    /// `value` held within the limits, and which limit held it.
    pub(crate) fn held(&self, value: f64) -> (f64, Option<&'static str>) {
        if value < self.lower {
            (self.lower, Some("lower"))
        } else if value > self.upper {
            (self.upper, Some("upper"))
        } else {
            (value, None)
        }
    }
}

/// The mate numbered `number`, when it is a joint.
pub(crate) fn joint(doc: &Document, placement: SlotId, number: usize) -> Result<Joint, String> {
    let mates = doc
        .placements
        .get(&placement)
        .map(|p| p.mates.clone())
        .unwrap_or_default();
    let m = mates.get(number.wrapping_sub(1)).ok_or_else(|| {
        format!("the assembly has {} mate(s); there is no mate {number}", mates.len())
    })?;
    if !m.kind.travels() {
        return Err(format!(
            "mate {number} is {}: it permits {}, so there is no joint to drag",
            m.kind.word(),
            m.kind.permits()
        ));
    }
    Ok(Joint {
        number,
        key: (m.a.path.clone(), m.b.path.clone()),
        kind: m.kind,
        lower: m.limits.lower.to_f64(),
        upper: m.limits.upper.to_f64(),
    })
}

/// One block of one occurrence where it stands, millimetres.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WorldBox {
    pub(crate) slot: SlotId,
    pub(crate) number: usize,
    pub(crate) design: String,
    pub(crate) block: usize,
    pub(crate) name: String,
    pub(crate) centre: V3,
    pub(crate) axes: [V3; 3],
    pub(crate) half: V3,
    /// When one of its axes stands vertical: its turn about the root z axis and its half sizes
    /// along that turned x, y and z. A box laid on a side or turned over is still such a block;
    /// `None` when it is tilted.
    pub(crate) square: Option<(f64, V3)>,
}

/// A box with axes `axes` and half sizes `half` as an upright block: its turn about z and its
/// half sizes along the turned x, y and z, when one axis stands vertical.
fn squared(axes: &[V3; 3], half: V3) -> Option<(f64, V3)> {
    let up = (0..3).find(|&k| (axes[k][2].abs() - 1.0).abs() <= 1e-9)?;
    let (i, j) = ((up + 1) % 3, (up + 2) % 3);
    let yaw = axes[i][1].atan2(axes[i][0]);
    Some((yaw, [half[i], half[j], half[up]]))
}

impl WorldBox {
    /// The eight corners, corner `i` on the + side of axis `k` where bit `k` of `i` is set.
    pub(crate) fn corners(&self) -> [V3; 8] {
        let mut out = [[0.0; 3]; 8];
        for (i, corner) in out.iter_mut().enumerate() {
            let mut p = self.centre;
            for k in 0..3 {
                let sign = if i & (1 << k) != 0 { 1.0 } else { -1.0 };
                p = add(p, scale(self.axes[k], sign * self.half[k]));
            }
            *corner = p;
        }
        out
    }

    /// Where a ray from `from` along `dir` first enters, and through which face.
    pub(crate) fn entered_by(&self, from: V3, dir: V3) -> Option<(f64, Face)> {
        let o = sub(from, self.centre);
        let (mut near, mut far) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut face = None;
        for k in 0..3 {
            let (p, d) = (dot(o, self.axes[k]), dot(dir, self.axes[k]));
            if d.abs() < 1e-12 {
                if p.abs() > self.half[k] {
                    return None;
                }
                continue;
            }
            let (t1, t2) = ((-self.half[k] - p) / d, (self.half[k] - p) / d);
            let (lo, hi) = if t1 < t2 { (t1, t2) } else { (t2, t1) };
            if lo > near {
                near = lo;
                // Entering on the − face when travelling along +axis.
                face = Some(Face {
                    axis: k,
                    positive: d < 0.0,
                });
            }
            far = far.min(hi);
        }
        if near > far || near <= 0.0 {
            return None;
        }
        face.map(|f| (near, f))
    }
}

/// Every block of every occurrence where `poses` put it.
pub(crate) fn world_boxes(
    members: &[Member],
    poses: &BTreeMap<SlotId, Pose>,
    designs: &BTreeMap<String, Design>,
) -> Vec<WorldBox> {
    let mut out = Vec::new();
    for m in members {
        let (Some(pose), Some(design)) = (poses.get(&m.slot), designs.get(&m.design)) else {
            continue;
        };
        let q = pose.rotation;
        for (i, block) in design.blocks.iter().enumerate() {
            let axes = block.axes().map(|a| rotate(q, a));
            out.push(WorldBox {
                slot: m.slot,
                number: m.number,
                design: m.design.clone(),
                block: i,
                name: block.name.clone(),
                centre: scale(pose.apply(scale(block.centre, 1e-3)), 1e3),
                axes,
                half: block.half,
                square: squared(&axes, block.half),
            });
        }
    }
    out
}

/// The face the ray from `from` along `dir` meets first.
pub(crate) fn pick(boxes: &[WorldBox], from: V3, dir: V3) -> Option<Pick> {
    let (t, face, b) = boxes
        .iter()
        .filter_map(|b| b.entered_by(from, dir).map(|(t, face)| (t, face, b)))
        .min_by(|x, y| x.0.total_cmp(&y.0))?;
    Some(Pick {
        slot: b.slot,
        number: b.number,
        design: b.design.clone(),
        block: b.block,
        block_name: b.name.clone(),
        face,
        point_mm: add(from, scale(dir, t)),
    })
}

/// The first collision along a removal path.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Collision {
    /// How far the moving occurrence had travelled, millimetres.
    pub(crate) travel_mm: f64,
    pub(crate) moving_block: String,
    pub(crate) against: usize,
    pub(crate) against_design: String,
    pub(crate) against_block: String,
    /// The signed gap there (negative: overlap) and its bound.
    pub(crate) gap_mm: f64,
    pub(crate) bound_mm: f64,
    /// A witness point on the moving occurrence and one on the other, in the root frame.
    pub(crate) witness_mm: [V3; 2],
}

/// What `Check removal` found.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Removal {
    pub(crate) moving: usize,
    /// The steps taken, in order: a unit direction and a distance, millimetres.
    pub(crate) steps: Vec<(V3, f64)>,
    pub(crate) first: Option<Collision>,
    /// The least clearance over the whole path against every other occurrence, millimetres.
    pub(crate) minimum_mm: f64,
    /// Its bound: wider than the blocks' own where the path turns.
    pub(crate) minimum_bound_mm: f64,
}

impl Removal {
    /// How far the mover stands from where it started after `travel_mm` along the steps.
    pub(crate) fn shift_at(&self, travel_mm: f64) -> V3 {
        let mut at = [0.0; 3];
        let mut left = travel_mm.max(0.0);
        for (d, distance) in &self.steps {
            let go = left.min(*distance);
            at = add(at, scale(*d, go));
            left -= go;
            if left <= 0.0 {
                break;
            }
        }
        at
    }
}

fn turned(p: [f64; 2], angle: f64) -> [f64; 2] {
    let (s, c) = angle.sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

/// The most steps one removal takes.
pub(crate) const MAX_STEPS: usize = 16;

/// Carries occurrence `moving` along `steps` (a direction, any length but not zero, and a
/// distance in millimetres, in order) from where it stands, past every block of every other
/// occurrence: the first collision and the least clearance. A tilted block is refused by name:
/// the interference check carries upright blocks.
pub(crate) fn removal(
    boxes: &[WorldBox],
    moving: usize,
    steps: &[(V3, f64)],
) -> Result<Removal, String> {
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(format!("a removal takes 1 to {MAX_STEPS} steps"));
    }
    let mut unit = Vec::with_capacity(steps.len());
    for (direction, distance_mm) in steps {
        let length = dot(*direction, *direction).sqrt();
        if !length.is_finite() || length < 1e-12 {
            return Err("a removal step runs along a direction that is not zero".to_owned());
        }
        if distance_mm.is_nan() || *distance_mm <= 0.0 || *distance_mm > MAX_MM {
            return Err(format!("a removal step runs above 0 and at most {MAX_MM} mm"));
        }
        unit.push((scale(*direction, 1.0 / length), *distance_mm));
    }
    let (mine, others): (Vec<&WorldBox>, Vec<&WorldBox>) =
        boxes.iter().partition(|b| b.number == moving);
    if mine.is_empty() {
        return Err(format!("occurrence {moving} has nothing to move"));
    }
    if others.is_empty() {
        return Err("nothing else stands in the assembly to collide with".to_owned());
    }
    let upright = |b: &WorldBox| {
        b.square.ok_or_else(|| {
            format!(
                "occurrence {} {} is tilted: the removal check carries upright blocks",
                b.number, b.name
            )
        })
    };
    // Where the mover's origin stands after each step, from where it starts.
    let mut corners = vec![[0.0; 3]];
    for (d, distance) in &unit {
        let last = corners[corners.len() - 1];
        corners.push(add(last, scale(*d, *distance)));
    }
    let mut first: Option<Collision> = None;
    let mut minimum = f64::INFINITY;
    let mut minimum_bound = 0.0;
    for m in &mine {
        let (ym, mh) = upright(m)?;
        for o in &others {
            let (yo, oh) = upright(o)?;
            // In the obstacle's own turned frame, where it stands square.
            let back = |p: V3| {
                let xy = turned([p[0], p[1]], -yo);
                [xy[0], xy[1], p[2]]
            };
            let a = Body::box_mm(vec![m.slot], [0.0, 0.0, m.centre[2]], scale(mh, 2.0));
            let b = Body::box_mm(vec![o.slot], back(o.centre), scale(oh, 2.0));
            let path: Vec<Transform> = corners
                .iter()
                .map(|c| {
                    let xy = back([m.centre[0] + c[0], m.centre[1] + c[1], 0.0]);
                    Transform {
                        yaw_rad: ym - yo,
                        offset_mm: [xy[0], xy[1], c[2]],
                    }
                })
                .collect();
            let found = interference::along_path(&a, &b, &path, -OVERLAP_MM);
            if found.minimum.gap_mm < minimum {
                minimum = found.minimum.gap_mm;
                minimum_bound = found.minimum.bound_mm;
            }
            let (Some(travel), Some((_, hit))) = (found.travel_mm, found.first_collision) else {
                continue;
            };
            if first.as_ref().is_some_and(|f| f.travel_mm <= travel) {
                continue;
            }
            let forth = |p: V3| {
                let xy = turned([p[0], p[1]], yo);
                [xy[0], xy[1], p[2]]
            };
            first = Some(Collision {
                travel_mm: travel,
                moving_block: m.name.clone(),
                against: o.number,
                against_design: o.design.clone(),
                against_block: o.name.clone(),
                gap_mm: hit.gap_mm,
                bound_mm: hit.bound_mm,
                witness_mm: [forth(hit.witness[0].point_mm), forth(hit.witness[1].point_mm)],
            });
        }
    }
    Ok(Removal {
        moving,
        steps: unit,
        first,
        minimum_mm: minimum,
        minimum_bound_mm: minimum_bound,
    })
}

/// A removal as a builder reads it.
pub(crate) fn removal_text(r: &Removal) -> String {
    let steps = r
        .steps
        .iter()
        .map(|(d, distance)| {
            format!(
                "({}, {}, {}) for {} mm",
                mm(d[0]),
                mm(d[1]),
                mm(d[2]),
                mm(*distance)
            )
        })
        .collect::<Vec<_>>()
        .join(", then ");
    let path = format!("occurrence {} along {steps}", r.moving);
    match &r.first {
        None if mm(r.minimum_bound_mm) == "0" => format!(
            "{path}: no collision; least clearance {} mm",
            mm(r.minimum_mm)
        ),
        None => format!(
            "{path}: no collision; least clearance {} mm (± {} mm)",
            mm(r.minimum_mm),
            mm(r.minimum_bound_mm)
        ),
        Some(c) if c.travel_mm <= 0.0 => format!(
            "{path}: its {} already overlaps occurrence {} ({}) {} by {} mm (± {} mm) where it \
             stands",
            c.moving_block,
            c.against,
            c.against_design,
            c.against_block,
            mm(-c.gap_mm),
            mm(c.bound_mm)
        ),
        Some(c) => format!(
            "{path}: first collision after {} mm of travel (± {} mm), its {} against occurrence {} \
             ({}) {}, witnesses ({}, {}, {}) and ({}, {}, {}) mm",
            mm(c.travel_mm),
            mm(c.bound_mm),
            c.moving_block,
            c.against,
            c.against_design,
            c.against_block,
            mm(c.witness_mm[0][0]),
            mm(c.witness_mm[0][1]),
            mm(c.witness_mm[0][2]),
            mm(c.witness_mm[1][0]),
            mm(c.witness_mm[1][1]),
            mm(c.witness_mm[1][2])
        ),
    }
}
