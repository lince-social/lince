//! A spatial workspace's World from its saved records (DW-9; the World's W-67; the split agreed
//! with the Program): `Stage::world_install`, `world_change`, `world_remove` and the camera read
//! back (`spatial_camera`), and what keeps such a World in step afterwards, once per spatial frame
//! of a view that shows it ([`Stage::records_frame`]):
//! - the rows that carry records are followed (their pids are the Program's, set with
//!   `set_item_pid`): a light, a model or a cloud moves with its row;
//! - each card's slab comes from its row (half extents, resolved pose, summary colour) and follows
//!   it: a dense per-row record of what the slab was made from, so an unchanged row costs a compare;
//! - model and cloud imports run on an `imports` worker, never on the Stage thread, once per asset
//!   whatever the worlds that want it, and land through the Stage's mail;
//! - so do a material's textures from local pictures, behind the gated path `material-texture`:
//!   decoded (at most 8 MiB, at most 1,024 px a side) and written whole into an image of their own
//!   on the worker, then named by the lowest free of the World's 64 texture slots (the albedo
//!   effects take the highest, DW-31) and given back when no material names them;
//! - terrain tiles are built on demand on the splat worker and enter when they land;
//! - the colliders are rebuilt at most once a frame after static geometry changed, and Dynamics
//!   gets their difference (DR-43).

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
use lince_world::world::{ObjectKind, World};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};

/// Tile jobs a spatial frame starts at most (each about 0.4 ms on the worker).
const TILE_JOBS_PER_FRAME: usize = 8;
/// Physics' tiles one heights job builds at most (each about 0.1 ms on the worker), one job a
/// spatial frame (DW-16).
const HEIGHTS_PER_JOB: usize = 16;

/// The Program's World commands as messages (tests and the proof; the Program calls the methods
/// from its extension, on the Stage thread).
#[derive(Debug)]
pub enum WorldCtl {
    /// [`Stage::world_install`]; the world's index answers on `reply`.
    Install {
        workspace: u8,
        records: Box<WorkspaceRecords>,
        reply: Option<mpsc::Sender<usize>>,
    },
    /// [`Stage::world_change`].
    Change {
        workspace: u8,
        change: Box<RecordChange>,
    },
    /// [`Stage::world_remove`].
    Remove { workspace: u8 },
    /// What world `world` holds ([`Stage::world_probe`]).
    Probe {
        world: usize,
        reply: mpsc::Sender<WorldProbe>,
    },
    /// What spatial view `view`'s camera controller has done ([`Stage::camera_probe`]); with
    /// `reset`, its measurements start again afterwards (a scenario's phases).
    Camera {
        view: u32,
        reset: bool,
        reply: mpsc::Sender<super::CameraProbe>,
    },
    /// Spatial view `view`'s camera alone ([`Stage::spatial_camera`]: cheap, for a scenario that
    /// steers by it).
    Pose {
        view: u32,
        reply: mpsc::Sender<Option<Camera>>,
    },
    /// The prediction terms spatial view `view`'s governor kept (`LINCE_STAGE_GOVERNOR_LOG=1`).
    Terms {
        view: u32,
        reply: mpsc::Sender<Vec<super::FrameTerms>>,
    },
    /// C9.6's check before edit mode ends (`Stage::spatial_may_leave_edit`, which shell's
    /// `set_edit_mode(false)` asks): whether it may end, the cameras inside geometry moved clear.
    MayLeaveEdit { reply: mpsc::Sender<bool> },
    /// [`Stage::show_effect`] (F5, DW-28): its statistics answer on `reply`.
    ShowEffect {
        view: u32,
        item: lince_wire::ItemId,
        source: String,
        cadence: super::Cadence,
        reply: Option<mpsc::Sender<Option<Arc<super::EffectStats>>>>,
    },
    /// [`Stage::set_effect_source`]: an edited program, checked while the shown one runs (R33).
    EffectSource {
        view: u32,
        item: lince_wire::ItemId,
        source: String,
    },
    /// [`Stage::hide_effect`].
    HideEffect { view: u32, item: lince_wire::ItemId },
    /// What the effects have done ([`Stage::effects_probe`]).
    Effects {
        reply: mpsc::Sender<super::EffectsProbe>,
    },
    /// [`Stage::show_effect_readback`] (frozen) and then [`Stage::effect_readback`]: the last
    /// pixels read answer on `reply`.
    Readback {
        item: lince_wire::ItemId,
        source: String,
        steps: u32,
        size: [u32; 2],
        reply: mpsc::Sender<Option<Arc<super::EffectPixels>>>,
    },
}

/// What a World holds, for tests and measurements.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldProbe {
    pub slabs: usize,
    pub models: usize,
    pub tiles: usize,
    pub splat_frames: usize,
    /// The enabled lights' positions.
    pub lights: Vec<[f64; 3]>,
    pub materials: usize,
    pub ambient: [f32; 3],
    pub colliders_version: u64,
    pub collider_boxes: usize,
    pub collider_meshes: usize,
    /// Imports asked for and not landed yet, across the Stage.
    pub imports_pending: usize,
    /// The world's clouds handed to its splat pass.
    pub clouds: usize,
    /// How long the last install took on the Stage thread, ns.
    pub install_ns: u64,
    /// The last spatial frame's records pass (rows, slabs, terrain, colliders), ns, and the longest.
    pub frame_ns: u64,
    pub frame_ns_max: u64,
    /// The longest import on the imports worker so far, ns.
    pub longest_import_ns: u64,
    /// The longest colliders' build, statics sync and import landing on the Stage thread, ns.
    pub colliders_ns_max: u64,
    pub statics_ns_max: u64,
    pub landing_ns_max: u64,
    /// How many times its GPU buffers grew (DW-12), and the longest landing of them on the Stage
    /// thread (new or grown: their sets and samplers; the memory is the 3D worker's, DW-26), ns.
    pub grows: u32,
    pub buffers_ns_max: u64,
    /// What the 3D worker has made for every World (DW-26), across the Stage.
    pub memory: super::MemoryStats,
    /// Bytes of device memory it holds: its buffers, its clouds', its views' order buffers.
    pub gpu_bytes: u64,
    /// GPU objects retired across the Stage and not yet dropped.
    pub retired: usize,
    /// Imported assets the Stage holds (shared by every world), and the bytes of their data.
    pub assets: usize,
    pub asset_bytes: u64,
    /// Terrain tiles drawn from a field that has changed under them since, tiles field changes
    /// made stale so far, and tiles that landed and entered so far (W-69).
    pub tiles_stale: usize,
    pub tiles_restaled: u64,
    pub tiles_built: u64,
    /// Physics' tiles held (DW-16), those of them a field change has reached since they were
    /// built, the statics the World's first Dynamics world holds and the colliders' version they
    /// were last brought to.
    pub physics_tiles: usize,
    pub physics_stale: usize,
    pub statics: usize,
    pub statics_version: u64,
    /// Its clouds' layers in flat views: (view, cloud, the placement's row) (DW-23).
    pub flat_layers: Vec<(u32, usize, u32)>,
    /// Layers of its shadow maps, and the maps drawn so far (DW-24).
    pub shadow_layers: usize,
    pub shadow_redraws: u64,
}

/// A physics tile's field version and heights (DW-16).
type PhysicsTile = (u64, Arc<[f32]>);

/// Per row of the placement table, for a world built from records: what its slab was made from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RowSeen {
    /// The pass that last saw the row among the workspace's.
    pass: u32,
    /// A row that carries a record (a light, a model, a cloud, a terrain effect): no slab.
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

/// What a World built from a workspace's records keeps beside it.
pub(crate) struct FromRecords {
    pub(crate) workspace: u8,
    pub(crate) sync: WorldSync,
    /// Each record placement's row, as last found by its pid; the placement count then.
    rows: HashMap<Pid, Row>,
    rows_scanned: u32,
    seen: Vec<RowSeen>,
    pass: u32,
    /// The terrain's tiles, the field the tile jobs read, the tiles being built (each with the
    /// field version its job reads).
    terrain: Terrain,
    field: Arc<Field>,
    building: HashMap<(i32, i32), u64>,
    /// Tiles a field change made stale, and tiles that landed and entered (measurements, W-69).
    tiles_restaled: u64,
    tiles_built: u64,
    /// Physics' tiles (DW-16): each tile the field reaches, its heights and the field version they
    /// were built from, whatever the views look at; those being built; whether some may be
    /// missing or stale (a pass over the candidates is due).
    physics: HashMap<(i32, i32), PhysicsTile>,
    physics_building: HashMap<(i32, i32), u64>,
    physics_due: bool,
    /// The field changed since the tiles were made: re-tiled at the next frame.
    terrain_due: bool,
    colliders_due: bool,
    colliders_version: u64,
    /// The time the terrain's demand counts from.
    epoch: Ns,
    install_ns: u64,
    frame_ns: u64,
    frame_ns_max: u64,
    /// The longest colliders' build, Dynamics' statics sync and import landing on the Stage
    /// thread, ns (measurements).
    colliders_ns_max: u64,
    statics_ns_max: u64,
    landing_ns_max: u64,
    /// The textures of its materials (gated, `material-texture`): each its World's texture slot
    /// and the image that slot names, kept here until no material names it.
    textures: HashMap<String, (u32, Arc<crate::gpu::ImageTexture>)>,
}

impl FromRecords {
    /// Physics' next heights job while tiles are missing or stale (DW-16): up to
    /// [`HEIGHTS_PER_JOB`] tiles nearest `near` (the cards are where the user looks); none once a
    /// pass finds every tile current or on its way (a refused landing makes a pass due again).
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

    /// The ground-hole window around camera position `cam` (W-31): one bit per drawn tile, and the
    /// window's parameters for the view block.
    pub(super) fn holes(&self, cam: DVec3) -> ([u32; lince_world::gpu::HOLE_WORDS], [f32; 4]) {
        self.terrain.holes(cam)
    }

    /// Gives static set `set` the arcs of this World's model meshes and terrain tiles, made at
    /// import and on the tile jobs (DW-15).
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

    /// What a world's buffers will hold, as far as its records tell (DW-20), given what they hold
    /// now (`now`: vertices, indices, objects, materials): every tile the field reaches that is not
    /// drawn yet adds its 65 × 65 vertices and its object, and the shared stitched index sets come
    /// with the first tile. Models add what they bring when they land.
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

    /// The row of placement `pid`, as last found (a model's placement, which picking selects).
    pub(super) fn row_of(&self, pid: Pid) -> Option<Row> {
        self.rows.get(&pid).copied()
    }

    fn note(&mut self, s: Synced) {
        self.terrain_due |= s.terrain;
        self.colliders_due |= s.statics || s.terrain;
    }
}

/// An import's result.
pub(crate) enum Imported {
    Model(Arc<ModelAsset>),
    Cloud(Arc<SplatCloud>),
    /// A material's texture, written whole (gated, `material-texture`).
    Texture(crate::gpu::ImageTexture),
}

/// The largest picture file a material's texture is decoded from (the old limit).
pub const TEXTURE_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// The longest side of a material's texture (the old `MAX_TEXTURE_SIDE`): a larger picture is
/// made smaller to fit.
pub const TEXTURE_SIDE: u32 = 1024;

/// What the imports worker made of an asset.
pub(crate) struct ImportDone {
    id: String,
    result: Result<Imported, String>,
    elapsed_ns: u64,
}

/// The imports worker: one asset at a time, never awaited.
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

/// Imported assets by id, shared by every world that shows them, and the imports under way.
#[derive(Default)]
pub(crate) struct Assets {
    models: HashMap<String, Arc<ModelAsset>>,
    clouds: HashMap<String, Arc<SplatCloud>>,
    /// Materials' textures (gated, `material-texture`), shared by the worlds that name them.
    textures: HashMap<String, Arc<crate::gpu::ImageTexture>>,
    importing: HashSet<String>,
    worker: Option<ImportWorker>,
    /// The longest import so far, ns (measurements).
    pub(crate) longest_import_ns: u64,
}

impl Assets {
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    /// Imported clouds and models nothing holds any more — no world's cloud, no world's model, no
    /// job — are dropped (DW-13): one asked for again is imported again. How many went.
    pub(crate) fn release_unused(&mut self) -> usize {
        let before = self.models.len() + self.clouds.len() + self.textures.len();
        self.models.retain(|_, m| Arc::strong_count(m) > 1);
        self.clouds.retain(|_, c| Arc::strong_count(c) > 1);
        self.textures.retain(|_, t| Arc::strong_count(t) > 1);
        before - self.models.len() - self.clouds.len() - self.textures.len()
    }

    /// Imported assets held, and the bytes of their data (a cloud's file, a model's meshes).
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

/// Reads and builds one asset: a glTF or GLB model with its detail chain and BVH, or a PLY or
/// `.gcloud` cloud with its octree (W-40, W-43, W-50), or a material's texture (gated).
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

/// A material's picture file as sRGB RGBA8 pixels at most [`TEXTURE_SIDE`] a side: a PNG, JPEG
/// or WebP of at most [`TEXTURE_FILE_BYTES`] (the old `textures::decode`).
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

/// Where a row's placement stands.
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

/// A card's body from its row: half extents times its scale, its summary colour as the tint (the
/// literal's red is in the low byte, as the World's tint; no colour, no tint).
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

impl<H: Host> Stage<H> {
    /// Installs (or replaces) the World of spatial workspace `workspace` from its saved records
    /// (W-67): lighting, materials, each placement's record at its row (the Program maps saved
    /// placements to rows with `set_item_pid`; a record whose row is not there yet is made when it
    /// appears), and each card's slab from its row. Models and clouds are imported on the imports
    /// worker and appear when they land. Returns the world's index, for `set_spatial`.
    pub fn world_install(&mut self, workspace: u8, records: WorkspaceRecords) -> usize {
        let t0 = now_ns();
        let mut world = World::new();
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

    /// Applies one change of a spatial workspace's records (W-67): only what it touches changes.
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

    /// The task reading of the element light placement `placement` of spatial workspace
    /// `workspace` is attached to (`None`: none), from the Program: a light whose driver is not
    /// the constant one shines its intensity times its driver's strength (the old "Next light
    /// driver"). Only a light's intensity changes, as any light change does.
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

    /// Textures no material of world `k` names any more: their slots name nothing, their images
    /// go past the frames that may sample them.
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

    /// Texture `id` landed: named by the lowest free texture slot of world `k` and sampled by every
    /// material that names it, if one still does (gated, `material-texture`).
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

    /// A mesh effect's geometry as the body of `placement`'s card in the World of spatial
    /// workspace `workspace`, in place of the box behind its face (render's DR-104; the old
    /// `description/shader/spatial/{instances,lighting}.rs`): the World's passes light it and
    /// let it cast and take shadows like any body. `None` gives the box back. Whether it was
    /// taken: `false` without the gate, for a workspace with no World, and for a geometry outside
    /// the limits (`lince_world::effect::mesh::mesh_data`: at most 4,096 vertices and 12,288
    /// indices, every index a vertex).
    ///
    /// **Gated** (`lince_wire::unvalidated`, path `mesh-effect`): new vertex data in the World's
    /// mesh arena, never compiled or run — validate on lavapipe (validation and GPU-assisted
    /// validation) before first real-GPU use. No shader, pass or pipeline is new: the mesh goes
    /// through `Meshes::add` and the staged uploads like a model's, and the one it replaces
    /// leaves the arena by the frame serial like a removed model's.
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

    /// Whether `placement`'s card has a mesh effect's geometry for a body in the World of
    /// `workspace` ([`Stage::set_effect_mesh`]): a World installed again has none.
    pub fn has_effect_mesh(&self, workspace: u8, placement: Pid) -> bool {
        self.records_world(workspace)
            .and_then(|k| self.spatial.worlds.get(k))
            .and_then(|w| w.records.as_ref())
            .is_some_and(|rec| rec.sync.has_slab_mesh(placement))
    }

    /// The Stage workspace of `item`'s placement, while the item has a row.
    pub fn item_workspace(&self, item: lince_wire::ItemId) -> Option<u8> {
        let row = self.item_row(item)?;
        self.shell.placements.workspace.get(row as usize).copied()
    }

    /// Removes the World of a spatial workspace (purged, or no longer spatial): its index stays
    /// valid, with an empty World, so no view's index moves.
    pub fn world_remove(&mut self, workspace: u8) {
        if let Some(k) = self.records_world(workspace) {
            self.replace_world(k, World::new(), Meshes::default());
            self.damage_world(k);
        }
    }

    /// The camera of a spatial view (for the Program to save it, with
    /// `lince_world::records::camera_record`).
    pub fn spatial_camera(&self, view: u32) -> Option<Camera> {
        self.spatial.view(view).map(|s| s.camera)
    }

    /// What world `world` holds.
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
                let _ = reply.send(self.spatial_may_leave_edit());
            }
            WorldCtl::Change { workspace, change } => self.world_change(workspace, *change),
            WorldCtl::Remove { workspace } => self.world_remove(workspace),
            WorldCtl::Probe { world, reply } => {
                let _ = reply.send(self.world_probe(world).unwrap_or_default());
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

    /// Once per spatial frame of a view showing world `k` (before its cull): the rows followed,
    /// the slabs, the terrain's tiles for camera `cam`, the colliders.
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

    /// The world built from `workspace`'s records, if any.
    pub(super) fn records_world(&self, workspace: u8) -> Option<usize> {
        self.spatial
            .worlds
            .iter()
            .position(|w| w.records.as_ref().is_some_and(|r| r.workspace == workspace))
    }

    /// The World of spatial workspace `workspace` and the slot of its material `material` (the
    /// record's pid), for `show_effect_on_material` and `hide_material_effect` (F5's albedo rule,
    /// the Program's P-85). `None` for a flat workspace — one that has no World, or shows flat
    /// now while its World is kept for the way back — and for a material it does not have.
    /// A removed material's slot is the next material's: whoever shows an effect on a slot asks
    /// again after every change of the workspace's records.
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

    /// The rows of `workspace` that show the placements `pids` (one pass over its rows).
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

    /// Replaces world `k`'s contents: the old World's GPU objects go once the frames that may use
    /// them have completed, and the views showing it draw everything again. Dynamics keeps what it
    /// had until the new World's statics replace it (the same set, diffed).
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

    /// Every output showing world `k` composes again.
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

    /// The rows that carry records followed, and each card's slab made, moved or removed with its
    /// row: one pass over the workspace's rows, an unchanged row a compare.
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

    /// The terrain: re-tiled when its field changed; the tiles camera `cam` wants built on the
    /// splat worker (a few a frame, nearest first); those nobody asked for in 2 s released.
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

    /// A terrain tile built on the worker: it enters world `k`, replacing the tile drawn there, if
    /// no change of the field has reached it since its job started (W-69).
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

    /// Physics' heights built on the worker (DW-16): each enters world `k`'s physics tiles if no
    /// change of the field has reached it since its job started and an effect still reaches it;
    /// Dynamics gets them with the next colliders' version.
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

    /// The colliders of world `k` rebuilt after static geometry changed (at most once a frame),
    /// and Dynamics brought to them (DR-43: only the difference goes).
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

    /// Notes how long a landing took on the Stage thread (measurements).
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

    /// The imports world `k`'s records asked for: landed at once from the shared assets, or sent
    /// to the imports worker (once per asset id).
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

    /// Damages the flat views that show world `k`'s workspace (records Worlds only), so that their
    /// next compose takes a cloud that landed or left (DW-23).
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

    /// The imports worker's results: each lands in every world waiting for it. Returns whether
    /// anything arrived.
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

    /// A scratch folder of this test's own under the system's temporary folder.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lince-stage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        dir
    }

    /// The old texture rules: a large picture made 1,024 px at most, its colour kept; a file that
    /// is not a picture, a folder and a file over 8 MiB refused.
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
