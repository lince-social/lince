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
//! history's closed-form extent; a board is the accepted frame 11 reads once for 05, 12 and 19
//! ([`lince_ecad::kicad::frame::frame`]): boxed over its outline, each drilled hole an axis to
//! pick, and a body over each placement's pads, turned and faced as the placement is.
//! Every dimension no source states is listed in [`Design::assumed`].
//!
//! **Removal is solved, not sampled.** [`removal`] carries each block of the moving occurrence
//! along a straight path past every block of every other occurrence with
//! [`lince_world::interference::along_path`], in the obstacle's own turned frame so a block
//! turned about z is checked exactly, and reports the first overlap with its witnesses keyed to
//! both occurrences. Touching is not a collision; overlapping by more than [`OVERLAP_MM`] is.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use lince_ailuros_project::board_measurements::{self, Height, Measurements};
use lince_ailuros_project::session::Session;
use lince_ecad::kicad::Side;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::footprint::{DrillHole, PadKind};
use lince_ecad::kicad::frame as board_frame;
use lince_scene::doc::mount::{Attachment, Frame, Limits, Mate, MateKind, Tolerance};
use lince_scene::doc::solve::{self, MateKey};
use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, DocOp, Document, MAX_SCALE, Occurrence,
    Placement, Pose, Rotation, Slot, multiply, normalized, rotate,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_world::cad::history as cad;
use lince_world::interference::{
    self, Body, Transform,
    spatial::{self, Geometry},
};

/// A point or a direction, millimetres where it is a point.
pub(crate) type V3 = [f64; 3];

/// The design the assembly itself is: its slots are the occurrences.
pub(crate) const ASSEMBLY: &str = "assembly";
/// The design that is the workbench's envelope: its board and the bodies seated on it.
pub(crate) const BENCH: &str = "bench";
/// What a subassembly's design is named: this prefix and the name it was given.
pub(crate) const SUBASSEMBLY: &str = "subassembly:";
/// How deep subassemblies nest inside one another.
pub(crate) const MAX_NESTING: usize = 8;
/// The longest subassembly name, characters.
const MAX_NAME: usize = 64;
const MECHANICAL: &str = "mechanical/";
const ELECTRONICS: &str = "electronics/";
/// Fallback dimensions only where neither a stack nor a measurement states them.
const BOARD_MM: f64 = 1.6;
/// Display height when there is no measurement or footprint height.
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
    /// What it is: `board`, a part reference, `body`; inside a subassembly, prefixed with the
    /// design it comes from.
    pub(crate) name: String,
    pub(crate) centre: V3,
    pub(crate) half: V3,
    /// How it is turned in the occurrence's frame: about z for a design's own block, any way for
    /// one a subassembly holds turned over.
    pub(crate) rotation: Rotation,
    /// Board outlines, holes and rule areas relative to the block centre.
    pub(crate) path: Vec<SlotId>,
    pub(crate) geometry: Geometry,
    pub(crate) contours: Arc<[super::boards::Contour]>,
}

impl Block {
    /// A block turned `yaw` radians about the occurrence's z axis.
    pub(crate) fn upright(name: &str, centre: V3, half: V3, yaw: f64) -> Block {
        let half_turn = yaw / 2.0;
        Block {
            name: name.to_owned(),
            centre,
            half,
            rotation: [0.0, 0.0, half_turn.sin(), half_turn.cos()],
            path: Vec::new(),
            geometry: Geometry::Box,
            contours: Arc::default(),
        }
    }

    /// Its three axes in the occurrence's frame.
    pub(crate) fn axes(&self) -> [V3; 3] {
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a| rotate(self.rotation, a))
    }
}

/// A hole drilled through a board, in the occurrence's own frame: an axis a mate may take.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bore {
    /// `J1.2`, `H1 hole`, `via <uuid>`, as the board frame names it.
    pub(crate) name: String,
    /// Its centre in the board's plane, millimetres.
    pub(crate) at: [f64; 2],
    /// A round hole's diameter, or a slot's width and length.
    pub(crate) diameter_mm: f64,
    pub(crate) slot_mm: Option<[f64; 2]>,
    pub(crate) angle_rad: f64,
    pub(crate) plated: bool,
}

impl Bore {
    fn size(&self) -> String {
        match self.slot_mm {
            None => format!("Ø{} mm", mm(self.diameter_mm)),
            Some([a, b]) => format!("slot {} × {} mm", mm(a), mm(b)),
        }
    }
    /// Transform a pick into the drill frame and measure its distance from the slot spine.
    pub(super) fn holds(&self, p: [f64; 2]) -> bool {
        let [x, y] = turned([p[0] - self.at[0], p[1] - self.at[1]], -self.angle_rad);
        let r = self.diameter_mm / 2.;
        let [dx, dy] = self.slot_mm.unwrap_or([self.diameter_mm; 2]).map(|d| d / 2. - r);
        (x.abs() - dx).max(0.).hypot((y.abs() - dy).max(0.)) <= r
    }

    pub(super) fn rim(&self, angle: f64) -> [f64; 2] {
        let (sin, cos) = angle.sin_cos();
        let r = self.diameter_mm / 2.;
        let [w, h] = self.slot_mm.unwrap_or([self.diameter_mm; 2]);
        let [x, y] = turned([
            cos * r + cos.signum() * (w / 2. - r),
            sin * r + sin.signum() * (h / 2. - r),
        ], self.angle_rad);
        [self.at[0] + x, self.at[1] + y]
    }
}

/// What a design is made of in the assembly.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Design {
    pub(crate) key: String,
    pub(crate) blocks: Vec<Block>,
    /// The holes through its first block, when it is a board; none for any other design.
    pub(crate) holes: Vec<Bore>,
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
    if key.starts_with(SUBASSEMBLY) {
        let mut leaf = |inner: &str| design(project, turn, session, inner);
        return subassembly_design(session.scene(), key, &mut leaf, 0);
    }
    let what = || {
        format!(
            "{key:?} is no design: a design is {BENCH} (the workbench's envelope), a part \
             mechanical/<name>.json, a board electronics/<name>.kicad_pcb or a \
             {SUBASSEMBLY}<name>"
        )
    };
    let part = key.starts_with(MECHANICAL)
        && key.ends_with(".json")
        && !lince_world::cad::exchange::is_record(key);
    let board = key.starts_with(ELECTRONICS) && key.ends_with(".kicad_pcb");
    if board {
        let measured = Measurements::read(session.bytes_of(board_measurements::PATH))
            .map_err(|e| e.to_string())?;
        // Once present, a broken board must be repaired, never hidden by the earlier box.
        return match session.bytes_of(key) {
            Some(bytes) => match measured.heights.get(key) {
                Some(heights) => board_with_heights(key, bytes, Some(heights)),
                None => board_design(key, bytes),
            },
            None => {
                let envelope = measured
                    .envelopes
                    .get(key)
                    .ok_or_else(|| format!("the project holds no {key} or measured envelope"))?;
                let mut block = Block::upright(
                    "measured board",
                    scale(add(envelope.min_mm, envelope.max_mm), 0.5),
                    scale(sub(envelope.max_mm, envelope.min_mm), 0.5),
                    0.0,
                );
                block.geometry = Geometry::Envelope;
                Ok(Design {
                    key: key.to_owned(),
                    blocks: vec![block],
                    holes: Vec::new(),
                    assumed: vec![format!(
                        "measured envelope from {} · layout pending",
                        envelope.source
                    )],
                })
            }
        };
    }
    if !part {
        return Err(what());
    }
    let bytes = session
        .sources()
        .get(key)
        .map(|staged| staged.bytes.clone())
        .ok_or_else(|| format!("the project holds no {key}"))?;
    let record = lince_world::cad::exchange::part_of(key)
        .map(lince_world::cad::exchange::record_path)
        .and_then(|path| session.sources().get(&path).map(|s| s.bytes.clone()));
    let mut part = part_design_with(key, &bytes, record.as_deref())?;
    match super::super::part::materials::layups::active(session, key) {
        Ok(stacks) => for (scope, layers) in stacks {
            if let Some(last) = layers.last() {
                let thickness = last.z_mm[1];
                let height = 2. * part.blocks[0].half[2];
                if !scope.starts_with("region:") && (height - thickness).abs() > 1e-6 {
                    part.assumed.push(format!(
                        "Review {key}#{scope} · layup {thickness:.4} mm differs from the accepted envelope {height:.4} mm. Contact uses the drawing"
                    ));
                }
            }
        },
        Err(why) => part.assumed.push(format!("Review material coverage · {why}")),
    }
    Ok(part)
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
                (p.starts_with(MECHANICAL)
                    && p.ends_with(".json")
                    && !lince_world::cad::exchange::is_record(p))
                    || (p.starts_with(ELECTRONICS) && p.ends_with(".kicad_pcb"))
            })
            .cloned(),
    );
    if let Ok(measured) = Measurements::read(session.bytes_of(board_measurements::PATH)) {
        keys.extend(
            measured
                .envelopes
                .into_keys()
                .filter(|key| session.bytes_of(key).is_none()),
        );
    }
    let subassemblies: BTreeSet<String> = session
        .scene()
        .definitions
        .values()
        .filter(|d| d.name.starts_with(SUBASSEMBLY))
        .map(|d| d.name.to_string())
        .collect();
    keys.extend(subassemblies);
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
        blocks.push(Block::upright(
            "board",
            slab.cuboid.center,
            slab.cuboid.half,
            slab.cuboid.yaw,
        ));
        if let Some(block) = blocks.last_mut() {
            block.geometry = Geometry::Preview;
        }
        assumed.push(format!("board: {}", slab.assumed));
    }
    for body in &bench.bodies {
        blocks.push(Block::upright(
            &body.part,
            body.cuboid.center,
            body.cuboid.half,
            body.cuboid.yaw,
        ));
        if let Some(block) = blocks.last_mut() {
            block.geometry = if body.assumed.is_empty() { Geometry::Envelope } else { Geometry::Preview };
        }
        assumed.extend(body.assumed.iter().map(|a| format!("{}: {a}", body.part)));
    }
    if blocks.is_empty() {
        return Err("the workbench has no board yet: add a protoboard first".to_owned());
    }
    Ok(Design {
        key: BENCH.to_owned(),
        blocks,
        holes: Vec::new(),
        assumed,
    })
}

/// A part, by the extent of its closed form, in its assembly frame.
pub(crate) fn part_design(key: &str, bytes: &[u8]) -> Result<Design, String> {
    part_design_with(key, bytes, None)
}

/// [`part_design`], or, for a part with no closed form, by the extent the solid kernel measured
/// in its record (`mechanical/<part>.solid.json`, 04's exchange) when that record is of the
/// revision the project holds now. A record of an earlier revision is refused by name.
pub(crate) fn part_design_with(
    key: &str,
    bytes: &[u8],
    record: Option<&[u8]>,
) -> Result<Design, String> {
    let history =
        cad::from_json(bytes).map_err(|e| format!("{key} is not a part's feature history: {e}"))?;
    let built = cad::rebuild(&history)
        .map_err(|failures| format!("{key} does not rebuild: {}", cad::describe(&failures)))?;
    let closed = !(built.solid.volume_mm3.is_nan() || built.solid.volume_mm3 <= 0.0);
    let e = match (closed, record) {
        (true, _) => built.solid.extent_mm,
        (false, Some(record)) => {
            let record = lince_world::cad::exchange::Record::from_json(record)?;
            record.at(&history.revision())?.extent()
        }
        (false, None) => {
            return Err(format!(
                "{key} has no closed form here: only a plain plate is measured without the solid \
                 kernel (04); export its STEP to record the kernel's measures"
            ));
        }
    };
    // In the part's assembly frame: its datum placement applied, as every other view places it.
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
    let mut body = Block::upright("body", centre, half, 0.);
    body.geometry = Geometry::from_program(&built.program, sub(centre, built.offset_mm));
    // A closed-form rectangular extrusion is the box itself. No tessellation or
    // kernel tolerance is involved in its analytic planes.
    if closed && !finished && matches!(&body.geometry, Geometry::Profile { .. })
        && !body.geometry.needs_profile_sweep(half)
    {
        body.geometry = Geometry::Box;
    }
    match &body.geometry {
        Geometry::Cells { parts, error_mm } => assumed.push(format!(
            "{key}: accepted profile and holes · {} solid cells · chord and model error ±{error_mm:.6} mm",
            parts.len()
        )),
        Geometry::Profile { error_mm, .. } => assumed.push(format!(
            "{key}: accepted convex extrusion · chord and model error ±{error_mm:.6} mm"
        )),
        Geometry::Envelope => assumed.push(format!(
            "{key}: outer envelope only. Review holes, finishes and cuts before deciding contact"
        )),
        _ => {}
    }
    Ok(Design {
        key: key.to_owned(),
        blocks: vec![body],
        holes: Vec::new(),
        assumed,
    })
}

/// A board, from the accepted frame 11 reads once for the assembly, power and manufacturing
/// ([`board_frame::frame`]), in the board's assembly frame: x right, y up the page (the file's y
/// turned), z out of the top face.
///
/// - **Shape.** One block over the accepted outline, arcs and circles included; a board whose
///   `Edge.Cuts` does not close is refused as 11 refuses it. Cutouts and through bores refine its clearance.
/// - **Holes.** Each hole on the board is a [`Bore`] a pick may take as its axis.
/// - **Placements.** A body over each placement's pads, turned by the placement's angle and on
///   its face; unplated holes are no pads, so a mounting hole has no body.
pub(crate) fn board_design(key: &str, bytes: &[u8]) -> Result<Design, String> {
    board_with_heights(key, bytes, None)
}

fn board_with_heights(
    key: &str,
    bytes: &[u8],
    heights: Option<&BTreeMap<String, Height>>,
) -> Result<Design, String> {
    let name = key.strip_prefix(ELECTRONICS).unwrap_or(key);
    let board = BoardFile::parse(name, bytes).map_err(|e| format!("{key} does not read: {e}"))?;
    let frame = board_frame::frame(&board).map_err(|e| format!("{key} has no accepted outline: {e}"))?;
    let at = |p: [i64; 2]| [p[0] as f64 / 1e6, -(p[1] as f64) / 1e6];
    let outline: Vec<[f64; 2]> = frame.outline.points.iter().copied().map(at).collect();
    let Some((lo, hi)) = extent(&outline) else {
        return Err(format!("{key}'s outline encloses no area"));
    };
    let (thickness, basis) = super::boards::thickness(&board, BOARD_MM)?;
    let mut blocks = vec![Block::upright(
        "board",
        [
            (lo[0] + hi[0]) / 2.0,
            (lo[1] + hi[1]) / 2.0,
            -thickness / 2.0,
        ],
        [
            (hi[0] - lo[0]) / 2.0,
            (hi[1] - lo[1]) / 2.0,
            thickness / 2.0,
        ],
        0.0,
    )];
    let mut assumed = vec![format!(
        "board: {thickness} mm thick ({basis}), accepted outline"
    )];
    if !frame.cutouts.is_empty() {
        assumed.push(format!(
            "board: {} cutout(s)",
            frame.cutouts.len()
        ));
    }
    let mut holes = Vec::new();
    for hole in &frame.holes {
        if !frame.on_board(hole.at) {
            assumed.push(format!(
                "board: {} lies off the board or in a cutout, so it is no axis",
                hole.name
            ));
            continue;
        }
        if matches!(&hole.of, board_frame::HoleOf::Via(_))
            && !(hole.layers.iter().any(|l| l == "F.Cu") && hole.layers.iter().any(|l| l == "B.Cu"))
        {
            assumed.push(format!("board: {} is not a through hole. Excluded from axes", hole.name));
            continue;
        }
        let (diameter_mm, slot_mm) = match hole.hole {
            DrillHole::Circle(d) => (d as f64 / 1e6, None),
            DrillHole::Oval([a, b]) => {
                let (a, b) = (a as f64 / 1e6, b as f64 / 1e6);
                (a.min(b), Some([a, b]))
            }
        };
        holes.push(Bore {
            name: hole.name.clone(),
            at: at(hole.at),
            diameter_mm,
            slot_mm,
            angle_rad: (f64::from(hole.rotation_mdeg) / 1e3).to_radians(),
            plated: hole.plated,
        });
    }
    let assumed_thickness = basis == "assumed";
    blocks[0].contours = super::boards::contours(&board, &frame, &holes, blocks[0].centre);
    // The accepted board frame is polygonal. The only additional chord error
    // comes from representing a slot or drill with 32 points on its rounded ends.
    let geometry = if assumed_thickness {
        Geometry::Preview
    } else {
        let rings: Vec<_> = blocks[0].contours.iter()
            .filter(|c| !c.keepout && c.points.first().is_some_and(|p| p[2] > 0.))
            .map(|c| c.points.iter().map(|p| [p[0], p[1]]).collect()).collect();
        let radius = holes.iter().map(|h| h.diameter_mm / 2.).fold(0., f64::max);
        let chord = radius * (1. - (std::f64::consts::PI / 32.).cos());
        Geometry::board(&rings, thickness / 2., chord + board_frame::JOIN_TOLERANCE as f64 / 1e6)
    };
    assumed.push(match &geometry {
        Geometry::Cells { error_mm, .. } => format!(
            "board: cutouts and through holes included · accepted frame ±{error_mm:.6} mm"
        ),
        Geometry::Envelope => "board: outer envelope only. Review close pairs at holes and edges".into(),
        _ => "board: preview only. Set the stack thickness in Board".into(),
    });
    blocks[0].geometry = geometry;
    for placement in board.placements() {
        // The frame's seat gives the placement's face and angle, as 12 and 19 read them.
        let Some(seat) = frame.seats.iter().find(|s| s.uuid == placement.uuid) else {
            continue;
        };
        let axes = lince_ecad::routing::AssemblyFrame {
            origin_nm: [0, 0],
            stack_nm: (thickness * 1e6).round() as i64,
        };
        let attachment = lince_ecad::kicad::finished::attachment(&axes, placement);
        let anchor = attachment.at.map(|v| v as f64 / 1e6);
        let yaw = (f64::from(attachment.angle) / 1000.0).to_radians();
        let (sin, cos) = yaw.sin_cos();
        // Each pad in the placement's own turned frame, so the body is turned with it. An
        // unplated hole is mechanical, no part's pad: a mounting hole has no body over it.
        let mut corners = Vec::new();
        for pad in placement
            .footprint
            .pads
            .iter()
            .filter(|pad| pad.kind != PadKind::NpThruHole)
        {
            let c = at(lince_ecad::kicad::finished::land(placement, pad));
            let d = [c[0] - anchor[0], c[1] - anchor[1]];
            let local = [cos * d[0] + sin * d[1], -sin * d[0] + cos * d[1]];
            let r = pad.size[0].max(pad.size[1]) as f64 / 2e6;
            corners.push([local[0] - r, local[1] - r]);
            corners.push([local[0] + r, local[1] + r]);
        }
        let measured = heights.and_then(|h| h.get(&seat.uuid));
        let bounds = measured.and_then(|h| h.bounds_mm);
        let Some((lo, hi)) = bounds.map(|[lo, hi]| (lo, hi)).or_else(|| extent(&corners)) else {
            continue;
        };
        let label = seat.reference.clone().unwrap_or_else(|| seat.uuid.clone());
        let (height, source) =
            super::boards::height(placement, measured, BODY_MM)?;
        let z = anchor[2] + attachment.axes[2][2] * height / 2.0;
        let middle = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let mut body = Block::upright(
            &label,
            [
                anchor[0] + cos * middle[0] - sin * middle[1],
                anchor[1] + sin * middle[0] + cos * middle[1],
                z,
            ],
            [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0, height / 2.0],
            yaw,
        );
        let extent = if bounds.is_none() {
            "pad extent only, measure body bounds"
        } else if assumed_thickness && seat.side == Side::Back {
            "measured bounds, back face position assumed"
        } else {
            "measured body envelope"
        };
        body.geometry = if bounds.is_some() && !(assumed_thickness && seat.side == Side::Back) {
            Geometry::Envelope
        } else {
            Geometry::Preview
        };
        blocks.push(body);
        assumed.push(format!(
            "{label} · {height} mm high ({source}), {extent} · attachment {anchor:.6?} mm · x {:?} · outward {:?}",
            attachment.axes[0], attachment.axes[2]
        ));
    }
    Ok(Design {
        key: key.to_owned(),
        blocks,
        holes,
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

/// The one definition of the subassembly `key`, or why there is none.
pub(crate) fn sub_definition<'a>(
    doc: &'a Document,
    key: &str,
) -> Result<(RevisionId, &'a Definition), String> {
    let found: Vec<(RevisionId, &Definition)> = doc
        .definitions
        .iter()
        .filter(|(_, d)| &*d.name == key && !d.slots.is_empty())
        .map(|(k, d)| (*k, d))
        .collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("the assembly has no {key}: press Make subassembly first")),
        many => Err(format!("{} designs are named {key}; a subassembly is one", many.len())),
    }
}

/// A subassembly as one design: the blocks of every occurrence it holds, where it holds them in
/// its own frame, each named after the design it comes from. `leaf` builds a design that is not
/// a subassembly; one inside is expanded the same way, at most [`MAX_NESTING`] deep.
pub(crate) fn subassembly_design(
    doc: &Document,
    key: &str,
    leaf: &mut dyn FnMut(&str) -> Result<Design, String>,
    depth: usize,
) -> Result<Design, String> {
    if depth >= MAX_NESTING {
        return Err(format!("subassemblies nest at most {MAX_NESTING} deep"));
    }
    let (_, definition) = sub_definition(doc, key)?;
    let mut blocks = Vec::new();
    let mut assumed: Vec<String> = Vec::new();
    for (child, slot) in &definition.slots {
        let inner = doc
            .definitions
            .get(&slot.definition)
            .map(|d| d.name.to_string())
            .ok_or_else(|| format!("{key} holds a design that is gone"))?;
        if (slot.pose.scale - 1.0).abs() > 1e-12 {
            return Err(format!("{key} holds {inner} scaled: a subassembly is rigid"));
        }
        let made = if inner.starts_with(SUBASSEMBLY) {
            subassembly_design(doc, &inner, leaf, depth + 1)?
        } else {
            leaf(&inner).map_err(|why| format!("{key} holds {inner}: {why}"))?
        };
        let pose = slot.pose;
        for b in made.blocks {
            blocks.push(Block {
                name: format!("{inner} {}", b.name),
                centre: scale(pose.apply(scale(b.centre, 1e-3)), 1e3),
                half: b.half,
                rotation: normalized(multiply(pose.rotation, b.rotation)),
                path: std::iter::once(*child).chain(b.path).collect(),
                geometry: b.geometry,
                contours: b.contours,
            });
        }
        for a in made.assumed {
            if !assumed.contains(&a) {
                assumed.push(a);
            }
        }
    }
    // A board's holes stay its own: a subassembly's axes are its occurrences' edges and frames.
    Ok(Design {
        key: key.to_owned(),
        blocks,
        holes: Vec::new(),
        assumed,
    })
}

/// `Make subassembly`: the occurrences numbered `numbers` become one subassembly named `name`,
/// as the ops of one guarded scene edit, and the slot of its occurrence. Nothing moves: each
/// keeps the pose it stands at (its mate's override included) inside the subassembly, which
/// stands at the assembly's origin. A subassembly is rigid. A fixed or keyed mate between two
/// of its occurrences is absorbed, since it holds them where they stand; a joint between them is
/// refused. A mate from one of them to an occurrence outside is kept, its frame carried into
/// the subassembly's frame, so the solve places the assembly as before.
pub(crate) fn make_subassembly(
    doc: &Document,
    placement: SlotId,
    name: &str,
    numbers: &[usize],
) -> Result<(Vec<DocOp>, SlotId), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("a subassembly is named with 1 to {MAX_NAME} characters"));
    }
    let key = format!("{SUBASSEMBLY}{name}");
    if doc.definitions.values().any(|d| *d.name == *key) {
        return Err(format!("the assembly already has {key}: choose another name"));
    }
    let all = members(doc, placement);
    let mut chosen: Vec<&Member> = Vec::new();
    for n in numbers {
        let m = all
            .iter()
            .find(|m| m.number == *n)
            .ok_or_else(|| format!("the assembly has no occurrence {n}"))?;
        if chosen.iter().any(|c| c.number == *n) {
            return Err(format!("occurrence {n} is named twice"));
        }
        chosen.push(m);
    }
    if chosen.is_empty() {
        return Err("name the occurrences it holds, such as 2, 3".to_owned());
    }
    let inside = |path: &[SlotId]| path.first().is_some_and(|s| chosen.iter().any(|c| c.slot == *s));
    let placed = doc
        .placements
        .get(&placement)
        .ok_or("the assembly's placement is gone")?;
    let old = doc
        .definitions
        .get(&placed.definition)
        .ok_or("the assembly's design is gone")?;
    if old.slots.values().any(|s| s.parent.is_some()) {
        return Err("an occurrence of the assembly is posed in another's frame".to_owned());
    }
    if placed.hidden.iter().any(|p| inside(p)) || placed.behaviors.iter().any(|b| inside(&b.path)) {
        return Err(
            "an occurrence chosen is hidden or selects a behavior model here; clear that first"
                .to_owned(),
        );
    }
    let sub_slot = SlotId::generate();
    // Each chosen occurrence inside the subassembly, where it stands in the assembly's frame.
    let mut slots = BTreeMap::new();
    let mut inner_pose: BTreeMap<SlotId, Pose> = BTreeMap::new();
    for c in &chosen {
        let resolved = doc
            .resolve(&Occurrence {
                placement,
                path: vec![c.slot],
            })
            .map_err(|e| format!("occurrence {} does not resolve: {e}", c.number))?;
        inner_pose.insert(c.slot, resolved.own);
        slots.insert(
            SlotId::generate(),
            Slot {
                definition: resolved.definition,
                pose: resolved.own,
                parent: None,
            },
        );
    }
    let numbered: BTreeMap<SlotId, usize> = all.iter().map(|m| (m.slot, m.number)).collect();
    let mut mates = Vec::new();
    for (i, m) in placed.mates.iter().enumerate() {
        let number = i + 1;
        if m.a.path.len() != 1 || m.b.path.len() != 1 {
            return Err(format!("mate {number} joins occurrences below the assembly's own"));
        }
        let (a_in, b_in) = (inside(&m.a.path), inside(&m.b.path));
        match (a_in, b_in) {
            (true, true) if m.kind.travels() => {
                return Err(format!(
                    "mate {number} is a {} joint between occurrences {} and {}: a subassembly is \
                     rigid, so leave one of them out or remove the joint",
                    m.kind.word(),
                    numbered.get(&m.a.path[0]).copied().unwrap_or(0),
                    numbered.get(&m.b.path[0]).copied().unwrap_or(0)
                ));
            }
            (true, true) => {}
            (false, false) => mates.push(m.clone()),
            _ => {
                let mut kept = m.clone();
                let side = if a_in { &mut kept.a } else { &mut kept.b };
                let own = inner_pose[&side.path[0]];
                side.path = vec![sub_slot];
                side.frame.pose = own.compose(&side.frame.pose);
                mates.push(kept);
            }
        }
    }
    mates.sort_by(|x, y| (&x.a.path, &x.b.path).cmp(&(&y.a.path, &y.b.path)));
    if let Some(pair) = mates
        .windows(2)
        .find(|w| (&w[0].a.path, &w[0].b.path) == (&w[1].a.path, &w[1].b.path))
    {
        let other = if inside(&pair[0].a.path) || pair[0].a.path == [sub_slot] {
            &pair[0].b.path
        } else {
            &pair[0].a.path
        };
        return Err(format!(
            "two of its occurrences are mated to occurrence {}: the subassembly keeps one mate \
             to it, so remove one of them first",
            numbered.get(&other[0]).copied().unwrap_or(0)
        ));
    }
    let sub_key = RevisionId::generate();
    let mut ops = vec![DocOp::Define {
        key: sub_key,
        definition: part_definition(&key, slots),
    }];
    let mut kept: BTreeMap<SlotId, Slot> = old
        .slots
        .iter()
        .filter(|(s, _)| !chosen.iter().any(|c| c.slot == **s))
        .map(|(s, slot)| (*s, slot.clone()))
        .collect();
    kept.insert(
        sub_slot,
        Slot {
            definition: sub_key,
            pose: Pose::IDENTITY,
            parent: None,
        },
    );
    let revision = RevisionId::generate();
    ops.push(DocOp::Define {
        key: revision,
        definition: Definition {
            slots: kept,
            ..old.clone()
        },
    });
    let mut moved = placed.clone();
    moved.definition = revision;
    moved.mates = mates;
    moved.overrides.retain(|o| !inside(&o.path));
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
    // Refused here exactly as the journal would refuse it, and placed as before.
    let mut probe = doc.clone();
    for op in &ops {
        op.apply(&mut probe).map_err(|e| e.to_string())?;
    }
    poses(&probe, placement, &Travel::new())?;
    Ok((ops, sub_slot))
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
    let existing = if design.starts_with(SUBASSEMBLY) {
        // A subassembly is placed as it was made: its design is never defined here.
        Some(sub_definition(doc, design)?.0)
    } else {
        doc.definitions
            .iter()
            .find(|(_, d)| {
                &*d.name == design && d.slots.is_empty() && d.kind == DefinitionKind::Part
            })
            .map(|(key, _)| *key)
    };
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

/// What a press in the view picks: the face under it, an edge of that face as an axis, or the
/// occurrence's own frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickMode {
    Face,
    Axis,
    Frame,
}

impl PickMode {
    /// The mode by its word, as `Pick as` takes it.
    pub(crate) fn of(word: &str) -> Result<PickMode, String> {
        match word.trim().to_ascii_lowercase().as_str() {
            "face" => Ok(PickMode::Face),
            "axis" | "edge" => Ok(PickMode::Axis),
            "frame" | "origin" => Ok(PickMode::Frame),
            other => Err(format!("{other:?} is no pick: pick a face, an axis or a frame")),
        }
    }
}

/// What a pick is: a face; the edge of that face running along block axis `along`, on the
/// `positive` or negative side of block axis `side`; the occurrence's own frame; or, as an axis
/// picked on a board's face over a drilled hole, that hole's axis ([`Pick::bore`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickKind {
    Face,
    Axis {
        along: usize,
        side: usize,
        positive: bool,
    },
    Frame,
    Bore,
}

/// A face picked in the view: the occurrence, the block, the face, where the ray met it and what
/// the pick takes from it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub(crate) slot: SlotId,
    pub(crate) number: usize,
    pub(crate) design: String,
    pub(crate) block: usize,
    pub(crate) block_name: String,
    pub(crate) face: Face,
    pub(crate) point_mm: V3,
    pub(crate) kind: PickKind,
    /// Where the ray met the block, in the block's own frame from its centre, millimetres.
    pub(crate) local_mm: V3,
    /// The hole taken, when `kind` is [`PickKind::Bore`].
    pub(crate) bore: Option<Bore>,
}

fn axis_word(k: usize) -> &'static str {
    ["x", "y", "z"][k.min(2)]
}

impl Pick {
    pub(crate) fn text(&self) -> String {
        let what = match self.kind {
            PickKind::Face => format!("{} {}", self.block_name, self.face.word()),
            PickKind::Axis {
                along,
                side,
                positive,
            } => format!(
                "{} {} edge along {} at {}{}",
                self.block_name,
                self.face.word(),
                axis_word(along),
                if positive { "+" } else { "-" },
                axis_word(side)
            ),
            PickKind::Frame => "origin frame".to_owned(),
            PickKind::Bore => match &self.bore {
                Some(b) => format!(
                    "{} hole {} {}{} axis on the {} face",
                    self.block_name,
                    b.name,
                    b.size(),
                    if b.plated { " plated" } else { "" },
                    self.face.word()
                ),
                None => format!("{} {} hole axis", self.block_name, self.face.word()),
            },
        };
        format!(
            "occurrence {} ({}) {what} at ({}, {}, {}) mm",
            self.number,
            self.design,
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

pub(super) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(super) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(super) fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub(super) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(super) fn cross(a: V3, b: V3) -> V3 {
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

/// The frame a pick gives its side of a mate, in the occurrence's own frame (metres). A face is
/// [`face_frame`]. An axis is the picked edge: at its midpoint, its z axis along the edge (the
/// block's + direction, the same for both sides, so a hinge or a slide runs along the two edges
/// together) and its x axis the face's outward normal on the `first` side and inward on the
/// other, so the two faces close face to face about the hinge. A frame is the occurrence's own
/// origin and axes.
pub(crate) fn pick_frame(pick: &Pick, block: &Block, first: bool) -> Frame {
    match (pick.kind, &pick.bore) {
        (PickKind::Bore, Some(bore)) => bore_frame(pick, bore, block),
        _ => edge_or_face_frame(pick, block, first),
    }
}

/// A hole's axis as a mate's frame, in the occurrence's own frame (metres): at the hole's centre
/// on the picked face, its z axis the block's z (the board's normal, the same for both sides, so
/// two holes or a hole and an edge line up along it). A slot also carries its drill angle.
fn bore_frame(pick: &Pick, bore: &Bore, block: &Block) -> Frame {
    let axes = block.axes();
    let (s, c) = if bore.slot_mm.is_some() { bore.angle_rad.sin_cos() } else { (0., 1.) };
    let x = add(scale(axes[0], c), scale(axes[1], s));
    let y = cross(axes[2], x);
    let face_z = block.centre[2] + pick.face.sign() * block.half[2];
    Frame {
        name: Text::from(
            format!("{} hole {} axis", pick.block_name, bore.name).as_str(),
        ),
        pose: Pose::at([bore.at[0], bore.at[1], face_z].map(|v| Coordinate::binary(v / 1e3)))
            .turned_to(rotation_of(x, y, axes[2])),
    }
}

fn edge_or_face_frame(pick: &Pick, block: &Block, first: bool) -> Frame {
    match pick.kind {
        PickKind::Face | PickKind::Bore => face_frame(pick, block, first),
        PickKind::Axis {
            along,
            side,
            positive,
        } => {
            let axes = block.axes();
            let normal = scale(axes[pick.face.axis], pick.face.sign());
            let z = axes[along];
            let x = if first { normal } else { scale(normal, -1.0) };
            let y = cross(z, x);
            let sign = if positive { 1.0 } else { -1.0 };
            let middle = add(
                add(block.centre, scale(normal, block.half[pick.face.axis])),
                scale(axes[side], sign * block.half[side]),
            );
            Frame {
                name: Text::from(
                    format!(
                        "{} {} edge along {} at {}{}",
                        pick.block_name,
                        pick.face.word(),
                        axis_word(along),
                        if positive { "+" } else { "-" },
                        axis_word(side)
                    )
                    .as_str(),
                ),
                pose: Pose::at(middle.map(|v| Coordinate::binary(v / 1e3)))
                    .turned_to(rotation_of(x, y, z)),
            }
        }
        PickKind::Frame => Frame {
            name: Text::from("origin"),
            pose: Pose::IDENTITY,
        },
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

/// A kind by its word: a hinge is revolute and a slide prismatic.
pub(crate) fn kind(word: &str) -> Result<MateKind, String> {
    let word = match word.trim().to_ascii_lowercase().as_str() {
        "hinge" => "revolute".to_owned(),
        "slide" | "sliding" => "prismatic".to_owned(),
        other => other.to_owned(),
    };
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
            frame: pick_frame(a, a_block, true),
            envelope: None,
        },
        b: Attachment {
            path: vec![b.slot],
            frame: pick_frame(b, b_block, false),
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
    // occurrences there. A loop that does not close is traced to its mates, this one named new.
    let key: MateKey = (vec![a.slot], vec![b.slot]);
    let solved = poses_tracing(&probe, placement, &Travel::new(), doc, Some(&key))?;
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
    poses_tracing(doc, placement, travel, doc, None)
}

/// [`poses`], a conflict traced to the mates as `numbers_from` numbers them, `new` being the mate
/// a pending edit adds.
fn poses_tracing(
    doc: &Document,
    placement: SlotId,
    travel: &Travel,
    numbers_from: &Document,
    new: Option<&MateKey>,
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
            format!(
                "the mates do not place the assembly: {}",
                described(numbers_from, placement, &e, new)
            )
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

/// A solve's refusal, its occurrences and mates by number as `doc` numbers them; `new` is the
/// mate a pending edit adds, named as such. A conflict is traced to every mate of its loop.
fn described(
    doc: &Document,
    placement: SlotId,
    e: &solve::SolveError,
    new: Option<&MateKey>,
) -> String {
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
    let held: Vec<MateKey> = doc
        .placements
        .get(&placement)
        .map(|p| p.mates.iter().map(|m| (m.a.path.clone(), m.b.path.clone())).collect())
        .unwrap_or_default();
    let mate = |key: &MateKey| {
        let pair = format!("{}–{}", name(key.0.as_slice()), name(key.1.as_slice()));
        if new == Some(key) {
            format!("the new mate ({pair})")
        } else {
            match held.iter().position(|k| k == key) {
                Some(i) => format!("mate {} ({pair})", i + 1),
                None => format!("the mate {pair}"),
            }
        }
    };
    match e {
        solve::SolveError::Conflict(c) => format!(
            "conflict: {} place {} {} mm and {:.4}° apart",
            c.mates.iter().map(&mate).collect::<Vec<_>>().join(", "),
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

/// The freedoms the mates leave, by occurrence: the ground of each mated group, how many
/// freedoms the mates on an occurrence's chain from that ground leave it, and the Kutzbach count
/// `6 (n − 1) − Σ (6 − f)` the mated occurrences keep together (negative: over-constrained). An
/// occurrence no mate names is held where it was placed. Solved with every joint at zero.
pub(crate) fn freedoms(doc: &Document, placement: SlotId) -> Result<String, String> {
    let all = members(doc, placement);
    if all.is_empty() {
        return Ok("The assembly has no occurrence yet.".to_owned());
    }
    let mates = doc
        .placements
        .get(&placement)
        .map(|p| p.mates.clone())
        .unwrap_or_default();
    let mut chain: BTreeMap<SlotId, (u32, usize)> = BTreeMap::new();
    let mut mobility = None;
    for m in &all {
        let named = mates
            .iter()
            .any(|x| x.a.path == [m.slot] || x.b.path == [m.slot]);
        if !named || chain.contains_key(&m.slot) {
            continue;
        }
        let found = solve::solve(doc, placement, &vec![m.slot], &Travel::new()).map_err(|e| {
            format!(
                "the mates do not place the assembly: {}",
                described(doc, placement, &e, None)
            )
        })?;
        chain.insert(m.slot, (0, m.number));
        for (path, f) in &found.chain_freedoms {
            if let [slot] = path.as_slice()
                && *slot != m.slot
            {
                chain.insert(*slot, (*f, m.number));
            }
        }
        mobility = Some(found.mobility);
    }
    let mut out: Vec<String> = all
        .iter()
        .map(|m| match chain.get(&m.slot) {
            None => format!("occurrence {}: unmated, held where it was placed", m.number),
            Some((_, ground)) if *ground == m.number => {
                format!("occurrence {}: ground of its group", m.number)
            }
            Some((f, ground)) => format!(
                "occurrence {}: {f} freedom(s) from occurrence {ground}",
                m.number
            ),
        })
        .collect();
    match mobility {
        Some(m) if m < 0 => out.push(format!("the mated occurrences are over-constrained by {}", -m)),
        Some(m) => out.push(format!("the mated occurrences keep {m} freedom(s)")),
        None => {}
    }
    Ok(out.join(" · "))
}

/// Where the definition places each occurrence, every joint at zero: its origin in the
/// assembly's frame (millimetres) and where its x and z axes point.
pub(crate) fn solved_text(doc: &Document, placement: SlotId) -> Result<String, String> {
    let frame = doc
        .resolve(&Occurrence {
            placement,
            path: Vec::new(),
        })
        .map_err(|e| e.to_string())?
        .pose;
    let solved = poses(doc, placement, &Travel::new())?;
    let back = inverse(&frame);
    let three = |v: V3| format!("({}, {}, {})", mm(v[0]), mm(v[1]), mm(v[2]));
    Ok(members(doc, placement)
        .iter()
        .filter_map(|m| {
            let pose = back.compose(solved.get(&m.slot)?);
            let at = pose.metres().map(|v| v * 1e3);
            Some(format!(
                "occurrence {} at {} mm, x {}, z {}",
                m.number,
                three(at),
                three(rotate(pose.rotation, [1.0, 0.0, 0.0])),
                three(rotate(pose.rotation, [0.0, 0.0, 1.0]))
            ))
        })
        .collect::<Vec<_>>()
        .join(" · "))
}

/// An exploded view of `boxes`: each occurrence carried `by_mm` straight out from the middle of
/// the assembly, along the line from that middle to its own. A view only: the design, its solve
/// and what is derived from it never see it.
pub(crate) fn exploded(boxes: &[WorldBox], by_mm: f64) -> Vec<WorldBox> {
    let mut middles: BTreeMap<SlotId, (V3, usize)> = BTreeMap::new();
    for b in boxes {
        let e = middles.entry(b.slot).or_insert(([0.0; 3], 0));
        e.0 = add(e.0, b.centre);
        e.1 += 1;
    }
    let middles: BTreeMap<SlotId, V3> = middles
        .into_iter()
        .map(|(slot, (sum, n))| (slot, scale(sum, 1.0 / n as f64)))
        .collect();
    if middles.is_empty() {
        return Vec::new();
    }
    let whole = scale(
        middles.values().fold([0.0; 3], |a, b| add(a, *b)),
        1.0 / middles.len() as f64,
    );
    boxes
        .iter()
        .map(|b| {
            let out = sub(middles[&b.slot], whole);
            let length = dot(out, out).sqrt();
            let dir = if length > 1e-9 {
                scale(out, 1.0 / length)
            } else {
                [0.0, 0.0, 1.0]
            };
            WorldBox {
                centre: add(b.centre, scale(dir, by_mm)),
                ..b.clone()
            }
        })
        .collect()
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
    /// Symmetric dimensional limit on this occurrence, shared by all its features.
    pub(crate) limit_mm: f64,
    pub(crate) path: Vec<SlotId>,
    pub(crate) geometry: Geometry,
    pub(crate) contours: Arc<[super::boards::Contour]>,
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
    /// `None` for a tilted box or a profile needing a spatial sweep.
    pub(crate) square: Option<(f64, V3)>,
}

/// A box with axes `axes` and half sizes `half` as an upright block: its turn about z and its
/// half sizes along the turned x, y and z, when one axis stands vertical.
fn squared(axes: &[V3; 3], half: V3) -> Option<(f64, V3)> {
    // Near vertical the cosine loses the tilt to second order. A small sine
    // still changes the swept corners of a long part to first order.
    let up = (0..3).find(|&k| {
        let [x, y, z] = axes[k];
        x.hypot(y) <= 16. * f64::EPSILON && (z.abs() - 1.).abs() <= 16. * f64::EPSILON
    })?;
    let (i, j) = ((up + 1) % 3, (up + 2) % 3);
    let yaw = axes[i][1].atan2(axes[i][0]);
    Some((yaw, [half[i], half[j], half[up]]))
}

#[cfg(test)]
#[test]
fn even_a_small_tilt_needs_the_spatial_sweep() {
    let tilted = |angle: f64| {
        let (s, c) = angle.sin_cos();
        squared(&[[1., 0., 0.], [0., c, s], [0., -s, c]], [1., 1000., 1.])
    };
    assert!(tilted(1e-6).is_none());
    assert_eq!(tilted(std::f64::consts::FRAC_PI_2).unwrap().1, [1., 1., 1000.]);
}

impl WorldBox {
    pub(crate) fn spatial(&self) -> Result<spatial::Body, String> {
        spatial::Body::placed(
            self.path.clone(),
            self.name.clone(),
            self.centre,
            self.axes,
            self.half,
            &self.geometry,
        )
    }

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
                limit_mm: 0.,
                path: std::iter::once(m.slot)
                    .chain(block.path.iter().copied())
                    .collect(),
                geometry: block.geometry.clone(),
                contours: block.contours.clone(),
                slot: m.slot,
                number: m.number,
                design: m.design.clone(),
                block: i,
                name: block.name.clone(),
                centre: scale(pose.apply(scale(block.centre, 1e-3)), 1e3),
                axes,
                half: block.half,
                square: if block.geometry.needs_profile_sweep(block.half) {
                    None
                } else {
                    squared(&axes, block.half)
                },
            });
        }
    }
    out
}

/// What the ray from `from` along `dir` meets first, taken as `mode` says: the face, the edge of
/// that face nearest the point it met, or the occurrence's frame.
pub(crate) fn pick(boxes: &[WorldBox], from: V3, dir: V3, mode: PickMode) -> Option<Pick> {
    let (t, face, b) = boxes
        .iter()
        .filter_map(|b| b.entered_by(from, dir).map(|(t, face)| (t, face, b)))
        .min_by(|x, y| x.0.total_cmp(&y.0))?;
    let point_mm = add(from, scale(dir, t));
    let kind = match mode {
        PickMode::Face => PickKind::Face,
        PickMode::Frame => PickKind::Frame,
        PickMode::Axis => {
            let local = [0, 1, 2].map(|k| dot(sub(point_mm, b.centre), b.axes[k]));
            let (i, j) = ((face.axis + 1) % 3, (face.axis + 2) % 3);
            // The edges along i stand at ±half_j, those along j at ±half_i: the nearer wins.
            if b.half[j] - local[j].abs() <= b.half[i] - local[i].abs() {
                PickKind::Axis {
                    along: i,
                    side: j,
                    positive: local[j] >= 0.0,
                }
            } else {
                PickKind::Axis {
                    along: j,
                    side: i,
                    positive: local[i] >= 0.0,
                }
            }
        }
    };
    let local_mm = [0, 1, 2].map(|k| dot(sub(point_mm, b.centre), b.axes[k]));
    Some(Pick {
        slot: b.slot,
        number: b.number,
        design: b.design.clone(),
        block: b.block,
        block_name: b.name.clone(),
        face,
        point_mm,
        kind,
        local_mm,
        bore: None,
    })
}

/// An axis picked on a board's top or bottom face over one of its drilled holes takes that
/// hole's axis instead of the face's nearest edge. Any other pick is returned as it was.
pub(crate) fn bored(mut pick: Pick, designs: &BTreeMap<String, Design>) -> Pick {
    if !matches!(pick.kind, PickKind::Axis { .. }) || pick.face.axis != 2 || pick.block != 0 {
        return pick;
    }
    let Some(design) = designs.get(&pick.design) else {
        return pick;
    };
    let Some(block) = design.blocks.first() else {
        return pick;
    };
    // The met point in the occurrence's frame, where the holes are stated.
    let axes = block.axes();
    let at = (0..3).fold(block.centre, |p, k| add(p, scale(axes[k], pick.local_mm[k])));
    if let Some(bore) = design.holes.iter().find(|h| h.holds([at[0], at[1]])) {
        pick.kind = PickKind::Bore;
        pick.bore = Some(bore.clone());
    }
    pick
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
    /// What prevents the nominal path from proving a fit or an interference.
    pub(crate) unresolved: Option<String>,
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

/// Return even the fast upright solver's witnesses in the assembly frame.
fn sweep_pair(m: &WorldBox, o: &WorldBox, corners: &[V3]) -> Result<interference::PathResult, String> {
    let (Some((ym, mh)), Some((yo, oh))) = (m.square, o.square) else {
        return spatial::along_path(&m.spatial()?, &o.spatial()?, corners, -OVERLAP_MM);
    };
    let back = |p: V3| {
        let xy = turned([p[0], p[1]], -yo);
        [xy[0], xy[1], p[2]]
    };
    let a = Body::box_mm(m.path.clone(), [0., 0., m.centre[2]], scale(mh, 2.));
    let b = Body::box_mm(o.path.clone(), back(o.centre), scale(oh, 2.));
    let path: Vec<Transform> = corners.iter().map(|c| {
        let xy = back([m.centre[0] + c[0], m.centre[1] + c[1], 0.]);
        Transform { yaw_rad: ym - yo, offset_mm: [xy[0], xy[1], c[2]] }
    }).collect();
    let mut result = interference::along_path(&a, &b, &path, -OVERLAP_MM);
    let error = |body: &WorldBox| match &body.geometry {
        Geometry::Profile { error_mm, .. } => *error_mm,
        _ => 0.,
    };
    let restore = |gap: &mut interference::Clearance| {
        gap.bound_mm += error(m) + error(o);
        for point in &mut gap.witness {
            let [x, y, z] = point.point_mm;
            let xy = turned([x, y], yo);
            point.point_mm = [xy[0], xy[1], z];
        }
    };
    restore(&mut result.minimum);
    if let Some((_, hit)) = &mut result.first_collision {
        restore(hit);
    }
    Ok(result)
}

/// Carries occurrence `moving` along `steps` (a direction, any length but not zero, and a
/// distance in millimetres, in order) from where it stands, past every block of every other
/// occurrence. Tilted blocks use the 3D solver in the solved assembly frame.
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
    // Where the mover's origin stands after each step, from where it starts.
    let mut corners = vec![[0.0; 3]];
    for (d, distance) in &unit {
        let last = corners[corners.len() - 1];
        corners.push(add(last, scale(*d, *distance)));
    }
    let mut first: Option<Collision> = None;
    let mut minimum = f64::INFINITY;
    let mut floor = f64::INFINITY;
    let mut unresolved = None;
    for m in &mine {
        for o in &others {
            let found = sweep_pair(m, o, &corners)?;
            let c = found.minimum.with_limits(m.limit_mm + o.limit_mm);
            let (lo, hi) = c.interval_mm();
            minimum = minimum.min(c.gap_mm);
            // The pair that establishes the lower bound can differ from the pair
            // with the smallest nominal gap.
            floor = floor.min(lo);
            let preview = [m, o].iter().any(|b| b.geometry == Geometry::Preview);
            let envelope = [m, o].iter().any(|b| b.geometry == Geometry::Envelope);
            let reason = if preview {
                Some("physical dimensions unverified")
            } else if lo <= -OVERLAP_MM && envelope {
                Some("outer envelopes may intersect")
            } else if lo <= -OVERLAP_MM && hi > -OVERLAP_MM {
                Some("gap spans the overlap threshold")
            } else {
                None
            };
            if let Some(reason) = reason {
                unresolved.get_or_insert_with(|| {
                    let points = c.witness.map(|w| w.point_mm);
                    format!(
                        "#{}/{} ↔ #{}/{} · {reason} · model gap {:.4} ± {:.4} mm including limits ±{} and ±{} mm · witnesses {:.4?} and {:.4?} mm",
                        m.number, m.name, o.number, o.name, c.gap_mm, c.bound_mm,
                        m.limit_mm, o.limit_mm, points[0], points[1]
                    )
                });
            }
            if let (Some(t), Some((_, hit))) = (found.travel_mm, found.first_collision)
                && first.as_ref().is_none_or(|f| t < f.travel_mm)
            {
                first = Some(Collision {
                    travel_mm: t,
                    moving_block: m.name.clone(),
                    against: o.number,
                    against_design: o.design.clone(),
                    against_block: o.name.clone(),
                    gap_mm: hit.gap_mm,
                    bound_mm: hit.bound_mm + m.limit_mm + o.limit_mm,
                    witness_mm: hit.witness.map(|w| w.point_mm),
                });
            }
        }
    }
    Ok(Removal {
        moving,
        steps: unit,
        first,
        minimum_mm: minimum,
        minimum_bound_mm: minimum - floor,
        unresolved,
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
    if let Some(why) = &r.unresolved {
        let at = r.first.as_ref().map_or_else(String::new, |c| {
            format!(" · first nominal overlap after {} mm", mm(c.travel_mm))
        });
        return format!("{path}: unresolved contact · {why}{at}");
    }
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

/// The number a free body — a tool or fingers — goes by in a release check: no occurrence has it.
pub(crate) const FREE: usize = 0;

/// A free body of envelope `size_mm` (x, y and z, square to the assembly's frame) whose leading
/// face reaches `at` after `distance_mm` along `along`, and then goes `further_mm` on: where it
/// starts and the step it takes. Its leading face is the one `along` meets first: from its centre
/// `Σ |u_k| size_k / 2` along the unit direction `u`.
pub(crate) fn reach(
    name: &str,
    at: V3,
    along: V3,
    size_mm: V3,
    distance_mm: f64,
    further_mm: f64,
) -> Result<(WorldBox, (V3, f64)), String> {
    let length = dot(along, along).sqrt();
    if !length.is_finite() || length < 1e-12 {
        return Err(format!("{name} reaches along a direction that is not zero"));
    }
    let u = scale(along, 1.0 / length);
    let half = scale(size_mm, 0.5);
    let lead = (0..3).map(|k| u[k].abs() * half[k]).sum::<f64>();
    let engaged = sub(at, scale(u, lead));
    let start = sub(engaged, scale(u, distance_mm));
    let body = WorldBox {
        limit_mm: 0.,
        path: Vec::new(),
        geometry: Geometry::Box,
        contours: Arc::default(),
        slot: SlotId::NIL,
        number: FREE,
        design: name.to_owned(),
        block: 0,
        name: name.to_owned(),
        centre: start,
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        half,
        square: Some((0.0, half)),
    };
    Ok((body, (u, distance_mm + further_mm)))
}

/// What one release step found: what moved, and its path past what still stands.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stepped {
    pub(crate) what: String,
    /// `None`: nothing else stood in its way to check against.
    pub(crate) found: Option<Removal>,
    /// A finding besides a collision: the part leaving other than back along its insertion.
    pub(crate) finding: Option<String>,
}

impl Stepped {
    pub(crate) fn clear(&self) -> bool {
        self.finding.is_none()
            && self.found.as_ref().is_none_or(|r| r.first.is_none() && r.unresolved.is_none())
    }
}

/// The release of occurrence `leaving` checked step by step (05, "Check the path of the tool,
/// fingers, plug and leaving part at each step"). A tool or fingers sweep their envelope to the
/// point they reach past every occurrence but the leaving one, which they are meant to touch; a
/// plug is pulled past everything still standing, and stands no more for the steps after; the part
/// leaves last along `part_steps`, back along its insertion. `plug_number` finds a plug's
/// occurrence.
pub(crate) fn release(
    boxes: &[WorldBox],
    leaving: usize,
    part_steps: &[(V3, f64)],
    release: &lince_ailuros_project::removals::Release,
    plug_number: &dyn Fn(&[SlotId]) -> Option<usize>,
) -> Result<Vec<Stepped>, String> {
    use lince_ailuros_project::removals::Act;
    release.check()?;
    let v = |p: &[lince_scene::doc::Decimal; 3]| p.map(lince_scene::doc::Decimal::to_f64);
    if !boxes.iter().any(|b| b.number == leaving) {
        return Err(format!("occurrence {leaving} has nothing to move"));
    }
    let mut gone: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for act in &release.steps {
        let standing: Vec<WorldBox> = boxes
            .iter()
            .filter(|b| !gone.contains(&b.number))
            .cloned()
            .collect();
        let swept = |name: &str, body: WorldBox, step: (V3, f64)| -> Result<Option<Removal>, String> {
            let mut all: Vec<WorldBox> =
                standing.iter().filter(|b| b.number != leaving).cloned().collect();
            if all.is_empty() {
                return Ok(None);
            }
            all.push(body);
            removal(&all, FREE, &[step]).map(Some).map_err(|why| format!("{name}: {why}"))
        };
        let stepped = match act {
            Act::Tool { fastener, at, along, distance_mm } => {
                let tool = release
                    .tool_of(fastener)
                    .ok_or_else(|| format!("no tool undoes {fastener}"))?;
                let (body, step) = reach(&tool.name, v(at), v(along), v(&tool.size_mm), distance_mm.to_f64(), 0.0)?;
                Stepped {
                    what: format!("{} undoing {fastener}", tool.name),
                    found: swept(&tool.name, body, step)?,
                    finding: None,
                }
            }
            Act::Fingers { latch, at, along, distance_mm, size_mm } => {
                let travel = latch
                    .as_ref()
                    .and_then(|l| release.latch(l))
                    .map_or(0.0, |l| l.travel_mm.to_f64());
                let (body, step) = reach("fingers", v(at), v(along), v(size_mm), distance_mm.to_f64(), travel)?;
                Stepped {
                    what: match latch {
                        Some(l) => format!("fingers pressing {l} {} mm", mm(travel)),
                        None => "fingers".to_owned(),
                    },
                    found: swept("fingers", body, step)?,
                    finding: None,
                }
            }
            Act::Plug { plug, along, distance_mm } => {
                let n = plug_number(plug.as_slice())
                    .ok_or("a plug the release pulls is no longer in the assembly")?;
                if n == leaving {
                    return Err("the plug is the leaving part itself: take it out by the part step".into());
                }
                let found = if standing.iter().any(|b| b.number != n) {
                    Some(removal(&standing, n, &[(v(along), distance_mm.to_f64())])?)
                } else {
                    None
                };
                gone.push(n);
                Stepped {
                    what: format!("plug, occurrence {n}"),
                    found,
                    finding: None,
                }
            }
            Act::Part => {
                let ins = v(&release.insertion);
                let ins = scale(ins, 1.0 / dot(ins, ins).sqrt());
                let finding = part_steps.first().and_then(|(d, _)| {
                    let length = dot(*d, *d).sqrt();
                    let cosine = dot(*d, ins) / length;
                    (cosine > -1.0 + 1e-9).then(|| {
                        format!(
                            "it leaves along ({}, {}, {}), not back along its insertion ({}, {}, {})",
                            mm(d[0] / length),
                            mm(d[1] / length),
                            mm(d[2] / length),
                            mm(-ins[0]),
                            mm(-ins[1]),
                            mm(-ins[2])
                        )
                    })
                });
                let found = if standing.iter().any(|b| b.number != leaving) {
                    Some(removal(&standing, leaving, part_steps)?)
                } else {
                    None
                };
                Stepped {
                    what: format!("the part, occurrence {leaving}"),
                    found,
                    finding,
                }
            }
        };
        out.push(stepped);
    }
    Ok(out)
}

/// A release check as a builder reads it: the verdict, then each step.
pub(crate) fn release_text(steps: &[Stepped], play_mm: f64) -> String {
    let lines: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let path = match &s.found {
                None => "clear: nothing else stands in its way".to_owned(),
                Some(r) if r.unresolved.is_some() => removal_text(r),
                Some(r) => match &r.first {
                    None => format!("clear, least clearance {} mm", mm(r.minimum_mm)),
                    Some(c) if c.travel_mm <= 0.0 => format!(
                        "its {} already overlaps occurrence {} ({}) {} by {} mm where it starts",
                        c.moving_block,
                        c.against,
                        c.against_design,
                        c.against_block,
                        mm(-c.gap_mm)
                    ),
                    Some(c) => format!(
                        "first collision after {} mm (± {} mm) against occurrence {} ({}) {}, \
                         witnesses ({}, {}, {}) and ({}, {}, {}) mm",
                        mm(c.travel_mm),
                        mm(c.bound_mm),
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
                },
            };
            let finding = s.finding.as_ref().map_or(String::new(), |f| format!("; {f}"));
            format!("step {} {}: {path}{finding}", k + 1, s.what)
        })
        .collect();
    let verdict = match steps.iter().position(|s| !s.clear()) {
        None => format!("releasable in {} step(s), play {} mm", steps.len(), mm(play_mm)),
        Some(k) if steps[k].found.as_ref().is_some_and(|r| r.unresolved.is_some()) => {
            format!("unresolved at step {}", k + 1)
        }
        Some(k) => format!("blocked at step {}", k + 1),
    };
    format!("{verdict} · {}", lines.join(" · "))
}
