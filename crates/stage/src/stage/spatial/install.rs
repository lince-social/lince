use super::{WorkerJob, WorldScene};
use crate::host::Host;
use crate::shell::placements::{Pose, Row, pl_flags};
use crate::stage::Stage;
use crate::sync::{Receiver, Sender, mailbox};
use crate::time::{Ns, now_ns};
use lince_scene::Pid;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Quat};
use lince_world::mesh::Meshes;
use lince_world::model::ModelAsset;
use lince_world::records::{
    AssetKind, AssetWanted, Placed, RecordChange, SlabFace, Synced, WorkspaceRecords, WorldSync,
    asset_source,
};
use lince_world::splat::format::SplatCloud;
use lince_world::terrain::{Field, Terrain, Tile};
use lince_world::world::{Material, ObjectKind, Pattern, World};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};

const TILE_JOBS_PER_FRAME: usize = 8;
const HEIGHTS_PER_JOB: usize = 16;

#[derive(Debug)]
pub enum WorldCtl {
    Install {
        workspace: u8,
        records: Box<WorkspaceRecords>,
        reply: Option<mpsc::Sender<usize>>,
    },
    Change {
        workspace: u8,
        change: Box<RecordChange>,
    },
    Remove { workspace: u8 },
    Probe {
        world: usize,
        reply: mpsc::Sender<WorldProbe>,
    },
    ProbePopulation {
        view: u32,
        count: usize,
        reply: mpsc::Sender<Option<usize>>,
    },
    ProbePlacement {
        view: u32,
        reply: mpsc::Sender<Option<(Camera, f64)>>,
    },
    ProbeGridScale {
        view: u32,
        items: Vec<lince_wire::ItemId>,
        scale: f32,
        reply: mpsc::Sender<bool>,
    },
    Camera {
        view: u32,
        reset: bool,
        reply: mpsc::Sender<super::CameraProbe>,
    },
    Pose {
        view: u32,
        reply: mpsc::Sender<Option<Camera>>,
    },
    Terms {
        view: u32,
        reply: mpsc::Sender<Vec<super::FrameTerms>>,
    },
    MayLeaveEdit { reply: mpsc::Sender<bool> },
    ShowEffect {
        view: u32,
        item: lince_wire::ItemId,
        source: String,
        cadence: super::Cadence,
        reply: Option<mpsc::Sender<Option<Arc<super::EffectStats>>>>,
    },
    EffectSource {
        view: u32,
        item: lince_wire::ItemId,
        source: String,
    },
    HideEffect { view: u32, item: lince_wire::ItemId },
    Effects {
        reply: mpsc::Sender<super::EffectsProbe>,
    },
    Readback {
        item: lince_wire::ItemId,
        source: String,
        steps: u32,
        size: [u32; 2],
        reply: mpsc::Sender<Option<Arc<super::EffectPixels>>>,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldProbe {
    pub instances: usize,
    pub visible_instances: u32,
    pub slabs: usize,
    pub models: usize,
    pub tiles: usize,
    pub splat_frames: usize,
    pub lights: Vec<[f64; 3]>,
    pub materials: usize,
    pub ambient: [f32; 3],
    pub colliders_version: u64,
    pub collider_boxes: usize,
    pub collider_meshes: usize,
    pub imports_pending: usize,
    pub clouds: usize,
    pub install_ns: u64,
    pub frame_ns: u64,
    pub frame_ns_max: u64,
    pub longest_import_ns: u64,
    pub colliders_ns_max: u64,
    pub statics_ns_max: u64,
    pub landing_ns_max: u64,
    pub grows: u32,
    pub buffers_ns_max: u64,
    pub memory: super::MemoryStats,
    pub gpu_bytes: u64,
    pub retired: usize,
    pub assets: usize,
    pub asset_bytes: u64,
    pub tiles_stale: usize,
    pub tiles_restaled: u64,
    pub tiles_built: u64,
    pub physics_tiles: usize,
    pub physics_stale: usize,
    pub statics: usize,
    pub statics_version: u64,
    pub flat_layers: Vec<(u32, usize, u32)>,
    pub shadow_layers: usize,
    pub shadow_redraws: u64,
}

type PhysicsTile = (u64, Arc<[f32]>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct RowSeen {
    pass: u32,
    record: bool,
    made: bool,
    pose: Pose,
    half: [f32; 3],
    colour: u32,
}

impl Default for RowSeen {
    fn default() -> Self {
        RowSeen {
            pass: 0,
            record: false,
            made: false,
            pose: Pose::flat(0.0, 0.0),
            half: [0.0; 3],
            colour: 0,
        }
    }
}

pub(crate) struct FromRecords {
    pub(crate) workspace: u8,
    pub(crate) sync: WorldSync,
    rows: HashMap<Pid, Row>,
    rows_scanned: u32,
    seen: Vec<RowSeen>,
    pass: u32,
    terrain: Terrain,
    field: Arc<Field>,
    building: HashMap<(i32, i32), u64>,
    tiles_restaled: u64,
    tiles_built: u64,
    physics: HashMap<(i32, i32), PhysicsTile>,
    physics_building: HashMap<(i32, i32), u64>,
    physics_due: bool,
    terrain_due: bool,
    colliders_due: bool,
    colliders_version: u64,
    epoch: Ns,
    install_ns: u64,
    frame_ns: u64,
    frame_ns_max: u64,
    colliders_ns_max: u64,
    statics_ns_max: u64,
    landing_ns_max: u64,
    textures: HashMap<String, (u32, Arc<crate::gpu::ImageTexture>)>,
}

impl FromRecords {
    fn physics_job(&mut self, world: usize, near: DVec3) -> Option<WorkerJob> {
        if !self.physics_due {
            return None;
        }
        let (terrain, physics, building) = (&self.terrain, &self.physics, &self.physics_building);
        let mut wanted: Vec<(i32, i32)> = terrain
            .candidates()
            .iter()
            .copied()
            .filter(|k| {
                !building.contains_key(k)
                    && !physics.get(k).is_some_and(|(v, _)| terrain.accepts(*k, *v))
            })
            .collect();
        if wanted.is_empty() {
            self.physics_due = false;
            return None;
        }
        let d = |k: &(i32, i32)| {
            (lince_world::terrain::tile_origin(*k) + DVec3::new(256.0, 256.0, 0.0) - near)
                .length_squared()
        };
        wanted.sort_by(|a, b| d(a).total_cmp(&d(b)));
        wanted.truncate(HEIGHTS_PER_JOB);
        let version = self.terrain.version;
        for &key in &wanted {
            self.physics_building.insert(key, version);
        }
        Some(WorkerJob::Heights {
            world,
            keys: wanted,
            version,
            field: self.field.clone(),
        })
    }

    pub(super) fn holes(&self, cam: DVec3) -> ([u32; lince_world::gpu::HOLE_WORDS], [f32; 4]) {
        self.terrain.holes(cam)
    }

    pub(super) fn seed(&self, set: &mut crate::scene::statics::StaticSet, meshes: &Meshes) {
        for (mesh, (vertices, triangles)) in self.sync.model_collision() {
            set.seed_mesh(meshes, mesh, vertices.clone(), triangles.clone());
        }
        set.use_tiles(Some(
            self.physics
                .iter()
                .map(|(k, (_, h))| (*k, h.clone()))
                .collect(),
        ));
    }

    pub(super) fn expected_needs(&self, meshes: &Meshes, now: [u64; 4]) -> [u64; 4] {
        use lince_world::terrain::{GRID, STITCHED_INDICES_MAX};
        let missing = self
            .terrain
            .candidates()
            .len()
            .saturating_sub(self.terrain.resident()) as u64;
        let stitched = if meshes.terrain_indices.is_none() && missing > 0 {
            STITCHED_INDICES_MAX as u64
        } else {
            0
        };
        [
            now[0] + missing * (GRID * GRID) as u64,
            now[1] + stitched,
            now[2] + missing,
            now[3],
        ]
    }

    pub(super) fn row_of(&self, pid: Pid) -> Option<Row> {
        self.rows.get(&pid).copied()
    }

    fn note(&mut self, s: Synced) {
        self.terrain_due |= s.terrain;
        self.colliders_due |= s.statics || s.terrain;
    }
}

pub(crate) enum Imported {
    Model(Arc<ModelAsset>),
    Cloud(Arc<SplatCloud>),
    Texture(crate::gpu::ImageTexture),
}

pub const TEXTURE_FILE_BYTES: u64 = 8 * 1024 * 1024;
pub const TEXTURE_SIDE: u32 = 1024;

pub(crate) struct ImportDone {
    id: String,
    result: Result<Imported, String>,
    elapsed_ns: u64,
}

pub(crate) struct ImportWorker {
    tx: Option<mpsc::Sender<AssetWanted>>,
    rx: Receiver<ImportDone>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ImportWorker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[derive(Default)]
pub(crate) struct Assets {
    models: HashMap<String, Arc<ModelAsset>>,
    clouds: HashMap<String, Arc<SplatCloud>>,
    textures: HashMap<String, Arc<crate::gpu::ImageTexture>>,
    importing: HashSet<String>,
    worker: Option<ImportWorker>,
    pub(crate) longest_import_ns: u64,
}

impl Assets {
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    pub(crate) fn release_unused(&mut self) -> usize {
        let before = self.models.len() + self.clouds.len() + self.textures.len();
        self.models.retain(|_, m| Arc::strong_count(m) > 1);
        self.clouds.retain(|_, c| Arc::strong_count(c) > 1);
        self.textures.retain(|_, t| Arc::strong_count(t) > 1);
        before - self.models.len() - self.clouds.len() - self.textures.len()
    }

    fn held(&self) -> (usize, u64) {
        let models: u64 = self
            .models
            .values()
            .map(|m| {
                m.meshes
                    .iter()
                    .map(|x| x.data.vertices.len() as u64 * 28 + x.data.indices.len() as u64 * 4)
                    .sum::<u64>()
            })
            .sum();
        let clouds: u64 = self.clouds.values().map(|c| c.bytes().len() as u64).sum();
        (self.models.len() + self.clouds.len(), models + clouds)
    }
}

fn import_worker(
    gpu: Option<crate::gpu::Gpu>,
    rx: mpsc::Receiver<AssetWanted>,
    mut tx: Sender<ImportDone>,
) {
    while let Ok(w) = rx.recv() {
        let t0 = now_ns();
        let result = import(&w, gpu.as_ref());
        tx.send(ImportDone {
            id: w.id,
            result,
            elapsed_ns: now_ns().saturating_sub(t0),
        });
        tx.flush();
        while tx.spilled() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

fn import(w: &AssetWanted, gpu: Option<&crate::gpu::Gpu>) -> Result<Imported, String> {
    let path = asset_source(&w.dir, w.kind)
        .ok_or_else(|| format!("no source file in {}", w.dir.display()))?;
    match w.kind {
        AssetKind::Texture => {
            let (pixels, width, height) = decode_texture(&path)?;
            let gpu = gpu.ok_or("no GPU to hold the texture")?;
            if !gpu.info().host_image_copy {
                return Err("this GPU does not write textures from the host".into());
            }
            let levels = crate::gpu::textures::full_levels(width, height);
            let mut data =
                vec![0u8; crate::gpu::textures::image_bytes(width, height, levels) as usize];
            crate::stage::images::build_levels(&pixels, width, height, levels, &mut data);
            let tex = crate::gpu::ImageTexture::written(gpu, width, height, levels, &data)
                .map_err(|e| e.to_string())?;
            Ok(Imported::Texture(tex))
        }
        AssetKind::Model => lince_world::model::import_file(&path)
            .map(|m| Imported::Model(Arc::new(m)))
            .map_err(|e| e.0),
        AssetKind::Splats => {
            let gaussians = lince_world::splat::import::read_file(&path).map_err(|e| e.0)?;
            let bytes = lince_world::splat::build::build(
                gaussians,
                &lince_world::splat::build::BuildOptions::default(),
            );
            SplatCloud::from_bytes(&bytes)
                .map(|c| Imported::Cloud(Arc::new(c)))
                .map_err(|e| e.to_string())
        }
    }
}

pub fn decode_texture(path: &std::path::Path) -> Result<(Vec<u8>, u32, u32), String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("a texture is a file".into());
    }
    let mut bytes = Vec::new();
    file.take(TEXTURE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > TEXTURE_FILE_BYTES {
        return Err("Texture files are limited to 8 MiB.".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return Err("Choose a PNG, JPEG or WebP texture.".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let mut decoded = reader.decode().map_err(|e| e.to_string())?;
    if decoded.width() > TEXTURE_SIDE || decoded.height() > TEXTURE_SIDE {
        decoded = decoded.thumbnail(TEXTURE_SIDE, TEXTURE_SIDE);
    }
    let pixels = decoded.into_rgba8();
    let (width, height) = (pixels.width().max(1), pixels.height().max(1));
    if pixels.as_raw().len() != width as usize * height as usize * 4 {
        return Err("an empty picture".into());
    }
    Ok((pixels.into_raw(), width, height))
}

fn placed(p: &Pose) -> Placed {
    Placed {
        pos: DVec3::new(p.pos[0], p.pos[1], p.pos[2]),
        rot: quat(p.rot),
        area_scale: p.scale,
    }
}

fn quat(r: [f32; 4]) -> Quat {
    Quat {
        x: r[0],
        y: r[1],
        z: r[2],
        w: r[3],
    }
}

fn slab_face(pose: &Pose, half: [f32; 3], colour: u32) -> SlabFace {
    let s = pose.scale;
    SlabFace {
        centre: DVec3::new(pose.pos[0], pose.pos[1], pose.pos[2]),
        rot: quat(pose.rot),
        half: [half[0] * s, half[1] * s, half[2] * s],
        tint: if colour == 0 {
            u32::MAX
        } else {
            colour | 0xFF00_0000
        },
    }
}

fn canvas_ground(bg: crate::shell::Background) -> Material {
    Material {
        colour: bg.bg,
        pattern_colour: bg.line,
        pattern: Pattern::Ground {
            spacing: bg.spacing as f32,
            thickness_px: bg.thickness,
            reach: bg.strength,
        },
        ..Material::ground()
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn update_world_background(&mut self, workspace: u8) {
        let Some(k) = self.records_world(workspace) else {
            return;
        };
        let ground = canvas_ground(self.shell.workspaces[workspace as usize].background);
        let world = &mut self.spatial.worlds[k].world;
        if world.material(world.ground_material) != Some(&ground) {
            world.set_material(world.ground_material, ground);
            self.damage_world(k);
        }
    }

    pub fn world_install(&mut self, workspace: u8, records: WorkspaceRecords) -> usize {
        let t0 = now_ns();
        let mut world = World::new();
        if let Some(ws) = self.shell.workspaces.get(workspace as usize) {
            world.set_material(world.ground_material, canvas_ground(ws.background));
        }
        let mut meshes = Meshes::default();
        let rows = self.rows_of_pids(workspace, records.records.iter().map(|r| r.0));
        let pl = &self.shell.placements;
        let (sync, synced) = WorldSync::install(&records, &mut world, &mut meshes, |pid| {
            rows.get(&pid).map(|&r| placed(&pl.resolved[r as usize]))
        });
        let field = sync.field();
        let mut terrain = Terrain::new(field.clone(), world.ground_material);
        terrain.loose_bounds = std::env::var("LINCE_STAGE_TILE_BOUNDS").is_ok_and(|v| v == "loose");
        let mut rec = FromRecords {
            workspace,
            sync,
            rows,
            rows_scanned: pl.len(),
            seen: Vec::new(),
            pass: 0,
            terrain,
            field: Arc::new(field),
            building: HashMap::new(),
            tiles_restaled: 0,
            tiles_built: 0,
            physics: HashMap::new(),
            physics_building: HashMap::new(),
            physics_due: true,
            terrain_due: false,
            colliders_due: true,
            colliders_version: 0,
            epoch: t0,
            install_ns: 0,
            frame_ns: 0,
            frame_ns_max: 0,
            colliders_ns_max: 0,
            statics_ns_max: 0,
            landing_ns_max: 0,
            textures: HashMap::new(),
        };
        if lince_wire::unvalidated::allows(lince_wire::unvalidated::path::MATERIAL_TEXTURE) {
            rec.sync.enable_textures();
        }
        rec.note(Synced {
            terrain: false,
            statics: synced.statics,
        });
        let k = match self.records_world(workspace) {
            Some(k) => {
                self.replace_world(k, world, meshes);
                k
            }
            None => self.add_world(world, meshes),
        };
        self.spatial.worlds[k].records = Some(Box::new(rec));
        self.follow_rows(k);
        self.request_imports(k);
        self.damage_world(k);
        if let Some(rec) = self.spatial.worlds[k].records.as_mut() {
            rec.install_ns = now_ns().saturating_sub(t0);
        }
        k
    }

    pub fn world_change(&mut self, workspace: u8, change: RecordChange) {
        let Some(k) = self.records_world(workspace) else {
            return;
        };
        if let RecordChange::Spatial { placement, .. } = &change {
            let known = self.spatial.worlds[k]
                .records
                .as_ref()
                .is_some_and(|r| r.rows.contains_key(placement));
            if !known {
                let found = self.rows_of_pids(workspace, std::iter::once(*placement));
                if let Some(rec) = self.spatial.worlds[k].records.as_mut() {
                    rec.rows.extend(found);
                }
            }
        }
        let serial = self.serial;
        let pl = &self.shell.placements;
        let Some(scene) = self.spatial.worlds.get_mut(k) else {
            return;
        };
        let WorldScene {
            world,
            meshes,
            records,
            ..
        } = scene;
        let Some(rec) = records.as_mut() else {
            return;
        };
        let rows = &rec.rows;
        let synced = rec.sync.apply(&change, world, meshes, serial, |pid| {
            rows.get(&pid).map(|&r| placed(&pl.resolved[r as usize]))
        });
        rec.note(synced);
        if let RecordChange::Spatial {
            placement, record, ..
        } = &change
            && let Some(&r) = rec.rows.get(placement)
        {
            if rec.seen.len() <= r as usize {
                rec.seen.resize(r as usize + 1, RowSeen::default());
            }
            let seen = &mut rec.seen[r as usize];
            seen.record = record.is_some();
            if seen.record && seen.made {
                let s = rec.sync.remove_slab(r, world, serial);
                rec.note(s);
            }
            rec.seen[r as usize].made = false;
            rec.seen[r as usize].pose = Pose {
                scale: f32::NAN,
                ..Pose::flat(0.0, 0.0)
            };
        }
        self.request_imports(k);
        self.free_textures(k);
        self.damage_world(k);
        self.release_gone_clouds(k);
        self.spatial.assets.release_unused();
    }

    pub fn world_light_reading(
        &mut self,
        workspace: u8,
        placement: Pid,
        reading: Option<lince_scene::spatial::TaskReading>,
    ) {
        let Some(k) = self.records_world(workspace) else {
            return;
        };
        let Some(WorldScene {
            world,
            records: Some(rec),
            ..
        }) = self.spatial.worlds.get_mut(k)
        else {
            return;
        };
        if rec.sync.set_light_reading(placement, reading, world) {
            self.damage_world(k);
        }
    }

    fn free_textures(&mut self, k: usize) {
        let serial = self.serial;
        let freed = match self
            .spatial
            .worlds
            .get_mut(k)
            .and_then(|w| w.records.as_mut())
        {
            Some(rec) => rec.sync.take_freed_textures(),
            None => return,
        };
        for (id, slot) in freed {
            self.set_world_textures(k, &[], [slot, u32::MAX]);
            if let Some((_, tex)) = self
                .spatial
                .worlds
                .get_mut(k)
                .and_then(|w| w.records.as_mut())
                .and_then(|r| r.textures.remove(&id))
            {
                self.spatial.retired.push((serial, Box::new(tex)));
            }
        }
    }

    fn land_texture(&mut self, k: usize, id: &str, tex: Arc<crate::gpu::ImageTexture>) {
        let waits = self
            .spatial
            .worlds
            .get(k)
            .and_then(|w| w.records.as_ref())
            .is_some_and(|r| r.sync.waits_for_texture(id));
        if !waits
            || !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::MATERIAL_TEXTURE)
        {
            return;
        }
        let free = self.spatial.worlds.get(k).and_then(|w| {
            (0..w.textures.len() as u32)
                .find(|&s| w.textures[s as usize] == ash::vk::ImageView::null())
        });
        let Some(slot) = free else {
            const WHY: &str = "Texture unavailable: every texture slot of this workspace is taken. Using plain material.";
            if let Some(rec) = self
                .spatial
                .worlds
                .get_mut(k)
                .and_then(|w| w.records.as_mut())
            {
                rec.sync.texture_failed(id, WHY);
            }
            self.links.ui_tx.send(lince_wire::UiEvent::TextureFailed {
                id: id.into(),
                why: WHY.into(),
            });
            return;
        };
        self.set_world_textures(k, &[(slot, tex.view())], [u32::MAX; 2]);
        let Some(WorldScene {
            world,
            records: Some(rec),
            ..
        }) = self.spatial.worlds.get_mut(k)
        else {
            return;
        };
        if rec.sync.texture_ready(id, slot, world) {
            rec.textures.insert(id.to_string(), (slot, tex));
            self.damage_world(k);
        } else {
            self.set_world_textures(k, &[], [slot, u32::MAX]);
            self.spatial.retired.push((self.serial, Box::new(tex)));
        }
    }

    pub fn set_effect_mesh(
        &mut self,
        workspace: u8,
        placement: Pid,
        mesh: Option<&lince_world::effect::mesh::Geometry>,
    ) -> bool {
        if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::MESH_EFFECT) {
            return false;
        }
        let Some(k) = self.records_world(workspace) else {
            return false;
        };
        let data = match mesh {
            Some(g) => match lince_world::effect::mesh::mesh_data(g) {
                Some(data) => Some(data),
                None => return false,
            },
            None => None,
        };
        let serial = self.serial;
        let Some(scene) = self.spatial.worlds.get_mut(k) else {
            return false;
        };
        let WorldScene {
            world,
            meshes,
            records,
            ..
        } = scene;
        let Some(rec) = records.as_mut() else {
            return false;
        };
        if data.is_none() && !rec.sync.has_slab_mesh(placement) {
            return true;
        }
        let synced = rec
            .sync
            .set_slab_mesh(placement, data.as_ref(), world, meshes, serial);
        rec.note(synced);
        self.set_body_motion(k, placement, mesh.and_then(|g| g.motion.clone()));
        self.damage_world(k);
        true
    }

    pub fn has_effect_mesh(&self, workspace: u8, placement: Pid) -> bool {
        self.records_world(workspace)
            .and_then(|k| self.spatial.worlds.get(k))
            .and_then(|w| w.records.as_ref())
            .is_some_and(|rec| rec.sync.has_slab_mesh(placement))
    }

    pub fn item_workspace(&self, item: lince_wire::ItemId) -> Option<u8> {
        let row = self.item_row(item)?;
        self.shell.placements.workspace.get(row as usize).copied()
    }

    pub fn world_remove(&mut self, workspace: u8) {
        if let Some(k) = self.records_world(workspace) {
            self.spatial.scale.floors.remove(&k);
            self.spatial.scale.observers.remove(&k);
            for sv in &self.spatial.views {
                if sv.world == k {
                    self.spatial.scale.secondary.remove(&sv.view);
                }
            }
            self.replace_world(k, World::new(), Meshes::default());
            self.damage_world(k);
        }
    }

    pub fn spatial_camera(&self, view: u32) -> Option<Camera> {
        self.spatial.view(view).map(|s| s.camera)
    }

    pub fn world_probe(&self, world: usize) -> Option<WorldProbe> {
        let scene = self.spatial.worlds.get(world)?;
        let count = |f: &dyn Fn(ObjectKind) -> bool| {
            scene
                .world
                .objects()
                .filter(|(_, o)| f(o.kind) && !o.hidden)
                .count()
        };
        let c = scene.colliders.as_deref();
        Some(WorldProbe {
            instances: scene.world.instances().occurrences(),
            visible_instances: scene.inst_culled.visible,
            slabs: count(&|k| k == ObjectKind::Slab),
            models: count(&|k| k == ObjectKind::Model),
            tiles: count(&|k| matches!(k, ObjectKind::Terrain { .. })),
            splat_frames: count(&|k| k == ObjectKind::Splats),
            lights: scene
                .world
                .lights()
                .iter()
                .flatten()
                .filter(|l| l.enabled)
                .map(|l| [l.pos.x, l.pos.y, l.pos.z])
                .collect(),
            materials: scene.world.material_slots(),
            ambient: scene.world.ambient,
            colliders_version: c.map_or(0, |c| c.version),
            collider_boxes: c.map_or(0, |c| c.boxes.len()),
            collider_meshes: c.map_or(0, |c| c.meshes.len()),
            imports_pending: self.spatial.assets.importing.len(),
            clouds: scene.clouds.iter().filter(|c| !c.gone).count(),
            install_ns: scene.records.as_ref().map_or(0, |r| r.install_ns),
            frame_ns: scene.records.as_ref().map_or(0, |r| r.frame_ns),
            frame_ns_max: scene.records.as_ref().map_or(0, |r| r.frame_ns_max),
            longest_import_ns: self.spatial.assets.longest_import_ns,
            colliders_ns_max: scene.records.as_ref().map_or(0, |r| r.colliders_ns_max),
            statics_ns_max: scene.records.as_ref().map_or(0, |r| r.statics_ns_max),
            landing_ns_max: scene.records.as_ref().map_or(0, |r| r.landing_ns_max),
            grows: scene.grows,
            buffers_ns_max: scene.buffers_ns_max,
            memory: self.spatial.memory.stats,
            gpu_bytes: self.spatial.world_gpu_bytes(world),
            retired: self.spatial.retired_count(),
            assets: self.spatial.assets.held().0,
            asset_bytes: self.spatial.assets.held().1,
            tiles_stale: scene.records.as_ref().map_or(0, |r| r.terrain.stale()),
            tiles_restaled: scene.records.as_ref().map_or(0, |r| r.tiles_restaled),
            tiles_built: scene.records.as_ref().map_or(0, |r| r.tiles_built),
            physics_tiles: scene.records.as_ref().map_or(0, |r| r.physics.len()),
            physics_stale: scene.records.as_ref().map_or(0, |r| {
                r.physics
                    .iter()
                    .filter(|(k, (v, _))| !r.terrain.accepts(**k, *v))
                    .count()
            }),
            statics: scene.statics.first().map_or(0, |(_, s)| s.len()),
            statics_version: scene
                .statics
                .first()
                .and_then(|(_, s)| s.version)
                .unwrap_or(0),
            flat_layers: self
                .spatial
                .flat
                .iter()
                .filter(|f| f.world == world)
                .map(|f| (f.view, f.cloud, f.row()))
                .collect(),
            shadow_layers: scene.gpu.as_ref().map_or(0, |b| b.shadow_layers()),
            shadow_redraws: scene.shadow_redraws,
        })
    }

    fn probe_population(&mut self, view: u32, count: usize) -> Option<usize> {
        if !(1..=4096).contains(&count) {
            return None;
        }
        let sv = self.spatial.view(view)?;
        let k = sv.world;
        let floor = self.spatial.scale.floors.get(&k)?;
        let scene = self.spatial.worlds.get(k)?;
        if scene.world.instances().occurrences() != 0 {
            return None;
        }
        let camera = sv.camera;
        let eye = camera.pos;
        let height = (eye.z - super::surface::height(floor, eye)).clamp(300., 10000.);
        let f = camera.forward();
        let forward = DVec3::new(f64::from(f.x), f64::from(f.y), 0.).normalize_or_zero();
        let focus = eye + forward * (height * 3.0);
        let width = (count as f64).sqrt().ceil() * 12.;
        let scale = height * 3.5 / width;
        let mut field = lince_world::population::occurrences(count, 0x0019);
        for o in &mut field {
            let v = o.pose.pos;
            let mut pos = focus + DVec3::new(v.x - width * 0.5, v.y - width * 0.5, 0.) * scale;
            pos.z = super::surface::height(floor, pos) + v.z * scale;
            o.pose.pos = pos;
            o.pose.scale *= scale as f32;
        }
        let scene = self.spatial.worlds.get_mut(k)?;
        let mesh = scene.meshes.add(&lince_world::population::rock(1));
        let material = scene
            .world
            .add_material(Material::lit([0.62, 0.58, 0.52], 0.8));
        let table = scene
            .world
            .add_instances(mesh, material, field, &scene.meshes);
        #[cfg(feature = "measure")]
        scene.observe_population(table);
        let rows = scene.world.instances().rows_of(table)?;
        if rows.len() != count {
            return None;
        }
        self.damage_world(k);
        Some(k)
    }

    pub(crate) fn on_world_ctl(&mut self, c: WorldCtl) {
        match c {
            WorldCtl::Install {
                workspace,
                records,
                reply,
            } => {
                let k = self.world_install(workspace, *records);
                if let Some(r) = reply {
                    let _ = r.send(k);
                }
            }
            WorldCtl::MayLeaveEdit { reply } => {
                let _ = reply.send(
                    self.active_workspace()
                        .is_none_or(|ws| self.spatial_may_leave_edit(ws)),
                );
            }
            WorldCtl::Change { workspace, change } => self.world_change(workspace, *change),
            WorldCtl::Remove { workspace } => self.world_remove(workspace),
            WorldCtl::Probe { world, reply } => {
                let _ = reply.send(self.world_probe(world).unwrap_or_default());
            }
            WorldCtl::ProbePopulation { view, count, reply } => {
                let _ = reply.send(self.probe_population(view, count));
            }
            WorldCtl::ProbeGridScale {
                view,
                items,
                scale,
                reply,
            } => {
                let workspace = self.shell.views.get(view as usize).map(|v| v.workspace);
                let rows = items
                    .iter()
                    .map(|&item| {
                        self.item_row(item).filter(|&row| {
                            Some(self.shell.placements.workspace[row as usize]) == workspace
                        })
                    })
                    .collect::<Option<Vec<_>>>();
                let applied = if let Some(rows) = rows
                    && (0.05..=1.).contains(&scale)
                    && self.is_spatial(view)
                {
                    for row in rows {
                        self.set_area_scale(row, scale);
                    }
                    true
                } else {
                    false
                };
                let _ = reply.send(applied);
            }
            WorldCtl::ProbePlacement { view, reply } => {
                let frame = self.spatial_camera(view).and_then(|cam| {
                    let at = [cam.pos.x, cam.pos.y];
                    let contact = self.placement_contact(view, Some(at))?;
                    let workspace = self.shell.views.get(view as usize)?.workspace;
                    let ws = self.shell.workspaces.get(workspace as usize)?;
                    Some((cam, contact.point[2] + ws.view3d.working_plane))
                });
                let _ = reply.send(frame);
            }
            WorldCtl::Camera { view, reset, reply } => {
                let _ = reply.send(self.camera_probe(view));
                if reset {
                    self.camera_probe_reset(view);
                }
            }
            WorldCtl::Pose { view, reply } => {
                let _ = reply.send(self.spatial_camera(view));
            }
            WorldCtl::Terms { view, reply } => {
                let _ = reply.send(
                    self.spatial
                        .view(view)
                        .map(|s| s.governor.terms.clone())
                        .unwrap_or_default(),
                );
            }
            WorldCtl::ShowEffect {
                view,
                item,
                source,
                cadence,
                reply,
            } => {
                let stats = self.show_effect(view, item, &source, cadence, None);
                if let Some(r) = reply {
                    let _ = r.send(stats);
                }
            }
            WorldCtl::EffectSource { view, item, source } => {
                self.set_effect_source(view, item, &source, None);
            }
            WorldCtl::HideEffect { view, item } => {
                self.hide_effect(view, item);
            }
            WorldCtl::Effects { reply } => {
                let _ = reply.send(self.effects_probe());
            }
            WorldCtl::Readback {
                item,
                source,
                steps,
                size,
                reply,
            } => {
                let pixels = if self.show_effect_readback(item, &source, steps, size, true, None) {
                    self.effect_readback(item)
                } else {
                    None
                };
                let _ = reply.send(pixels);
            }
        }
    }

    pub(super) fn records_frame(&mut self, k: usize, cam: &Camera, now: Ns) {
        if self
            .spatial
            .worlds
            .get(k)
            .is_none_or(|w| w.records.is_none())
        {
            return;
        }
        let t0 = now_ns();
        self.follow_rows(k);
        self.terrain_frame(k, cam, now);
        self.refresh_colliders(k);
        if let Some(rec) = self
            .spatial
            .worlds
            .get_mut(k)
            .and_then(|w| w.records.as_mut())
        {
            rec.frame_ns = now_ns().saturating_sub(t0);
            rec.frame_ns_max = rec.frame_ns_max.max(rec.frame_ns);
        }
    }

    pub(super) fn records_world(&self, workspace: u8) -> Option<usize> {
        self.spatial
            .worlds
            .iter()
            .position(|w| w.records.as_ref().is_some_and(|r| r.workspace == workspace))
    }

    pub fn world_material(&self, workspace: u8, material: Pid) -> Option<(usize, u16)> {
        let k = self.records_world(workspace)?;
        self.shell
            .workspaces
            .get(workspace as usize)?
            .spatial
            .filter(|entry| entry.world == k)?;
        let slot = self.spatial.worlds[k]
            .records
            .as_ref()?
            .sync
            .material_slot(material)?;
        Some((k, slot))
    }

    fn rows_of_pids(&self, workspace: u8, pids: impl Iterator<Item = Pid>) -> HashMap<Pid, Row> {
        let wanted: HashSet<Pid> = pids.collect();
        let mut out = HashMap::new();
        if wanted.is_empty() {
            return out;
        }
        let Some(ws) = self.shell.workspaces.get(workspace as usize) else {
            return out;
        };
        for &r in &ws.z_list {
            if let Some(pid) = self.saved.pid(r)
                && wanted.contains(&pid)
            {
                out.insert(pid, r);
            }
        }
        out
    }

    fn replace_world(&mut self, k: usize, world: World, meshes: Meshes) {
        let serial = self.serial;
        let Some(slot) = self.spatial.worlds.get_mut(k) else {
            return;
        };
        let mut old = std::mem::replace(slot, WorldScene::new(world, meshes));
        slot.statics = std::mem::take(&mut old.statics);
        for (_, set) in &mut slot.statics {
            set.version = None;
        }
        self.spatial.retired.push((serial, Box::new(old)));
        for sv in self.spatial.views.iter_mut().filter(|s| s.world == k) {
            sv.layer_shows = None;
            sv.over_shows = None;
            sv.over_pending = None;
            for vc in sv.clouds.drain(..) {
                if let Some(d) = vc.gpu {
                    self.spatial.retired.push((serial, Box::new(d)));
                }
            }
        }
    }

    pub(super) fn damage_world(&mut self, k: usize) {
        let views: Vec<u32> = self
            .spatial
            .views
            .iter()
            .filter(|s| s.world == k)
            .map(|s| s.view)
            .collect();
        for v in views {
            if let Some(o) = self.shell.views.get(v as usize).map(|v| v.output as usize) {
                self.outputs[o].damage.add_full();
                self.outputs[o].dirty = true;
            }
        }
    }

    fn follow_rows(&mut self, k: usize) {
        let serial = self.serial;
        let Some(workspace) = self
            .spatial
            .worlds
            .get(k)
            .and_then(|w| w.records.as_ref())
            .map(|r| r.workspace)
        else {
            return;
        };
        let missing = self.spatial.worlds[k].records.as_ref().is_some_and(|r| {
            r.sync.placements().any(|p| !r.rows.contains_key(&p))
                && r.rows_scanned != self.shell.placements.len()
        });
        if missing {
            let pids: Vec<Pid> = self.spatial.worlds[k]
                .records
                .as_ref()
                .map(|r| {
                    r.sync
                        .placements()
                        .filter(|p| !r.rows.contains_key(p))
                        .collect()
                })
                .unwrap_or_default();
            let found = self.rows_of_pids(workspace, pids.into_iter());
            let n = self.shell.placements.len();
            if let Some(rec) = self.spatial.worlds[k].records.as_mut() {
                rec.rows.extend(found);
                rec.rows_scanned = n;
            }
        }
        let (shell, saved) = (&self.shell, &self.saved);
        let Some(scene) = self.spatial.worlds.get_mut(k) else {
            return;
        };
        let WorldScene {
            world,
            meshes,
            records,
            ..
        } = scene;
        let Some(rec) = records.as_mut() else {
            return;
        };
        let pl = &shell.placements;
        let mut gone = Vec::new();
        let rows: Vec<(Pid, Row)> = rec.rows.iter().map(|(p, r)| (*p, *r)).collect();
        for (pid, r) in rows {
            if rec.seen.len() <= r as usize {
                rec.seen.resize(r as usize + 1, RowSeen::default());
            }
            if rec.sync.placed(pid).is_none() {
                rec.seen[r as usize].record = false;
                rec.rows.remove(&pid);
                continue;
            }
            if saved.pid(r) != Some(pid) || r >= pl.len() {
                gone.push(pid);
                continue;
            }
            rec.seen[r as usize].record = true;
            let at = placed(&pl.resolved[r as usize]);
            if rec.sync.placed(pid) != Some(at) {
                let s = rec.sync.moved(pid, at, world, meshes, serial);
                rec.note(s);
            }
        }
        for pid in gone {
            rec.rows.remove(&pid);
            rec.rows_scanned = u32::MAX;
        }
        let Some(ws) = shell.workspaces.get(workspace as usize) else {
            return;
        };
        rec.pass = rec.pass.wrapping_add(1).max(1);
        let pass = rec.pass;
        for &r in &ws.z_list {
            let i = r as usize;
            if rec.seen.len() <= i {
                rec.seen.resize(i + 1, RowSeen::default());
            }
            let seen = rec.seen[i];
            if seen.record {
                rec.seen[i].pass = pass;
                continue;
            }
            let (pose, half, colour) = (pl.resolved[i], pl.half_ext[i], pl.summary_colour[i]);
            let wants = half[2] > 0.0 && pl.flags[i] & pl_flags::HIDDEN == 0;
            if seen.made == wants && seen.pose == pose && seen.half == half && seen.colour == colour
            {
                rec.seen[i].pass = pass;
                continue;
            }
            let s = if wants {
                rec.sync.slab(
                    r,
                    saved.pid(r),
                    slab_face(&pose, half, colour),
                    world,
                    meshes,
                )
            } else {
                rec.sync.remove_slab(r, world, serial)
            };
            rec.note(s);
            rec.seen[i] = RowSeen {
                pass,
                record: false,
                made: wants,
                pose,
                half,
                colour,
            };
        }
        for i in 0..rec.seen.len() {
            if rec.seen[i].made && rec.seen[i].pass != pass {
                let s = rec.sync.remove_slab(i as u32, world, serial);
                rec.note(s);
                rec.seen[i] = RowSeen::default();
            }
        }
    }

    fn terrain_frame(&mut self, k: usize, cam: &Camera, now: Ns) {
        let serial = self.serial;
        let mut jobs = Vec::new();
        {
            let Some(scene) = self.spatial.worlds.get_mut(k) else {
                return;
            };
            let WorldScene {
                world,
                meshes,
                records,
                ..
            } = scene;
            let Some(rec) = records.as_mut() else {
                return;
            };
            if rec.terrain_due {
                let stale = rec
                    .terrain
                    .set_field(rec.sync.field(), world, meshes, serial);
                rec.tiles_restaled += stale as u64;
                rec.field = Arc::new(rec.terrain.field.clone());
                let FromRecords {
                    building,
                    terrain,
                    physics,
                    physics_building,
                    ..
                } = &mut **rec;
                building.retain(|key, version| terrain.accepts(*key, *version));
                let candidates: HashSet<(i32, i32)> =
                    terrain.candidates().iter().copied().collect();
                physics.retain(|key, _| candidates.contains(key));
                physics_building.retain(|key, version| terrain.accepts(*key, *version));
                rec.physics_due = true;
                rec.terrain_due = false;
                rec.colliders_due = true;
            }
            let now_s = now.saturating_sub(rec.epoch) as f64 * 1e-9;
            if !rec.field.effects.is_empty() {
                for key in rec.terrain.demand_view(cam, now_s) {
                    if jobs.len() >= TILE_JOBS_PER_FRAME {
                        break;
                    }
                    if !rec.building.contains_key(&key) {
                        rec.building.insert(key, rec.terrain.version);
                        jobs.push(WorkerJob::Tile {
                            world: k,
                            key,
                            version: rec.terrain.version,
                            field: rec.field.clone(),
                        });
                    }
                }
            }
            if rec.terrain.release_unused(now_s, world, meshes, serial) > 0 {
                rec.colliders_due = true;
            }
            if let Some(job) = rec.physics_job(k, cam.pos) {
                jobs.push(job);
            }
        }
        if !jobs.is_empty() {
            self.ensure_splat_worker();
            if let Some(tx) = self.spatial.worker.as_ref().and_then(|w| w.tx.as_ref()) {
                for j in jobs {
                    let _ = tx.send(j);
                }
            }
        }
    }

    pub(super) fn tile_landed(&mut self, k: usize, key: (i32, i32), version: u64, tile: Tile) {
        let (now, serial) = (now_ns(), self.serial);
        let Some(scene) = self.spatial.worlds.get_mut(k) else {
            return;
        };
        let WorldScene {
            world,
            meshes,
            records,
            ..
        } = scene;
        let Some(rec) = records.as_mut() else {
            return;
        };
        if rec.building.get(&key) == Some(&version) {
            rec.building.remove(&key);
        }
        let now_s = now.saturating_sub(rec.epoch) as f64 * 1e-9;
        if !rec
            .terrain
            .replace(tile, version, world, meshes, now_s, serial)
        {
            return;
        }
        rec.tiles_built += 1;
        rec.colliders_due = true;
        self.damage_world(k);
        self.landed_in(k, now);
    }

    pub(super) fn heights_landed(
        &mut self,
        k: usize,
        version: u64,
        tiles: crate::scene::statics::GivenTiles,
    ) {
        let Some(rec) = self
            .spatial
            .worlds
            .get_mut(k)
            .and_then(|w| w.records.as_mut())
        else {
            return;
        };
        let mut changed = false;
        for (key, heights) in tiles {
            if rec.physics_building.get(&key) == Some(&version) {
                rec.physics_building.remove(&key);
            }
            let newer = rec.physics.get(&key).is_none_or(|(v, _)| *v < version);
            if newer && rec.terrain.accepts(key, version) && rec.terrain.candidates().contains(&key)
            {
                rec.physics.insert(key, (version, heights));
                changed = true;
            } else {
                rec.physics_due = true;
            }
        }
        let near = self
            .spatial
            .views
            .iter()
            .find(|v| v.world == k)
            .map_or(DVec3::ZERO, |v| v.camera.pos);
        let next = self
            .spatial
            .worlds
            .get_mut(k)
            .and_then(|w| w.records.as_mut())
            .and_then(|rec| {
                rec.colliders_due |= changed;
                rec.physics_job(k, near)
            });
        if let Some(job) = next {
            self.ensure_splat_worker();
            if let Some(tx) = self.spatial.worker.as_ref().and_then(|w| w.tx.as_ref()) {
                let _ = tx.send(job);
            }
        }
        if changed {
            self.refresh_colliders(k);
        }
    }

    fn refresh_colliders(&mut self, k: usize) {
        let Some(scene) = self.spatial.worlds.get_mut(k) else {
            return;
        };
        let WorldScene {
            world,
            meshes,
            records,
            colliders,
            ..
        } = scene;
        let Some(rec) = records.as_mut() else {
            return;
        };
        if !rec.colliders_due {
            return;
        }
        let t0 = now_ns();
        rec.colliders_due = false;
        rec.colliders_version += 1;
        *colliders = Some(Arc::new(rec.sync.colliders(
            world,
            meshes,
            rec.colliders_version,
        )));
        let t1 = now_ns();
        rec.colliders_ns_max = rec.colliders_ns_max.max(t1.saturating_sub(t0));
        self.sync_statics(k);
        let t2 = now_ns();
        if let Some(rec) = self
            .spatial
            .worlds
            .get_mut(k)
            .and_then(|w| w.records.as_mut())
        {
            rec.statics_ns_max = rec.statics_ns_max.max(t2.saturating_sub(t1));
        }
    }

    fn landed_in(&mut self, k: usize, t0: Ns) {
        let ns = now_ns().saturating_sub(t0);
        if let Some(rec) = self
            .spatial
            .worlds
            .get_mut(k)
            .and_then(|w| w.records.as_mut())
        {
            rec.landing_ns_max = rec.landing_ns_max.max(ns);
        }
    }

    fn request_imports(&mut self, k: usize) {
        let wanted = match self
            .spatial
            .worlds
            .get_mut(k)
            .and_then(|w| w.records.as_mut())
        {
            Some(rec) => rec.sync.take_wanted(),
            None => return,
        };
        for w in wanted {
            let cached_model = self.spatial.assets.models.get(&w.id).cloned();
            let cached_cloud = self.spatial.assets.clouds.get(&w.id).cloned();
            if w.kind == AssetKind::Texture
                && let Some(t) = self.spatial.assets.textures.get(&w.id).cloned()
            {
                self.land_texture(k, &w.id, t);
                continue;
            }
            match (w.kind, cached_model, cached_cloud) {
                (AssetKind::Model, Some(m), _) => self.land_model(k, &w.id, m),
                (AssetKind::Splats, _, Some(c)) => self.land_cloud(k, &w.id, c),
                _ => {
                    if self.spatial.assets.importing.insert(w.id.clone()) {
                        let wake = self.links.wake.clone();
                        let gpu = self.gfx.gpu().cloned();
                        let assets = &mut self.spatial.assets;
                        if assets.worker.is_none() {
                            let (job_tx, job_rx) = mpsc::channel::<AssetWanted>();
                            let (done_tx, done_rx) = mailbox::<ImportDone>(16, Some(wake));
                            if let Ok(join) = std::thread::Builder::new()
                                .name("imports".into())
                                .spawn(move || import_worker(gpu, job_rx, done_tx))
                            {
                                assets.worker = Some(ImportWorker {
                                    tx: Some(job_tx),
                                    rx: done_rx,
                                    join: Some(join),
                                });
                            }
                        }
                        if let Some(tx) = assets.worker.as_ref().and_then(|wk| wk.tx.as_ref()) {
                            let _ = tx.send(w);
                        }
                    }
                }
            }
        }
    }

    fn land_model(&mut self, k: usize, id: &str, model: Arc<ModelAsset>) {
        let t0 = now_ns();
        let Some(scene) = self.spatial.worlds.get_mut(k) else {
            return;
        };
        let WorldScene {
            world,
            meshes,
            records,
            ..
        } = scene;
        let Some(rec) = records.as_mut() else {
            return;
        };
        if rec.sync.waits_for(id) {
            if super::world_log() {
                eprintln!("world-log {t0} model {id} lands");
            }
            let s = rec.sync.model_ready(id, model, world, meshes);
            rec.note(s);
            self.damage_world(k);
            self.landed_in(k, t0);
        }
    }

    fn land_cloud(&mut self, k: usize, id: &str, cloud: Arc<SplatCloud>) {
        let frames = match self.spatial.worlds.get_mut(k) {
            Some(WorldScene {
                world,
                meshes,
                records: Some(rec),
                ..
            }) if rec.sync.waits_for(id) => rec.sync.cloud_frame(id, world, meshes),
            _ => return,
        };
        for (_, object) in frames {
            self.add_splats_shared(k, cloud.clone(), object);
        }
        self.damage_world(k);
        self.damage_flat_views_of(k);
    }

    pub(super) fn damage_flat_views_of(&mut self, k: usize) {
        let Some(ws) = self
            .spatial
            .worlds
            .get(k)
            .and_then(|w| w.records.as_ref())
            .map(|r| r.workspace)
        else {
            return;
        };
        let views: Vec<u32> = self
            .shell
            .workspaces
            .get(ws as usize)
            .map_or(Vec::new(), |w| w.shown_by.clone());
        for v in views {
            if self.spatial.view(v).is_some() {
                continue;
            }
            if let Some(o) = self.shell.views.get(v as usize).map(|v| v.output as usize) {
                self.outputs[o].damage.add_full();
                self.outputs[o].dirty = true;
            }
        }
    }

    pub(super) fn on_import_results(&mut self) -> bool {
        let mut done = Vec::new();
        if let Some(w) = self.spatial.assets.worker.as_mut() {
            while let Some(d) = w.rx.recv() {
                done.push(d);
            }
        }
        if done.is_empty() {
            return false;
        }
        for d in done {
            let assets = &mut self.spatial.assets;
            assets.importing.remove(&d.id);
            assets.longest_import_ns = assets.longest_import_ns.max(d.elapsed_ns);
            let worlds: Vec<usize> = (0..self.spatial.worlds.len()).collect();
            match d.result {
                Ok(Imported::Model(m)) => {
                    self.spatial.assets.models.insert(d.id.clone(), m.clone());
                    for k in worlds {
                        self.land_model(k, &d.id, m.clone());
                    }
                }
                Ok(Imported::Cloud(c)) => {
                    self.spatial.assets.clouds.insert(d.id.clone(), c.clone());
                    for k in worlds {
                        self.land_cloud(k, &d.id, c.clone());
                    }
                }
                Ok(Imported::Texture(t)) => {
                    let t = Arc::new(t);
                    self.spatial.assets.textures.insert(d.id.clone(), t.clone());
                    for k in worlds {
                        self.land_texture(k, &d.id, t.clone());
                    }
                    self.spatial.assets.release_unused();
                }
                Err(e) => {
                    eprintln!("lince-stage: asset {} not imported: {e}", d.id);
                    let mut texture = false;
                    for w in self.spatial.worlds.iter_mut() {
                        if let Some(rec) = w.records.as_mut() {
                            if rec.sync.waits_for_texture(&d.id) {
                                rec.sync.texture_failed(&d.id, &e);
                                texture = true;
                            }
                            rec.sync.import_failed(&d.id);
                        }
                    }
                    if texture {
                        let why = format!(
                            "Texture unavailable: {}. Using plain material.",
                            e.trim_end_matches('.')
                        );
                        self.links.ui_tx.send(lince_wire::UiEvent::TextureFailed {
                            id: d.id.as_str().into(),
                            why: why.into(),
                        });
                    }
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lince-stage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        dir
    }

    #[test]
    fn a_texture_is_decoded_at_most_1024_px_and_other_files_are_refused() {
        let dir = scratch("texture");
        let png = dir.join("source.png");
        image::RgbaImage::from_pixel(2048, 512, image::Rgba([120, 180, 220, 255]))
            .save(&png)
            .expect("a PNG");
        let (pixels, w, h) = decode_texture(&png).expect("decoded");
        assert_eq!((w, h), (1024, 256));
        assert_eq!(&pixels[..4], &[120, 180, 220, 255]);
        assert_eq!(asset_source(&dir, AssetKind::Texture), Some(png.clone()));
        std::fs::write(&png, b"untrusted non-image bytes").expect("written");
        assert!(decode_texture(&png).is_err());
        assert!(decode_texture(&dir).is_err(), "a folder");
        let big = dir.join("big.png");
        std::fs::File::create(&big)
            .and_then(|f| f.set_len(TEXTURE_FILE_BYTES + 1))
            .expect("a large file");
        assert!(decode_texture(&big).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
