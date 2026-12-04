//! A spatial workspace's World from its saved 3D records (J-24; the split agreed with the 3D
//! workstream, its DW-9 and W-67; P-47).
//!
//! At load the Program places a spatial workspace's items (its 3D camera in use) with their slab
//! depth (`half_ext[2] = depth / 2`) at their 3D poses, and the placements that carry a record —
//! lights, models, splat clouds, terrain effects — as rows with their pids; then the Stage installs
//! the World from the records (`Stage::world_install`) and follows the rows itself: slabs, imports
//! of `<data>/assets/<id>/source.*` off its thread, terrain tiles, colliders. A J-24 operation the
//! Program saves afterwards reaches the World as one change (`Stage::world_change`), worked out
//! from what the Program keeps of each spatial workspace (`Index`). A card shows one of its
//! workspace's materials through its setting `3d.material`; an attached light (a light placement
//! in an element's group) follows the element's task through its setting `3d.light-drive`, the
//! element's task reading given to it by the Program (`Spaces::light_readings`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lince_scene::spatial::LightDrive;
use lince_scene::{Content, Dim, Pid, Placement, PlacementValue, Scene, SceneOp, Text, Value};
use lince_stage::host::Host;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::Stage;
use lince_wire::ItemId;
use lince_world::records::{RecordChange, WorkspaceRecords};

/// The data directory's asset folder: `<data>/assets/<32-hex id>/source.{gltf,glb,gcloud,ply}`.
pub fn assets_dir(data: &Path) -> PathBuf {
    data.join("assets")
}

/// Whether workspace `ws` is spatial: its 3D camera is the one in use.
pub fn is_spatial(scene: &Scene, ws: Pid) -> bool {
    scene
        .workspaces
        .get(&ws)
        .is_some_and(|w| w.cameras.dim == Dim::Spatial)
}

/// The material placement `pid` names with its setting `3d.material`.
fn material_of(scene: &Scene, pid: Pid) -> Option<Pid> {
    match scene
        .settings
        .get(&(pid, Text::from(lince_scene::spatial::MATERIAL_KEY)))
    {
        Some(Value::Pid(m)) => Some(*m),
        _ => None,
    }
}

/// The driver light placement `pid` names with its setting `3d.light-drive`.
fn drive_of(scene: &Scene, pid: Pid) -> LightDrive {
    LightDrive::of(
        scene
            .settings
            .get(&(pid, Text::from(lince_scene::spatial::LIGHT_DRIVE_KEY))),
    )
}

/// What the Stage needs of a spatial workspace beside its ordinary items: the placements that
/// carry a record, and the records the World is installed from.
#[derive(Clone, Debug)]
pub struct SpatialLoad {
    pub carriers: Vec<Placement>,
    pub records: WorkspaceRecords,
    /// Every placement's content, for later changes.
    pub index: Index,
}

/// Workspace `ws`'s spatial part, when it is spatial; `assets`: the data directory's asset folder.
pub fn load(scene: &Scene, ws: Pid, assets: &Path) -> Option<SpatialLoad> {
    if !is_spatial(scene, ws) {
        return None;
    }
    let placements: Vec<&Placement> = scene
        .placements
        .values()
        .filter(|p| p.workspace == ws)
        .collect();
    let records = WorkspaceRecords {
        lighting: scene.lighting.get(&ws).copied().unwrap_or_default(),
        materials: scene
            .materials
            .values()
            .filter(|m| m.workspace == ws)
            .cloned()
            .collect(),
        records: placements
            .iter()
            .filter_map(|p| {
                scene
                    .spatial
                    .get(&p.pid)
                    .map(|s| (p.pid, p.content.clone(), s.clone()))
            })
            .collect(),
        slab_materials: placements
            .iter()
            .filter_map(|p| material_of(scene, p.pid).map(|m| (p.pid, m)))
            .collect(),
        assets: assets.to_path_buf(),
    };
    let carriers = placements
        .iter()
        .filter(|p| scene.spatial.contains_key(&p.pid))
        .map(|p| (*p).clone())
        .collect();
    let index = Index {
        contents: placements
            .iter()
            .map(|p| (p.pid, p.content.clone()))
            .collect(),
        carriers: records.records.iter().map(|(pid, ..)| *pid).collect(),
        materials: records.materials.iter().map(|m| m.pid).collect(),
        slabs: records.slab_materials.iter().copied().collect(),
        groups: placements
            .iter()
            .filter_map(|p| p.group.map(|g| (p.pid, g)))
            .collect(),
        drives: placements
            .iter()
            .filter(|p| p.content == Content::Light)
            .filter_map(|p| {
                Some((
                    p.pid,
                    Some(drive_of(scene, p.pid)).filter(|d| *d != LightDrive::Constant)?,
                ))
            })
            .collect(),
    };
    Some(SpatialLoad {
        carriers,
        records,
        index,
    })
}

/// A placement's pose in 3D: its position with its elevation, its orientation (upright without
/// one).
pub fn pose(p: &Placement) -> Pose {
    Pose {
        pos: p.pos.to_units(),
        rot: p.orientation.unwrap_or(lince_scene::IDENTITY),
        scale: 1.0,
    }
}

/// A placement's half extents in a spatial workspace: its natural size and its slab's depth.
pub fn half_ext(p: &Placement) -> [f32; 3] {
    [p.natural[0] / 2.0, p.natural[1] / 2.0, p.depth / 2.0]
}

/// Places the record carriers on Stage workspace `ws` with their pids: rows the World follows
/// (Content builds nothing for them). The items in order, `None` where the Stage made none.
pub fn place_carriers<H: Host>(
    stage: &mut Stage<H>,
    ws: u8,
    carriers: &[Placement],
) -> Vec<Option<ItemId>> {
    carriers
        .iter()
        .map(|p| {
            let item = stage.add_item(
                ws,
                pose(p),
                half_ext(p),
                crate::window::literal_colour(p.summary.colour),
                Authority::Authored,
            )?;
            stage.set_item_pid(item, p.pid);
            stage.set_item_flags(item, p.flags);
            Some(item)
        })
        .collect()
}

/// What the Program keeps of a spatial workspace to turn a J-24 operation into the World's change:
/// each placement's content, those that carry a record, the workspace's materials, and the
/// material each card's slab shows (its `3d.material` setting).
#[derive(Clone, Debug, Default)]
pub struct Index {
    contents: HashMap<Pid, Content>,
    carriers: HashSet<Pid>,
    materials: HashSet<Pid>,
    slabs: HashMap<Pid, Pid>,
    /// Each grouped placement's group, and the light placements' drivers other than the constant
    /// one (`3d.light-drive`).
    groups: HashMap<Pid, Pid>,
    drives: HashMap<Pid, LightDrive>,
}

impl Index {
    /// The light placements attached to placement `placement`: the lights in its group, but itself.
    pub fn attached_lights(&self, placement: Pid) -> Vec<Pid> {
        let Some(g) = self.groups.get(&placement) else {
            return Vec::new();
        };
        self.groups
            .iter()
            .filter(|(p, q)| {
                *q == g && **p != placement && self.contents.get(p) == Some(&Content::Light)
            })
            .map(|(p, _)| *p)
            .collect()
    }

    /// Whether placement `placement` is in this workspace.
    pub fn holds(&self, placement: Pid) -> bool {
        self.contents.contains_key(&placement)
    }

    /// The World's changes that give it the lights' drivers (after its install).
    pub fn drive_changes(&self) -> Vec<RecordChange> {
        self.drives
            .iter()
            .map(|(p, d)| RecordChange::LightDrive {
                placement: *p,
                drive: *d,
            })
            .collect()
    }

    /// The material placement `placement`'s slab shows, when it names one (F5's albedo rule,
    /// P-85: where the placement's mesh effect goes).
    pub fn slab_material(&self, placement: Pid) -> Option<Pid> {
        self.slabs.get(&placement).copied()
    }

    /// The World's change for `op`, when it touches this workspace's World (`ws`); the index
    /// follows the operation.
    pub fn change(&mut self, ws: Pid, op: &SceneOp) -> Option<RecordChange> {
        match op {
            SceneOp::SetMaterial(m) if m.workspace == ws => {
                self.materials.insert(m.pid);
                Some(RecordChange::Material((**m).clone()))
            }
            SceneOp::RemoveMaterial(pid) if self.materials.remove(pid) => {
                Some(RecordChange::MaterialRemoved(*pid))
            }
            SceneOp::SetLighting {
                workspace,
                lighting,
            } if *workspace == ws => Some(RecordChange::Lighting(lighting.unwrap_or_default())),
            SceneOp::SetSpatial { pid, spatial } => {
                let content = self.contents.get(pid)?.clone();
                if spatial.is_some() {
                    self.carriers.insert(*pid);
                } else {
                    self.carriers.remove(pid);
                }
                Some(RecordChange::Spatial {
                    placement: *pid,
                    content,
                    record: spatial.as_deref().cloned(),
                })
            }
            SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Group(g),
            } => {
                if self.contents.contains_key(pid) {
                    match g {
                        Some(g) => self.groups.insert(*pid, *g),
                        None => self.groups.remove(pid),
                    };
                }
                None
            }
            SceneOp::Setting { pid, key, value }
                if &**key == lince_scene::spatial::LIGHT_DRIVE_KEY
                    && self.contents.contains_key(pid) =>
            {
                let drive = LightDrive::of(value.as_ref());
                match drive {
                    LightDrive::Constant => self.drives.remove(pid),
                    d => self.drives.insert(*pid, d),
                };
                Some(RecordChange::LightDrive {
                    placement: *pid,
                    drive,
                })
            }
            SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Content(c),
            } => {
                let was = self.contents.get_mut(pid)?;
                *was = c.clone();
                self.carriers.contains(pid).then(|| RecordChange::Content {
                    placement: *pid,
                    content: c.clone(),
                })
            }
            SceneOp::Setting { pid, key, value }
                if &**key == lince_scene::spatial::MATERIAL_KEY
                    && self.contents.contains_key(pid) =>
            {
                let material = match value {
                    Some(Value::Pid(m)) => Some(*m),
                    _ => None,
                };
                match material {
                    Some(m) => self.slabs.insert(*pid, m),
                    None => self.slabs.remove(pid),
                };
                Some(RecordChange::SlabMaterial {
                    placement: *pid,
                    material,
                })
            }
            SceneOp::AddPlacement(np) if np.placement.workspace == ws => {
                self.contents
                    .insert(np.placement.pid, np.placement.content.clone());
                if let Some(g) = np.placement.group {
                    self.groups.insert(np.placement.pid, g);
                }
                if let Some(d) = np
                    .settings
                    .iter()
                    .find_map(|(key, value)| {
                        (&**key == lince_scene::spatial::LIGHT_DRIVE_KEY)
                            .then(|| LightDrive::of(Some(value)))
                    })
                    .filter(|d| *d != LightDrive::Constant)
                {
                    self.drives.insert(np.placement.pid, d);
                    return Some(RecordChange::LightDrive {
                        placement: np.placement.pid,
                        drive: d,
                    });
                }
                let material = np.settings.iter().find_map(|(key, value)| match value {
                    Value::Pid(m) if &**key == lince_scene::spatial::MATERIAL_KEY => Some(*m),
                    _ => None,
                })?;
                self.slabs.insert(np.placement.pid, material);
                Some(RecordChange::SlabMaterial {
                    placement: np.placement.pid,
                    material: Some(material),
                })
            }
            SceneOp::RemovePlacement(pid) => {
                self.contents.remove(pid);
                self.carriers.remove(pid);
                self.slabs.remove(pid);
                self.groups.remove(pid);
                self.drives.remove(pid);
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{
        Batch, BatchSink, Cameras, Lighting, NewWorkspace, Workspace as SavedWorkspace,
    };
    use lince_stage::stage::proto::StageCtl;
    use lince_stage::stage::spatial::{WorldCtl, WorldProbe};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// The fixture's room beside a flat Graph: its scene, the two workspaces and the lamp.
    fn room_scene() -> (Scene, Pid, Pid, Pid) {
        let mut s = Scene::new();
        let graph = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: SavedWorkspace::new(graph, "Graph", 0),
            settings: Vec::new(),
        })))
        .expect("Graph");
        let (room, batch, _) = crate::fixtures::room(1);
        let mut lamp = Pid::NIL;
        for op in &batch.ops {
            if let SceneOp::AddPlacement(np) = op
                && np.placement.content == Content::Light
            {
                lamp = np.placement.pid;
            }
            s.apply(op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        }
        s.check().expect("consistent");
        (s, graph, room, lamp)
    }

    /// The room's records, its carriers and its slabs' material, as the Stage installs them; a
    /// saved 3D operation becomes the World's change, a flat workspace's none.
    #[test]
    fn a_spatial_workspace_loads_its_records_and_turns_operations_into_changes() {
        let (s, graph, room, lamp) = room_scene();
        assert!(
            load(&s, graph, Path::new("/a")).is_none(),
            "a flat workspace has no World"
        );
        let mut l = load(&s, room, Path::new("/a")).expect("the room is spatial");
        assert_eq!(l.records.assets, Path::new("/a"));
        assert_eq!(l.records.records.len(), 3, "the lamp, the model, the hill");
        assert_eq!(l.carriers.len(), 3);
        assert_eq!(
            (l.records.materials.len(), l.records.slab_materials.len()),
            (1, 1),
            "one card in the room's material"
        );
        assert_eq!(l.records.lighting, Lighting::default());
        let lighting = Lighting {
            ambient: [0.3, 0.3, 0.3],
            exposure_ev100: 6.0,
        };
        assert!(
            matches!(l.index.change(room, &SceneOp::SetLighting { workspace: room, lighting: Some(lighting) }), Some(RecordChange::Lighting(x)) if x == lighting)
        );
        assert!(
            l.index
                .change(
                    room,
                    &SceneOp::SetLighting {
                        workspace: graph,
                        lighting: Some(lighting)
                    }
                )
                .is_none(),
            "another workspace's"
        );
        assert!(
            matches!(l.index.change(room, &SceneOp::SetSpatial { pid: lamp, spatial: None }), Some(RecordChange::Spatial { placement, record: None, .. }) if placement == lamp)
        );
        assert!(
            l.index
                .change(
                    room,
                    &SceneOp::SetPlacement {
                        pid: lamp,
                        value: PlacementValue::Content(Content::Empty)
                    }
                )
                .is_none()
        );
        let card = l.records.slab_materials[0].0;
        assert!(
            matches!(l.index.change(room, &SceneOp::Setting { pid: card, key: lince_scene::spatial::MATERIAL_KEY.into(), value: None }), Some(RecordChange::SlabMaterial { placement, material: None }) if placement == card)
        );
        let m = l.records.materials[0].pid;
        assert!(
            matches!(l.index.change(room, &SceneOp::RemoveMaterial(m)), Some(RecordChange::MaterialRemoved(x)) if x == m)
        );
        assert!(
            l.index.change(room, &SceneOp::RemoveMaterial(m)).is_none(),
            "not the room's any more"
        );
    }

    /// A light grouped with a card is attached to it, and its driver setting is the World's change.
    #[test]
    fn an_attached_lights_driver_is_the_worlds_change() {
        use lince_scene::spatial::{LIGHT_DRIVE_KEY, LightDrive};
        let (s, _, room, lamp) = room_scene();
        let mut l = load(&s, room, Path::new("/a")).expect("the room is spatial");
        assert!(l.index.drive_changes().is_empty(), "every light constant");
        let card = l.records.slab_materials[0].0;
        assert!(l.index.attached_lights(card).is_empty(), "not grouped yet");
        let g = Pid::generate();
        for p in [card, lamp] {
            assert!(
                l.index
                    .change(
                        room,
                        &SceneOp::SetPlacement {
                            pid: p,
                            value: PlacementValue::Group(Some(g))
                        }
                    )
                    .is_none()
            );
        }
        assert_eq!(l.index.attached_lights(card), vec![lamp]);
        assert!(
            l.index.attached_lights(lamp).is_empty(),
            "a light is not attached to itself"
        );
        let set = |v: Option<Value>| SceneOp::Setting {
            pid: lamp,
            key: LIGHT_DRIVE_KEY.into(),
            value: v,
        };
        assert!(
            matches!(l.index.change(room, &set(LightDrive::Progress.value())), Some(RecordChange::LightDrive { placement, drive: LightDrive::Progress }) if placement == lamp)
        );
        assert_eq!(l.index.drive_changes().len(), 1);
        assert!(matches!(
            l.index.change(room, &set(None)),
            Some(RecordChange::LightDrive {
                drive: LightDrive::Constant,
                ..
            })
        ));
        assert!(l.index.drive_changes().is_empty());
        assert!(
            l.index
                .change(
                    room,
                    &SceneOp::SetPlacement {
                        pid: lamp,
                        value: PlacementValue::Group(None)
                    }
                )
                .is_none()
        );
        assert!(l.index.attached_lights(card).is_empty(), "ungrouped");
    }

    /// F5's albedo rule on the null Stage (P-85), with the room placed as at start. A mesh effect
    /// of the card that names the room's material shows as that material. The material removed
    /// while its effect shows, the effect is on the card itself, and the material that then takes
    /// the freed slot never shows it, whether it comes in a later batch or in the same one. A
    /// workspace shown flat gives no slot, nor does a flat workspace or an unknown material.
    #[test]
    fn a_mesh_effect_shows_as_its_cards_material_and_never_on_the_one_that_takes_its_slot() {
        use crate::adding::MeshProbe;
        use crate::effects::Change;
        struct ToTest(mpsc::Sender<Batch>);
        impl BatchSink for ToTest {
            fn push(&mut self, batch: Batch) {
                let _ = self.0.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }
        let (scene, graph, room, _lamp) = room_scene();
        let dir = tempfile::tempdir().expect("a data folder");
        let assets = assets_dir(dir.path());
        let records = load(&scene, room, &assets)
            .expect("the room is spatial")
            .records;
        let (card, a) = records.slab_materials[0];
        let spec = records
            .materials
            .iter()
            .find(|m| m.pid == a)
            .expect("the room's material")
            .clone();
        let (others, held, order) = crate::spaces::loads(&scene, graph, &assets);
        let (stage_ends, _content, _dynamics) = lince_wire::channels().expect("rings");
        let (tx, _batches) = mpsc::channel();
        let (stage, _grants, (adder, world, flat, room_ws, item)) =
            lince_stage::harness::spawn_null_with(
                lince_stage::harness::NullStageConfig::default(),
                stage_ends,
                move |s| {
                    let canvas = s.add_workspace();
                    let v = s.add_view(0, canvas);
                    s.set_camera(v, [250.0, -100.0], 1.0);
                    s.set_workspace_pid(canvas, graph);
                    let sink = crate::adding::SharedSink::new(Box::new(ToTest(tx)));
                    s.set_batch_sink(Box::new(sink.clone()));
                    let (mut ext, adder) = crate::adding::Ext::new(None, canvas, graph, Some(sink))
                        .expect("the extension");
                    ext.spaces_mut().placed(graph, canvas, Cameras::default());
                    let placed = ext.place_saved(s, others, held, &order);
                    let room_placed = placed
                        .iter()
                        .find(|p| p.pid == room)
                        .expect("the room is placed");
                    let item = (1..4096u32)
                        .find(|&i| s.item_pid(i) == Some(card))
                        .expect("the card's item");
                    (
                        (
                            adder,
                            room_placed.world.expect("the room's World"),
                            canvas,
                            room_placed.stage,
                            item,
                        ),
                        ext,
                    )
                },
            )
            .expect("the null Stage");
        let probe = |materials: Vec<(u8, Pid)>| -> MeshProbe {
            adder
                .mesh_probe(materials)
                .expect("the Stage thread answers")
        };
        let program: std::sync::Arc<str> = std::sync::Arc::from(
            "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> { return vec4<f32>(uv, 0.5 + 0.5 * sin(t), 1.0); }",
        );
        let another = |pid: Pid| {
            SceneOp::SetMaterial(Box::new(lince_scene::spatial::MaterialSpec {
                pid,
                ..spec.clone()
            }))
        };
        let names = |material: Pid| SceneOp::Setting {
            pid: card,
            key: lince_scene::spatial::MATERIAL_KEY.into(),
            value: Some(Value::Pid(material)),
        };

        let p = probe(vec![(flat, a), (room_ws, Pid::generate()), (room_ws, a)]);
        assert_eq!((p.slots[0], p.slots[1]), (None, None));
        let (in_world, slot) = p.slots[2].expect("the room's material has a slot");
        assert_eq!(in_world, world);
        assert_eq!((p.on_material.len(), p.on_item.len(), p.views), (0, 0, 0));

        assert!(adder.effects(vec![Change::Show {
            item,
            program: program.clone(),
            report: (7, 1),
            mesh: true
        }]));
        let p = probe(Vec::new());
        assert_eq!(
            (p.on_material, p.on_item, p.views),
            (vec![(world, slot, a, item)], vec![], 1)
        );

        assert!(adder.record(vec![SceneOp::RemoveMaterial(a)]));
        let p = probe(vec![(room_ws, a)]);
        assert_eq!(p.slots, [None]);
        assert_eq!(
            (p.on_material, p.on_item, p.views),
            (vec![], vec![item], 1),
            "off the slot the moment its material goes"
        );
        let b = Pid::generate();
        assert!(adder.record(vec![another(b)]));
        let p = probe(vec![(room_ws, b)]);
        assert_eq!(
            p.slots,
            [Some((world, slot))],
            "the next material takes the freed slot"
        );
        assert_eq!(
            (p.on_material, p.on_item, p.views),
            (vec![], vec![item], 1),
            "one effect view in all: the card's"
        );

        assert!(adder.record(vec![names(b)]));
        let p = probe(Vec::new());
        assert_eq!(
            (p.on_material, p.on_item, p.views),
            (vec![(world, slot, b, item)], vec![], 1)
        );
        let c = Pid::generate();
        assert!(adder.record(vec![SceneOp::RemoveMaterial(b), another(c)]));
        let p = probe(vec![(room_ws, c)]);
        assert_eq!(p.slots, [Some((world, slot))]);
        assert_eq!((p.on_material, p.on_item, p.views), (vec![], vec![item], 1));

        assert!(adder.record(vec![names(c)]));
        assert_eq!(probe(Vec::new()).on_material, vec![(world, slot, c, item)]);
        assert!(adder.spatial(room, false, None));
        let p = probe(vec![(room_ws, c)]);
        assert_eq!(p.slots, [None], "a workspace shown flat");
        assert_eq!((p.on_material, p.on_item, p.views), (vec![], vec![item], 1));
        assert!(adder.spatial(room, true, None));
        let p = probe(vec![(room_ws, c)]);
        assert_eq!(
            (p.slots, p.on_material, p.on_item, p.views),
            (
                vec![Some((world, slot))],
                vec![(world, slot, c, item)],
                vec![],
                1
            )
        );

        assert!(adder.effects(vec![Change::Hide { item }]));
        let p = probe(Vec::new());
        assert_eq!((p.on_material.len(), p.on_item.len(), p.views), (0, 0, 0));
        stage.stop().expect("a clean stop");
    }

    /// The room on the null Stage (P-47), as the Program places it at start: its cards with their
    /// slabs, its lamp, model and hill as rows, its World installed from its records; the model
    /// lands from the data directory's assets. Shown, it is in 3D (its hill's tiles are built as the
    /// view looks); a saved 3D operation changes its World; back on Graph the canvas is flat.
    #[test]
    fn the_room_is_installed_shown_in_3d_and_follows_saved_operations() {
        const PATIENCE: Duration = Duration::from_secs(60);
        struct ToTest(mpsc::Sender<Batch>);
        impl BatchSink for ToTest {
            fn push(&mut self, batch: Batch) {
                let _ = self.0.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }
        let (scene, graph, room, lamp) = room_scene();
        let dir = tempfile::tempdir().expect("a data folder");
        let assets = assets_dir(dir.path());
        crate::fixtures::write_room_model(&assets).expect("the room's model");
        let (others, held, order) = crate::spaces::loads(&scene, graph, &assets);
        let (stage_ends, content, dynamics) = lince_wire::channels().expect("rings");
        let (tx, batches) = mpsc::channel();
        let (mut stage, _grants, (adder, world, canvas)) = lince_stage::harness::spawn_null_with(
            lince_stage::harness::NullStageConfig::default(),
            stage_ends,
            move |s| {
                let canvas = s.add_workspace();
                let v = s.add_view(0, canvas);
                s.set_camera(v, [250.0, -100.0], 1.0);
                s.set_workspace_pid(canvas, graph);
                let sink = crate::adding::SharedSink::new(Box::new(ToTest(tx)));
                s.set_batch_sink(Box::new(sink.clone()));
                let (mut ext, adder) = crate::adding::Ext::new(None, canvas, graph, Some(sink))
                    .expect("the extension");
                ext.spaces_mut().placed(graph, canvas, Cameras::default());
                let placed = ext.place_saved(s, others, held, &order);
                let world = placed.iter().find(|p| p.pid == room).and_then(|p| p.world);
                ((adder, world, canvas), ext)
            },
        )
        .expect("the null Stage");
        let world = world.expect("the room's World");
        let probe = |stage: &mut lince_stage::harness::StageHandle| -> WorldProbe {
            let (rtx, rrx) = mpsc::channel();
            stage.send(StageCtl::World(WorldCtl::Probe { world, reply: rtx }));
            rrx.recv_timeout(PATIENCE).expect("a probe")
        };
        let until = |stage: &mut lince_stage::harness::StageHandle,
                     what: &str,
                     cond: &dyn Fn(&WorldProbe) -> bool|
         -> WorldProbe {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let p = probe(stage);
                if cond(&p) {
                    return p;
                }
                assert!(Instant::now() < deadline, "{what}: {p:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let p = probe(&mut stage);
        assert_eq!(p.slabs, 4, "a slab for each card");
        assert_eq!(p.lights, vec![[100.0, 100.0, 300.0]], "the lamp at its row");
        assert!(
            p.materials >= 3,
            "the ground, the slabs', the room's: {}",
            p.materials
        );
        until(&mut stage, "the model lands", &|p| {
            p.models == 1 && p.imports_pending == 0
        });
        assert!(adder.show(room, None));
        until(&mut stage, "the hill's tiles as the view looks", &|p| {
            p.tiles > 0
        });
        let lighting = Lighting {
            ambient: [0.3, 0.3, 0.3],
            exposure_ev100: 6.0,
        };
        assert!(adder.save(vec![SceneOp::SetLighting {
            workspace: room,
            lighting: Some(lighting)
        }]));
        until(&mut stage, "the lighting changes", &|p| {
            p.ambient == [0.3, 0.3, 0.3]
        });
        let saved = batches.recv_timeout(PATIENCE).expect("saved");
        assert!(
            matches!(saved.ops.as_slice(), [SceneOp::SetLighting { workspace, .. }] if *workspace == room)
        );
        assert!(adder.save(vec![SceneOp::SetSpatial {
            pid: lamp,
            spatial: None
        }]));
        until(&mut stage, "the lamp's row becomes a card", &|p| {
            p.lights.is_empty() && p.slabs == 5
        });
        use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
        use lince_world::camera::Camera;
        use lince_world::math::DVec3;
        let ws_probe = |stage: &mut lince_stage::harness::StageHandle| -> WorkspacesProbe {
            let (rtx, rrx) = mpsc::channel();
            stage.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply: rtx }));
            rrx.recv_timeout(PATIENCE).expect("a probe")
        };
        let in_3d = |p: &WorkspacesProbe| p.views[0].2.map(|(w, c)| (w, c.pos));
        let until_ws = |stage: &mut lince_stage::harness::StageHandle,
                        what: &str,
                        cond: &dyn Fn(&WorkspacesProbe) -> bool| {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let p = ws_probe(stage);
                if cond(&p) {
                    return p;
                }
                assert!(Instant::now() < deadline, "{what}: {:?}", p.views);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let saved = lince_world::records::camera(&scene.workspaces[&room].cameras.spatial, 1.0);
        let p = ws_probe(&mut stage);
        let room_ws = p.views[0].0;
        assert_eq!(
            in_3d(&p),
            Some((world, saved.pos)),
            "shown in 3D through its saved camera"
        );
        let look = |x: f64| {
            Camera::from_yaw_pitch(
                DVec3::new(x, -900.0, 700.0),
                0.2,
                -0.5,
                saved.fov_y,
                saved.near,
                saved.aspect,
            )
        };
        stage.send(StageCtl::Workspaces(WorkspacesCtl::SpatialCamera {
            view: 0,
            camera: look(300.0),
        }));
        stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
            view: 0,
            workspace: canvas,
        }));
        let p = ws_probe(&mut stage);
        assert_eq!(
            (p.views[0].0, in_3d(&p)),
            (canvas, None),
            "Graph shows flat"
        );
        assert_eq!(
            p.kept[room_ws as usize].map(|(w, c)| (w, c.pos)),
            Some((world, look(300.0).pos)),
            "the room keeps the camera it was left at"
        );
        assert!(adder.show(room, None));
        until_ws(
            &mut stage,
            "the room in 3D through the camera it was left at",
            &|p| p.views[0].0 == room_ws && in_3d(p) == Some((world, look(300.0).pos)),
        );
        stage.send(StageCtl::Workspaces(WorkspacesCtl::SpatialCamera {
            view: 0,
            camera: look(-250.0),
        }));
        assert!(adder.show(graph, None));
        until_ws(&mut stage, "Graph flat", &|p| {
            p.views[0].0 == canvas && in_3d(p).is_none()
        });
        assert!(adder.save_camera(room));
        let cameras = loop {
            let b = batches
                .recv_timeout(PATIENCE)
                .expect("the room's cameras are saved");
            if let [
                SceneOp::SetWorkspace {
                    pid,
                    value: lince_scene::WorkspaceValue::Cameras(c),
                },
            ] = b.ops.as_slice()
                && *pid == room
            {
                break *c;
            }
        };
        let want = lince_world::records::camera_record(&look(-250.0));
        assert_eq!(
            cameras.spatial.pos, want.pos,
            "the 3D camera it was left at"
        );
        assert!(
            cameras
                .spatial
                .orient
                .iter()
                .zip(want.orient)
                .all(|(a, b)| (a - b).abs() < 1e-6)
        );
        stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
            view: 0,
            workspace: room_ws,
        }));
        assert_eq!(
            in_3d(&ws_probe(&mut stage)),
            Some((world, look(-250.0).pos))
        );
        let dims = |batches: &mpsc::Receiver<Batch>, pid: Pid| loop {
            let b = batches
                .recv_timeout(PATIENCE)
                .expect("the cameras are saved");
            if let [
                SceneOp::SetWorkspace {
                    pid: p,
                    value: lince_scene::WorkspaceValue::Cameras(c),
                },
            ] = b.ops.as_slice()
                && *p == pid
            {
                break *c;
            }
        };
        assert!(adder.spatial(room, false, None));
        until_ws(&mut stage, "the room flat", &|p| {
            p.views[0].0 == room_ws && in_3d(p).is_none()
        });
        let c = dims(&batches, room);
        assert_eq!(
            (c.dim, c.spatial.pos),
            (Dim::Flat, want.pos),
            "its mode saved, the 3D camera it was seen with kept"
        );
        assert!(adder.spatial(room, true, None));
        until_ws(
            &mut stage,
            "the room in 3D again through that camera",
            &|p| in_3d(p) == Some((world, look(-250.0).pos)),
        );
        assert_eq!(dims(&batches, room).dim, Dim::Spatial);
        assert!(adder.spatial(graph, true, None));
        assert_eq!(dims(&batches, graph).dim, Dim::Spatial);
        assert!(adder.show(graph, None));
        until_ws(&mut stage, "Graph in 3D over a World of its own", &|p| {
            p.views[0].0 == canvas && in_3d(p).is_some_and(|(w, _)| w != world)
        });
        assert!(adder.spatial(graph, false, None));
        until_ws(&mut stage, "Graph flat again", &|p| {
            p.views[0].0 == canvas && in_3d(p).is_none()
        });
        assert!(adder.show(graph, None));
        let deadline = Instant::now() + PATIENCE;
        while stage
            .probe(0)
            .is_none_or(|v| v.centre != [250.0, -100.0] || v.zoom != 1.0)
        {
            assert!(Instant::now() < deadline, "Graph shown");
            std::thread::sleep(Duration::from_millis(5));
        }
        stage.stop().expect("a clean stop");
        drop((content, dynamics));
    }
}
