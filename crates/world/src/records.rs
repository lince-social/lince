use crate::camera::Camera;
use crate::collide::Colliders;
use crate::gpu::MAX_LIGHTS;
use crate::math::{DVec3, Quat, Vec3};
use crate::mesh::{MeshId, Meshes};
use crate::model::{Entered, ModelAsset};
use crate::terrain::{Effect, Field, Preset};
use crate::world::{
    Exposure, Light, LightKind, Material, Object, ObjectId, ObjectKind, Pattern, Pose, World,
};
use lince_scene::spatial::{LightDrive, TaskReading};
use lince_scene::{
    Content, InstanceSpec, LightSpec, Lighting, MaterialSpec, Pid, Spatial, SpatialCamera,
    TerrainEffectSpec, TerrainPreset, Texture, WorldPos,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct WorkspaceRecords {
    pub lighting: Lighting,
    pub materials: Vec<MaterialSpec>,
    pub records: Vec<(Pid, Content, Spatial)>,
    pub slab_materials: Vec<(Pid, Pid)>,
    pub assets: PathBuf,
}

#[derive(Clone, Debug)]
pub enum RecordChange {
    Material(MaterialSpec),
    MaterialRemoved(Pid),
    Spatial {
        placement: Pid,
        content: Content,
        record: Option<Spatial>,
    },
    Lighting(Lighting),
    Content { placement: Pid, content: Content },
    SlabMaterial {
        placement: Pid,
        material: Option<Pid>,
    },
    LightDrive { placement: Pid, drive: LightDrive },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub pos: DVec3,
    pub rot: Quat,
    pub area_scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Model,
    Splats,
    Texture,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssetWanted {
    pub id: String,
    pub kind: AssetKind,
    pub dir: PathBuf,
}

pub fn asset_source(dir: &Path, kind: AssetKind) -> Option<PathBuf> {
    let names: &[&str] = match kind {
        AssetKind::Model => &["source.glb", "source.gltf"],
        AssetKind::Splats => &["source.gcloud", "source.ply"],
        AssetKind::Texture => &["source.png", "source.jpg", "source.jpeg", "source.webp"],
    };
    names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

pub fn material(s: &MaterialSpec) -> Material {
    let pattern = match &s.texture {
        Texture::Plain | Texture::Asset(_) => Pattern::None,
        Texture::Grain => Pattern::Grain,
        Texture::Tiles { grout } => Pattern::Tiles { grout: *grout },
        Texture::Brushed => Pattern::Brushed,
    };
    Material {
        lit: s.lit,
        colour: s.colour,
        roughness: s.roughness,
        metallic: s.metallic,
        emissive: s.emissive,
        cast: s.cast_shadows,
        receive: s.receive_shadows,
        pattern,
        pattern_colour: s.pattern_colour,
        texture: None,
        repeat: [s.repeat; 2],
        cutout: s.cutout,
    }
}

pub fn light(s: &LightSpec, pos: DVec3) -> Light {
    let dir = Vec3::new(s.dir[0], s.dir[1], s.dir[2]);
    let dir = if dir.length() > 0.0 {
        dir.normalize_or_zero()
    } else {
        -Vec3::Z
    };
    let (kind, range) = match s.kind {
        lince_scene::LightKind::Point => (LightKind::Point, s.range),
        lince_scene::LightKind::Spot { inner, outer } => {
            (LightKind::Spot { inner, outer }, s.range)
        }
        lince_scene::LightKind::Directional => (LightKind::Directional, f32::MAX),
    };
    Light {
        kind,
        pos,
        dir,
        colour: s.colour,
        intensity: s.intensity,
        range,
        shadow: s.shadow,
        enabled: s.enabled,
    }
}

pub fn effect(s: &TerrainEffectSpec, centre: [f64; 2]) -> Effect {
    let preset = match s.preset {
        TerrainPreset::Hill => Preset::Hill,
        TerrainPreset::Valley => Preset::Valley,
        TerrainPreset::Slope => Preset::Slope,
        TerrainPreset::Ring => Preset::Ring,
        TerrainPreset::Formula(_) => Preset::Formula,
    };
    Effect {
        centre,
        rotation: s.rotation,
        preset,
        amplitude: s.amplitude,
        extent: s.radii,
        falloff: s.falloff,
        formula: None,
        enabled: s.enabled,
    }
}

pub fn lighting(l: &Lighting) -> ([f32; 3], Exposure) {
    (l.ambient, Exposure::ev100(l.exposure_ev100))
}

pub fn position(p: &WorldPos) -> DVec3 {
    let c = lince_scene::CELL_UNITS;
    DVec3::new(
        p.cell[0] as f64 * c + p.offset[0],
        p.cell[1] as f64 * c + p.offset[1],
        p.cell[2] as f64 * c + p.offset[2],
    )
}

pub fn orientation(q: &lince_scene::Quat) -> Quat {
    let r = Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    };
    let n = (r.x * r.x + r.y * r.y + r.z * r.z + r.w * r.w).sqrt();
    if n > 0.0 && n.is_finite() {
        Quat {
            x: r.x / n,
            y: r.y / n,
            z: r.z / n,
            w: r.w / n,
        }
    } else {
        Quat::IDENTITY
    }
}

pub fn camera(c: &SpatialCamera, aspect: f32) -> Camera {
    Camera {
        pos: position(&c.pos),
        orient: orientation(&c.orient),
        fov_y: c.fov_y,
        near: c.near,
        aspect,
    }
}

pub fn camera_record(c: &Camera) -> SpatialCamera {
    SpatialCamera {
        pos: WorldPos::from_units([c.pos.x, c.pos.y, c.pos.z]),
        orient: [c.orient.x, c.orient.y, c.orient.z, c.orient.w],
        fov_y: c.fov_y,
        near: c.near,
    }
}

pub fn instance_pose(s: &InstanceSpec, at: &Placed) -> Pose {
    let k = s.scale * at.area_scale;
    Pose {
        pos: at.pos,
        rot: at.rot,
        scale: Vec3::new(k, k, k),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlabFace {
    pub centre: DVec3,
    pub rot: Quat,
    pub half: [f32; 3],
    pub tint: u32,
}

#[derive(Clone, Debug)]
enum Made {
    Light {
        slot: usize,
    },
    Terrain,
    Waiting,
    Model {
        objects: Vec<ObjectId>,
    },
    Splats {
        object: ObjectId,
    },
}

#[derive(Clone, Debug)]
struct Held {
    record: Spatial,
    content: Content,
    at: Placed,
    made: Made,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    pub terrain: bool,
    pub statics: bool,
}

impl Synced {
    fn or(self, o: Synced) -> Synced {
        Synced {
            terrain: self.terrain || o.terrain,
            statics: self.statics || o.statics,
        }
    }
}

#[derive(Debug, Default)]
pub struct WorldSync {
    materials: HashMap<Pid, u16>,
    free_materials: Vec<u16>,
    slab_material: u16,
    slab_materials: HashMap<Pid, Pid>,
    slab_meshes: HashMap<Pid, MeshId>,
    unit_box: MeshId,
    lights: [Option<Pid>; MAX_LIGHTS],
    held: HashMap<Pid, Held>,
    slabs: HashMap<u32, (ObjectId, Option<Pid>)>,
    entered: HashMap<String, (Arc<ModelAsset>, Entered)>,
    assets: PathBuf,
    wanted: Vec<AssetWanted>,
    asked: HashMap<String, AssetKind>,
    drives: HashMap<Pid, LightDrive>,
    readings: HashMap<Pid, TaskReading>,
    textures_on: bool,
    material_assets: HashMap<Pid, String>,
    textures: HashMap<String, u32>,
    textures_asked: HashSet<String>,
    textures_failed: HashMap<String, String>,
    textures_freed: Vec<(String, u32)>,
}

impl WorldSync {
    pub fn install(
        records: &WorkspaceRecords,
        world: &mut World,
        meshes: &mut Meshes,
        resolve: impl Fn(Pid) -> Option<Placed>,
    ) -> (WorldSync, Synced) {
        let mut s = WorldSync {
            assets: records.assets.clone(),
            unit_box: meshes.add_unit_box(),
            ..WorldSync::default()
        };
        s.slab_material = world.add_material(Material::default());
        let (ambient, exposure) = lighting(&records.lighting);
        world.ambient = ambient;
        world.exposure = exposure;
        for m in &records.materials {
            s.set_material(m, world);
        }
        s.slab_materials = records.slab_materials.iter().copied().collect();
        let mut synced = Synced::default();
        for (pid, content, record) in &records.records {
            let at = resolve(*pid);
            synced = synced.or(s.set_record(
                *pid,
                content.clone(),
                Some(record.clone()),
                at,
                world,
                meshes,
                0,
            ));
        }
        (s, synced)
    }

    pub fn apply(
        &mut self,
        change: &RecordChange,
        world: &mut World,
        meshes: &mut Meshes,
        serial: u64,
        resolve: impl Fn(Pid) -> Option<Placed>,
    ) -> Synced {
        match change {
            RecordChange::Material(m) => {
                self.set_material(m, world);
                Synced::default()
            }
            RecordChange::MaterialRemoved(pid) => {
                self.name_texture(*pid, None);
                if let Some(slot) = self.materials.remove(pid) {
                    world.set_material(slot, Material::default());
                    self.free_materials.push(slot);
                    self.retint_slabs(world, meshes);
                }
                Synced::default()
            }
            RecordChange::Spatial {
                placement,
                content,
                record,
            } => {
                let at = resolve(*placement).or_else(|| self.held.get(placement).map(|h| h.at));
                self.set_record(
                    *placement,
                    content.clone(),
                    record.clone(),
                    at,
                    world,
                    meshes,
                    serial,
                )
            }
            RecordChange::Lighting(l) => {
                let (ambient, exposure) = lighting(l);
                world.ambient = ambient;
                world.exposure = exposure;
                world.serials.world += 1;
                Synced::default()
            }
            RecordChange::Content { placement, content } => {
                let Some(h) = self.held.get(placement) else {
                    return Synced::default();
                };
                if h.content == *content {
                    return Synced::default();
                }
                let (record, at) = (h.record.clone(), h.at);
                self.set_record(
                    *placement,
                    content.clone(),
                    Some(record),
                    Some(at),
                    world,
                    meshes,
                    serial,
                )
            }
            RecordChange::SlabMaterial {
                placement,
                material,
            } => {
                match material {
                    Some(m) => self.slab_materials.insert(*placement, *m),
                    None => self.slab_materials.remove(placement),
                };
                self.retint_slabs(world, meshes);
                Synced::default()
            }
            RecordChange::LightDrive { placement, drive } => {
                match drive {
                    LightDrive::Constant => self.drives.remove(placement),
                    d => self.drives.insert(*placement, *d),
                };
                self.relight(*placement, world);
                Synced::default()
            }
        }
    }

    pub fn set_light_reading(
        &mut self,
        placement: Pid,
        reading: Option<TaskReading>,
        world: &mut World,
    ) -> bool {
        let before = self.readings.get(&placement).copied();
        if before == reading {
            return false;
        }
        match reading {
            Some(r) => self.readings.insert(placement, r),
            None => self.readings.remove(&placement),
        };
        let drive = self.light_drive(placement);
        drive != LightDrive::Constant
            && drive.strength(before) != drive.strength(reading)
            && self.relight(placement, world)
    }

    pub fn light_drive(&self, placement: Pid) -> LightDrive {
        self.drives.get(&placement).copied().unwrap_or_default()
    }

    fn shine(&self, placement: Pid, spec: &LightSpec, pos: DVec3) -> Light {
        let mut l = light(spec, pos);
        l.intensity *= self
            .light_drive(placement)
            .strength(self.readings.get(&placement).copied());
        l
    }

    fn relight(&self, placement: Pid, world: &mut World) -> bool {
        if let Some(Held {
            record: Spatial::Light(spec),
            made: Made::Light { slot },
            at,
            ..
        }) = self.held.get(&placement)
        {
            world.set_light(*slot, Some(self.shine(placement, spec, at.pos)));
            return true;
        }
        false
    }

    pub fn enable_textures(&mut self) {
        if self.textures_on {
            return;
        }
        self.textures_on = true;
        let ids: Vec<String> = self.material_assets.values().cloned().collect();
        for id in ids {
            self.want_texture(&id);
        }
    }

    pub fn waits_for_texture(&self, id: &str) -> bool {
        self.textures_asked.contains(id)
    }

    pub fn texture_ready(&mut self, id: &str, slot: u32, world: &mut World) -> bool {
        self.textures_asked.remove(id);
        if !self.material_assets.values().any(|a| a == id) {
            return false;
        }
        self.textures.insert(id.to_string(), slot);
        for (m, a) in &self.material_assets {
            if a == id
                && let Some(&s) = self.materials.get(m)
            {
                world.set_material_texture(s, Some(slot));
            }
        }
        true
    }

    pub fn texture_failed(&mut self, id: &str, why: &str) {
        self.textures_asked.remove(id);
        self.textures_failed.insert(id.to_string(), why.to_string());
    }

    pub fn texture_failure(&self, id: &str) -> Option<&str> {
        self.textures_failed.get(id).map(String::as_str)
    }

    pub fn texture_slot(&self, id: &str) -> Option<u32> {
        self.textures.get(id).copied()
    }

    pub fn take_freed_textures(&mut self) -> Vec<(String, u32)> {
        std::mem::take(&mut self.textures_freed)
    }

    fn want_texture(&mut self, id: &str) {
        if !self.textures_on
            || self.textures.contains_key(id)
            || self.textures_asked.contains(id)
            || self.textures_failed.contains_key(id)
            || !lince_scene::spatial::is_asset_id(id)
        {
            return;
        }
        self.textures_asked.insert(id.to_string());
        self.wanted.push(AssetWanted {
            dir: self.assets.join(id),
            id: id.to_string(),
            kind: AssetKind::Texture,
        });
    }

    fn name_texture(&mut self, pid: Pid, id: Option<&str>) {
        let old = match id {
            Some(id) => self.material_assets.insert(pid, id.to_string()),
            None => self.material_assets.remove(&pid),
        };
        if let Some(id) = id {
            self.want_texture(id);
        }
        if let Some(old) =
            old.filter(|o| Some(o.as_str()) != id && !self.material_assets.values().any(|a| a == o))
        {
            self.textures_asked.remove(&old);
            self.textures_failed.remove(&old);
            if let Some(slot) = self.textures.remove(&old) {
                self.textures_freed.push((old, slot));
            }
        }
    }

    pub fn moved(
        &mut self,
        placement: Pid,
        at: Placed,
        world: &mut World,
        meshes: &mut Meshes,
        serial: u64,
    ) -> Synced {
        let Some(h) = self.held.get(&placement) else {
            return Synced::default();
        };
        if h.at == at {
            return Synced::default();
        }
        let (content, record) = (h.content.clone(), h.record.clone());
        match (&record, &h.made) {
            (Spatial::Light(spec), Made::Light { slot }) => {
                let slot = *slot;
                world.set_light(slot, Some(self.shine(placement, spec, at.pos)));
                if let Some(h) = self.held.get_mut(&placement) {
                    h.at = at;
                }
                Synced::default()
            }
            (Spatial::Instance(spec), Made::Model { objects }) => {
                let pose = instance_pose(spec, &at);
                for &o in objects {
                    world.set_pose(o, pose, meshes);
                }
                if let Some(h) = self.held.get_mut(&placement) {
                    h.at = at;
                }
                Synced {
                    terrain: false,
                    statics: true,
                }
            }
            (Spatial::Instance(spec), Made::Splats { object }) => {
                world.set_pose(*object, instance_pose(spec, &at), meshes);
                if let Some(h) = self.held.get_mut(&placement) {
                    h.at = at;
                }
                Synced::default()
            }
            _ => self.set_record(
                placement,
                content,
                Some(record),
                Some(at),
                world,
                meshes,
                serial,
            ),
        }
    }

    pub fn material_slot(&self, material: Pid) -> Option<u16> {
        self.materials.get(&material).copied()
    }

    pub fn placements(&self) -> impl Iterator<Item = Pid> + '_ {
        self.held.keys().copied()
    }

    pub fn placed(&self, placement: Pid) -> Option<Placed> {
        self.held.get(&placement).map(|h| h.at)
    }

    pub fn cloud_placements(&self) -> impl Iterator<Item = (Pid, ObjectId)> + '_ {
        self.held.iter().filter_map(|(p, h)| match h.made {
            Made::Splats { object } => Some((*p, object)),
            _ => None,
        })
    }

    pub fn field(&self) -> Field {
        let mut effects: BTreeMap<Pid, Effect> = BTreeMap::new();
        for (pid, h) in &self.held {
            if let Spatial::Terrain(spec) = &h.record {
                effects.insert(*pid, effect(spec, [h.at.pos.x, h.at.pos.y]));
            }
        }
        Field {
            effects: effects
                .into_values()
                .filter(|e| e.enabled && e.amplitude != 0.0)
                .collect(),
        }
    }

    pub fn take_wanted(&mut self) -> Vec<AssetWanted> {
        std::mem::take(&mut self.wanted)
    }

    pub fn model_ready(
        &mut self,
        id: &str,
        asset: Arc<ModelAsset>,
        world: &mut World,
        meshes: &mut Meshes,
    ) -> Synced {
        self.asked.remove(id);
        let free = &mut self.free_materials;
        let entered = asset.enter_with(meshes, |m| match free.pop() {
            Some(slot) => {
                world.set_material(slot, m);
                slot
            }
            None => world.add_material(m),
        });
        self.entered.insert(id.to_string(), (asset, entered));
        let waiting: Vec<Pid> = self
            .held
            .iter()
            .filter(|(_, h)| {
                matches!(h.made, Made::Waiting)
                    && source_of(&h.content).is_some_and(|(s, k)| s == id && k == AssetKind::Model)
            })
            .map(|(p, _)| *p)
            .collect();
        let mut synced = Synced::default();
        for p in waiting {
            synced = synced.or(self.make_model(p, world, meshes));
        }
        synced
    }

    pub fn cloud_frame(
        &mut self,
        id: &str,
        world: &mut World,
        meshes: &Meshes,
    ) -> Vec<(Pid, ObjectId)> {
        self.asked.remove(id);
        let waiting: Vec<Pid> = self
            .held
            .iter()
            .filter(|(_, h)| {
                matches!(h.made, Made::Waiting)
                    && source_of(&h.content).is_some_and(|(s, k)| s == id && k == AssetKind::Splats)
            })
            .map(|(p, _)| *p)
            .collect();
        let mut out = Vec::new();
        for p in waiting {
            let Some(h) = self.held.get_mut(&p) else {
                continue;
            };
            let Spatial::Instance(spec) = &h.record else {
                continue;
            };
            let object = world.add(
                Object {
                    kind: ObjectKind::Splats,
                    pose: instance_pose(spec, &h.at),
                    mesh: MeshId::NONE,
                    material: 0,
                    tint: u32::MAX,
                    flags: 0,
                    hidden: false,
                },
                meshes,
            );
            h.made = Made::Splats { object };
            out.push((p, object));
        }
        out
    }

    pub fn import_failed(&mut self, id: &str) {
        self.asked.remove(id);
    }

    pub fn waits_for(&self, id: &str) -> bool {
        self.asked.contains_key(id)
    }

    pub fn models_pending(&self) -> bool {
        self.asked.values().any(|k| *k == AssetKind::Model)
    }

    pub fn slab(
        &mut self,
        key: u32,
        placement: Option<Pid>,
        face: SlabFace,
        world: &mut World,
        meshes: &Meshes,
    ) -> Synced {
        let out = face.rot.rotate(Vec3::Z);
        let d = face.half[2] as f64;
        let centre = DVec3::new(
            face.centre.x - out.x as f64 * d,
            face.centre.y - out.y as f64 * d,
            face.centre.z - out.z as f64 * d,
        );
        let pose = Pose {
            pos: centre,
            rot: face.rot,
            scale: Vec3::new(2.0 * face.half[0], 2.0 * face.half[1], 2.0 * face.half[2]),
        };
        let material = self.slab_material_of(placement);
        let obj = Object {
            kind: ObjectKind::Slab,
            pose,
            mesh: self.slab_mesh_of(placement),
            material,
            tint: if self.uses_own_material(placement) {
                u32::MAX
            } else {
                face.tint
            },
            flags: 0,
            hidden: false,
        };
        match self.slabs.get(&key) {
            Some(&(id, _)) => {
                let same = world.get(id).is_some_and(|o| *o == obj);
                if !same {
                    world.update(id, obj, meshes);
                }
                self.slabs.insert(key, (id, placement));
                Synced {
                    terrain: false,
                    statics: !same,
                }
            }
            None => {
                let id = world.add(obj, meshes);
                self.slabs.insert(key, (id, placement));
                Synced {
                    terrain: false,
                    statics: true,
                }
            }
        }
    }

    pub fn remove_slab(&mut self, key: u32, world: &mut World, serial: u64) -> Synced {
        match self.slabs.remove(&key) {
            Some((id, _)) => {
                world.remove(id, serial);
                Synced {
                    terrain: false,
                    statics: true,
                }
            }
            None => Synced::default(),
        }
    }

    pub fn slab_keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.slabs.keys().copied()
    }

    pub fn set_slab_mesh(
        &mut self,
        placement: Pid,
        data: Option<&crate::mesh::MeshData>,
        world: &mut World,
        meshes: &mut Meshes,
        serial: u64,
    ) -> Synced {
        let old = self.slab_meshes.remove(&placement);
        if let Some(data) = data {
            let id = meshes.add(data);
            self.slab_meshes.insert(placement, id);
        }
        let mesh = self.slab_mesh_of(Some(placement));
        let slabs: Vec<ObjectId> = self
            .slabs
            .values()
            .filter(|(_, p)| *p == Some(placement))
            .map(|(id, _)| *id)
            .collect();
        for id in slabs {
            let Some(mut obj) = world.get(id).copied() else {
                continue;
            };
            if obj.mesh != mesh {
                obj.mesh = mesh;
                world.update(id, obj, meshes);
            }
        }
        if let Some(old) = old {
            meshes.remove(old, serial);
        }
        Synced::default()
    }

    pub fn has_slab_mesh(&self, placement: Pid) -> bool {
        self.slab_meshes.contains_key(&placement)
    }

    pub fn slab_mesh(&self, placement: Pid) -> Option<MeshId> {
        self.slab_meshes.get(&placement).copied()
    }

    pub fn colliders(&self, world: &World, meshes: &Meshes, version: u64) -> Colliders {
        let mut c = Colliders::from_world(world, meshes, Some(self.field()));
        for (pid, h) in &self.held {
            if let (Made::Model { .. }, Spatial::Instance(spec), Some((id, _))) =
                (&h.made, &h.record, source_of(&h.content))
                && let Some((asset, _)) = self.entered.get(&id)
            {
                c.add_mesh_tagged(
                    asset.collider.clone(),
                    instance_pose(spec, &h.at),
                    Some(pid.0),
                );
            }
        }
        c.version = version;
        c
    }

    fn set_material(&mut self, m: &MaterialSpec, world: &mut World) {
        let asset = match &m.texture {
            Texture::Asset(id) => Some(id.to_string()),
            _ => None,
        };
        if let Some(id) = &asset
            && self.textures_failed.remove(id).is_some()
        {
            self.textures_asked.remove(id);
        }
        self.name_texture(m.pid, asset.as_deref());
        let mut mat = material(m);
        mat.texture = asset
            .as_deref()
            .and_then(|id| self.textures.get(id))
            .copied();
        match self.materials.get(&m.pid) {
            Some(&slot) => world.set_material(slot, mat),
            None => {
                let slot = match self.free_materials.pop() {
                    Some(slot) => {
                        world.set_material(slot, mat);
                        slot
                    }
                    None => world.add_material(mat),
                };
                self.materials.insert(m.pid, slot);
            }
        }
    }

    fn slab_material_of(&self, placement: Option<Pid>) -> u16 {
        placement
            .and_then(|p| self.slab_materials.get(&p))
            .and_then(|m| self.materials.get(m))
            .copied()
            .unwrap_or(self.slab_material)
    }

    fn slab_mesh_of(&self, placement: Option<Pid>) -> MeshId {
        placement
            .and_then(|p| self.slab_meshes.get(&p))
            .copied()
            .unwrap_or(self.unit_box)
    }

    fn uses_own_material(&self, placement: Option<Pid>) -> bool {
        self.slab_material_of(placement) != self.slab_material
    }

    fn retint_slabs(&mut self, world: &mut World, meshes: &Meshes) {
        let slabs: Vec<(u32, ObjectId, Option<Pid>)> = self
            .slabs
            .iter()
            .map(|(k, (id, p))| (*k, *id, *p))
            .collect();
        for (_, id, placement) in slabs {
            let Some(mut obj) = world.get(id).copied() else {
                continue;
            };
            let material = self.slab_material_of(placement);
            if obj.material != material {
                obj.material = material;
                world.update(id, obj, meshes);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "a record, its placement, and the World it changes"
    )]
    fn set_record(
        &mut self,
        pid: Pid,
        content: Content,
        record: Option<Spatial>,
        at: Option<Placed>,
        world: &mut World,
        meshes: &mut Meshes,
        serial: u64,
    ) -> Synced {
        let mut synced = self.unmake(pid, world, meshes, serial);
        let Some(record) = record else {
            return synced;
        };
        if !record.fits(&content) {
            return synced;
        }
        let at = at.unwrap_or(Placed {
            pos: DVec3::ZERO,
            rot: Quat::IDENTITY,
            area_scale: 1.0,
        });
        let made = match &record {
            Spatial::Light(spec) => match self.lights.iter().position(Option::is_none) {
                Some(slot) => {
                    world.set_light(slot, Some(self.shine(pid, spec, at.pos)));
                    self.lights[slot] = Some(pid);
                    Made::Light { slot }
                }
                None => Made::Waiting,
            },
            Spatial::Terrain(_) => {
                synced.terrain = true;
                synced.statics = true;
                Made::Terrain
            }
            Spatial::Instance(_) => Made::Waiting,
        };
        self.held.insert(
            pid,
            Held {
                record,
                content,
                at,
                made,
            },
        );
        if matches!(self.held.get(&pid).map(|h| &h.made), Some(Made::Waiting)) {
            synced = synced.or(self.make_instance(pid, world, meshes));
        }
        synced
    }

    fn make_instance(&mut self, pid: Pid, world: &mut World, meshes: &mut Meshes) -> Synced {
        let Some((id, kind)) = self.held.get(&pid).and_then(|h| source_of(&h.content)) else {
            return Synced::default();
        };
        match kind {
            AssetKind::Model if self.entered.contains_key(&id) => {
                self.make_model(pid, world, meshes)
            }
            _ => {
                if !self.asked.contains_key(&id) && lince_scene::spatial::is_asset_id(&id) {
                    self.asked.insert(id.clone(), kind);
                    self.wanted.push(AssetWanted {
                        dir: self.assets.join(&id),
                        id,
                        kind,
                    });
                }
                Synced::default()
            }
        }
    }

    fn make_model(&mut self, pid: Pid, world: &mut World, meshes: &mut Meshes) -> Synced {
        let Some(h) = self.held.get_mut(&pid) else {
            return Synced::default();
        };
        let (Spatial::Instance(spec), Some((id, _))) = (&h.record, source_of(&h.content)) else {
            return Synced::default();
        };
        let Some((asset, entered)) = self.entered.get(&id) else {
            return Synced::default();
        };
        let objects = asset.instance(entered, world, meshes, instance_pose(spec, &h.at));
        h.made = Made::Model { objects };
        Synced {
            terrain: false,
            statics: true,
        }
    }

    fn unmake(&mut self, pid: Pid, world: &mut World, meshes: &mut Meshes, serial: u64) -> Synced {
        let Some(h) = self.held.remove(&pid) else {
            return Synced::default();
        };
        match h.made {
            Made::Light { slot } => {
                world.set_light(slot, None);
                self.lights[slot] = None;
                if let Some(next) = self
                    .held
                    .iter()
                    .find(|(_, h)| {
                        matches!(h.record, Spatial::Light(_)) && matches!(h.made, Made::Waiting)
                    })
                    .map(|(p, _)| *p)
                    && let Some(Held {
                        record: Spatial::Light(spec),
                        at,
                        ..
                    }) = self.held.get(&next)
                {
                    let l = self.shine(next, spec, at.pos);
                    world.set_light(slot, Some(l));
                    self.lights[slot] = Some(next);
                    if let Some(h) = self.held.get_mut(&next) {
                        h.made = Made::Light { slot };
                    }
                }
                Synced::default()
            }
            Made::Terrain => Synced {
                terrain: true,
                statics: true,
            },
            Made::Waiting => Synced::default(),
            Made::Model { objects } => {
                for o in objects {
                    world.remove(o, serial);
                }
                if let Some((id, _)) = source_of(&h.content) {
                    self.leave_if_unused(&id, world, meshes, serial);
                }
                Synced {
                    terrain: false,
                    statics: true,
                }
            }
            Made::Splats { object } => {
                world.remove(object, serial);
                Synced::default()
            }
        }
    }
}

impl WorldSync {
    fn leave_if_unused(&mut self, id: &str, world: &mut World, meshes: &mut Meshes, serial: u64) {
        if self.held.values().any(|h| {
            matches!(h.made, Made::Model { .. })
                && source_of(&h.content).is_some_and(|(s, _)| s == id)
        }) {
            return;
        }
        let Some((_, entered)) = self.entered.remove(id) else {
            return;
        };
        for m in entered.meshes {
            meshes.remove(m, serial);
        }
        for slot in entered.materials {
            world.set_material(slot, Material::default());
            self.free_materials.push(slot);
        }
    }

    pub fn models_entered(&self) -> usize {
        self.entered.len()
    }

    pub fn model_collision(
        &self,
    ) -> impl Iterator<Item = (MeshId, crate::mesh::CollisionArcs)> + '_ {
        self.entered.iter().flat_map(move |(id, (asset, entered))| {
            let scale = self.largest_scale(id);
            entered
                .meshes
                .iter()
                .zip(&asset.meshes)
                .filter_map(move |(&mesh, m)| m.collision_for(scale).map(|c| (mesh, c)))
        })
    }

    fn largest_scale(&self, id: &str) -> f32 {
        self.held
            .values()
            .filter_map(|h| match (&h.record, source_of(&h.content)) {
                (Spatial::Instance(spec), Some((source, AssetKind::Model))) if source == id => {
                    Some(spec.scale * h.at.area_scale)
                }
                _ => None,
            })
            .reduce(f32::max)
            .unwrap_or(InstanceSpec::default().scale)
    }
}

fn source_of(c: &Content) -> Option<(String, AssetKind)> {
    match c {
        Content::Model { source } => Some((source.to_string(), AssetKind::Model)),
        Content::Splat { source } => Some((source.to_string(), AssetKind::Splats)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::LightKind as SceneLight;

    fn pid(n: u128) -> Pid {
        Pid(n)
    }

    fn at(x: f64, y: f64, z: f64) -> Placed {
        Placed {
            pos: DVec3::new(x, y, z),
            rot: Quat::IDENTITY,
            area_scale: 1.0,
        }
    }

    fn box_model() -> Arc<ModelAsset> {
        let b = crate::mesh::unit_box();
        Arc::new(ModelAsset::from_parts(
            vec![(b.vertices.clone(), b.indices.clone(), 0)],
            vec![Material::lit([0.5, 0.5, 0.5], 0.5)],
        ))
    }

    const ASSET: &str = "0123456789abcdef0123456789abcdef";

    fn records() -> WorkspaceRecords {
        let ws = pid(1);
        let mut red = MaterialSpec::new(pid(10), ws);
        red.colour = [0.8, 0.1, 0.1, 1.0];
        red.texture = Texture::Tiles { grout: 0.1 };
        let lamp = LightSpec {
            shadow: Some(1024),
            ..LightSpec::default()
        };
        let sun = LightSpec {
            kind: SceneLight::Directional,
            dir: [0.0, 0.0, -2.0],
            intensity: 20_000.0,
            ..LightSpec::default()
        };
        let hill = TerrainEffectSpec {
            name: "hill".into(),
            enabled: true,
            preset: TerrainPreset::Hill,
            amplitude: 300.0,
            radii: [800.0, 800.0],
            rotation: 0.0,
            falloff: 3.0,
        };
        WorkspaceRecords {
            lighting: Lighting {
                ambient: [0.1, 0.1, 0.1],
                exposure_ev100: 7.0,
            },
            materials: vec![red],
            records: vec![
                (pid(20), Content::Light, Spatial::Light(lamp)),
                (pid(21), Content::Light, Spatial::Light(sun)),
                (
                    pid(30),
                    Content::Native {
                        kind: lince_scene::spatial::TERRAIN_KIND.into(),
                    },
                    Spatial::Terrain(hill),
                ),
                (
                    pid(40),
                    Content::Model {
                        source: ASSET.into(),
                    },
                    Spatial::Instance(InstanceSpec {
                        scale: 50.0,
                        budget: None,
                    }),
                ),
            ],
            slab_materials: vec![(pid(50), pid(10))],
            assets: PathBuf::from("/assets"),
        }
    }

    fn resolve(p: Pid) -> Option<Placed> {
        Some(match p.0 {
            20 => at(0.0, 0.0, 300.0),
            30 => at(1000.0, 2000.0, 0.0),
            40 => at(500.0, 0.0, 0.0),
            _ => at(0.0, 0.0, 0.0),
        })
    }

    #[test]
    fn records_convert_to_the_worlds_types() {
        let r = records();
        let m = material(&r.materials[0]);
        assert_eq!(
            (m.colour, m.pattern, m.repeat, m.lit),
            (
                [0.8, 0.1, 0.1, 1.0],
                Pattern::Tiles { grout: 0.1 },
                [1.0, 1.0],
                false
            )
        );
        let Spatial::Light(sun) = &r.records[1].2 else {
            unreachable!()
        };
        let l = light(sun, DVec3::ZERO);
        assert_eq!(
            (l.kind, l.dir, l.range),
            (LightKind::Directional, -Vec3::Z, f32::MAX),
            "normalised; a directional light has no range"
        );
        let zero = LightSpec {
            dir: [0.0; 3],
            ..LightSpec::default()
        };
        assert_eq!(light(&zero, DVec3::ZERO).dir, -Vec3::Z);
        let formula = TerrainEffectSpec {
            preset: TerrainPreset::Formula("x * y".into()),
            ..match &r.records[2].2 {
                Spatial::Terrain(t) => t.clone(),
                _ => unreachable!(),
            }
        };
        let e = effect(&formula, [0.0, 0.0]);
        assert_eq!((e.preset, e.height(10.0, 10.0)), (Preset::Formula, 0.0));
        assert!(
            effect(
                match &r.records[2].2 {
                    Spatial::Terrain(t) => t,
                    _ => unreachable!(),
                },
                [0.0, 0.0]
            )
            .height(0.0, 0.0)
                > 299.0
        );
        let (ambient, exposure) = lighting(&r.lighting);
        assert_eq!((ambient, exposure), ([0.1, 0.1, 0.1], Exposure::ev100(7.0)));
    }

    #[test]
    fn the_camera_round_trips_through_the_saved_record() {
        let saved = SpatialCamera {
            pos: WorldPos::from_units([3_000_000.25, -12.5, 640.0]),
            orient: [0.0, 0.0, 0.38268343, 0.9238795],
            fov_y: 1.05,
            near: 0.5,
        };
        let c = camera(&saved, 16.0 / 9.0);
        assert_eq!(
            (c.pos, c.fov_y, c.aspect),
            (DVec3::new(3_000_000.25, -12.5, 640.0), 1.05, 16.0 / 9.0)
        );
        let back = camera_record(&c);
        assert_eq!(position(&back.pos), position(&saved.pos));
        assert!(
            back.orient
                .iter()
                .zip(&saved.orient)
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "normalised on the way in: {:?}",
            back.orient
        );
        assert_eq!((back.fov_y, back.near), (saved.fov_y, saved.near));
        assert_eq!(camera_record(&camera(&back, 1.0)).orient, back.orient);
        assert_eq!(
            camera(&SpatialCamera::default(), 1.0).orient,
            Quat::IDENTITY
        );
    }

    #[test]
    fn install_makes_every_record_and_asks_for_the_assets() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, synced) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        assert_eq!(
            synced,
            Synced {
                terrain: true,
                statics: true
            }
        );
        assert_eq!(
            (world.ambient, world.exposure),
            ([0.1, 0.1, 0.1], Exposure::ev100(7.0))
        );
        let lights = world.lights();
        assert_eq!(lights.iter().flatten().count(), 2);
        assert!(lights.iter().flatten().any(|l| l.kind == LightKind::Point
            && l.pos == DVec3::new(0.0, 0.0, 300.0)
            && l.shadow == Some(1024)));
        let f = sync.field();
        assert_eq!(f.effects.len(), 1);
        assert_eq!(f.effects[0].centre, [1000.0, 2000.0]);
        assert_eq!(
            sync.take_wanted(),
            vec![AssetWanted {
                id: ASSET.into(),
                kind: AssetKind::Model,
                dir: PathBuf::from("/assets").join(ASSET)
            }]
        );
        assert!(sync.take_wanted().is_empty());
    }

    #[test]
    fn a_model_is_made_when_it_lands_and_its_instances_share_its_meshes() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, _) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        assert_eq!(sync.take_wanted().len(), 1);
        let before = world.objects().count();
        let synced = sync.model_ready(ASSET, box_model(), &mut world, &mut meshes);
        assert!(synced.statics);
        assert_eq!(
            world.objects().count(),
            before + 1,
            "one object for the model's one mesh"
        );
        let model = world
            .objects()
            .find(|(_, o)| o.kind == ObjectKind::Model)
            .map(|(_, o)| *o)
            .expect("made");
        assert_eq!(
            (model.pose.pos, model.pose.scale),
            (DVec3::new(500.0, 0.0, 0.0), Vec3::new(50.0, 50.0, 50.0))
        );
        let meshes_before = meshes.len();
        sync.apply(
            &RecordChange::Spatial {
                placement: pid(41),
                content: Content::Model {
                    source: ASSET.into(),
                },
                record: Some(Spatial::Instance(InstanceSpec {
                    scale: 100.0,
                    budget: None,
                })),
            },
            &mut world,
            &mut meshes,
            0,
            |_| {
                Some(Placed {
                    area_scale: 2.0,
                    ..at(-500.0, 0.0, 0.0)
                })
            },
        );
        assert_eq!(
            (meshes.len(), world.objects().count()),
            (meshes_before, before + 2)
        );
        assert!(sync.take_wanted().is_empty());
        assert!(
            world.objects().any(|(_, o)| o.kind == ObjectKind::Model
                && o.pose.scale == Vec3::new(200.0, 200.0, 200.0)),
            "100 units a metre times the Area's 2"
        );
        sync.moved(pid(40), at(600.0, 10.0, 0.0), &mut world, &mut meshes, 0);
        assert!(world.objects().any(
            |(_, o)| o.kind == ObjectKind::Model && o.pose.pos == DVec3::new(600.0, 10.0, 0.0)
        ));
        sync.apply(
            &RecordChange::Spatial {
                placement: pid(40),
                content: Content::Model {
                    source: ASSET.into(),
                },
                record: None,
            },
            &mut world,
            &mut meshes,
            1,
            resolve,
        );
        assert_eq!(world.objects().count(), before + 1);
        assert_eq!(sync.colliders(&world, &meshes, 7).version, 7);
    }

    #[test]
    fn a_models_collision_follows_its_largest_instance_scale() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, _) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        sync.take_wanted();
        let (p, idx) = crate::simplify::tests::sphere(30, 60, 1.0);
        let n = crate::mesh::smooth_normals(&p, &idx);
        let verts = p
            .iter()
            .zip(&n)
            .map(|(p, n)| crate::mesh::vertex(*p, *n, [0.0; 2], [1.0; 4]))
            .collect();
        let sphere = Arc::new(ModelAsset::from_parts(
            vec![(verts, idx, 0)],
            vec![Material::lit([0.5, 0.5, 0.5], 0.5)],
        ));
        let data = sphere.meshes[0].data.clone();
        let for_scale = |scale: f32| data.triangles(data.physics_level(scale)) as usize;
        let seeded = |sync: &WorldSync| {
            sync.model_collision()
                .map(|(_, arcs)| arcs.1.len())
                .collect::<Vec<_>>()
        };
        sync.model_ready(ASSET, sphere.clone(), &mut world, &mut meshes);
        assert_eq!(
            seeded(&sync),
            vec![for_scale(50.0)],
            "placement 40: 50 units a metre"
        );
        let second = RecordChange::Spatial {
            placement: pid(41),
            content: Content::Model {
                source: ASSET.into(),
            },
            record: Some(Spatial::Instance(InstanceSpec {
                scale: 100.0,
                budget: None,
            })),
        };
        sync.apply(&second, &mut world, &mut meshes, 0, |_| {
            Some(Placed {
                area_scale: 4.0,
                ..at(-500.0, 0.0, 0.0)
            })
        });
        assert!(
            for_scale(400.0) > for_scale(50.0),
            "a finer level at 400 units a metre"
        );
        assert_eq!(seeded(&sync), vec![for_scale(400.0)]);
        sync.apply(
            &RecordChange::Spatial {
                placement: pid(41),
                content: Content::Model {
                    source: ASSET.into(),
                },
                record: None,
            },
            &mut world,
            &mut meshes,
            1,
            resolve,
        );
        assert_eq!(seeded(&sync), vec![for_scale(50.0)]);
    }

    #[test]
    fn a_models_last_instance_takes_its_meshes_and_materials_with_it() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, _) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        sync.take_wanted();
        let (meshes_before, materials_before) = (meshes.len(), world.material_slots());
        sync.model_ready(ASSET, box_model(), &mut world, &mut meshes);
        let second = RecordChange::Spatial {
            placement: pid(41),
            content: Content::Model {
                source: ASSET.into(),
            },
            record: Some(Spatial::Instance(InstanceSpec::default())),
        };
        sync.apply(&second, &mut world, &mut meshes, 0, resolve);
        assert_eq!(
            (meshes.len(), world.material_slots(), sync.models_entered()),
            (meshes_before + 1, materials_before + 1, 1)
        );
        sync.apply(
            &RecordChange::Spatial {
                placement: pid(40),
                content: Content::Model {
                    source: ASSET.into(),
                },
                record: None,
            },
            &mut world,
            &mut meshes,
            5,
            resolve,
        );
        assert_eq!(
            (meshes.len(), sync.models_entered()),
            (meshes_before + 1, 1)
        );
        sync.apply(
            &RecordChange::Spatial {
                placement: pid(41),
                content: Content::Model {
                    source: ASSET.into(),
                },
                record: None,
            },
            &mut world,
            &mut meshes,
            6,
            resolve,
        );
        assert_eq!(sync.models_entered(), 0);
        meshes.frames_completed(5);
        assert_eq!(meshes.len(), meshes_before + 1, "frame 6 may still draw it");
        meshes.frames_completed(6);
        assert_eq!(meshes.len(), meshes_before);
        sync.apply(&second, &mut world, &mut meshes, 7, resolve);
        assert_eq!(sync.take_wanted().len(), 1, "asked for again");
        sync.model_ready(ASSET, box_model(), &mut world, &mut meshes);
        assert_eq!(
            (world.material_slots(), sync.models_entered()),
            (materials_before + 1, 1)
        );
    }

    #[test]
    fn a_light_change_rewrites_that_light_and_a_ninth_waits_for_a_slot() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, _) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        let lamp_slot = world
            .lights()
            .iter()
            .position(|l| l.is_some_and(|l| l.kind == LightKind::Point))
            .expect("lamp");
        let sun_slot = world
            .lights()
            .iter()
            .position(|l| l.is_some_and(|l| l.kind == LightKind::Directional))
            .expect("sun");
        let serials = world.serials;
        let brighter = LightSpec {
            intensity: 16_000.0,
            shadow: Some(1024),
            ..LightSpec::default()
        };
        let synced = sync.apply(
            &RecordChange::Spatial {
                placement: pid(20),
                content: Content::Light,
                record: Some(Spatial::Light(brighter)),
            },
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(synced, Synced::default(), "no terrain, no static geometry");
        assert_eq!(
            world.lights()[lamp_slot].map(|l| l.intensity),
            Some(16_000.0)
        );
        assert_eq!(
            world.serials.lights[sun_slot], serials.lights[sun_slot],
            "the sun's map stays valid"
        );
        for n in 0..7u128 {
            sync.apply(
                &RecordChange::Spatial {
                    placement: pid(100 + n),
                    content: Content::Light,
                    record: Some(Spatial::Light(LightSpec::default())),
                },
                &mut world,
                &mut meshes,
                0,
                resolve,
            );
        }
        assert_eq!(world.lights().iter().flatten().count(), MAX_LIGHTS);
        sync.apply(
            &RecordChange::Spatial {
                placement: pid(21),
                content: Content::Light,
                record: None,
            },
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(
            world.lights().iter().flatten().count(),
            MAX_LIGHTS,
            "the waiting light took the sun's slot"
        );
        assert!(world.lights()[sun_slot].is_some_and(|l| l.kind == LightKind::Point));
        sync.moved(pid(20), at(5.0, 5.0, 250.0), &mut world, &mut meshes, 0);
        assert_eq!(
            world.lights()[lamp_slot].map(|l| l.pos),
            Some(DVec3::new(5.0, 5.0, 250.0))
        );
    }

    #[test]
    fn a_driven_light_follows_its_task_reading_and_is_dark_without_one() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, _) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        let lamp = world
            .lights()
            .iter()
            .position(|l| l.is_some_and(|l| l.kind == LightKind::Point))
            .expect("lamp");
        let intensity = |w: &World| w.lights()[lamp].map(|l| l.intensity);
        assert_eq!(
            intensity(&world),
            Some(8_000.0),
            "constant: its own intensity"
        );
        sync.apply(
            &RecordChange::LightDrive {
                placement: pid(20),
                drive: LightDrive::Progress,
            },
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(
            intensity(&world),
            Some(0.0),
            "no reading yet: dark, as the old"
        );
        sync.set_light_reading(
            pid(20),
            Some(TaskReading {
                pending: true,
                completed: false,
                progress: Some(0.5),
            }),
            &mut world,
        );
        assert_eq!(intensity(&world), Some(4_000.0));
        sync.moved(pid(20), at(5.0, 5.0, 250.0), &mut world, &mut meshes, 0);
        assert_eq!(intensity(&world), Some(4_000.0));
        let brighter = LightSpec {
            intensity: 16_000.0,
            ..LightSpec::default()
        };
        sync.apply(
            &RecordChange::Spatial {
                placement: pid(20),
                content: Content::Light,
                record: Some(Spatial::Light(brighter)),
            },
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(
            world
                .lights()
                .iter()
                .flatten()
                .filter(|l| l.kind == LightKind::Point)
                .map(|l| l.intensity)
                .next(),
            Some(8_000.0)
        );
        sync.apply(
            &RecordChange::LightDrive {
                placement: pid(20),
                drive: LightDrive::Completed,
            },
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(
            world
                .lights()
                .iter()
                .flatten()
                .filter(|l| l.kind == LightKind::Point)
                .map(|l| l.intensity)
                .next(),
            Some(0.0),
            "pending, not completed"
        );
        sync.apply(
            &RecordChange::LightDrive {
                placement: pid(20),
                drive: LightDrive::Constant,
            },
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(
            world
                .lights()
                .iter()
                .flatten()
                .filter(|l| l.kind == LightKind::Point)
                .map(|l| l.intensity)
                .next(),
            Some(16_000.0)
        );
        assert_eq!(sync.light_drive(pid(20)), LightDrive::Constant);
    }

    #[test]
    fn an_asset_texture_is_asked_for_once_enabled_named_when_it_lands_and_freed_when_unnamed() {
        const PICTURE: &str = "fedcba9876543210fedcba9876543210";
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let mut recs = records();
        let mut wood = MaterialSpec::new(pid(12), pid(1));
        wood.texture = Texture::Asset(PICTURE.into());
        recs.materials.push(wood.clone());
        let (mut sync, _) = WorldSync::install(&recs, &mut world, &mut meshes, resolve);
        let slot = sync.material_slot(pid(12)).expect("its slot");
        assert!(
            sync.take_wanted()
                .iter()
                .all(|w| w.kind != AssetKind::Texture),
            "the gate closed: the colour stands in"
        );
        assert_eq!(world.material(slot).and_then(|m| m.texture), None);
        sync.enable_textures();
        let wanted: Vec<AssetWanted> = sync
            .take_wanted()
            .into_iter()
            .filter(|w| w.kind == AssetKind::Texture)
            .collect();
        assert_eq!(
            wanted,
            vec![AssetWanted {
                id: PICTURE.into(),
                kind: AssetKind::Texture,
                dir: PathBuf::from("/assets").join(PICTURE)
            }]
        );
        assert!(sync.waits_for_texture(PICTURE));
        assert!(sync.texture_ready(PICTURE, 3, &mut world));
        assert_eq!(world.material(slot).and_then(|m| m.texture), Some(3));
        sync.apply(
            &RecordChange::Material(MaterialSpec {
                roughness: 0.3,
                ..wood.clone()
            }),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(world.material(slot).and_then(|m| m.texture), Some(3));
        assert!(sync.take_wanted().is_empty(), "not asked for again");
        sync.apply(
            &RecordChange::Material(MaterialSpec {
                texture: Texture::Grain,
                ..wood.clone()
            }),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(world.material(slot).and_then(|m| m.texture), None);
        assert_eq!(sync.take_freed_textures(), vec![(PICTURE.to_string(), 3)]);
        sync.apply(
            &RecordChange::Material(wood.clone()),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(sync.take_wanted().len(), 1);
        sync.texture_failed(PICTURE, "not a picture");
        assert_eq!(sync.texture_failure(PICTURE), Some("not a picture"));
        sync.apply(
            &RecordChange::Material(wood.clone()),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(sync.take_wanted().len(), 1, "retried");
        assert_eq!(sync.texture_failure(PICTURE), None);
        sync.apply(
            &RecordChange::MaterialRemoved(pid(12)),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert!(!sync.texture_ready(PICTURE, 4, &mut world));
    }

    #[test]
    fn terrain_lighting_and_materials_change_in_place() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, _) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        let synced = sync.moved(pid(30), at(0.0, 0.0, 0.0), &mut world, &mut meshes, 0);
        assert!(synced.terrain);
        assert_eq!(sync.field().effects[0].centre, [0.0, 0.0]);
        sync.apply(
            &RecordChange::Lighting(Lighting::default()),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(world.exposure, Exposure::ev100(6.0));
        let red = world.material_slots();
        sync.apply(
            &RecordChange::MaterialRemoved(pid(10)),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        sync.apply(
            &RecordChange::Material(MaterialSpec::new(pid(11), pid(1))),
            &mut world,
            &mut meshes,
            0,
            resolve,
        );
        assert_eq!(world.material_slots(), red, "no new slot");
    }

    #[test]
    fn a_slab_lies_behind_its_face_and_shows_its_cards_material() {
        let mut world = World::new();
        let mut meshes = Meshes::default();
        let (mut sync, _) = WorldSync::install(&records(), &mut world, &mut meshes, resolve);
        let face = SlabFace {
            centre: DVec3::new(0.0, 0.0, 100.0),
            rot: Quat::IDENTITY,
            half: [140.0, 90.0, 10.0],
            tint: 0x00FF_0000,
        };
        assert!(
            sync.slab(7, Some(pid(60)), face, &mut world, &meshes)
                .statics
        );
        let slab = world
            .objects()
            .find(|(_, o)| o.kind == ObjectKind::Slab)
            .map(|(_, o)| *o)
            .expect("made");
        assert_eq!(
            (slab.pose.pos, slab.pose.scale, slab.tint),
            (
                DVec3::new(0.0, 0.0, 90.0),
                Vec3::new(280.0, 180.0, 20.0),
                0x00FF_0000
            )
        );
        assert!(
            !sync
                .slab(7, Some(pid(60)), face, &mut world, &meshes)
                .statics,
            "unchanged: nothing written"
        );
        sync.slab(8, Some(pid(50)), face, &mut world, &meshes);
        assert!(world.objects().any(|(_, o)| o.kind == ObjectKind::Slab
            && o.tint == u32::MAX
            && o.material != slab.material));
        assert!(sync.remove_slab(7, &mut world, 1).statics);
        assert_eq!(sync.slab_keys().collect::<Vec<_>>(), vec![8]);
    }
}
