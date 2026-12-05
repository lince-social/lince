//! Stage 019's fixture and route: many occurrences of one definition shown in two views, one
//! source edited, the views closed — with what was made, reused, invalidated and released, and
//! the time each view's population work took a frame. Then the same with 100,000 occurrences.
//!
//! **The fixture** is made here from seeds: a definition (a rock of radius 3 whose shape the
//! revision changes, [`rock`]) with four detail levels, and its occurrences on a jittered grid 12
//! units apart, each turned, scaled and tinted — one instance table, no object record. The
//! definition's draw product is kept in a [`Shared`] store keyed by source, revision and purpose;
//! each view that shows the population demands it.
//!
//! **The route**: two views (one circling low over the field, one higher and slower) run 60 Hz
//! frames: each culls the table over its hierarchy, writes its instance list and its draws (one
//! per mesh and level, [`crate::instances`]), and demands the product it draws. A frame is
//! known complete [`IN_FLIGHT`] frames later, as on the Stage, and only then are products no view
//! demands released. An edit makes revision `r + 1`: both views demand it, it is made once, the
//! table switches to it, and revision `r` goes once both views let go and their last frame
//! completed. Moving one occurrence dirties one row.
//!
//! What runs here is the World side of the Stage's frame (the cull, the lists and the draws, the
//! demand and the releases); the GPU's share is the Stage's, measured by its own runs.

use crate::camera::Camera;
use crate::gpu::{DrawIndexed, INSTANCE_LIST_CAPACITY, ObjectGpu};
use crate::instances::{self, Instance, InstanceCulled, TableId};
use crate::math::{DVec3, Quat, Rng, Vec3, pack_rgba8};
use crate::mesh::{LevelData, MeshData, MeshId, Meshes, vertex};
use crate::products::{Consumer, Demanded, ProductKey, Purpose, Shared, SourceKey};
use crate::world::{Light, Material, Pose, World};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The frame period at 60 Hz.
pub const FRAME: Duration = Duration::from_nanos(16_666_667);
/// The population's share of a frame's CPU (the architecture's 1 ms of Stage CPU a frame).
pub const BUDGET_NS: u64 = 1_000_000;
/// Occurrences of the fixture.
pub const OCCURRENCES: usize = 1_000;
/// Occurrences of the large run.
pub const LARGE: usize = 100_000;
/// Frames a step runs.
pub const STEP_FRAMES: u32 = 60;
/// Frames submitted before the GPU completes one: a frame is known complete this many later.
pub const IN_FLIGHT: u64 = 2;
/// Object rows handed to the GPU a frame at most (as the Stage's flush).
pub const ROW_FLUSH_BYTES: usize = 4 << 20;
const SPACING: f64 = 12.0;
const HEIGHT_PX: f32 = 1080.0;
/// The definition's source id.
const DEFINITION: u128 = 0x0019_0000_0000_0000_0000_0000_0000_0019;
/// The product store: 8 slots of 1 MiB.
const SLOTS: usize = 8;
const SLOT_BYTES: usize = 1 << 20;
/// The detail levels of the definition: segments around and rings.
const LEVELS: [(usize, usize); 4] = [(48, 24), (24, 12), (12, 6), (6, 3)];
const RADIUS: f32 = 3.0;

/// How a step's frames are paced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// One frame each 16.7 ms, as the desktop would.
    RealTime,
    /// As fast as they run (tests).
    Unpaced,
}

/// A draw product: the definition's mesh in the arena.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawProduct {
    pub mesh: MeshId,
    pub triangles: u32,
    pub bytes: usize,
}

/// The displacement of the rock at revision `revision`.
fn amplitude(revision: u64) -> f32 {
    0.12 + 0.06 * (revision % 3) as f32
}

/// The definition at `revision`: a sphere of radius 3 displaced by bands, at four detail levels
/// (48 × 24, 24 × 12, 12 × 6 and 6 × 3 segments), each with its own vertices, faces outward.
/// Level errors are estimated from the chord of a segment and the displacement it loses.
pub fn rock(revision: u64) -> MeshData {
    let a = amplitude(revision);
    let phase = revision as f32 * 0.7;
    let mut data = MeshData::default();
    let full = LEVELS[0].0 as f32;
    for (k, &(seg, rings)) in LEVELS.iter().enumerate() {
        let v0 = data.vertices.len() as u32;
        let i0 = data.indices.len() as u32;
        for i in 0..=rings {
            let th = std::f32::consts::PI * i as f32 / rings as f32;
            for j in 0..=seg {
                let ph = std::f32::consts::TAU * j as f32 / seg as f32;
                let n = Vec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos());
                let d = 1.0 + a * (3.0 * ph + phase).sin() * (2.0 * th).sin();
                let shade = 0.45 + 0.1 * d;
                data.vertices.push(vertex(
                    n * (RADIUS * d),
                    n,
                    [j as f32 / seg as f32, i as f32 / rings as f32],
                    [shade, shade * 0.92, shade * 0.85, 1.0],
                ));
            }
        }
        let at = |i: usize, j: usize| (i * (seg + 1) + j) as u32;
        for i in 0..rings {
            for j in 0..seg {
                data.indices
                    .extend_from_slice(&[at(i, j), at(i + 1, j), at(i, j + 1)]);
                data.indices
                    .extend_from_slice(&[at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        let chord = (std::f32::consts::PI / seg as f32).powi(2) * 0.5;
        let error = if k == 0 {
            0.0
        } else {
            RADIUS * (chord + a * (1.0 - seg as f32 / full))
        };
        data.levels.push(LevelData {
            indices: (i0, data.indices.len() as u32 - i0),
            first_vertex: v0,
            error,
        });
    }
    // Each level's indices count from its own first vertex (`first_vertex`).
    data
}

/// The occurrences: a jittered grid 12 units apart, turned, scaled and tinted.
pub fn occurrences(n: usize, seed: u64) -> Vec<Instance> {
    let side = (n as f64).sqrt().ceil().max(1.0) as usize;
    let mut rng = Rng::new(seed);
    (0..n)
        .map(|k| {
            let (i, j) = ((k % side) as f64, (k / side) as f64);
            let s = rng.range(0.7, 1.4);
            Instance {
                pose: Pose {
                    pos: DVec3::new(
                        i * SPACING + rng.range(-3.0, 3.0) as f64,
                        j * SPACING + rng.range(-3.0, 3.0) as f64,
                        (RADIUS * s * 0.6) as f64,
                    ),
                    rot: Quat::from_axis_angle(Vec3::Z, rng.range(0.0, std::f32::consts::TAU)),
                    scale: Vec3::new(s, s * rng.range(0.8, 1.2), s * rng.range(0.6, 1.0)),
                },
                tint: pack_rgba8([
                    rng.range(0.8, 1.0),
                    rng.range(0.8, 1.0),
                    rng.range(0.75, 0.95),
                    1.0,
                ]),
            }
        })
        .collect()
}

/// A camera at `pos` looking at `target`.
fn looking(pos: DVec3, target: DVec3) -> Camera {
    let d = (target - pos).as_vec3().normalize_or_zero();
    let pitch = d.z.clamp(-1.0, 1.0).asin();
    let yaw = d.x.atan2(-d.y);
    Camera::from_yaw_pitch(pos, yaw, pitch, 1.0, 0.5, 16.0 / 9.0)
}

/// One view of the population.
#[derive(Clone, Debug)]
struct View {
    consumer: Consumer,
    camera: Camera,
    culled: InstanceCulled,
    scratch: instances::Scratch,
    list: Vec<u32>,
    cmds: Vec<DrawIndexed>,
    open: bool,
    /// The product it draws and demands.
    drawn: Option<ProductKey>,
    /// This step: ns of population work per frame, and the last frame's draws.
    times: Vec<u64>,
    last: instances::Commands,
}

impl View {
    fn new(k: u32) -> View {
        View {
            consumer: Consumer(k),
            camera: looking(DVec3::new(0.0, -100.0, 50.0), DVec3::ZERO),
            culled: InstanceCulled::default(),
            scratch: instances::Scratch::default(),
            list: Vec::new(),
            cmds: Vec::new(),
            open: false,
            drawn: None,
            times: Vec::new(),
            last: instances::Commands::default(),
        }
    }

    /// Bytes of its own buffers.
    fn bytes(&self) -> usize {
        self.culled.bytes()
            + self.list.capacity() * 4
            + self.cmds.capacity() * size_of::<DrawIndexed>()
    }
}

/// What one view did in a step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewReport {
    pub visible: u32,
    pub draws: u32,
    pub drawn: u32,
    pub dropped: u32,
    pub triangles: u64,
    pub list: u32,
    pub median_ns: u64,
    pub p95_ns: u64,
    /// Frames whose population work stayed within [`BUDGET_NS`].
    pub within: u32,
    pub frames: u32,
}

/// What a step did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub what: String,
    pub occurrences: usize,
    /// Object records the world holds (none per occurrence).
    pub records: usize,
    pub frames: u32,
    /// Frames whose work ended within their 16.7 ms period.
    pub on_time: u32,
    pub views: Vec<ViewReport>,
    pub made: u64,
    pub reused: u64,
    pub released: u64,
    pub released_bytes: u64,
    pub resident: usize,
    pub resident_bytes: usize,
    pub slots: usize,
    pub capacity_bytes: usize,
    pub peak_slots: usize,
    pub peak_bytes: usize,
    /// Object rows handed to the GPU this step, bytes.
    pub row_bytes: u64,
    /// Mesh bytes handed to the GPU this step.
    pub mesh_bytes: u64,
    pub cpu_bytes_per_occurrence: f64,
    /// Bytes of the views' own buffers freed this step (closing).
    pub view_bytes_freed: usize,
    /// Extra lines (the edit's, the close's).
    pub notes: Vec<String>,
}

fn kib(b: f64) -> String {
    if b >= 1024.0 * 1024.0 {
        format!("{:.2} MiB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.1} KiB", b / 1024.0)
    }
}

impl Report {
    /// The report as the status shows it: the first line says which step it was.
    pub fn text(&self) -> String {
        let mut out = vec![format!(
            "{}: {} occurrences of one definition in one instance table, {} object records and no Stage row for them.",
            self.what, self.occurrences, self.records
        )];
        for (k, v) in self.views.iter().enumerate() {
            if v.frames == 0 {
                continue;
            }
            out.push(format!(
                "View {}: {} visible, {} draws (one per mesh and level), {} triangles, {} list entries{}; population work {:.3} ms median, {:.3} ms at p95, {} of {} frames within 1 ms.",
                k + 1,
                v.visible,
                v.draws,
                v.triangles,
                v.list,
                if v.dropped > 0 {
                    format!(", {} past the list's capacity", v.dropped)
                } else {
                    String::new()
                },
                v.median_ns as f64 * 1e-6,
                v.p95_ns as f64 * 1e-6,
                v.within,
                v.frames
            ));
        }
        if self.frames > 0 {
            out.push(format!(
                "{} of {} frames ended within their 16.7 ms period.",
                self.on_time, self.frames
            ));
        }
        out.push(format!(
            "Products: {} made, {} reused by another view, {} released after the last view and its frame ({}); resident {} of {} slots ({} of {}); peak {} slots, {}.",
            self.made,
            self.reused,
            self.released,
            kib(self.released_bytes as f64),
            self.resident,
            self.slots,
            kib(self.resident_bytes as f64),
            kib(self.capacity_bytes as f64),
            self.peak_slots,
            kib(self.peak_bytes as f64)
        ));
        out.push(format!(
            "Uploaded this step: {} of object rows ({} rows of {} bytes), {} of meshes. Per occurrence {} bytes on the GPU and {:.0} on the CPU.",
            kib(self.row_bytes as f64),
            self.row_bytes / size_of::<ObjectGpu>() as u64,
            size_of::<ObjectGpu>(),
            kib(self.mesh_bytes as f64),
            size_of::<ObjectGpu>(),
            self.cpu_bytes_per_occurrence
        ));
        out.extend(self.notes.iter().cloned());
        out.join("\n")
    }
}

/// The fixture, its two views and the product store.
pub struct Population {
    pub world: World,
    pub meshes: Meshes,
    pub products: Shared<DrawProduct>,
    pub table: TableId,
    /// The definition's current revision.
    pub revision: u64,
    views: Vec<View>,
    frame: u64,
    /// The product the table draws.
    drawn: ProductKey,
    /// Bytes handed to the GPU since the last report.
    row_bytes: u64,
    mesh_bytes: u64,
    /// Frames the table changed its product, and the revision it left.
    notes: Vec<String>,
}

fn key(revision: u64) -> ProductKey {
    ProductKey {
        source: SourceKey {
            source: DEFINITION,
            revision,
        },
        purpose: Purpose::Draw,
    }
}

impl Population {
    /// The fixture with `n` occurrences; no view is open yet.
    pub fn open(n: usize) -> Population {
        let mut world = World::new();
        world.set_light(
            0,
            Some(Light::directional(Vec3::new(0.3, 0.2, -1.0), [1.0; 3], 4.0)),
        );
        let material = world.add_material(Material::lit([0.62, 0.58, 0.52], 0.8));
        let mut meshes = Meshes::default();
        let mut products = Shared::new(SLOTS, SLOT_BYTES);
        let first = key(1);
        // The fixture's own demand while it places the table (released at its first frame).
        let opener = Consumer(0);
        let _ = products.demand(first, opener, 0);
        let (product, bytes) = make(&mut meshes, 1);
        let mesh = product.mesh;
        products.fulfil(first, Arc::new(product), bytes);
        let table = world.add_instances(mesh, material, occurrences(n, 0x0019), &meshes);
        Population {
            world,
            meshes,
            products,
            table,
            revision: 1,
            views: vec![View::new(1), View::new(2)],
            frame: 0,
            drawn: first,
            row_bytes: 0,
            mesh_bytes: bytes as u64,
            notes: Vec::new(),
        }
    }

    /// Occurrences shown.
    pub fn occurrences(&self) -> usize {
        self.world.instances().occurrences()
    }

    fn side(&self) -> f64 {
        (self.occurrences() as f64).sqrt().ceil() * SPACING
    }

    /// The cameras at frame `f`: one circling low over the field, one higher and slower.
    fn place_cameras(&mut self) {
        let side = self.side();
        let c = DVec3::new(side * 0.5, side * 0.5, 0.0);
        let t = self.frame as f64 / 60.0;
        let a = t * 0.25;
        let r = side * 0.55 + 40.0;
        let low = DVec3::new(c.x + r * a.cos(), c.y + r * a.sin(), side * 0.08 + 12.0);
        self.views[0].camera = looking(low, c);
        let b = -t * 0.08;
        let high = DVec3::new(
            c.x + 0.2 * r * b.cos(),
            c.y + 0.2 * r * b.sin(),
            side * 0.4 + 30.0,
        );
        let target = DVec3::new(
            c.x + 0.25 * side * b.sin(),
            c.y - 0.25 * side * b.cos(),
            0.0,
        );
        self.views[1].camera = looking(high, target);
    }

    /// One frame of every open view.
    fn step_frame(&mut self) {
        self.frame += 1;
        let f = self.frame;
        self.place_cameras();
        let current = key(self.revision);
        let drawn = self.drawn;
        let row_limit = self.world.objects.len() as u32;
        for v in self.views.iter_mut() {
            if !v.open {
                continue;
            }
            let t0 = Instant::now();
            instances::cull_view(
                &self.world,
                &self.meshes,
                &v.camera,
                HEIGHT_PX,
                &mut v.scratch,
                &mut v.culled,
            );
            v.last = v.culled.commands(
                0,
                &self.meshes,
                row_limit,
                INSTANCE_LIST_CAPACITY,
                &mut v.list,
                &mut v.cmds,
            );
            v.times.push(t0.elapsed().as_nanos() as u64);
            if v.culled.visible > 0 {
                let _ = self.products.demand(drawn, v.consumer, f);
                v.drawn = Some(drawn);
                if current != drawn
                    && self.products.demand(current, v.consumer, f) == Demanded::Make
                {
                    let (product, bytes) = make(&mut self.meshes, self.revision);
                    self.mesh_bytes += bytes as u64;
                    self.products.fulfil(current, Arc::new(product), bytes);
                }
            } else if let Some(old) = v.drawn.take() {
                self.products.release(old, v.consumer, f);
            }
        }
        if f == 1 {
            // The fixture's own demand, held while it placed the table.
            self.products.release_all(Consumer(0), 0);
        }
        // The new revision landed: the table draws it, the views let the old one go.
        if current != self.drawn
            && let Some(p) = self.products.get(current).cloned()
        {
            let old = self.drawn;
            self.world
                .set_instance_mesh(self.table, p.mesh, &self.meshes);
            for v in &mut self.views {
                if v.drawn == Some(old) {
                    self.products.release(old, v.consumer, f);
                    v.drawn = Some(current);
                }
            }
            self.drawn = current;
            self.notes.push(format!(
                "Frame {f}: the table draws revision {}; revision {} is left to its last frame ({f}).",
                current.source.revision, old.source.revision
            ));
        }
        // Frames up to f − IN_FLIGHT completed: what nobody demands goes.
        let completed = f.saturating_sub(IN_FLIGHT);
        for (k, payload) in self.products.frames_completed(completed) {
            if let Some(p) = payload {
                self.meshes.remove(p.mesh, completed);
                self.notes.push(format!(
                    "Frame {f}: revision {} released ({}), its last frame {completed} completed.",
                    k.source.revision,
                    kib(p.bytes as f64)
                ));
            }
        }
        self.meshes.frames_completed(completed);
        self.world.frames_completed(completed);
        let flushed: u64 = self
            .world
            .objects
            .take_dirty_budget(ROW_FLUSH_BYTES)
            .iter()
            .map(|(_, b)| b.len() as u64)
            .sum();
        self.row_bytes += flushed;
    }

    /// Runs `frames` frames and reports them as `what`.
    fn run(&mut self, what: &str, frames: u32, pace: Pace) -> Report {
        for v in &mut self.views {
            v.times.clear();
        }
        let start = Instant::now();
        let mut on_time = 0;
        for i in 0..frames {
            let deadline = start + FRAME * (i + 1);
            self.step_frame();
            let now = Instant::now();
            if now <= deadline {
                on_time += 1;
                if pace == Pace::RealTime {
                    std::thread::sleep(deadline - now);
                }
            }
        }
        let mut r = self.report(what);
        r.frames = frames;
        r.on_time = on_time;
        r
    }

    fn report(&mut self, what: &str) -> Report {
        let s = self.products.stats;
        let views = self
            .views
            .iter()
            .map(|v| {
                let mut t = v.times.clone();
                t.sort_unstable();
                let pick = |q: f64| {
                    t.get(((t.len() as f64 - 1.0) * q).round() as usize)
                        .copied()
                        .unwrap_or(0)
                };
                ViewReport {
                    visible: v.culled.visible,
                    draws: v.last.draws,
                    drawn: v.last.drawn,
                    dropped: v.last.dropped,
                    triangles: v.culled.triangles[0],
                    list: v.list.len() as u32,
                    median_ns: pick(0.5),
                    p95_ns: pick(0.95),
                    within: t.iter().filter(|&&x| x <= BUDGET_NS).count() as u32,
                    frames: t.len() as u32,
                }
            })
            .collect();
        let cpu = self
            .world
            .instances()
            .get(self.table)
            .map_or(0.0, |t| t.bytes_per_instance());
        let r = Report {
            what: what.to_string(),
            occurrences: self.occurrences(),
            records: self.world.len(),
            frames: 0,
            on_time: 0,
            views,
            made: s.made,
            reused: s.reused,
            released: s.released,
            released_bytes: s.released_bytes,
            resident: self.products.len(),
            resident_bytes: self.products.bytes(),
            slots: self.products.capacity(),
            capacity_bytes: self.products.capacity_bytes(),
            peak_slots: s.peak_slots,
            peak_bytes: s.peak_bytes,
            row_bytes: self.row_bytes,
            mesh_bytes: self.mesh_bytes,
            cpu_bytes_per_occurrence: cpu,
            view_bytes_freed: 0,
            notes: std::mem::take(&mut self.notes),
        };
        self.row_bytes = 0;
        self.mesh_bytes = 0;
        r
    }

    /// Opens both views (if closed) and runs `frames` frames.
    pub fn show(&mut self, what: &str, frames: u32, pace: Pace) -> Report {
        for v in &mut self.views {
            v.open = true;
        }
        self.run(what, frames, pace)
    }

    /// Edits the definition (a new revision of its source) and moves one occurrence into the low
    /// view, then runs `frames` frames.
    pub fn edit(&mut self, what: &str, frames: u32, pace: Pace) -> Report {
        self.revision += 1;
        let side = self.side();
        let i = (self.occurrences() / 2) as u32;
        if let Some(mut inst) = self
            .world
            .instances()
            .get(self.table)
            .and_then(|t| t.instance(i))
            .copied()
        {
            inst.pose.pos = DVec3::new(side * 0.5, side * 0.5, inst.pose.pos.z);
            inst.pose.scale *= 2.0;
            self.world.set_instance(self.table, i, inst);
        }
        let mut r = self.run(what, frames, pace);
        r.notes.insert(
            0,
            format!(
                "Edited the definition to revision {} and moved occurrence {i}: one row for the occurrence, none for the {} others.",
                self.revision,
                self.occurrences().saturating_sub(1)
            ),
        );
        r
    }

    /// Closes both views: each lets go of what it demands at the current frame; frames run on
    /// until that frame completed and the products went.
    pub fn close(&mut self, what: &str, pace: Pace) -> Report {
        let f = self.frame;
        let mut freed = 0;
        let mut let_go = 0;
        for v in &mut self.views {
            if v.open {
                let_go += self.products.release_all(v.consumer, f);
                freed += v.bytes();
            }
            v.open = false;
            v.drawn = None;
            v.culled = InstanceCulled::default();
            v.list = Vec::new();
            v.cmds = Vec::new();
            v.scratch = instances::Scratch::default();
        }
        let mut r = self.run(what, IN_FLIGHT as u32 + 1, pace);
        r.view_bytes_freed = freed;
        r.notes.insert(
            0,
            format!(
                "Closed both views at frame {f}: they let go of {let_go} demands and {} of their own buffers.",
                kib(freed as f64)
            ),
        );
        r
    }
}

/// Makes the draw product of `revision` and hands its mesh to the GPU (here at once): the
/// product and its bytes.
fn make(meshes: &mut Meshes, revision: u64) -> (DrawProduct, usize) {
    let data = rock(revision);
    let bytes = data.vertices.len() * size_of::<crate::gpu::Vertex>() + data.indices.len() * 4;
    let triangles = data.triangles(0);
    let mesh = meshes.add(&data);
    let _ = meshes.take_uploads(usize::MAX);
    (
        DrawProduct {
            mesh,
            triangles,
            bytes,
        },
        bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_definition_has_four_levels_facing_outward_with_growing_errors() {
        let d = rock(1);
        assert_eq!(d.levels.len(), 4);
        assert!(d.levels.windows(2).all(|l| l[0].error < l[1].error));
        assert!(d.triangles(0) > 4 * d.triangles(1) - 8);
        let l = d.levels[0];
        let v = &d.vertices[l.first_vertex as usize..];
        let mut outward = 0;
        for t in d.indices[l.indices.0 as usize..(l.indices.0 + l.indices.1) as usize]
            .as_chunks::<3>()
            .0
        {
            let p = |i: u32| Vec3::from_array(v[i as usize].pos);
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let n = (b - a).cross(c - a);
            if n.dot(a + b + c) > 0.0 {
                outward += 1;
            }
        }
        // Every triangle away from the poles faces outward (those at the poles are degenerate).
        assert!(
            outward * 10 >= d.triangles(0) * 9,
            "{outward} of {}",
            d.triangles(0)
        );
    }

    /// The completion check's first part: many occurrences in two views, one source edited
    /// (reuse and invalidation), the views closed (peak and released resources).
    #[test]
    fn two_views_share_one_product_an_edit_reuses_and_invalidates_and_closing_releases() {
        let mut p = Population::open(OCCURRENCES);
        let shown = p.show("Showed the population in two views", 20, Pace::Unpaced);
        assert_eq!(shown.records, 0, "no object record per occurrence");
        assert_eq!(shown.occurrences, OCCURRENCES);
        for v in &shown.views {
            assert!(v.visible > 0, "{v:?}");
            assert!(
                v.draws >= 1 && v.draws <= 4,
                "one draw per mesh and level: {v:?}"
            );
            assert_eq!(v.drawn, v.visible);
            assert_eq!(v.dropped, 0);
        }
        assert_eq!(
            shown.made, 1,
            "one product for both views and every occurrence"
        );
        assert!(shown.reused >= 1, "the second view reused it");
        assert_eq!(
            shown.row_bytes,
            (OCCURRENCES * size_of::<ObjectGpu>()) as u64
        );

        let edited = p.edit("Edited one source", 20, Pace::Unpaced);
        assert_eq!(edited.made, 2, "the new revision was made once");
        assert_eq!(
            edited.released, 1,
            "the old revision went after both views let go"
        );
        assert_eq!(edited.row_bytes, size_of::<ObjectGpu>() as u64, "one row");
        assert!(edited.mesh_bytes > 0);
        assert_eq!(edited.resident, 1);
        assert!(p.products.get(key(1)).is_none() && p.products.get(key(2)).is_some());
        assert!(edited.text().starts_with("Edited one source"));

        let closed = p.close("Closed the views", Pace::Unpaced);
        assert_eq!(closed.resident, 0, "nothing stays once no view demands it");
        assert_eq!(closed.resident_bytes, 0);
        assert_eq!(closed.released, 2);
        // Both revisions were held at once at the peak, and both are released.
        assert_eq!(closed.released_bytes, closed.peak_bytes as u64);
        assert!(closed.peak_slots <= 2);
        assert!(closed.view_bytes_freed > 0);
        assert!(p.meshes.is_empty(), "the meshes went with their products");
    }

    /// The completion check's second part (its timing is the showcase's, not a unit test's): with
    /// 100,000 occurrences no row exists per occurrence and each view still draws one indirect
    /// draw per mesh and level.
    #[test]
    fn a_hundred_thousand_occurrences_have_no_row_and_one_draw_per_mesh_and_level() {
        let mut p = Population::open(LARGE);
        let r = p.show("Showed 100,000 occurrences", 3, Pace::Unpaced);
        assert_eq!(r.records, 0);
        assert_eq!(r.occurrences, LARGE);
        assert_eq!(
            p.world.columns.cx.len(),
            0,
            "no culling column per occurrence"
        );
        for v in &r.views {
            assert!(v.visible > 1000, "{v:?}");
            assert!(v.draws <= 4, "{v:?}");
            assert!(v.list <= INSTANCE_LIST_CAPACITY);
            assert_eq!(v.drawn + v.dropped, v.visible);
        }
        assert_eq!(r.made, 1);
        assert!(r.text().contains("100000 occurrences"));
    }
}
