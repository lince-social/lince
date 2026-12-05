//! The world model as data (C9.1, `02e` §11.1): objects, materials as table rows, lights.
//!
//! The Stage owns the GPU copies. This module owns the CPU side of the two mutable tables
//! (objects and materials — "one copy, changed only by staged copies at the head of a frame",
//! C2.3) with their dirty ranges, the culling columns of every object, and the per-view light
//! block. A change bumps [`Serials`], from which the Stage derives `WorldLayer.stale`.

use crate::camera::Camera;
use crate::coords::{self, split3};
use crate::gpu::{
    self, LightGpu, MaterialGpu, ObjectGpu, ShadowGpu, WorldViewGpu, light_kind,
    material_flags as mf, object_flags as of,
};
use crate::math::{DVec3, Quat, Vec3, pack_rgba8};
use crate::mesh::MeshId;
use bytemuck::Pod;
use std::ops::Range;

/// At most this many disjoint dirty ranges are kept per table (C2.3).
pub const MAX_DIRTY: usize = 8;
/// Dirty ranges closer than this many slots are merged (C2.3).
pub const MERGE_GAP: u32 = 64;

/// Disjoint, sorted slot ranges written since the last flush.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirtyRanges {
    ranges: Vec<Range<u32>>,
}

impl DirtyRanges {
    /// Marks `slot` dirty, merging ranges closer than [`MERGE_GAP`] and, past [`MAX_DIRTY`]
    /// ranges, the two closest.
    pub fn add(&mut self, slot: u32) {
        self.add_range(slot..slot + 1);
    }

    pub fn add_range(&mut self, r: Range<u32>) {
        if r.is_empty() {
            return;
        }
        let at = self.ranges.partition_point(|x| x.end + MERGE_GAP < r.start);
        let mut merged = r;
        let mut end = at;
        while end < self.ranges.len() && self.ranges[end].start <= merged.end + MERGE_GAP {
            merged.start = merged.start.min(self.ranges[end].start);
            merged.end = merged.end.max(self.ranges[end].end);
            end += 1;
        }
        self.ranges.splice(at..end, std::iter::once(merged));
        while self.ranges.len() > MAX_DIRTY {
            let i = (0..self.ranges.len() - 1)
                .min_by_key(|&i| self.ranges[i + 1].start - self.ranges[i].end)
                .unwrap_or(0);
            let next = self.ranges.remove(i + 1);
            self.ranges[i].end = next.end;
        }
    }

    pub fn ranges(&self) -> &[Range<u32>] {
        &self.ranges
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn clear(&mut self) {
        self.ranges.clear();
    }
}

/// The CPU copy of a mutable GPU table: rows and what changed since the Stage last flushed it.
#[derive(Clone, Debug, Default)]
pub struct Table<T: Pod> {
    rows: Vec<T>,
    dirty: DirtyRanges,
}

impl<T: Pod> Table<T> {
    pub fn new() -> Table<T> {
        Table {
            rows: Vec::new(),
            dirty: DirtyRanges::default(),
        }
    }

    pub fn rows(&self) -> &[T] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, slot: u32) -> Option<&T> {
        self.rows.get(slot as usize)
    }

    /// Writes a row, growing the table with zeroed rows if needed.
    pub fn set(&mut self, slot: u32, value: T) {
        let i = slot as usize;
        if i >= self.rows.len() {
            self.rows.resize(i + 1, T::zeroed());
        }
        self.rows[i] = value;
        self.dirty.add(slot);
    }

    /// The ranges to copy and their bytes, then forgets them: the Stage's flush (C2.3 step 10).
    pub fn take_dirty(&mut self) -> Vec<(Range<u32>, &[u8])> {
        let ranges = std::mem::take(&mut self.dirty);
        ranges
            .ranges()
            .iter()
            .map(|r| {
                let end = (r.end as usize).min(self.rows.len());
                let start = (r.start as usize).min(end);
                (
                    r.start..end as u32,
                    bytemuck::cast_slice(&self.rows[start..end]),
                )
            })
            .collect()
    }

    pub fn dirty(&self) -> &DirtyRanges {
        &self.dirty
    }

    /// Writes rows from `start` on, growing the table with zeroed rows if needed: one dirty range.
    pub fn set_range(&mut self, start: u32, values: &[T]) {
        if values.is_empty() {
            return;
        }
        let i = start as usize;
        let end = i + values.len();
        if end > self.rows.len() {
            self.rows.resize(end, T::zeroed());
        }
        self.rows[i..end].copy_from_slice(values);
        self.dirty.add_range(start..end as u32);
    }

    /// Copies the rows of `src` to start at `dst` (the ranges may overlap), growing the table if
    /// needed: one dirty range at the destination.
    pub fn copy_rows(&mut self, src: Range<u32>, dst: u32) {
        let s = (src.start as usize).min(self.rows.len());
        let e = (src.end as usize).min(self.rows.len()).max(s);
        if s == e {
            return;
        }
        let d = dst as usize;
        let n = e - s;
        if d + n > self.rows.len() {
            self.rows.resize(d + n, T::zeroed());
        }
        self.rows.copy_within(s..e, d);
        self.dirty.add_range(dst..(d + n) as u32);
    }

    /// Like [`Table::take_dirty`], but at most `max_bytes` of rows (and at least one row): the
    /// rest stays dirty for a later flush. A large population's rows reach the GPU over several
    /// frames instead of filling the staging ring at once (Workspace stage 019).
    pub fn take_dirty_budget(&mut self, max_bytes: usize) -> Vec<(Range<u32>, &[u8])> {
        let row = size_of::<T>().max(1);
        let mut left = (max_bytes / row).clamp(1, u32::MAX as usize) as u32;
        let ranges = std::mem::take(&mut self.dirty.ranges);
        let mut taken: Vec<Range<u32>> = Vec::with_capacity(ranges.len());
        for r in ranges {
            if left == 0 {
                self.dirty.ranges.push(r);
                continue;
            }
            let n = (r.end - r.start).min(left);
            taken.push(r.start..r.start + n);
            left -= n;
            if r.start + n < r.end {
                self.dirty.ranges.push(r.start + n..r.end);
            }
        }
        taken
            .into_iter()
            .map(|r| {
                let end = (r.end as usize).min(self.rows.len());
                let start = (r.start as usize).min(end);
                (
                    r.start..end as u32,
                    bytemuck::cast_slice(&self.rows[start..end]),
                )
            })
            .collect()
    }
}

impl DirtyRanges {
    /// Rows the ranges cover.
    pub fn rows(&self) -> u64 {
        self.ranges.iter().map(|r| (r.end - r.start) as u64).sum()
    }
}

/// A procedural pattern of a material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pattern {
    None,
    Grain,
    /// Grout width as a fraction of a tile.
    Tiles {
        grout: f32,
    },
    Brushed,
    /// The canvas grid (`05t` §12): spacing in units (8–128), line thickness in pixels (0.5–4),
    /// arm reach 0–1 ("Pattern" 0–100).
    Ground {
        spacing: f32,
        thickness_px: f32,
        reach: f32,
    },
}

/// A material as authored (`02e` §11.1; the product's fields, `nucleus::canvas::appearance`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub lit: bool,
    /// sRGB colour and alpha, 0–1, as the user picks it.
    pub colour: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
    /// Emissive strength, 0–32, times the base colour (the product's single number).
    pub emissive: f32,
    pub cast: bool,
    pub receive: bool,
    pub pattern: Pattern,
    /// sRGB colour of the pattern's marks.
    pub pattern_colour: [f32; 4],
    pub texture: Option<u32>,
    pub repeat: [f32; 2],
    pub cutout: bool,
}

impl Default for Material {
    /// The product's default material.
    fn default() -> Material {
        Material {
            lit: false,
            colour: [0.4, 0.4, 0.45, 1.0],
            roughness: 0.65,
            metallic: 0.0,
            emissive: 0.0,
            cast: true,
            receive: true,
            pattern: Pattern::None,
            pattern_colour: [0.0, 0.0, 0.0, 0.0],
            texture: None,
            repeat: [1.0, 1.0],
            cutout: false,
        }
    }
}

impl Material {
    /// A lit material of the given sRGB colour.
    pub fn lit(colour: [f32; 3], roughness: f32) -> Material {
        Material {
            lit: true,
            colour: [colour[0], colour[1], colour[2], 1.0],
            roughness,
            ..Material::default()
        }
    }

    /// The ground: the canvas background with its grid (`05t` §12 defaults: background 18, 18, 20;
    /// pattern 44, 44, 49; spacing 32; thickness 1 px; pattern 100).
    pub fn ground() -> Material {
        Material {
            lit: false,
            colour: [18.0 / 255.0, 18.0 / 255.0, 20.0 / 255.0, 1.0],
            pattern: Pattern::Ground {
                spacing: 32.0,
                thickness_px: 1.0,
                reach: 1.0,
            },
            pattern_colour: [44.0 / 255.0, 44.0 / 255.0, 49.0 / 255.0, 1.0],
            cast: false,
            ..Material::default()
        }
    }

    /// The table row.
    pub fn gpu(&self) -> MaterialGpu {
        let lin = |c: f32| crate::math::srgb_to_linear(c.clamp(0.0, 1.0));
        let base = [
            lin(self.colour[0]),
            lin(self.colour[1]),
            lin(self.colour[2]),
            self.colour[3].clamp(0.0, 1.0),
        ];
        let e = self.emissive.clamp(0.0, 32.0);
        let mut flags = 0;
        if self.lit {
            flags |= mf::LIT;
        }
        if self.cast {
            flags |= mf::CAST;
        }
        if self.receive {
            flags |= mf::RECEIVE;
        }
        if self.cutout {
            flags |= mf::CUTOUT;
        }
        if self.texture.is_some() {
            flags |= mf::TEXTURED;
        }
        let (pattern, a, b, repeat) = match self.pattern {
            Pattern::None => (mf::PATTERN_NONE, 0.0, 0.0, self.repeat),
            Pattern::Grain => (mf::PATTERN_GRAIN, 0.0, 0.0, self.repeat),
            Pattern::Tiles { grout } => (mf::PATTERN_TILES, grout, 0.0, self.repeat),
            Pattern::Brushed => (mf::PATTERN_BRUSHED, 0.0, 0.0, self.repeat),
            Pattern::Ground {
                spacing,
                thickness_px,
                reach,
            } => (
                mf::PATTERN_GROUND,
                thickness_px,
                reach,
                [spacing.clamp(8.0, 128.0), 0.0],
            ),
        };
        flags |= pattern << mf::PATTERN_SHIFT;
        MaterialGpu {
            base,
            emissive: [base[0] * e, base[1] * e, base[2] * e],
            roughness: self.roughness.clamp(0.089, 1.0),
            repeat,
            metallic: self.metallic.clamp(0.0, 1.0),
            flags,
            tex: self.texture.unwrap_or(gpu::NO_TEXTURE),
            pattern_colour: pack_rgba8(self.pattern_colour),
            pattern_a: a,
            pattern_b: b,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    /// Light from far away along `dir`, intensity in lux.
    Directional,
    /// Light from `pos`, intensity in lumens, reach `range`. A shadowed point light casts its shadow
    /// into a downward cone of [`POINT_SHADOW_CONE`] (DECISIONS.md W-13).
    Point,
    /// A point light limited to a cone: inner and outer half-angles in radians.
    Spot { inner: f32, outer: f32 },
}

/// Half-angle of the downward cone in which a shadowed point light casts shadows.
pub const POINT_SHADOW_CONE: f32 = 1.2;

/// A light (`02e` §11.1; the product's fields: position, colour, intensity, range, shadow quality).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub kind: LightKind,
    pub pos: DVec3,
    /// The direction it shines (directional, spot).
    pub dir: Vec3,
    /// sRGB colour, 0–1.
    pub colour: [f32; 3],
    pub intensity: f32,
    /// Units (1–100,000).
    pub range: f32,
    /// Shadow map size in pixels (256, 512 or 1024), or none.
    pub shadow: Option<u32>,
    pub enabled: bool,
}

impl Light {
    pub fn point(pos: DVec3, colour: [f32; 3], intensity: f32, range: f32) -> Light {
        Light {
            kind: LightKind::Point,
            pos,
            dir: -Vec3::Z,
            colour,
            intensity,
            range,
            shadow: None,
            enabled: true,
        }
    }

    pub fn directional(dir: Vec3, colour: [f32; 3], intensity: f32) -> Light {
        Light {
            kind: LightKind::Directional,
            pos: DVec3::ZERO,
            dir: dir.normalize_or_zero(),
            colour,
            intensity,
            range: f32::MAX,
            shadow: None,
            enabled: true,
        }
    }

    /// Estimated illuminance at a point, for choosing each object's strongest lights.
    pub fn strength_at(&self, p: DVec3, radius: f32) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let lum = self.colour[0] * 0.2126 + self.colour[1] * 0.7152 + self.colour[2] * 0.0722;
        match self.kind {
            LightKind::Directional => self.intensity * lum,
            LightKind::Point | LightKind::Spot { .. } => {
                let d = ((p - self.pos).length() as f32 - radius).max(1.0);
                if d > self.range {
                    return 0.0;
                }
                let m = d * 0.01;
                self.intensity / (4.0 * std::f32::consts::PI) * lum / (m * m).max(1e-4)
            }
        }
    }
}

/// How light units become pixel values: pixel = radiance × `scale`, `scale = 1 / (1.2 · 2^EV₁₀₀)`
/// as a camera's exposure value would set it. The default, EV₁₀₀ = 6 (indoors), shows a white wall
/// 2 m from the product's default point light (8,000 lm) at two thirds of full white
/// (DECISIONS.md W-14).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exposure {
    pub scale: f32,
}

impl Exposure {
    pub fn ev100(ev: f32) -> Exposure {
        Exposure {
            scale: 1.0 / (1.2 * ev.exp2()),
        }
    }
}

impl Default for Exposure {
    fn default() -> Exposure {
        Exposure::ev100(6.0)
    }
}

/// Position, rotation and per-axis scale of an object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pos: DVec3,
    pub rot: Quat,
    pub scale: Vec3,
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        pos: DVec3::ZERO,
        rot: Quat::IDENTITY,
        scale: Vec3::new(1.0, 1.0, 1.0),
    };

    pub fn at(pos: DVec3) -> Pose {
        Pose {
            pos,
            ..Pose::IDENTITY
        }
    }

    /// Local → world for a point, in double precision.
    pub fn apply(&self, p: Vec3) -> DVec3 {
        self.pos + self.rot.rotate_d(p.mul_elem(self.scale).as_dvec3())
    }

    /// Local → world for a direction (not normalised).
    pub fn apply_vector(&self, v: Vec3) -> Vec3 {
        self.rot.rotate(v.mul_elem(self.scale))
    }

    /// The object row's 3 × 4 affine (rows) and cell.
    pub fn model(&self) -> ([f32; 12], [i32; 3]) {
        let (cell, off) = split3(self.pos);
        let [c0, c1, c2] = self.rot.to_basis();
        let (c0, c1, c2) = (c0 * self.scale.x, c1 * self.scale.y, c2 * self.scale.z);
        (
            [
                c0.x, c1.x, c2.x, off[0], c0.y, c1.y, c2.y, off[1], c0.z, c1.z, c2.z, off[2],
            ],
            cell,
        )
    }
}

/// What an object is (C9.1: one opaque pipeline draws all of these).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    /// The body of an item: a box behind its face (DECISIONS.md W-20).
    Slab,
    /// A member of a Room drawn as a box: floor, wall, desk, computer.
    RoomProxy,
    /// One mesh of an imported model.
    Model,
    /// A terrain tile; its levels follow `crate::terrain` and are stitched to its neighbours.
    Terrain { key: (i32, i32) },
    /// A mesh produced by an effect's deform job (F5).
    ShaderMesh,
    /// The frame of a splat cloud, read by the splat pass only.
    Splats,
}

/// An object as the world model holds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Object {
    pub kind: ObjectKind,
    pub pose: Pose,
    pub mesh: MeshId,
    pub material: u16,
    /// sRGB8 RGBA tint, `0xFFFF_FFFF` none.
    pub tint: u32,
    /// Extra [`crate::gpu::object_flags`].
    pub flags: u32,
    pub hidden: bool,
}

/// An object's slot: its row in the object table, its `first_instance` in draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId(pub u32);

/// Version counters from which the Stage derives `WorldLayer.stale` (C9.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Serials {
    /// Any object, material or light changed: OPAQUE.
    pub world: u64,
    /// A shadow caster moved, appeared or vanished: every SHADOW(i).
    pub casters: u64,
    /// Light `i` changed: SHADOW(i).
    pub lights: [u64; gpu::MAX_LIGHTS],
}

/// Bits of a world layer's staleness (C9.1 `WorldStale`).
pub mod stale {
    pub const OPAQUE: u32 = 1;
    pub const OVER: u32 = 2;
    /// `SHADOW(i)` is `SHADOW_0 << i` for shadow-map layer i.
    pub const SHADOW_0: u32 = 4;
}

impl Serials {
    /// What a layer that last showed `seen` must redraw now (C9.2): any change → OPAQUE; a caster
    /// change → every shadow map; light i's change → its map. `shadow_lights[layer]` names the light
    /// in each shadow-map layer.
    pub fn stale_since(
        &self,
        seen: &Serials,
        shadow_lights: &[Option<usize>; gpu::MAX_SHADOWS],
    ) -> u32 {
        let mut bits = 0;
        if self.world != seen.world {
            bits |= stale::OPAQUE;
        }
        for (layer, light) in shadow_lights.iter().enumerate() {
            if let Some(i) = light
                && (self.casters != seen.casters || self.lights.get(*i) != seen.lights.get(*i))
            {
                bits |= stale::SHADOW_0 << layer;
            }
        }
        bits
    }
}

/// Per-object culling data, one column per field: the hot loop of [`crate::cull`] reads these.
#[derive(Clone, Debug, Default)]
pub struct Columns {
    pub cx: Vec<f64>,
    pub cy: Vec<f64>,
    pub cz: Vec<f64>,
    pub radius: Vec<f32>,
    /// The centre relative to [`Columns::origin`] in single precision, and the radius grown by
    /// that rounding: what the culling scan reads, so its loop is single precision throughout
    /// (DECISIONS.md W-26).
    pub fx: Vec<f32>,
    pub fy: Vec<f32>,
    pub fz: Vec<f32>,
    pub fr: Vec<f32>,
    /// Fixed at the world's first object.
    pub origin: Option<DVec3>,
    /// Mesh of each slot; `MeshId::NONE` for a free slot.
    pub mesh: Vec<MeshId>,
    /// Bit 0 visible-capable (live, not hidden, not a splat frame); bit 1 casts shadows; bit 2 a
    /// terrain tile.
    pub bits: Vec<u8>,
    /// Largest scale factor of the pose, for detail errors.
    pub scale: Vec<f32>,
}

pub const BIT_DRAWN: u8 = 1;
pub const BIT_CASTS: u8 = 2;
pub const BIT_TERRAIN: u8 = 4;

/// The world of one workspace.
#[derive(Clone, Debug)]
pub struct World {
    pub objects: Table<ObjectGpu>,
    pub materials: Table<MaterialGpu>,
    records: Vec<Option<Object>>,
    pub columns: Columns,
    free: Vec<u32>,
    retiring: Vec<(u64, u32)>,
    material_desc: Vec<Material>,
    lights: [Option<Light>; gpu::MAX_LIGHTS],
    pub serials: Serials,
    /// Ambient light as the share of a surface's base colour it shows unlit, linear RGB (the
    /// Room's ambient colour × intensity). Not scaled by the exposure.
    pub ambient: [f32; 3],
    pub exposure: Exposure,
    /// Material slot of the ground.
    pub ground_material: u16,
    /// Populations drawn from instance tables (Workspace stage 019): their rows sit in `objects`
    /// above every object slot, and they have no record, column or slot here.
    pub(crate) instance_tables: crate::instances::Instances,
}

impl Default for World {
    fn default() -> World {
        World::new()
    }
}

impl World {
    /// An empty world whose material slot 0 is the ground.
    pub fn new() -> World {
        let mut w = World {
            objects: Table::new(),
            materials: Table::new(),
            records: Vec::new(),
            columns: Columns::default(),
            free: Vec::new(),
            retiring: Vec::new(),
            material_desc: Vec::new(),
            lights: [None; gpu::MAX_LIGHTS],
            serials: Serials::default(),
            ambient: [0.18, 0.18, 0.2],
            exposure: Exposure::default(),
            ground_material: 0,
            instance_tables: Default::default(),
        };
        w.ground_material = w.add_material(Material::ground());
        w
    }

    pub fn add_material(&mut self, m: Material) -> u16 {
        let slot = self.material_desc.len() as u16;
        self.material_desc.push(m);
        self.materials.set(slot as u32, m.gpu());
        self.serials.world += 1;
        slot
    }

    pub fn set_material(&mut self, slot: u16, m: Material) {
        if let Some(d) = self.material_desc.get_mut(slot as usize) {
            *d = m;
            self.materials.set(slot as u32, m.gpu());
            self.serials.world += 1;
            self.serials.casters += 1;
        }
    }

    /// Material `slot` samples world texture `texture` (or none): its shading changes, not its
    /// shadow (the casters' serial stays: an effect drawn into a material, the Stage's DW-31, swaps
    /// its texture every image without redrawing the shadow maps).
    pub fn set_material_texture(&mut self, slot: u16, texture: Option<u32>) {
        if let Some(d) = self.material_desc.get_mut(slot as usize)
            && d.texture != texture
        {
            d.texture = texture;
            self.materials.set(slot as u32, d.gpu());
            self.serials.world += 1;
        }
    }

    pub fn material(&self, slot: u16) -> Option<&Material> {
        self.material_desc.get(slot as usize)
    }

    /// Material slots in use (the ground's included).
    pub fn material_slots(&self) -> usize {
        self.material_desc.len()
    }

    /// Puts a light in slot `i` (0–7), or clears it.
    pub fn set_light(&mut self, i: usize, light: Option<Light>) {
        if i < gpu::MAX_LIGHTS {
            self.lights[i] = light;
            self.serials.lights[i] += 1;
            self.serials.world += 1;
            self.assign_lights_all();
        }
    }

    pub fn lights(&self) -> &[Option<Light>; gpu::MAX_LIGHTS] {
        &self.lights
    }

    /// The four strongest lights at a sphere, as an [`ObjectGpu::lights`] word.
    pub fn lights_word(&self, centre: DVec3, radius: f32) -> u32 {
        let mut ranked: Vec<(f32, u8)> = self
            .lights
            .iter()
            .enumerate()
            .filter_map(|(i, l)| l.map(|l| (l.strength_at(centre, radius), i as u8)))
            .filter(|(s, _)| *s > 0.0)
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut word = u32::MAX;
        for (k, (_, i)) in ranked.iter().take(gpu::LIGHTS_PER_OBJECT).enumerate() {
            word &= !(0xFF << (8 * k));
            word |= (*i as u32) << (8 * k);
        }
        word
    }

    fn assign_lights_all(&mut self) {
        for slot in 0..self.records.len() as u32 {
            if self.records[slot as usize].is_some() {
                self.write_row(slot);
            }
        }
        self.rewrite_instance_lights();
    }

    pub fn add(&mut self, obj: Object, bounds: &crate::mesh::Meshes) -> ObjectId {
        let slot = self.free.pop().unwrap_or(self.records.len() as u32);
        self.keep_instances_above(slot);
        let i = slot as usize;
        if i >= self.records.len() {
            self.records.resize(i + 1, None);
            let c = &mut self.columns;
            c.cx.resize(i + 1, 0.0);
            c.cy.resize(i + 1, 0.0);
            c.cz.resize(i + 1, 0.0);
            c.radius.resize(i + 1, 0.0);
            c.fx.resize(i + 1, 0.0);
            c.fy.resize(i + 1, 0.0);
            c.fz.resize(i + 1, 0.0);
            c.fr.resize(i + 1, -1.0);
            c.mesh.resize(i + 1, MeshId::NONE);
            c.bits.resize(i + 1, 0);
            c.scale.resize(i + 1, 1.0);
        }
        self.records[i] = Some(obj);
        self.update_columns(slot, bounds);
        self.write_row(slot);
        self.serials.world += 1;
        self.serials.casters += 1;
        ObjectId(slot)
    }

    pub fn get(&self, id: ObjectId) -> Option<&Object> {
        self.records.get(id.0 as usize).and_then(|r| r.as_ref())
    }

    /// Moves an object.
    pub fn set_pose(&mut self, id: ObjectId, pose: Pose, meshes: &crate::mesh::Meshes) {
        if let Some(Some(o)) = self.records.get_mut(id.0 as usize) {
            o.pose = pose;
            self.update_columns(id.0, meshes);
            self.write_row(id.0);
            self.serials.world += 1;
            if self.columns.bits[id.0 as usize] & BIT_CASTS != 0 {
                self.serials.casters += 1;
            }
        }
    }

    /// Changes anything about an object.
    pub fn update(&mut self, id: ObjectId, obj: Object, meshes: &crate::mesh::Meshes) {
        if let Some(r) = self.records.get_mut(id.0 as usize)
            && r.is_some()
        {
            *r = Some(obj);
            self.update_columns(id.0, meshes);
            self.write_row(id.0);
            self.serials.world += 1;
            self.serials.casters += 1;
        }
    }

    /// Removes an object at frame `serial`. Its slot is hidden at once and reused only after
    /// [`World::frames_completed`] passes that frame (G5).
    pub fn remove(&mut self, id: ObjectId, serial: u64) {
        let i = id.0 as usize;
        if let Some(r) = self.records.get_mut(i)
            && r.take().is_some()
        {
            self.columns.mesh[i] = MeshId::NONE;
            self.columns.bits[i] = 0;
            let mut row = self
                .objects
                .get(id.0)
                .copied()
                .unwrap_or_else(bytemuck::Zeroable::zeroed);
            row.material_flags |= of::HIDDEN;
            self.objects.set(id.0, row);
            self.retiring.push((serial, id.0));
            self.serials.world += 1;
            self.serials.casters += 1;
        }
    }

    /// Frames up to `serial` have completed on the GPU: their freed slots (and the rows of removed
    /// instance tables) become reusable.
    pub fn frames_completed(&mut self, serial: u64) {
        self.instance_tables.frames_completed(serial);
        let free = &mut self.free;
        self.retiring.retain(|&(s, slot)| {
            if s <= serial {
                free.push(slot);
                false
            } else {
                true
            }
        });
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.iter().all(Option::is_none)
    }

    pub fn objects(&self) -> impl Iterator<Item = (ObjectId, &Object)> {
        self.records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.as_ref().map(|o| (ObjectId(i as u32), o)))
    }

    fn update_columns(&mut self, slot: u32, meshes: &crate::mesh::Meshes) {
        let i = slot as usize;
        let Some(o) = self.records[i] else { return };
        let (centre, radius) = match meshes.get(o.mesh) {
            Some(m) => {
                let s = o.pose.scale.abs().max_element();
                (o.pose.apply(m.bounds.centre), m.bounds.radius * s)
            }
            None => (o.pose.pos, 0.0),
        };
        let c = &mut self.columns;
        c.cx[i] = centre.x;
        c.cy[i] = centre.y;
        c.cz[i] = centre.z;
        c.radius[i] = radius;
        let origin = *c.origin.get_or_insert(centre);
        let rel = centre - origin;
        c.fx[i] = rel.x as f32;
        c.fy[i] = rel.y as f32;
        c.fz[i] = rel.z as f32;
        c.fr[i] = radius + (rel.length() * 1.0e-6) as f32 + 1.0e-3;
        c.mesh[i] = o.mesh;
        c.scale[i] = o.pose.scale.abs().max_element();
        let material = self
            .material_desc
            .get(o.material as usize)
            .copied()
            .unwrap_or_default();
        let mut bits = 0;
        if !o.hidden && o.kind != ObjectKind::Splats && o.mesh != MeshId::NONE {
            bits |= BIT_DRAWN;
            if material.cast && o.flags & of::NO_CAST == 0 {
                bits |= BIT_CASTS;
            }
        }
        if matches!(o.kind, ObjectKind::Terrain { .. }) {
            bits |= BIT_TERRAIN;
        }
        c.bits[i] = bits;
    }

    fn write_row(&mut self, slot: u32) {
        let i = slot as usize;
        let Some(o) = self.records[i] else { return };
        let (model, cell) = o.pose.model();
        let mut flags = o.flags & 0xFFFF_0000;
        if o.hidden {
            flags |= of::HIDDEN;
        }
        if o.kind == ObjectKind::Splats {
            flags |= of::SPLATS;
        }
        if matches!(o.kind, ObjectKind::Terrain { .. }) {
            flags |= of::TERRAIN;
        }
        let centre = DVec3::new(self.columns.cx[i], self.columns.cy[i], self.columns.cz[i]);
        let lights = self.lights_word(centre, self.columns.radius[i]);
        self.objects.set(
            slot,
            ObjectGpu {
                model,
                cell,
                material_flags: o.material as u32 | flags,
                lights,
                tint: o.tint,
            },
        );
    }

    /// The uniform of one spatial frame: camera, tier, lights relative to the camera, shadows.
    pub fn view_gpu(&self, view: &ViewParams) -> WorldViewGpu {
        let cam = &view.camera;
        let (cell, off) = cam.split();
        let mut lights = [LightGpu::zeroed(); gpu::MAX_LIGHTS];
        let k = self.exposure.scale;
        for (i, l) in self.lights.iter().enumerate() {
            let Some(l) = l else { continue };
            if !l.enabled {
                continue;
            }
            let lin = |c: f32| crate::math::srgb_to_linear(c.clamp(0.0, 1.0));
            let (kind, scale) = match l.kind {
                LightKind::Directional => (light_kind::DIRECTIONAL, 1.0),
                LightKind::Point => (light_kind::POINT, 1.0 / (4.0 * std::f32::consts::PI)),
                LightKind::Spot { .. } => (light_kind::SPOT, 1.0 / (4.0 * std::f32::consts::PI)),
            };
            let s = l.intensity * scale * k;
            let (cos_inner, cos_outer) = match l.kind {
                LightKind::Spot { inner, outer } => (inner.cos(), outer.cos()),
                _ => (1.0, -1.0),
            };
            let shadow = view
                .shadow_layers
                .iter()
                .position(|&x| x == Some(i))
                .map_or(-1, |p| p as i32);
            lights[i] = LightGpu {
                pos: coords::rel_d(l.pos, cam.pos).to_array(),
                kind,
                colour: [
                    lin(l.colour[0]) * s,
                    lin(l.colour[1]) * s,
                    lin(l.colour[2]) * s,
                ],
                range: l.range,
                dir: l.dir.normalize_or_zero().to_array(),
                cos_outer,
                shadow,
                cos_inner,
                _pad: [0; 2],
            };
        }
        let spacing = match self.material(self.ground_material).map(|m| m.pattern) {
            Some(Pattern::Ground { spacing, .. }) => spacing.clamp(8.0, 128.0) as f64,
            _ => 32.0,
        };
        let modulo = |v: f64| v.rem_euclid(spacing) as f32;
        let ground_lights = self.lights_word(DVec3::new(cam.pos.x, cam.pos.y, 0.0), 1.0e6);
        let mut flags = 0;
        if !view.shadows_on {
            flags |= gpu::world_view_flags::NO_SHADOWS;
        }
        if !view.ground {
            flags |= gpu::world_view_flags::NO_GROUND;
        }
        WorldViewGpu {
            cell,
            flags,
            off,
            time: view.time,
            rel_to_clip: cam.rel_to_clip(),
            viewport: view.viewport,
            ambient: [self.ambient[0], self.ambient[1], self.ambient[2], 0.0],
            ground: [
                (-cam.pos.z) as f32,
                modulo(cam.pos.x),
                modulo(cam.pos.y),
                cam.focal_px(view.viewport[3]),
            ],
            params: [
                view.lights_per_object.min(4),
                view.shadow_taps,
                self.ground_material as u32,
                ground_lights,
            ],
            holes: view.holes,
            lights,
            shadows: view.shadows,
        }
    }
}

/// What one spatial frame tells [`World::view_gpu`].
#[derive(Clone, Debug)]
pub struct ViewParams {
    pub camera: Camera,
    /// Render-target sub-rectangle at scale `s`: x, y, w, h in pixels.
    pub viewport: [f32; 4],
    pub time: f32,
    /// From the governor's tier (C9.3).
    pub lights_per_object: u32,
    pub shadow_taps: u32,
    pub shadows_on: bool,
    pub ground: bool,
    /// Which light occupies each shadow-map layer.
    pub shadow_layers: [Option<usize>; gpu::MAX_SHADOWS],
    /// Filled by [`crate::shadow::plan`].
    pub shadows: [ShadowGpu; gpu::MAX_SHADOWS],
    /// From [`crate::terrain::Holes`].
    pub holes: [f32; 4],
}

impl ViewParams {
    pub fn new(camera: Camera, viewport: [f32; 4]) -> ViewParams {
        ViewParams {
            camera,
            viewport,
            time: 0.0,
            lights_per_object: 4,
            shadow_taps: 4,
            shadows_on: true,
            ground: true,
            shadow_layers: [None; gpu::MAX_SHADOWS],
            shadows: [ShadowGpu::zeroed(); gpu::MAX_SHADOWS],
            holes: [0.0, 0.0, 0.0, crate::terrain::TILE_SIZE as f32],
        }
    }
}

use bytemuck::Zeroable;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Meshes;

    #[test]
    fn dirty_ranges_merge_and_stay_few() {
        let mut d = DirtyRanges::default();
        d.add(5);
        d.add(10);
        assert_eq!(d.ranges().len(), 1, "closer than 64 slots: merged");
        assert_eq!((d.ranges()[0].start, d.ranges()[0].end), (5, 11));
        d.add(1000);
        assert_eq!(d.ranges().len(), 2);
        for k in 0..20 {
            d.add(10_000 + k * 1000);
        }
        assert!(d.ranges().len() <= MAX_DIRTY);
        for s in [5, 10, 1000, 10_000, 29_000] {
            assert!(d.ranges().iter().any(|r| r.contains(&s)), "{s}");
        }
        for w in d.ranges().windows(2) {
            assert!(w[0].end < w[1].start);
        }
    }

    #[test]
    fn table_flush_returns_changed_bytes_once() {
        let mut t: Table<u32> = Table::new();
        t.set(3, 7);
        t.set(4, 9);
        let d = t.take_dirty();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0, 3..5);
        assert_eq!(d[0].1, bytemuck::cast_slice::<u32, u8>(&[7, 9]));
        assert!(t.take_dirty().is_empty());
    }

    #[test]
    fn pose_model_rows_place_points() {
        let pose = Pose {
            pos: DVec3::new(1000.5, -20.25, 64.0),
            rot: Quat::from_axis_angle(Vec3::Z, 0.5),
            scale: Vec3::new(2.0, 3.0, 4.0),
        };
        let (m, cell) = pose.model();
        let p = Vec3::new(0.3, -0.7, 0.9);
        let local = Vec3::new(
            m[0] * p.x + m[1] * p.y + m[2] * p.z + m[3],
            m[4] * p.x + m[5] * p.y + m[6] * p.z + m[7],
            m[8] * p.x + m[9] * p.y + m[10] * p.z + m[11],
        );
        let world = coords::join3(cell, [0.0; 3]) + local.as_dvec3();
        assert!((world - pose.apply(p)).abs().max_element() < 1e-4);
    }

    #[test]
    fn objects_get_their_strongest_lights_and_slots_are_reused_after_completion() {
        let mut meshes = Meshes::default();
        let cube = meshes.add_unit_box();
        let mut w = World::new();
        let mat = w.add_material(Material::lit([0.8, 0.8, 0.8], 0.5));
        let near = Light::point(DVec3::new(0.0, 0.0, 100.0), [1.0; 3], 8000.0, 1000.0);
        let far = Light::point(DVec3::new(900.0, 0.0, 100.0), [1.0; 3], 8000.0, 1000.0);
        let out_of_range = Light::point(DVec3::new(5000.0, 0.0, 100.0), [1.0; 3], 8000.0, 1000.0);
        w.set_light(2, Some(far));
        w.set_light(5, Some(near));
        w.set_light(6, Some(out_of_range));
        let obj = Object {
            kind: ObjectKind::Slab,
            pose: Pose::IDENTITY,
            mesh: cube,
            material: mat,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        };
        let id = w.add(obj, &meshes);
        let row = *w.objects.get(id.0).unwrap();
        assert_eq!(row.lights & 0xFF, 5, "nearest first");
        assert_eq!((row.lights >> 8) & 0xFF, 2);
        assert_eq!(row.lights >> 16, 0xFFFF, "out of range: not listed");
        assert_eq!(row.material_flags & 0xFFFF, mat as u32);
        w.remove(id, 10);
        assert!(w.objects.get(id.0).unwrap().material_flags & of::HIDDEN != 0);
        let id2 = w.add(obj, &meshes);
        assert_ne!(id2, id, "slot not reused before its frame completed");
        w.frames_completed(10);
        let id3 = w.add(obj, &meshes);
        assert_eq!(id3, id);
    }

    #[test]
    fn staleness_follows_what_changed() {
        let mut meshes = Meshes::default();
        let cube = meshes.add_unit_box();
        let mut w = World::new();
        let mat = w.add_material(Material::lit([0.5; 3], 0.5));
        let mut sun = Light::directional(-Vec3::Z, [1.0; 3], 100.0);
        sun.shadow = Some(1024);
        w.set_light(0, Some(sun));
        w.set_light(3, Some(Light::point(DVec3::ZERO, [1.0; 3], 100.0, 100.0)));
        let layers = [Some(0), None];
        let seen = w.serials;
        assert_eq!(w.serials.stale_since(&seen, &layers), 0, "nothing changed");
        let id = w.add(
            Object {
                kind: ObjectKind::Slab,
                pose: Pose::IDENTITY,
                mesh: cube,
                material: mat,
                tint: u32::MAX,
                flags: 0,
                hidden: false,
            },
            &meshes,
        );
        assert_eq!(
            w.serials.stale_since(&seen, &layers),
            stale::OPAQUE | stale::SHADOW_0,
            "a caster appeared"
        );
        let seen = w.serials;
        w.set_light(3, Some(Light::point(DVec3::ZERO, [1.0; 3], 200.0, 100.0)));
        assert_eq!(
            w.serials.stale_since(&seen, &layers),
            stale::OPAQUE,
            "an unshadowed light: no map is stale"
        );
        let seen = w.serials;
        w.set_light(
            0,
            Some(Light {
                intensity: 120.0,
                ..sun
            }),
        );
        assert_eq!(
            w.serials.stale_since(&seen, &layers),
            stale::OPAQUE | stale::SHADOW_0
        );
        let _ = id;
    }

    #[test]
    fn exposure_shows_the_default_lamp_as_documented() {
        let k = Exposure::default().scale;
        let pixel = (1.0 / std::f32::consts::PI) * 8000.0 / (4.0 * std::f32::consts::PI) * k / 4.0;
        assert!((pixel - 0.66).abs() < 0.02, "{pixel}");
    }

    #[test]
    fn view_block_places_lights_relative_to_the_camera() {
        let mut w = World::new();
        w.set_light(
            0,
            Some(Light::point(
                DVec3::new(1_000_000.0, 5.0, 100.0),
                [1.0; 3],
                8000.0,
                1000.0,
            )),
        );
        let cam =
            Camera::from_yaw_pitch(DVec3::new(1_000_010.0, 5.0, 150.0), 0.0, 0.0, 1.0, 0.5, 1.5);
        let v = w.view_gpu(&ViewParams::new(cam, [0.0, 0.0, 1344.0, 756.0]));
        assert_eq!(v.lights[0].pos, [-10.0, 0.0, -50.0]);
        assert_eq!(v.lights[0].kind, light_kind::POINT);
        assert_eq!(v.ground[0], -150.0);
        assert_eq!(v.lights[1].kind, light_kind::OFF);
    }
}
