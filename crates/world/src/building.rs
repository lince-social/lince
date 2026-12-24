use std::collections::BTreeMap;

use lince_scene::doc::finish::{Feature, Shape};
use lince_scene::doc::relation::{self, Limits, Motion, Relation};
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, Document, Placement, Pose, from_degrees, rotate,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

pub const ALONG_WALL: &str = "Along wall";
pub const ON_SLAB: &str = "On slab";
pub const PLAN_CUT: f64 = 1.2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Structure {
    pub slab: SlotId,
    pub walls: [SlotId; 4],
    pub door: SlotId,
    pub window: SlotId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpeningView {
    pub name: String,
    pub from: f64,
    pub to: f64,
    pub sill: f64,
    pub head: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WallView {
    pub slot: SlotId,
    pub name: String,
    pub centre: [f64; 3],
    pub along: [f64; 3],
    pub across: [f64; 3],
    pub length: f64,
    pub thickness: f64,
    pub height: f64,
    pub openings: Vec<OpeningView>,
}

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

fn inverted(pose: &Pose) -> Pose {
    let [x, y, z, w] = pose.rotation;
    let back = [-x, -y, -z, w];
    let t = rotate(back, pose.metres());
    Pose::at([-t[0], -t[1], -t[2]].map(Coordinate::binary)).turned_to(back)
}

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

pub const DOOR_LIMITS: Limits = Limits {
    lower: -1.55,
    upper: 1.55,
};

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
        assert_eq!(plan_after.lines.len() % 4, 0);
    }
}
