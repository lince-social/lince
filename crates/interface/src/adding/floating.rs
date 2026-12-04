//! Runtime presentations of Record effects. Their authored settings belong to
//! the source Castle or Record. The derived placement, material and geometry
//! follow the Stage's resolved Record pose and disappear with the publication.
use super::*;
use crate::effects::{
    floating::{Face, Update},
    mesh, volume,
};
use lince_scene::spatial::MaterialSpec;
use lince_world::{
    effect::mesh::{Geometry, Shape},
    math::{Quat, Vec3},
    records::RecordChange,
};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Placed {
    wanted: BTreeMap<ItemId, Face>,
    rows: BTreeMap<ItemId, Row>,
    sphere: Option<Arc<Geometry>>,
}
struct Row {
    item: ItemId,
    pid: Pid,
    workspace: u8,
    material: Pid,
    slot: Option<(usize, u16)>,
    texture: Option<(Arc<str>, (u64, u64), bool, bool)>,
    geometry: Option<Arc<Geometry>>,
    views: BTreeMap<u32, (Arc<str>, (u64, u64), bool)>,
}
impl Row {
    fn unbind<H: Host>(&mut self, stage: &mut Stage<H>) {
        if let Some(slot) = self.slot.take() {
            if stage.world_material(self.workspace, self.material) == Some(slot)
                || stage.has_effect_mesh(self.workspace, self.pid)
            {
                stage.hide_material_effect(slot.0, slot.1);
            }
        }
        self.texture = None;
        stage.world_change(
            self.workspace,
            RecordChange::SlabMaterial {
                placement: self.pid,
                material: None,
            },
        );
        stage.world_change(self.workspace, RecordChange::MaterialRemoved(self.material));
    }
    fn release<H: Host>(mut self, stage: &mut Stage<H>, poster: Option<&Poster>) {
        for view in self.views.keys() {
            stage.hide_effect(*view, self.item);
        }
        if self.slot.is_some() {
            self.unbind(stage);
        }
        if self.geometry.is_some() {
            stage.set_effect_mesh(self.workspace, self.pid, None);
        }
        stage.remove_unsaved(&[self.pid]);
        if let Some(poster) = poster {
            let id = self.item;
            poster.post(move |w| w.remove_item(id));
        }
    }
    fn bind<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        ws_pid: Pid,
        face: &Face,
        steps: Option<u32>,
    ) -> bool {
        let mut slot = stage.world_material(self.workspace, self.material);
        if slot.is_none() || self.texture.as_ref().is_some_and(|key| key.3 != face.mesh) {
            let mut material = MaterialSpec::new(self.material, ws_pid);
            material.colour = [1.; 4];
            material.lit = face.mesh;
            stage.world_change(self.workspace, RecordChange::Material(material));
            stage.world_change(
                self.workspace,
                RecordChange::SlabMaterial {
                    placement: self.pid,
                    material: Some(self.material),
                },
            );
            slot = stage.world_material(self.workspace, self.material);
            self.texture = None;
        }
        if self.slot != slot {
            self.texture = None;
            self.slot = slot;
        }
        if let Some((world, slot)) = slot {
            let key = (face.program.clone(), face.report, face.frozen, face.mesh);
            if self.texture.as_ref() == Some(&key) {
                return true;
            }
            let cadence = effect_cadence(face.frozen);
            let effect = match steps {
                Some(n) => stage.show_volume_effect_on_material(
                    world,
                    slot,
                    &face.program,
                    n,
                    cadence,
                    Some(face.report),
                ),
                None => stage.show_effect_on_material(
                    world,
                    slot,
                    &face.program,
                    cadence,
                    Some(face.report),
                ),
            };
            if effect.is_some() {
                self.texture = Some(key);
                return true;
            }
        }
        self.unbind(stage);
        false
    }

    fn show<H: Host>(&mut self, stage: &mut Stage<H>, views: &[u32], face: &Face, material: bool) {
        let wanted: BTreeSet<_> = views
            .iter()
            .copied()
            .filter(|v| !material || !stage.is_spatial(*v))
            .collect();
        self.views.retain(|view, _| {
            if wanted.contains(view) {
                true
            } else {
                stage.hide_effect(*view, self.item);
                false
            }
        });
        let display = (face.program.clone(), face.report, face.frozen);
        for v in wanted {
            if self.views.get(&v) == Some(&display) {
                continue;
            }
            let same_mode = lince_wire::effect_inputs::enabled()
                && self
                    .views
                    .get(&v)
                    .is_some_and(|old| volume::steps_of(&old.0) == volume::steps_of(&face.program));
            if !same_mode && self.views.remove(&v).is_some() {
                stage.hide_effect(v, self.item);
            }
            let cadence = effect_cadence(face.frozen);
            let accepted = match volume::steps_of(&face.program) {
                Some(steps) => stage
                    .show_volume_effect(
                        v,
                        self.item,
                        &face.program,
                        steps,
                        cadence,
                        Some(face.report),
                    )
                    .is_some(),
                None => stage
                    .show_effect(v, self.item, &face.program, cadence, Some(face.report))
                    .is_some(),
            };
            if accepted {
                self.views.insert(v, display.clone());
            }
        }
    }
}

impl Placed {
    pub fn update(&mut self, changes: Update) {
        for (item, face) in changes {
            if let Some(face) = face {
                self.wanted.insert(item, face);
            } else {
                self.wanted.remove(&item);
            }
        }
    }
    pub fn contains(&self, item: ItemId) -> bool {
        self.wanted.contains_key(&item)
    }

    /// Drop old albedos before the ordinary material binder can reuse a
    /// numeric slot in a replacement World. A material UID names its owner.
    pub fn world_changed<H: Host>(&mut self, stage: &mut Stage<H>) {
        for row in self.rows.values_mut() {
            if let Some(at) = row.slot
                && stage.world_material(row.workspace, row.material) != Some(at)
            {
                stage.hide_material_effect(at.0, at.1);
                row.texture = None;
                row.slot = None;
                stage.world_change(
                    row.workspace,
                    RecordChange::SlabMaterial {
                        placement: row.pid,
                        material: None,
                    },
                );
                stage.world_change(row.workspace, RecordChange::MaterialRemoved(row.material));
            }
        }
    }
    pub fn sync<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        spaces: &crate::spaces::Spaces,
        bodies: &HashMap<ItemId, Arc<Geometry>>,
        poster: Option<&Poster>,
    ) {
        if self.wanted.is_empty() && self.rows.is_empty() {
            return;
        }
        let stale: Vec<_> = self
            .rows
            .iter()
            .filter(|(owner, row)| {
                !self.wanted.contains_key(owner)
                    || stage.item_workspace(**owner) != Some(row.workspace)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            if let Some(row) = self.rows.remove(&id) {
                row.release(stage, poster);
            }
        }
        let views: Vec<_> = (0..stage.output_descs().len())
            .filter_map(|o| stage.canvas_view(o))
            .collect();
        let mut shapes_left = mesh::BODIES_MOST;
        for (&owner, face) in &self.wanted {
            let Some(owner_row) = stage.item_row(owner) else {
                continue;
            };
            let index = owner_row as usize;
            let pl = &stage.shell().placements;
            let (ws, record, h, hidden) = (
                pl.workspace[index],
                pl.resolved[index],
                pl.half_ext[index],
                pl.hidden(owner_row),
            );
            let steps = volume::steps_of(&face.program);
            if hidden || steps.is_some() && !volume::shown() {
                if let Some(row) = self.rows.remove(&owner) {
                    row.release(stage, poster);
                }
                continue;
            }
            let presented: Vec<_> = views
                .iter()
                .copied()
                .filter(|v| stage.shell().views[*v as usize].workspace == ws)
                .collect();
            if presented.is_empty() {
                if let Some(row) = self.rows.remove(&owner) {
                    row.release(stage, poster);
                }
                continue;
            }
            let camera = presented.iter().find_map(|v| stage.spatial_camera(*v));
            let spatial = camera.is_some();
            let shape = if !spatial || !mesh::shown() || shapes_left == 0 {
                None
            } else if face.mesh {
                bodies.get(&owner).cloned()
            } else if face.placement.sphere {
                Some(
                    self.sphere
                        .get_or_insert_with(|| {
                            Arc::new(lince_world::effect::mesh::shape(Shape::Sphere))
                        })
                        .clone(),
                )
            } else {
                None
            };
            let orientation = camera.map(|c| c.orient);
            if !self.rows.contains_key(&owner) {
                let pid = Pid::generate();
                let (pose, half) = placement(record, h, face, orientation, shape.is_some());
                let Some(item) = stage.presentation_item(ws, pid, pose, half) else {
                    continue;
                };
                self.rows.insert(
                    owner,
                    Row {
                        item,
                        pid,
                        workspace: ws,
                        material: Pid::generate(),
                        slot: None,
                        texture: None,
                        geometry: None,
                        views: Default::default(),
                    },
                );
            }
            let Some(row) = self.rows.get_mut(&owner) else {
                continue;
            };
            if let Some(effect_row) = stage.item_row(row.item) {
                let capture = stage.capture_policy(owner_row).1;
                stage.set_capture_allowed(effect_row, capture);
            }
            let needs_image = shape.is_some() && (!face.mesh || face.program.contains("fn shade("));
            let shape = if needs_image {
                shape
                    .filter(|_| row.bind(stage, spaces.pid_of(ws).unwrap_or(Pid::NIL), face, steps))
            } else {
                if row.slot.is_some() {
                    row.unbind(stage);
                }
                shape
            };
            let same = match (&row.geometry, &shape) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same || shape.is_some() && !stage.has_effect_mesh(ws, row.pid) {
                let geometry = shape.as_deref().map(stage_geometry);
                if stage.set_effect_mesh(ws, row.pid, geometry.as_ref()) {
                    row.geometry = shape;
                } else {
                    if row.geometry.take().is_some() {
                        stage.set_effect_mesh(ws, row.pid, None);
                    }
                    if row.slot.is_some() {
                        row.unbind(stage);
                    }
                }
            }
            let body = row.geometry.is_some();
            if body {
                shapes_left -= 1;
            }
            let (pose, half) = placement(record, h, face, orientation, body);
            stage.place_presentation(row.item, pose, half);
            row.show(stage, &presented, face, body);
        }
    }
}

fn placement(
    record: Pose,
    half: [f32; 3],
    face: &Face,
    camera: Option<Quat>,
    solid: bool,
) -> (Pose, [f32; 3]) {
    let p = face.placement;
    let rotation = Quat::from_array(record.rot);
    let facing = if p.billboard {
        camera.unwrap_or(rotation)
    } else {
        rotation
    };
    let side = p.size * 0.5;
    let centre = rotation.rotate(Vec3::new(
        0.,
        -half[1] + side,
        if camera.is_some() { p.elevation } else { 0. },
    )) * record.scale;
    let depth = if solid { side } else { 0. };
    let offset = centre + facing.rotate(Vec3::Z) * (depth * record.scale);
    (
        Pose {
            pos: [
                record.pos[0] + f64::from(offset.x),
                record.pos[1] + f64::from(offset.y),
                record.pos[2] + f64::from(offset.z),
            ],
            rot: facing.to_array(),
            scale: record.scale,
        },
        [side, side, depth],
    )
}

fn stage_geometry(source: &Geometry) -> Geometry {
    let mut geometry = source.clone();
    for vertex in &mut geometry.vertices {
        vertex.position.swap(1, 2);
        vertex.normal.swap(1, 2);
    }
    for triangle in geometry.indices.chunks_exact_mut(3) {
        triangle.swap(1, 2);
    }
    geometry
}
