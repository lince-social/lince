//! The stage's supplied scene: what the person exporting holds, and the profile they carry.
//!
//! - **The scene**: stage 005c's bracket assembly placed twice, a washer imported from the
//!   example parts library, a jig imported from the owner's private workshop notes, and a spare
//!   bolt defined but placed nowhere.
//! - **Its sources**: the parts library (public, credited, CC0) and the workshop notes (private).
//! - **Payloads** (stage 018's tile products, D05.2): the ground under the scene as a height
//!   layer of 129 × 129 samples (21 tiles in three levels; level 0 required), a box mesh each for
//!   the bracket, the screw and the washer (required), the jig's (private), the spare bolt's
//!   (unused), and a 100 KiB scan of the bracket at level 1 (shared, seven chunks).
//! - **The profile**: "Carry the bracket scene", for the people the scene is shared with, to
//!   level 1, for drawing.
//!
//! Everything is made from formulas and fixed seeds: the same fixture every time.

use std::collections::BTreeMap;

use lince_scene::doc::{
    BracketAssembly, Coordinate, Definition, DefinitionKind, Document, Placement, Pose,
    bracket_assembly,
};
use lince_scene::ids::{DocumentId, ObjectId, RevisionId};
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::Rights;
use super::export::{Catalogue, Profile, SourceDocument, SourcePayload};
use super::manifest::{Format, Purpose};
use crate::math::{DVec3, Rng, Vec3};
use crate::tileset::build::build;
use crate::tileset::id::TileId;
use crate::tileset::payload::encode;
use crate::tileset::source::{Data, HeightGrid, MeshSource, Sources};

/// Samples along each side of the ground.
pub const GROUND_SAMPLES: usize = 129;
/// Bytes of the bracket's scan.
pub const SCAN_BYTES: usize = 100 * 1024;
/// The profile's name.
pub const PROFILE: &str = "Carry the bracket scene";

/// The fixture and the names a check needs.
#[derive(Clone, Debug)]
pub struct Supplied {
    pub catalogue: Catalogue,
    pub profile: Profile,
    pub scene: DocumentId,
    pub library: DocumentId,
    pub notes: DocumentId,
    pub ids: BracketAssembly,
    pub washer: RevisionId,
    pub jig: RevisionId,
    pub spare: RevisionId,
    /// The name of the required ground payload at level 0.
    pub ground_root: String,
}

fn part(name: &str, source: Option<DocumentId>) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

fn at(x: f64, z: f64) -> Pose {
    Pose::at([
        Coordinate::binary(x),
        Coordinate::binary(0.0),
        Coordinate::binary(z),
    ])
}

/// A box of half-extents `h`, four vertices a face with the face's normal.
fn cuboid(h: Vec3) -> Option<MeshSource> {
    let mut positions = Vec::with_capacity(24);
    let mut normals = Vec::with_capacity(24);
    let mut uvs = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::Z, Vec3::X, Vec3::Y),
    ];
    for (n, u, v) in faces {
        for sign in [1.0f32, -1.0] {
            let n = n * sign;
            let (u, v) = (u * sign, v);
            let base = positions.len() as u32;
            for (a, b) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let p = n * n.dot(h).abs() + u * (a * u.dot(h).abs()) + v * (b * v.dot(h).abs());
                positions.push(p);
                normals.push(n);
                uvs.push([(a + 1.0) * 0.5, (b + 1.0) * 0.5]);
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    MeshSource::new(positions, normals, uvs, indices)
}

/// The ground's heights: gentle relief from a formula.
fn ground() -> Option<HeightGrid> {
    let n = GROUND_SAMPLES;
    let heights = (0..n * n)
        .map(|k| {
            let (x, y) = ((k % n) as f64 * 2.0, (k / n) as f64 * 2.0);
            (3.0 * (x * 0.03).sin() * (y * 0.025).cos() + 0.8 * (x * 0.11 + y * 0.07).sin()) as f32
        })
        .collect();
    HeightGrid::new(2.0, [n, n], heights)
}

/// The tile payloads of a layer to `max_level`, each with its tile's level.
fn tiles(sources: &mut Sources, name: &str, data: Data, max_level: u8) -> Vec<(TileId, Vec<u8>)> {
    let Ok(id) = sources.publish(name, DVec3::ZERO, data) else {
        return Vec::new();
    };
    let Some(layer) = sources.layer(id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![layer.tileset.root()];
    while let Some(tile) = stack.pop() {
        if let Some(product) = build(layer, tile) {
            out.push((tile, encode(&product)));
        }
        if tile.level() < max_level {
            stack.extend(layer.tileset.available_children(tile));
        }
    }
    out.sort_by_key(|(t, _)| (t.level(), t.bits()));
    out
}

#[allow(
    clippy::too_many_arguments,
    reason = "one payload's fields, named at each call"
)]
fn payload(
    owner: Pid,
    name: String,
    format: Format,
    level: u8,
    rights: Rights,
    required: bool,
    bytes: Vec<u8>,
    credit: Option<(&str, &str)>,
) -> SourcePayload {
    SourcePayload {
        owner,
        name,
        purpose: Purpose::Draw,
        format,
        level,
        rights,
        required,
        bytes,
        credit: credit.map(|(a, b)| (a.to_string(), b.to_string())),
    }
}

/// The supplied scene, its sources, its payloads and the profile.
pub fn supplied() -> Supplied {
    let (mut scene, ids) = bracket_assembly();
    let library = DocumentId::generate();
    let notes = DocumentId::generate();
    let (washer, jig, spare, hinge) = (
        RevisionId::generate(),
        RevisionId::generate(),
        RevisionId::generate(),
        RevisionId::generate(),
    );

    let mut parts = Document::new();
    parts.id = library;
    let washer_def = part("Washer", None);
    parts.definitions.insert(washer, washer_def.clone());
    parts.definitions.insert(hinge, part("Hinge", None));

    let mut workshop = Document::new();
    workshop.id = notes;
    let jig_def = part("Drilling jig", None);
    workshop.definitions.insert(jig, jig_def.clone());

    scene.definitions.insert(
        washer,
        Definition {
            source: Some(library),
            ..washer_def.clone()
        },
    );
    scene.definitions.insert(
        jig,
        Definition {
            source: Some(notes),
            ..jig_def.clone()
        },
    );
    let spare_def = part("Spare bolt", None);
    scene.definitions.insert(spare, spare_def.clone());
    scene.placements.insert(
        lince_scene::ids::SlotId::generate(),
        Placement::new(washer, at(0.25, 0.0)),
    );
    scene.placements.insert(
        lince_scene::ids::SlotId::generate(),
        Placement::new(jig, at(-0.3, 0.1)),
    );

    let part_of = |key: RevisionId| {
        scene
            .definitions
            .get(&key)
            .map(|d| d.part.pid())
            .unwrap_or_default()
    };
    let (bracket_part, screw_part) = (part_of(ids.bracket), part_of(ids.screw));
    let scene_id = scene.id;

    let mut catalogue = Catalogue::default();
    let mut sources = Sources::new();
    let ground_name =
        |tile: TileId| format!("Ground tile {} at level {}", tile.bits(), tile.level());
    let mut ground_root = String::new();
    if let Some(grid) = ground() {
        for (tile, bytes) in tiles(&mut sources, "Ground", Data::Height(grid), 2) {
            let name = ground_name(tile);
            if tile.level() == 0 {
                ground_root = name.clone();
            }
            catalogue.payloads.push(payload(
                scene_id.pid(),
                name,
                Format::Tile,
                tile.level(),
                Rights::Public,
                tile.level() == 0,
                bytes,
                Some(("Lince fixture ground", "CC0-1.0")),
            ));
        }
    }
    let meshes: [(&str, Pid, Vec3, Rights, bool, Option<(&str, &str)>); 5] = [
        (
            "Bracket",
            bracket_part,
            Vec3::new(0.06, 0.005, 0.04),
            Rights::Shared,
            true,
            None,
        ),
        (
            "Screw",
            screw_part,
            Vec3::new(0.004, 0.03, 0.004),
            Rights::Shared,
            true,
            None,
        ),
        (
            "Washer",
            washer_def.part.pid(),
            Vec3::new(0.012, 0.002, 0.012),
            Rights::Public,
            true,
            Some(("Lince example parts", "CC0-1.0")),
        ),
        (
            "Drilling jig",
            jig_def.part.pid(),
            Vec3::new(0.1, 0.05, 0.08),
            Rights::Private,
            false,
            None,
        ),
        (
            "Spare bolt",
            spare_def.part.pid(),
            Vec3::new(0.005, 0.04, 0.005),
            Rights::Shared,
            false,
            None,
        ),
    ];
    for (name, owner, half, rights, required, credit) in meshes {
        let Some(mesh) = cuboid(half) else {
            continue;
        };
        for (tile, bytes) in tiles(&mut sources, name, Data::Mesh(mesh), 0) {
            catalogue.payloads.push(payload(
                owner,
                format!("{name} surface"),
                Format::Tile,
                tile.level(),
                rights,
                required,
                bytes,
                credit,
            ));
        }
    }
    let mut rng = Rng::new(20);
    let scan: Vec<u8> = (0..SCAN_BYTES).map(|_| rng.next_u64() as u8).collect();
    catalogue.payloads.push(payload(
        bracket_part,
        "Bracket scan".into(),
        Format::Raw,
        1,
        Rights::Shared,
        false,
        scan,
        None,
    ));

    catalogue.documents.insert(
        scene_id,
        SourceDocument {
            name: "Bracket scene".into(),
            document: scene,
            rights: Rights::Shared,
            credit: None,
        },
    );
    catalogue.documents.insert(
        library,
        SourceDocument {
            name: "Example parts library".into(),
            document: parts,
            rights: Rights::Public,
            credit: Some(("Lince example parts".into(), "CC0-1.0".into())),
        },
    );
    catalogue.documents.insert(
        notes,
        SourceDocument {
            name: "Workshop notes".into(),
            document: workshop,
            rights: Rights::Private,
            credit: None,
        },
    );
    Supplied {
        catalogue,
        profile: Profile {
            name: PROFILE.into(),
            scene: scene_id,
            grant: Rights::Shared,
            max_level: 1,
            purposes: vec![Purpose::Draw],
        },
        scene: scene_id,
        library,
        notes,
        ids,
        washer,
        jig,
        spare,
        ground_root,
    }
}
