//! A structure built from reusable parts, and its drawings (Workspace 11.T02, D07.1, D10.2,
//! D11.6, stage 064).
//!
//! Walls, a slab and openings are placements of shared definitions on the one store, each a
//! stage 062 exact part (its block is its source dimensions) whose definition requires its
//! material (a material definition: the assignment). Walls stand on the slab by a fixed relation;
//! an opening is a hole feature of its wall (D07.1), not a topology edit: a placement framed in the
//! wall, held by a prismatic joint along the wall (stage 034), so moving it is posing one
//! coordinate within limits that keep it inside the wall.
//!
//! Plans, sections and elevations are generated from the same accepted document each time
//! ([`walls`]): a plan cuts every wall at a height and leaves a gap for each opening the cut
//! crosses; a section cuts a wall along its centre line and shows its openings; an elevation
//! projects a wall's face. Each is a [`Drawing`] of line segments, with a line of text.

use std::collections::BTreeMap;

use lince_scene::doc::finish::{Feature, Shape};
use lince_scene::doc::relation::{self, Limits, Motion, Relation};
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, Document, Placement, Pose, from_degrees, rotate,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

/// The relation that holds an opening in its wall.
pub const ALONG_WALL: &str = "Along wall";
/// The relation that holds a wall on the slab.
pub const ON_SLAB: &str = "On slab";
/// The plan's cut, metres above the slab's top.
pub const PLAN_CUT: f64 = 1.2;

/// The structure's parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Structure {
    pub slab: SlotId,
    /// South, north, west, east.
    pub walls: [SlotId; 4],
    pub door: SlotId,
    pub window: SlotId,
}

/// One opening of a wall, along it from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct OpeningView {
    pub name: String,
    pub from: f64,
    pub to: f64,
    /// Above the wall's bottom.
    pub sill: f64,
    pub head: f64,
}

/// One wall as the drawings read it.
#[derive(Clone, Debug, PartialEq)]
pub struct WallView {
    pub slot: SlotId,
    pub name: String,
    /// The centre of its bottom face, and its direction and normal, in the root frame.
    pub centre: [f64; 3],
    pub along: [f64; 3],
    pub across: [f64; 3],
    pub length: f64,
    pub thickness: f64,
    pub height: f64,
    pub openings: Vec<OpeningView>,
}

/// Line segments in a drawing's plane, metres.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub lines: Vec<[[f64; 2]; 2]>,
    pub text: String,
}

fn block(shape: Option<&Shape>) -> Option<[f64; 3]> {
    match shape?.features.first()? {
        Feature::Block { size } => Some(*size),
        _ => None,
    }
}

fn name_of(doc: &Document, slot: SlotId) -> String {
    relation::part_name(doc, slot)
}

/// Every wall of the document (a placement held by a relation named [`ON_SLAB`]) with its
/// openings, read from the accepted geometry.
pub fn walls(doc: &Document) -> Vec<WallView> {
    let mut out = Vec::new();
    for (slot, placement) in &doc.placements {
        if !placement.relations.iter().any(|r| &*r.name == ON_SLAB) {
            continue;
        }
        let (Some([length, thickness, height]), Ok(frame)) =
            (block(placement.shape.as_ref()), doc.frame(*slot))
        else {
            continue;
        };
        let mut openings: Vec<OpeningView> = doc
            .placements
            .iter()
            .filter(|(_, p)| p.parent == Some(*slot))
            .filter_map(|(o, p)| {
                let joint = p.relations.iter().find(|r| &*r.name == ALONG_WALL)?;
                let [width, _, tall] = block(p.shape.as_ref())?;
                let sill = joint.base.metres()[2];
                Some(OpeningView {
                    name: name_of(doc, *o),
                    from: joint.value - width / 2.0 + length / 2.0,
                    to: joint.value + width / 2.0 + length / 2.0,
                    sill,
                    head: sill + tall,
                })
            })
            .collect();
        openings.sort_by(|a, b| a.from.total_cmp(&b.from));
        out.push(WallView {
            slot: *slot,
            name: name_of(doc, *slot),
            centre: frame.metres(),
            along: rotate(frame.rotation, [1.0, 0.0, 0.0]),
            across: rotate(frame.rotation, [0.0, 1.0, 0.0]),
            length,
            thickness,
            height,
            openings,
        });
    }
    out
}

/// A length as the drawings write it: at most three decimals.
pub fn metres(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn at(wall: &WallView, s: f64, t: f64) -> [f64; 2] {
    let d = s - wall.length / 2.0;
    [
        wall.centre[0] + wall.along[0] * d + wall.across[0] * t,
        wall.centre[1] + wall.along[1] * d + wall.across[1] * t,
    ]
}

fn rectangle(lines: &mut Vec<[[f64; 2]; 2]>, corners: [[f64; 2]; 4]) {
    for i in 0..4 {
        lines.push([corners[i], corners[(i + 1) % 4]]);
    }
}

/// The plan: every wall cut `cut` metres above its bottom, solid between the openings the cut
/// crosses. Its text is one line per wall: the solid pieces and the openings along it.
pub fn plan(doc: &Document, cut: f64) -> Drawing {
    let mut drawing = Drawing::default();
    let mut text = Vec::new();
    for wall in walls(doc) {
        let half = wall.thickness / 2.0;
        let crossing: Vec<&OpeningView> = wall
            .openings
            .iter()
            .filter(|o| o.sill <= cut && cut <= o.head)
            .collect();
        let mut pieces = Vec::new();
        let mut start = 0.0;
        let mut words = Vec::new();
        for o in &crossing {
            if o.from > start {
                pieces.push((start, o.from));
                words.push(format!("wall {}–{}", metres(start), metres(o.from)));
            }
            words.push(format!("{} {}–{}", o.name, metres(o.from), metres(o.to)));
            start = o.to;
        }
        if wall.length > start {
            pieces.push((start, wall.length));
            words.push(format!("wall {}–{}", metres(start), metres(wall.length)));
        }
        for (a, b) in pieces {
            rectangle(
                &mut drawing.lines,
                [
                    at(&wall, a, -half),
                    at(&wall, b, -half),
                    at(&wall, b, half),
                    at(&wall, a, half),
                ],
            );
        }
        text.push(format!("{}: {} m", wall.name, words.join(", ")));
    }
    drawing.text = format!("Plan at {} m: {}", metres(cut), text.join("; "));
    drawing
}

fn wall_view(doc: &Document, wall: SlotId) -> Option<WallView> {
    walls(doc).into_iter().find(|w| w.slot == wall)
}

/// Section A–A: `wall` cut along its centre line, looking across it: its outline from its
/// start, heights in the root frame, and its openings as holes.
pub fn section(doc: &Document, wall: SlotId) -> Drawing {
    let Some(view) = wall_view(doc, wall) else {
        return Drawing::default();
    };
    let base = view.centre[2];
    let mut drawing = Drawing::default();
    let box_of = |s0: f64, s1: f64, z0: f64, z1: f64| [[s0, z0], [s1, z0], [s1, z1], [s0, z1]];
    rectangle(
        &mut drawing.lines,
        box_of(0.0, view.length, base, base + view.height),
    );
    let mut words = vec![format!(
        "{} 0–{} m from {} to {} m",
        view.name,
        metres(view.length),
        metres(base),
        metres(base + view.height)
    )];
    for o in &view.openings {
        rectangle(
            &mut drawing.lines,
            box_of(o.from, o.to, base + o.sill, base + o.head),
        );
        words.push(format!(
            "{} {}–{} m from {} to {} m",
            o.name,
            metres(o.from),
            metres(o.to),
            metres(base + o.sill),
            metres(base + o.head)
        ));
    }
    drawing.text = format!("Section A–A: {}", words.join("; "));
    drawing
}

/// The elevation of `wall`'s outer face: its outline and its openings projected, seen from
/// outside (the run of the wall reversed).
pub fn elevation(doc: &Document, wall: SlotId) -> Drawing {
    let Some(view) = wall_view(doc, wall) else {
        return Drawing::default();
    };
    let cut = section(doc, wall);
    let flip = |p: [f64; 2]| [view.length - p[0], p[1]];
    Drawing {
        lines: cut
            .lines
            .iter()
            .map(|[a, b]| [flip(*a), flip(*b)])
            .collect(),
        text: format!(
            "Elevation of {}: {} openings seen from outside",
            view.name,
            view.openings.len()
        ),
    }
}

/// Each placement's definition, its source dimensions and its material.
pub fn sources(doc: &Document) -> Vec<(String, [f64; 3], Vec<String>)> {
    let mut seen = BTreeMap::new();
    for placement in doc.placements.values() {
        let Some(size) = block(placement.shape.as_ref()) else {
            continue;
        };
        let Some(definition) = doc.definitions.get(&placement.definition) else {
            continue;
        };
        let materials: Vec<String> = definition
            .requires
            .iter()
            .filter_map(|r| doc.definitions.get(r))
            .filter(|d| matches!(d.kind, DefinitionKind::Material { .. }))
            .map(|d| d.name.to_string())
            .collect();
        seen.entry((definition.name.to_string(), size.map(f64::to_bits)))
            .or_insert((size, materials));
    }
    seen.into_iter()
        .map(|((name, _), (size, materials))| (name, size, materials))
        .collect()
}

fn definition(name: &str, kind: DefinitionKind, requires: Vec<RevisionId>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind,
        source: None,
        requires,
        local_only: false,
        slots: BTreeMap::new(),
    }
}

fn material(name: &str, grade: &str) -> Definition {
    definition(
        name,
        DefinitionKind::Material {
            grade: Text::from(grade),
        },
        Vec::new(),
    )
}

fn at3(x: f64, y: f64, z: f64) -> Pose {
    Pose::at([x, y, z].map(Coordinate::binary))
}

fn solid(size: [f64; 3]) -> Shape {
    Shape {
        features: vec![Feature::Block { size }],
        anchors: Vec::new(),
    }
}

/// The pose of a part held by `joint` alone at `value`, in its parent's frame: the parent's port,
/// the joint's motion along or about its z axis, then back from the part's port. Ports here have
/// scale one. (Stage 037 brings `relation::joint_pose`, the same forward kinematics, to the
/// relation module; this stage does not depend on it.)
fn joint_pose(joint: &Relation, value: f64) -> Pose {
    let motion = match joint.motion {
        Motion::Revolute => {
            let half = value / 2.0;
            Pose::IDENTITY.turned_to([0.0, 0.0, half.sin(), half.cos()])
        }
        Motion::Prismatic => Pose::at([0.0, 0.0, value].map(Coordinate::binary)),
        _ => Pose::IDENTITY,
    };
    joint.base.compose(&motion).compose(&inverted(&joint.port))
}

/// The rigid inverse of `pose` (scale one).
fn inverted(pose: &Pose) -> Pose {
    let [x, y, z, w] = pose.rotation;
    let back = [-x, -y, -z, w];
    let t = rotate(back, pose.metres());
    Pose::at([-t[0], -t[1], -t[2]].map(Coordinate::binary)).turned_to(back)
}

/// Places `key` in `parent`, held by `joint`, with the block `size`.
fn place(
    doc: &mut Document,
    key: RevisionId,
    parent: SlotId,
    joint: Relation,
    size: [f64; 3],
) -> SlotId {
    let slot = SlotId::generate();
    let pose = joint_pose(&joint, joint.value);
    doc.placements.insert(
        slot,
        Placement {
            parent: Some(parent),
            relations: vec![joint],
            shape: Some(solid(size)),
            ..Placement::new(key, pose)
        },
    );
    slot
}

/// The door's limits along the south wall: it stays inside the wall.
pub const DOOR_LIMITS: Limits = Limits {
    lower: -1.55,
    upper: 1.55,
};

/// A room on a 4 × 3 m slab: four walls of two shared definitions ("Wall 4 m", "Wall 2.6 m",
/// concrete, 200 mm thick, 2.7 m tall) fixed on the slab; a door (900 × 2100 mm, oak) in the
/// south wall a metre left of its centre and a window (1200 × 1000 mm at a 900 mm sill, glass)
/// in the north wall, each on a prismatic joint along its wall.
pub fn building() -> (Document, Structure) {
    let mut doc = Document::new();
    let keys: [RevisionId; 8] = std::array::from_fn(|_| RevisionId::generate());
    let [
        concrete,
        oak,
        glass,
        slab_key,
        long,
        short,
        door_key,
        window_key,
    ] = keys;
    // `requires` lists keys in ascending order.
    let one = |k: RevisionId| vec![k];
    doc.definitions
        .insert(concrete, material("Concrete", "C30/37"));
    doc.definitions.insert(oak, material("Oak", "European oak"));
    doc.definitions
        .insert(glass, material("Glass", "laminated glass"));
    doc.definitions.insert(
        slab_key,
        definition("Slab", DefinitionKind::Part, one(concrete)),
    );
    doc.definitions.insert(
        long,
        definition("Wall 4 m", DefinitionKind::Part, one(concrete)),
    );
    doc.definitions.insert(
        short,
        definition("Wall 2.6 m", DefinitionKind::Part, one(concrete)),
    );
    doc.definitions
        .insert(door_key, definition("Door", DefinitionKind::Part, one(oak)));
    doc.definitions.insert(
        window_key,
        definition("Window", DefinitionKind::Part, one(glass)),
    );
    let slab = SlotId::generate();
    doc.placements.insert(
        slab,
        Placement {
            shape: Some(solid([4.0, 3.0, 0.2])),
            ..Placement::new(slab_key, Pose::IDENTITY)
        },
    );
    let quarter = from_degrees([0.0, 0.0, 90.0]);
    let on = |base: Pose| relation::relation(ON_SLAB, slab, Motion::Fixed, Pose::IDENTITY, base);
    let south = place(
        &mut doc,
        long,
        slab,
        on(at3(0.0, -1.4, 0.2)),
        [4.0, 0.2, 2.7],
    );
    let north = place(
        &mut doc,
        long,
        slab,
        on(at3(0.0, 1.4, 0.2)),
        [4.0, 0.2, 2.7],
    );
    let west = place(
        &mut doc,
        short,
        slab,
        on(at3(-1.9, 0.0, 0.2).turned_to(quarter)),
        [2.6, 0.2, 2.7],
    );
    let east = place(
        &mut doc,
        short,
        slab,
        on(at3(1.9, 0.0, 0.2).turned_to(quarter)),
        [2.6, 0.2, 2.7],
    );
    // An opening slides along its wall: the joint's z axis is the wall's x.
    let along = from_degrees([0.0, 90.0, 0.0]);
    let door = place(
        &mut doc,
        door_key,
        south,
        Relation {
            value: -1.0,
            limits: Some(DOOR_LIMITS),
            ..relation::relation(
                ALONG_WALL,
                south,
                Motion::Prismatic,
                Pose::IDENTITY,
                Pose::IDENTITY.turned_to(along),
            )
        },
        [0.9, 0.2, 2.1],
    );
    let window = place(
        &mut doc,
        window_key,
        north,
        Relation {
            value: 0.5,
            limits: Some(Limits {
                lower: -1.4,
                upper: 1.4,
            }),
            ..relation::relation(
                ALONG_WALL,
                north,
                Motion::Prismatic,
                Pose::IDENTITY,
                at3(0.0, 0.0, 0.9).turned_to(along),
            )
        },
        [1.2, 0.2, 1.0],
    );
    (
        doc,
        Structure {
            slab,
            walls: [south, north, west, east],
            door,
            window,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::doc::apply_all;
    use lince_scene::doc::relation::Writer;

    #[test]
    fn the_structure_is_valid_and_its_walls_share_definitions() {
        let (doc, ids) = building();
        assert_eq!(doc.validate(), Ok(()));
        let views = walls(&doc);
        assert_eq!(views.len(), 4);
        let definitions: std::collections::BTreeSet<_> = ids
            .walls
            .iter()
            .map(|w| doc.placements[w].definition)
            .collect();
        assert_eq!(
            definitions.len(),
            2,
            "four walls from two shared definitions"
        );
        for w in ids.walls {
            assert!(relation::residual(&doc, w) < relation::TOLERANCE);
        }
        let sources = sources(&doc);
        assert!(sources.contains(&(
            "Wall 4 m".to_owned(),
            [4.0, 0.2, 2.7],
            vec!["Concrete".to_owned()]
        )));
        assert!(sources.contains(&("Door".to_owned(), [0.9, 0.2, 2.1], vec!["Oak".to_owned()])));
    }

    /// Completion check 1 on the document: the door moved along its wall shows at its new
    /// position in the plan and in the section; past the wall's end it is refused.
    #[test]
    fn a_moved_opening_shows_in_plan_and_section() {
        let (mut doc, ids) = building();
        let south = ids.walls[0];
        let plan_before = plan(&doc, PLAN_CUT);
        assert!(
            plan_before
                .text
                .contains("Wall 4 m: wall 0–0.55, Door 0.55–1.45, wall 1.45–4 m"),
            "{}",
            plan_before.text
        );
        assert!(plan_before.text.contains("Window 1.9–3.1"));
        assert_eq!(
            section(&doc, south).text,
            "Section A–A: Wall 4 m 0–4 m from 0.2 to 2.9 m; Door 0.55–1.45 m from 0.2 to 2.3 m"
        );
        let ops = relation::pose(&doc, ids.door, ALONG_WALL, 0.5, Writer::Author).expect("moved");
        apply_all(&mut doc, &ops).expect("applies");
        let plan_after = plan(&doc, PLAN_CUT);
        assert!(
            plan_after
                .text
                .contains("Wall 4 m: wall 0–2.05, Door 2.05–2.95, wall 2.95–4 m"),
            "{}",
            plan_after.text
        );
        assert_ne!(plan_after.lines, plan_before.lines);
        assert_eq!(
            section(&doc, south).text,
            "Section A–A: Wall 4 m 0–4 m from 0.2 to 2.9 m; Door 2.05–2.95 m from 0.2 to 2.3 m"
        );
        assert_eq!(elevation(&doc, south).lines.len(), 8);
        assert!(relation::pose(&doc, ids.door, ALONG_WALL, 1.8, Writer::Author).is_err());
        // The plan's lines: one rectangle per solid piece, four sides each.
        assert_eq!(plan_after.lines.len() % 4, 0);
    }
}
