//! World instance tables (Workspace stage 019; contract 05 D05.3; architecture M2.R5): populations
//! — repeated occurrences of one definition, such as buildings, pads, atoms or parts — drawn
//! without a Stage row, a World object record or any Content work per occurrence.
//!
//! A table holds one mesh (the definition's shared draw product, [`crate::products`]), one
//! material and its occurrences: a pose and a tint each. Each occurrence has one row of the
//! object table ([`crate::gpu::ObjectGpu`], 72 bytes) in a region above every object slot, so
//! editing one occurrence dirties one row and a new product of the definition dirties none.
//! Occurrences are culled over a bounding-volume hierarchy of their spheres (median splits, leaves
//! of [`LEAF`] occurrences kept as columns so the plane tests run as straight loops the compiler
//! vectorises), and each view's draws are one indexed indirect draw per mesh and detail level:
//! `instance_count` occurrences whose object rows the instance list names
//! ([`crate::gpu::INSTANCED`], binding 9).
//!
//! Lights are chosen per leaf (the four strongest at the leaf's sphere), not per occurrence.
//! Instances cast no shadow yet: the shadow lists keep objects only.
//!
//! ```text
//! per view and frame:  cull (BVH, frustum, detail per tier, triangles per tier)  → governor
//!                      commands(tier) → instance list (u32 rows) + one draw per mesh and level
//! ```

use crate::camera::Camera;
use crate::cull::{ListView, TIERS, TOLERANCE_PX};
use crate::gpu::{DrawIndexed, INSTANCED, ObjectGpu};
use crate::math::{DVec3, Vec3};
use crate::mesh::{MAX_LEVELS, MeshId, Meshes, Sphere};
use crate::world::{Pose, World};
use std::ops::Range;

/// Occurrences in a leaf of a table's hierarchy.
pub const LEAF: usize = 16;
/// Rows kept free between the last object slot and the instance region when the region is placed
/// or moved, at least.
const HEADROOM: u32 = 1024;
const NONE: u32 = u32::MAX;

/// An instance table's handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TableId(pub u32);

/// One occurrence: where it is and how it is tinted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    pub pose: Pose,
    /// sRGB8 RGBA multiplied into the material's colour, `0xFFFF_FFFF` none.
    pub tint: u32,
}

impl Instance {
    pub fn at(pose: Pose) -> Instance {
        Instance {
            pose,
            tint: u32::MAX,
        }
    }
}

/// A node of a table's hierarchy: a box around the spheres below it, relative to the table's
/// origin.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Node {
    lo: [f32; 3],
    hi: [f32; 3],
    /// Leaf: its first entry. Inner: its second child (the first follows this node).
    first: u32,
    /// Entries of a leaf; 0 for an inner node.
    count: u32,
    parent: u32,
}

/// One occurrence's sphere as the hierarchy is built from it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Item {
    c: [f32; 3],
    r: f32,
    s: f32,
}

/// The hierarchy over a table's occurrences, with their spheres as columns in leaf order.
#[derive(Clone, Debug, Default)]
pub struct InstanceBvh {
    nodes: Vec<Node>,
    x: Vec<f32>,
    y: Vec<f32>,
    z: Vec<f32>,
    r: Vec<f32>,
    /// Largest scale of the occurrence's pose (detail errors).
    s: Vec<f32>,
    /// The occurrence of each entry.
    index: Vec<u32>,
    /// The entry of each occurrence.
    entry_of: Vec<u32>,
    /// The leaf node of each entry.
    leaf_of: Vec<u32>,
}

fn grow(lo: &mut [f32; 3], hi: &mut [f32; 3], c: [f32; 3], r: f32) {
    for ((l, h), v) in lo.iter_mut().zip(hi.iter_mut()).zip(c) {
        *l = l.min(v - r);
        *h = h.max(v + r);
    }
}

impl InstanceBvh {
    fn build(items: &[Item]) -> InstanceBvh {
        let n = items.len();
        let mut order: Vec<u32> = (0..n as u32).collect();
        let mut b = InstanceBvh {
            nodes: Vec::with_capacity(2 * n / LEAF + 2),
            ..InstanceBvh::default()
        };
        if n > 0 {
            b.split(items, &mut order, 0, n, NONE);
        }
        b.x = order.iter().map(|&i| items[i as usize].c[0]).collect();
        b.y = order.iter().map(|&i| items[i as usize].c[1]).collect();
        b.z = order.iter().map(|&i| items[i as usize].c[2]).collect();
        b.r = order.iter().map(|&i| items[i as usize].r).collect();
        b.s = order.iter().map(|&i| items[i as usize].s).collect();
        b.entry_of = vec![0; n];
        for (e, &i) in order.iter().enumerate() {
            b.entry_of[i as usize] = e as u32;
        }
        b.leaf_of = vec![NONE; n];
        for (k, node) in b.nodes.iter().enumerate() {
            if node.count > 0 {
                b.leaf_of[node.first as usize..(node.first + node.count) as usize].fill(k as u32);
            }
        }
        b.index = order;
        b
    }

    /// The node over `order[start..end]`, then its children: median split on the longest axis of
    /// the centres.
    fn split(
        &mut self,
        items: &[Item],
        order: &mut [u32],
        start: usize,
        end: usize,
        parent: u32,
    ) -> u32 {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let (mut clo, mut chi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &i in &order[start..end] {
            let it = items[i as usize];
            grow(&mut lo, &mut hi, it.c, it.r);
            grow(&mut clo, &mut chi, it.c, 0.0);
        }
        let me = self.nodes.len() as u32;
        self.nodes.push(Node {
            lo,
            hi,
            first: start as u32,
            count: (end - start) as u32,
            parent,
        });
        if end - start <= LEAF {
            return me;
        }
        let ext = [chi[0] - clo[0], chi[1] - clo[1], chi[2] - clo[2]];
        let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
            0
        } else if ext[1] >= ext[2] {
            1
        } else {
            2
        };
        let mid = start + (end - start) / 2;
        order[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            items[a as usize].c[axis].total_cmp(&items[b as usize].c[axis])
        });
        let left = self.split(items, order, start, mid, me);
        debug_assert_eq!(left, me + 1);
        let right = self.split(items, order, mid, end, me);
        let node = &mut self.nodes[me as usize];
        node.first = right;
        node.count = 0;
        me
    }

    /// Entries (occurrences) it holds.
    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Nodes it holds.
    pub fn nodes(&self) -> usize {
        self.nodes.len()
    }

    /// Bytes its nodes and columns take.
    pub fn bytes(&self) -> usize {
        self.nodes.len() * size_of::<Node>() + self.index.len() * (5 * 4 + 3 * 4)
    }

    /// The box of `entries`.
    fn entry_box(&self, entries: Range<usize>) -> ([f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let (s, e) = (entries.start, entries.end);
        for (((&x, &y), &z), &r) in self.x[s..e]
            .iter()
            .zip(&self.y[s..e])
            .zip(&self.z[s..e])
            .zip(&self.r[s..e])
        {
            grow(&mut lo, &mut hi, [x, y, z], r);
        }
        (lo, hi)
    }

    /// Occurrence `i`'s sphere changed: its entry, its leaf's box and every box above it.
    fn refit(&mut self, i: u32, item: Item) {
        let Some(&e) = self.entry_of.get(i as usize) else {
            return;
        };
        let e = e as usize;
        self.x[e] = item.c[0];
        self.y[e] = item.c[1];
        self.z[e] = item.c[2];
        self.r[e] = item.r;
        self.s[e] = item.s;
        let mut k = self.leaf_of[e];
        if k == NONE {
            return;
        }
        let leaf = self.nodes[k as usize];
        let (lo, hi) = self.entry_box(leaf.first as usize..(leaf.first + leaf.count) as usize);
        self.nodes[k as usize].lo = lo;
        self.nodes[k as usize].hi = hi;
        k = leaf.parent;
        while k != NONE {
            let n = self.nodes[k as usize];
            let (a, b) = (self.nodes[k as usize + 1], self.nodes[n.first as usize]);
            let node = &mut self.nodes[k as usize];
            for ((l, h), ((al, ah), (bl, bh))) in node.lo.iter_mut().zip(node.hi.iter_mut()).zip(
                a.lo.iter()
                    .zip(a.hi.iter())
                    .zip(b.lo.iter().zip(b.hi.iter())),
            ) {
                *l = al.min(*bl);
                *h = ah.max(*bh);
            }
            k = n.parent;
        }
    }

    /// The leaf of occurrence `i`.
    fn leaf_of_instance(&self, i: u32) -> Option<u32> {
        let e = *self.entry_of.get(i as usize)?;
        self.leaf_of.get(e as usize).copied().filter(|&k| k != NONE)
    }
}

/// One population: a mesh, a material, occurrences.
#[derive(Clone, Debug)]
pub struct InstanceTable {
    mesh: MeshId,
    material: u16,
    instances: Vec<Instance>,
    /// First row in the instance region.
    first: u32,
    /// The occurrences' spheres are relative to this point (single precision far from the world's
    /// origin, as the object columns are: DECISIONS.md W-26).
    origin: DVec3,
    /// The mesh's sphere in its own coordinates, when the table last placed its occurrences.
    bounds: Sphere,
    bvh: InstanceBvh,
    /// Occurrences moved since the hierarchy was built (refitted in place).
    refits: usize,
}

impl InstanceTable {
    pub fn mesh(&self) -> MeshId {
        self.mesh
    }

    pub fn material(&self) -> u16 {
        self.material
    }

    pub fn len(&self) -> usize {
        self.instances.len()
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub fn instance(&self, i: u32) -> Option<&Instance> {
        self.instances.get(i as usize)
    }

    pub fn bvh(&self) -> &InstanceBvh {
        &self.bvh
    }

    /// CPU bytes per occurrence: its pose and tint, its columns and its share of the hierarchy.
    pub fn bytes_per_instance(&self) -> f64 {
        if self.instances.is_empty() {
            return 0.0;
        }
        (self.instances.len() * size_of::<Instance>() + self.bvh.bytes()) as f64
            / self.instances.len() as f64
    }

    fn item(&self, inst: &Instance) -> Item {
        let s = inst.pose.scale.abs().max_element();
        let c = (inst.pose.apply(self.bounds.centre) - self.origin).as_vec3();
        let r = self.bounds.radius * s;
        // Grown by the rounding of the relative centre, as the object columns are.
        let r = r + (c.length() * 1.0e-6) + 1.0e-3;
        Item {
            c: c.to_array(),
            r,
            s,
        }
    }
}

/// Every instance table of a world and the region of object rows they use.
#[derive(Clone, Debug, Default)]
pub struct Instances {
    tables: Vec<Option<InstanceTable>>,
    free_ids: Vec<u32>,
    /// First object row of the region; above every object slot.
    base: u32,
    /// Rows the region spans.
    len: u32,
    /// Free row ranges inside the region, relative, sorted.
    free: Vec<Range<u32>>,
    /// Rows of removed tables and the frame that last could draw them.
    retiring: Vec<(u64, Range<u32>)>,
}

impl Instances {
    pub fn get(&self, id: TableId) -> Option<&InstanceTable> {
        self.tables.get(id.0 as usize).and_then(Option::as_ref)
    }

    pub fn tables(&self) -> impl Iterator<Item = (TableId, &InstanceTable)> {
        self.tables
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.as_ref().map(|t| (TableId(i as u32), t)))
    }

    /// Occurrences in all tables.
    pub fn occurrences(&self) -> usize {
        self.tables().map(|(_, t)| t.len()).sum()
    }

    /// The object rows of the region.
    pub fn rows(&self) -> Range<u32> {
        self.base..self.base + self.len
    }

    /// The object row of occurrence `i` of `table`.
    pub fn row_of(&self, table: TableId, i: u32) -> Option<u32> {
        let t = self.get(table)?;
        ((i as usize) < t.len()).then_some(self.base + t.first + i)
    }

    /// The object rows of `table`.
    pub fn rows_of(&self, table: TableId) -> Option<Range<u32>> {
        let t = self.get(table)?;
        let start = self.base + t.first;
        Some(start..start + t.len() as u32)
    }

    /// A relative range of `n` rows: first fit, else the region grows at its end.
    fn alloc(&mut self, n: u32) -> u32 {
        if let Some(i) = self.free.iter().position(|r| r.end - r.start >= n) {
            let start = self.free[i].start;
            self.free[i].start += n;
            if self.free[i].is_empty() {
                self.free.remove(i);
            }
            return start;
        }
        let start = self.len;
        self.len += n;
        start
    }

    fn release(&mut self, r: Range<u32>) {
        if r.is_empty() {
            return;
        }
        let at = self.free.partition_point(|x| x.start < r.start);
        self.free.insert(at, r);
        if at + 1 < self.free.len() && self.free[at].end == self.free[at + 1].start {
            self.free[at].end = self.free[at + 1].end;
            self.free.remove(at + 1);
        }
        if at > 0 && self.free[at - 1].end == self.free[at].start {
            self.free[at - 1].end = self.free[at].end;
            self.free.remove(at);
        }
    }

    /// Frames up to `serial` have completed: removed tables' rows become reusable.
    pub(crate) fn frames_completed(&mut self, serial: u64) {
        let mut done = Vec::new();
        self.retiring.retain(|(s, r)| {
            if *s <= serial {
                done.push(r.clone());
                false
            } else {
                true
            }
        });
        for r in done {
            self.release(r);
        }
    }
}

/// The rows of the region start this far above `slots` object slots.
fn headroom(slots: u32) -> u32 {
    HEADROOM.max(slots / 2)
}

/// The object row of an occurrence.
fn instance_row(inst: &Instance, material: u16, lights: u32) -> ObjectGpu {
    let (model, cell) = inst.pose.model();
    ObjectGpu {
        model,
        cell,
        material_flags: material as u32,
        lights,
        tint: inst.tint,
    }
}

impl World {
    /// The instance tables.
    pub fn instances(&self) -> &Instances {
        &self.instance_tables
    }

    /// A population of `mesh` in `material`: one row per occurrence in the instance region, a
    /// hierarchy over their spheres. No object record, column or slot is made.
    pub fn add_instances(
        &mut self,
        mesh: MeshId,
        material: u16,
        instances: Vec<Instance>,
        meshes: &Meshes,
    ) -> TableId {
        if self.instance_tables.len == 0 {
            let slots = self.len() as u32;
            self.instance_tables.base = slots + headroom(slots);
        }
        let n = instances.len() as u32;
        let first = self.instance_tables.alloc(n);
        let bounds = meshes.get(mesh).map(|m| m.bounds).unwrap_or_default();
        let origin = instances.first().map_or(DVec3::ZERO, |i| i.pose.pos);
        let mut table = InstanceTable {
            mesh,
            material,
            instances,
            first,
            origin,
            bounds,
            bvh: InstanceBvh::default(),
            refits: 0,
        };
        let items: Vec<Item> = table.instances.iter().map(|i| table.item(i)).collect();
        table.bvh = InstanceBvh::build(&items);
        let id = match self.instance_tables.free_ids.pop() {
            Some(i) => {
                self.instance_tables.tables[i as usize] = Some(table);
                TableId(i)
            }
            None => {
                self.instance_tables.tables.push(Some(table));
                TableId(self.instance_tables.tables.len() as u32 - 1)
            }
        };
        self.write_instance_rows(id);
        self.serials.world += 1;
        id
    }

    /// Moves or retints occurrence `i` of `table`: one row and the boxes above its leaf.
    pub fn set_instance(&mut self, table: TableId, i: u32, inst: Instance) -> bool {
        let base = self.instance_tables.base;
        let Some(t) = self
            .instance_tables
            .tables
            .get_mut(table.0 as usize)
            .and_then(Option::as_mut)
        else {
            return false;
        };
        let Some(slot) = t.instances.get_mut(i as usize) else {
            return false;
        };
        *slot = inst;
        let item = t.item(&inst);
        t.bvh.refit(i, item);
        t.refits += 1;
        if t.refits > (t.instances.len() / 4).max(64) {
            let items: Vec<Item> = t.instances.iter().map(|x| t.item(x)).collect();
            t.bvh = InstanceBvh::build(&items);
            t.refits = 0;
        }
        let (row, material, leaf) = (base + t.first + i, t.material, t.bvh.leaf_of_instance(i));
        let lights = leaf
            .and_then(|k| self.leaf_lights(table, k))
            .unwrap_or(u32::MAX);
        self.objects.set(row, instance_row(&inst, material, lights));
        self.serials.world += 1;
        true
    }

    /// `table` draws `mesh` from now on: a new product of its definition (a new revision of the
    /// source, or another purpose). Rows stay as they are; the boxes are made again only when
    /// the mesh's sphere differs.
    pub fn set_instance_mesh(&mut self, table: TableId, mesh: MeshId, meshes: &Meshes) -> bool {
        let Some(t) = self
            .instance_tables
            .tables
            .get_mut(table.0 as usize)
            .and_then(Option::as_mut)
        else {
            return false;
        };
        t.mesh = mesh;
        let bounds = meshes.get(mesh).map(|m| m.bounds).unwrap_or_default();
        if bounds != t.bounds {
            t.bounds = bounds;
            let items: Vec<Item> = t.instances.iter().map(|x| t.item(x)).collect();
            t.bvh = InstanceBvh::build(&items);
            t.refits = 0;
        }
        self.serials.world += 1;
        true
    }

    /// Removes `table` at frame `serial`: it is drawn no more, and its rows are reused once that
    /// frame completed ([`World::frames_completed`]).
    pub fn remove_instances(&mut self, table: TableId, serial: u64) -> bool {
        let Some(t) = self
            .instance_tables
            .tables
            .get_mut(table.0 as usize)
            .and_then(Option::take)
        else {
            return false;
        };
        let r = t.first..t.first + t.instances.len() as u32;
        self.instance_tables.retiring.push((serial, r));
        self.instance_tables.free_ids.push(table.0);
        self.serials.world += 1;
        true
    }

    /// The light word of leaf `leaf` of `table`: the four strongest lights at its sphere.
    fn leaf_lights(&self, table: TableId, leaf: u32) -> Option<u32> {
        let t = self.instance_tables.get(table)?;
        let n = t.bvh.nodes.get(leaf as usize)?;
        let lo = Vec3::from_array(n.lo);
        let hi = Vec3::from_array(n.hi);
        let centre = t.origin + ((lo + hi) * 0.5).as_dvec3();
        let radius = (hi - lo).length() * 0.5;
        Some(self.lights_word(centre, radius))
    }

    /// Every row of `table`.
    fn write_instance_rows(&mut self, table: TableId) {
        let base = self.instance_tables.base;
        let Some(t) = self.instance_tables.get(table) else {
            return;
        };
        let mut leaf_word = vec![u32::MAX; t.bvh.nodes.len()];
        for (k, n) in t.bvh.nodes.iter().enumerate() {
            if n.count > 0 {
                leaf_word[k] = self.leaf_lights(table, k as u32).unwrap_or(u32::MAX);
            }
        }
        let rows: Vec<ObjectGpu> = t
            .instances
            .iter()
            .enumerate()
            .map(|(i, inst)| {
                let lights = t
                    .bvh
                    .leaf_of_instance(i as u32)
                    .and_then(|k| leaf_word.get(k as usize).copied())
                    .unwrap_or(u32::MAX);
                instance_row(inst, t.material, lights)
            })
            .collect();
        let start = base + t.first;
        self.objects.set_range(start, &rows);
    }

    /// The lights changed: every table's rows take their leaves' new light words.
    pub(crate) fn rewrite_instance_lights(&mut self) {
        let ids: Vec<TableId> = self.instance_tables.tables().map(|(id, _)| id).collect();
        for id in ids {
            self.write_instance_rows(id);
        }
    }

    /// An object is about to take slot `slot`: the instance region moves above it if it would
    /// overlap (its rows are copied once; the tables keep their places within it).
    pub(crate) fn keep_instances_above(&mut self, slot: u32) {
        let inst = &self.instance_tables;
        if inst.len == 0 || slot < inst.base {
            return;
        }
        let (old, len) = (inst.base, inst.len);
        let new_base = slot + 1 + headroom(slot + 1);
        self.objects.copy_rows(old..old + len, new_base);
        self.instance_tables.base = new_base;
        self.serials.world += 1;
    }
}

/// Reusable buffers of the instance cull.
#[derive(Clone, Debug, Default)]
pub struct Scratch {
    /// Node and its contiguous span in leaf order, split at the same median as InstanceBvh::split.
    stack: Vec<(u32, Range<usize>)>,
}

/// One table's visible occurrences in an [`InstanceCulled`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Group {
    mesh: MeshId,
    /// Its entries in `rows` and `levels`.
    start: u32,
    end: u32,
    /// One past its last object row.
    row_end: u32,
    /// Occurrences per tier and level.
    counts: [[u32; MAX_LEVELS]; TIERS],
}

/// What [`cull`] found for one view.
#[derive(Clone, Debug, Default)]
pub struct InstanceCulled {
    groups: Vec<Group>,
    /// Object row of each visible occurrence.
    rows: Vec<u32>,
    /// Its level at each tier, two bits a tier.
    levels: Vec<u16>,
    /// Triangles drawn at each tier after detail selection.
    pub triangles: [u64; TIERS],
    /// Visible occurrences.
    pub visible: u32,
    /// Occurrences whose sphere was tested (a node wholly inside skips the test).
    pub tested: u32,
    /// Nodes visited.
    pub nodes: u32,
    /// Tables culled.
    pub tables: u32,
    /// Σ of the visible spheres' projected areas at tier 0, pixels (the governor's overdraw).
    pub covered_px: f64,
}

/// What [`InstanceCulled::commands`] made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Commands {
    /// Draws: one per mesh and level shown.
    pub draws: u32,
    /// Occurrences drawn.
    pub drawn: u32,
    /// Visible occurrences not drawn: past the list's capacity or past the object buffer.
    pub dropped: u32,
}

/// Culls every instance table of `world` for `view` (the opaque pass's list view).
pub fn cull(
    world: &World,
    meshes: &Meshes,
    view: &ListView,
    scratch: &mut Scratch,
    out: &mut InstanceCulled,
) {
    out.groups.clear();
    out.rows.clear();
    out.levels.clear();
    out.triangles = [0; TIERS];
    out.visible = 0;
    out.tested = 0;
    out.nodes = 0;
    out.tables = 0;
    out.covered_px = 0.0;
    let inst = &world.instance_tables;
    let detail = view.detail;
    let inv_scales = detail.scales.map(|s| 1.0 / s.max(1e-6));
    for (_, t) in inst.tables() {
        let Some(mesh) = meshes.get(t.mesh) else {
            continue;
        };
        if !mesh.ready || mesh.terrain || t.bvh.nodes.is_empty() {
            continue;
        }
        out.tables += 1;
        let n_levels = (mesh.n_levels as usize).clamp(1, MAX_LEVELS);
        let errors: [f32; MAX_LEVELS] = std::array::from_fn(|k| mesh.levels[k].error);
        // Once even the first tier reaches the last level, every subsequent tier keeps it.
        // A single comparison suffices only if it implies every intervening comparison.
        let last = n_levels - 1;
        let last_bounds_all = errors[1..n_levels].iter().all(|&e| e <= errors[last]);
        let all_last = (0..TIERS).fold(0u16, |packed, _| (packed << 2) | last as u16);
        let mut coarsest = 0u32;
        let tris: [u64; MAX_LEVELS] =
            std::array::from_fn(|k| (mesh.levels[k].index_count / 3) as u64);
        // The planes relative to the table's origin (in double precision, then rounded), and the
        // camera there.
        let shift = view.origin - t.origin;
        let mut planes = [[0.0f32, 0.0, 0.0, f32::MAX]; 6];
        for (p, q) in planes
            .iter_mut()
            .zip(&view.frustum.planes[..view.frustum.n])
        {
            let w = q[3] as f64
                - (q[0] as f64 * shift.x + q[1] as f64 * shift.y + q[2] as f64 * shift.z);
            *p = [q[0], q[1], q[2], w as f32];
        }
        let cam = shift.as_vec3();
        let start = out.rows.len() as u32;
        let mut counts = [[0u32; MAX_LEVELS]; TIERS];
        let row0 = inst.base + t.first;
        let b = &t.bvh;
        scratch.stack.clear();
        scratch.stack.push((0, 0..b.len()));
        let mut margin = [0.0f32; LEAF];
        'nodes: while let Some((k, entries)) = scratch.stack.pop() {
            out.nodes += 1;
            let node = b.nodes[k as usize];
            let mut all_in = true;
            for p in &planes {
                // The box's corner farthest along the plane's normal, and the nearest.
                let far = [
                    if p[0] >= 0.0 { node.hi[0] } else { node.lo[0] },
                    if p[1] >= 0.0 { node.hi[1] } else { node.lo[1] },
                    if p[2] >= 0.0 { node.hi[2] } else { node.lo[2] },
                ];
                let near = [
                    if p[0] >= 0.0 { node.lo[0] } else { node.hi[0] },
                    if p[1] >= 0.0 { node.lo[1] } else { node.hi[1] },
                    if p[2] >= 0.0 { node.lo[2] } else { node.hi[2] },
                ];
                if p[0] * far[0] + p[1] * far[1] + p[2] * far[2] + p[3] < 0.0 {
                    continue 'nodes;
                }
                if p[0] * near[0] + p[1] * near[1] + p[2] * near[2] + p[3] < 0.0 {
                    all_in = false;
                }
            }
            // A box wholly inside the frustum contributes its entire span in traversal
            // order. Only a straddling box needs its children or a leaf's sphere tests.
            let (s, e) = (entries.start, entries.end);
            if !all_in && node.count == 0 {
                let mid = s + (e - s) / 2;
                scratch.stack.push((node.first, mid..e));
                scratch.stack.push((k + 1, s..mid));
                continue;
            }
            let (xs, ys, zs, rs, ss) = (&b.x[s..e], &b.y[s..e], &b.z[s..e], &b.r[s..e], &b.s[s..e]);
            if all_in {
                out.rows.extend(b.index[s..e].iter().map(|&row| row0 + row));
                out.levels.reserve(e - s);
            } else {
                let m = &mut margin[..e - s];
                out.tested += (e - s) as u32;
                for (((mj, &x), &y), (&z, &r)) in
                    m.iter_mut().zip(xs).zip(ys).zip(zs.iter().zip(rs))
                {
                    let mut d = f32::MAX;
                    for p in &planes {
                        let v = p[0] * x + p[1] * y + p[2] * z + p[3];
                        d = if v < d { v } else { d };
                    }
                    *mj = d + r;
                }
            }
            for j in 0..e - s {
                if !all_in {
                    if margin[j] < 0.0 {
                        continue;
                    }
                    out.rows.push(row0 + b.index[s + j]);
                }
                let (dx, dy, dz) = (xs[j] - cam.x, ys[j] - cam.y, zs[j] - cam.z);
                let dist = ((dx * dx + dy * dy + dz * dz).sqrt() - rs[j])
                    .max(0.0)
                    .max(detail.near);
                let r_px = (rs[j] * detail.focal_px / (dist + rs[j])).min(detail.focal_px);
                out.covered_px += (std::f32::consts::PI * r_px * r_px) as f64;
                let base = TOLERANCE_PX * dist / (detail.focal_px * ss[j].max(1e-6));
                if last == 0 || (last_bounds_all && errors[last] <= base * inv_scales[0]) {
                    coarsest += 1;
                    out.levels.push(all_last);
                    continue;
                }
                let mut packed = 0u16;
                let mut level = 0usize;
                for (tier, (inv, c)) in inv_scales.iter().zip(counts.iter_mut()).enumerate() {
                    let limit = base * inv;
                    while level + 1 < n_levels && errors[level + 1] <= limit {
                        level += 1;
                    }
                    packed |= (level as u16) << (2 * tier);
                    c[level] += 1;
                }
                out.levels.push(packed);
            }
        }
        let end = out.rows.len() as u32;
        if end == start {
            continue;
        }
        for (tri, c) in out.triangles.iter_mut().zip(&mut counts) {
            c[last] += coarsest;
            *tri += c
                .iter()
                .zip(&tris)
                .map(|(&n, &per)| n as u64 * per)
                .sum::<u64>();
        }
        out.groups.push(Group {
            mesh: t.mesh,
            start,
            end,
            row_end: row0 + t.len() as u32,
            counts,
        });
    }
    out.groups.sort_by_key(|g| g.mesh);
    out.visible = out.rows.len() as u32;
}

/// Culls every instance table for the opaque pass of a perspective camera.
pub fn cull_view(
    world: &World,
    meshes: &Meshes,
    cam: &Camera,
    height_px: f32,
    scratch: &mut Scratch,
    out: &mut InstanceCulled,
) {
    cull(
        world,
        meshes,
        &ListView::perspective(cam, height_px),
        scratch,
        out,
    );
}

impl InstanceCulled {
    /// The draws for `tier`: the instance list (object rows, at most `capacity`) and one indexed
    /// indirect draw per mesh and level, whose `first_instance` is [`INSTANCED`] plus its first
    /// entry in the list. Tables sharing a mesh share its draws (the material is in the row).
    /// Tables with rows at or past `row_limit` (the object buffer's capacity) are left out.
    pub fn commands(
        &self,
        tier: usize,
        meshes: &Meshes,
        row_limit: u32,
        capacity: u32,
        list: &mut Vec<u32>,
        out: &mut Vec<DrawIndexed>,
    ) -> Commands {
        let tier = tier.min(TIERS - 1);
        list.clear();
        out.clear();
        let mut done = Commands::default();
        let mut g = 0;
        while g < self.groups.len() {
            let mesh_id = self.groups[g].mesh;
            let mut h = g;
            let mut counts = [0u32; MAX_LEVELS];
            while h < self.groups.len() && self.groups[h].mesh == mesh_id {
                let gr = &self.groups[h];
                if gr.row_end <= row_limit {
                    for (c, &n) in counts.iter_mut().zip(&gr.counts[tier]) {
                        *c += n;
                    }
                } else {
                    done.dropped += gr.end - gr.start;
                }
                h += 1;
            }
            let run = g..h;
            g = h;
            let total: u32 = counts.iter().sum();
            let Some(mesh) = meshes.get(mesh_id) else {
                done.dropped += total;
                continue;
            };
            if total == 0 {
                continue;
            }
            if list.len() as u64 + total as u64 > capacity as u64 {
                done.dropped += total;
                continue;
            }
            let start = list.len();
            list.resize(start + total as usize, 0);
            let mut cursor = [0usize; MAX_LEVELS];
            let mut at = start;
            for (c, &n) in cursor.iter_mut().zip(&counts) {
                *c = at;
                at += n as usize;
            }
            for gr in &self.groups[run] {
                if gr.row_end > row_limit {
                    continue;
                }
                let (s, e) = (gr.start as usize, gr.end as usize);
                for (&row, &lv) in self.rows[s..e].iter().zip(&self.levels[s..e]) {
                    let l = ((lv >> (2 * tier)) & 3) as usize;
                    list[cursor[l]] = row;
                    cursor[l] += 1;
                }
            }
            let mut first = start as u32;
            for (l, &n) in counts.iter().enumerate() {
                let lv = mesh.level(l);
                if n > 0 && lv.index_count > 0 {
                    out.push(DrawIndexed {
                        index_count: lv.index_count,
                        instance_count: n,
                        first_index: lv.first_index,
                        vertex_offset: lv.vertex_offset,
                        first_instance: INSTANCED + first,
                    });
                    done.draws += 1;
                    done.drawn += n;
                }
                first += n;
            }
        }
        done
    }

    /// Whether any visible occurrence draws `mesh`.
    pub fn shows_mesh(&self, mesh: MeshId) -> bool {
        self.groups.iter().any(|g| g.mesh == mesh)
    }

    /// The meshes shown, each once.
    pub fn meshes(&self) -> impl Iterator<Item = MeshId> + '_ {
        self.groups
            .iter()
            .enumerate()
            .filter(|(i, g)| *i == 0 || self.groups[i - 1].mesh != g.mesh)
            .map(|(_, g)| g.mesh)
    }

    /// Bytes its buffers hold (a view's share of the working set).
    pub fn bytes(&self) -> usize {
        self.rows.capacity() * 4
            + self.levels.capacity() * 2
            + self.groups.capacity() * size_of::<Group>()
    }
}

#[cfg(test)]
mod tests;
