//! Stage 018's fixture and route: a supplied height grid and a supplied mesh, opened coarse,
//! zoomed into, left again, and edited — with what became resident or obsolete at each step, the
//! payload sizes and the time the view's own thread spent.
//!
//! **The fixture** is made here from seeds, so anyone with the binary has it: the ground is a
//! 257 × 257 grid at 2 units (512 × 512 units of rolling relief, about 85 tiles in four levels),
//! the sculpture a displaced sphere of about 16,000 triangles standing on it (an octree of a few
//! levels). [`Scene::open_with`] takes any other grid and mesh (an imported model's, through
//! [`MeshSource::from_mesh_data`]).
//!
//! **The route**: the camera looks at a point of the ground obliquely from 20,000 units (where
//! only the covering roots are needed), moves to 15 units over a second, and back. Each step runs
//! 60 Hz frames: in real time (sleeping to each frame's deadline, the showcase) or settled (each
//! frame waits for the pool, for repeatable tests), then keeps the camera still until nothing is
//! in flight and the grace of obsolete products has passed.

use super::payload::Sizes;
use super::pool::{Class, Workers};
use super::refine::{Encoded, FrameReport, GRACE_FRAMES, Refinement};
use super::select::View;
use super::source::{Data, HeightGrid, LayerId, MeshSource, Sources};
use crate::camera::Camera;
use crate::math::{DVec3, Vec3};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The frame period at 60 Hz.
pub const FRAME: Duration = Duration::from_nanos(16_666_667);
/// The view thread's budget for refinement a frame (the architecture's 1 ms a frame).
pub const WORK_BUDGET_NS: u64 = 1_000_000;
/// Distance of the opened view from its point.
pub const FAR: f64 = 20_000.0;
/// Distance of the zoomed-in view.
pub const NEAR: f64 = 15.0;
/// Frames of a camera move.
pub const MOVE_FRAMES: u32 = 60;
/// The most frames a step waits for its requests after the camera stops.
const SETTLE_LIMIT: u32 = 900;
const HEIGHT_PX: f32 = 1080.0;

/// How a step's frames are paced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// One frame each 16.7 ms, as the desktop would.
    RealTime,
    /// Keep the same cadence from a scheduled start, including any work already done.
    RealTimeFrom(Instant),
    /// Each frame waits for the pool to finish what it asked: repeatable.
    Settled,
}

/// The ground of the fixture: rolling relief with ridges, seeded by nothing but its formula.
pub fn ground() -> HeightGrid {
    let n = 257;
    let s = 2.0;
    let heights = (0..n * n)
        .map(|k| {
            let (x, y) = ((k % n) as f64 * s, (k / n) as f64 * s);
            let h = 18.0 * (x * 0.011).sin() * (y * 0.013).cos()
                + 6.0 * (x * 0.05 + y * 0.031).sin()
                + 2.5 * (x * 0.17).sin() * (y * 0.15).sin()
                + 4.0 * (1.0 - ((x - 300.0).hypot(y - 300.0) / 120.0).min(1.0)).powi(2);
            h as f32
        })
        .collect();
    HeightGrid::new(s, [n, n], heights).unwrap_or_else(|| HeightGrid {
        spacing: s,
        size: [2, 2],
        heights: Arc::from(vec![0.0f32; 4]),
    })
}

/// The sculpture of the fixture: a sphere of radius 30 displaced by two bands, 64 rings of 128
/// segments, faces outward.
pub fn sculpture() -> MeshSource {
    let (rings, segments) = (64usize, 128usize);
    let mut positions = Vec::with_capacity((rings + 1) * (segments + 1));
    let mut uvs = Vec::with_capacity(positions.capacity());
    for i in 0..=rings {
        let th = std::f32::consts::PI * i as f32 / rings as f32;
        for j in 0..=segments {
            let ph = std::f32::consts::TAU * j as f32 / segments as f32;
            let r = 30.0
                * (1.0 + 0.15 * (5.0 * th).sin() * (7.0 * ph).cos() + 0.04 * (23.0 * th).sin());
            positions.push(Vec3::new(th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos()) * r);
            uvs.push([j as f32 / segments as f32, i as f32 / rings as f32]);
        }
    }
    let at = |i: usize, j: usize| (i * (segments + 1) + j) as u32;
    let mut indices = Vec::with_capacity(rings * segments * 6);
    for i in 0..rings {
        for j in 0..segments {
            for t in [
                [at(i, j), at(i + 1, j), at(i, j + 1)],
                [at(i, j + 1), at(i + 1, j), at(i + 1, j + 1)],
            ] {
                let p = t.map(|v| positions[v as usize]);
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                if n.length_squared() < 1e-12 {
                    continue;
                }
                if n.dot(p[0] + p[1] + p[2]) >= 0.0 {
                    indices.extend_from_slice(&t);
                } else {
                    indices.extend_from_slice(&[t[0], t[2], t[1]]);
                }
            }
        }
    }
    let normals = crate::mesh::smooth_normals(&positions, &indices);
    MeshSource::new(positions, normals, uvs, indices).unwrap_or_else(|| MeshSource {
        positions: Arc::from(vec![Vec3::ZERO; 3]),
        normals: Arc::from(vec![Vec3::Z; 3]),
        uvs: Arc::from(vec![[0.0f32; 2]; 3]),
        indices: Arc::from(vec![0u32, 1, 2]),
    })
}

/// What one step did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub name: String,
    pub frames: u32,
    /// Kept products per level, ground then sculpture.
    pub resident: [Vec<usize>; 2],
    pub became_resident: usize,
    pub became_obsolete: usize,
    /// Released products per level.
    pub obsolete_by_level: Vec<usize>,
    pub submitted: usize,
    pub cancelled: usize,
    pub stale: usize,
    /// The deepest level drawn at the end, ground then sculpture.
    pub deepest: [u8; 2],
    /// The view thread's refinement time per frame, nanoseconds: median, 95th percentile, most.
    pub work_ns: [u64; 3],
    /// Both layers' refinement times summed per frame, in playback order.
    #[cfg(feature = "measure")]
    pub refinement_ns: Vec<u64>,
    /// Frames whose refinement passed [`WORK_BUDGET_NS`].
    pub over_budget: u32,
    /// Real-time frames whose work ended after their deadline.
    pub late: u32,
    /// Whether every request was answered before the step ended.
    pub settled: bool,
}

impl Step {
    /// The step in words, for the showcase's status.
    pub fn line(&self) -> String {
        let levels = |v: &[usize]| {
            let n: usize = v.iter().sum();
            let deepest = v.iter().rposition(|&c| c > 0).unwrap_or(0);
            format!("{n} (to level {deepest})")
        };
        let obsolete_deepest = self.obsolete_by_level.iter().rposition(|&c| c > 0);
        format!(
            "{}: {} frames. Resident: ground {}, sculpture {}. Became resident {}, obsolete {}{}. Requests {}, cancelled {}, stale results dropped {}. Deepest drawn: ground level {}, sculpture level {}. Refinement on the view's thread: median {:.0} µs, 95th {:.0} µs, longest {:.0} µs; {} of {} frames over 1 ms{}{}.",
            self.name,
            self.frames,
            levels(self.resident[0].as_slice()),
            levels(self.resident[1].as_slice()),
            self.became_resident,
            self.became_obsolete,
            obsolete_deepest.map_or(String::new(), |l| format!(" (down to level {l})")),
            self.submitted,
            self.cancelled,
            self.stale,
            self.deepest[0],
            self.deepest[1],
            self.work_ns[0] as f64 / 1000.0,
            self.work_ns[1] as f64 / 1000.0,
            self.work_ns[2] as f64 / 1000.0,
            self.over_budget,
            self.frames,
            if self.late > 0 {
                format!(", {} late", self.late)
            } else {
                String::new()
            },
            if self.settled { "" } else { "; still loading" },
        )
    }
}

/// The fixture opened: its layers and one view's refinement of each.
#[derive(Debug)]
pub struct Scene {
    pub sources: Sources,
    pub ground: LayerId,
    pub sculpture: LayerId,
    pub views: [Refinement; 2],
    pub encoded: Encoded,
    /// The point looked at, in the world.
    pub target: DVec3,
    /// The camera's distance from it now.
    pub distance: f64,
}

impl Scene {
    /// The stage's fixture, opened from far away.
    pub fn open() -> Option<Scene> {
        Scene::open_with(ground(), sculpture())
    }

    /// A grid and a mesh published as two layers (the mesh standing on the grid near its middle),
    /// viewed from far away.
    pub fn open_with(grid: HeightGrid, mesh: MeshSource) -> Option<Scene> {
        let mut sources = Sources::new();
        let ground = sources
            .publish("ground", DVec3::ZERO, Data::Height(grid))
            .ok()?;
        let layer = sources.layer(ground)?;
        let e = layer.tileset.bounds;
        let (tx, ty) = (
            e.min.x + (e.max.x - e.min.x) * 0.585,
            e.min.y + (e.max.y - e.min.y) * 0.585,
        );
        let target = DVec3::new(tx, ty, layer.height(tx, ty));
        let mb = mesh.bounds();
        let stand = DVec3::new(
            e.min.x + (e.max.x - e.min.x) * 0.5,
            e.min.y + (e.max.y - e.min.y) * 0.5,
            0.0,
        );
        let base = layer.height(stand.x, stand.y) - mb.min.z;
        let sculpture = sources
            .publish(
                "sculpture",
                DVec3::new(stand.x, stand.y, base),
                Data::Mesh(mesh),
            )
            .ok()?;
        let encoded: Encoded = Arc::new(Mutex::new(HashMap::new()));
        Some(Scene {
            views: [
                Refinement::new(ground, encoded.clone()),
                Refinement::new(sculpture, encoded.clone()),
            ],
            sources,
            ground,
            sculpture,
            encoded,
            target,
            distance: FAR,
        })
    }

    /// The camera at `distance` from the point, looking at it obliquely.
    pub fn camera(&self, distance: f64) -> Camera {
        let (yaw, pitch) = (0.6f32, -0.5f32);
        let mut cam = Camera::from_yaw_pitch(self.target, yaw, pitch, 1.0, 0.5, 16.0 / 9.0);
        cam.pos = self.target - cam.forward().as_dvec3() * distance;
        cam
    }

    /// Submit exactly the selected coverage. A child hides only its own
    /// parent region, and an edited product stays visible until its replacement lands.
    pub fn stage_view(&self) -> Arc<lince_wire::scale::ScaleView> {
        use lince_wire::scale::{ScaleView, TileDraw};
        let cam = self.camera(self.distance);
        let (cell, off) = cam.split();
        let mut tiles = Vec::new();
        for view in &self.views {
            let Some(layer) = self.sources.layer(view.layer) else {
                continue;
            };
            for draw in &view.selection().draws {
                let Some(resident) = view.products.get(draw.tile) else {
                    continue;
                };
                let p = &resident.product;
                let Some(geometry) = view.staged.get(&draw.tile) else {
                    continue;
                };
                let (cell, off) = crate::coords::split3(layer.origin + p.bounds.origin);
                tiles.push(TileDraw {
                    layer: p.layer,
                    tile: draw.tile.bits(),
                    revision: p.revision,
                    cell,
                    off,
                    extent: p.bounds.extent.to_array(),
                    ranges: p.ranges_masked(draw.mask),
                    geometry: geometry.clone(),
                });
            }
        }
        Arc::new(ScaleView {
            atoms: None,
            root: 0,
            metres_per_unit: 0.01,
            cell,
            off,
            near: cam.near,
            projection: cam.rel_to_clip(),
            size: [1920, HEIGHT_PX as u32],
            instances: Arc::default(),
            tiles: tiles.into(),
        })
    }

    fn views_of(&self, cam: &Camera) -> [View; 2] {
        let origin = |id: LayerId| self.sources.layer(id).map_or(DVec3::ZERO, |l| l.origin);
        [
            View::perspective(cam, HEIGHT_PX, origin(self.ground)),
            View::perspective(cam, HEIGHT_PX, origin(self.sculpture)),
        ]
    }

    /// One frame of both views at `distance`.
    fn frame(&mut self, distance: f64, pool: &Workers) -> [FrameReport; 2] {
        pool.begin_frame();
        let cam = self.camera(distance);
        let views = self.views_of(&cam);
        let [g, s] = &mut self.views;
        [
            g.frame(&self.sources, &views[0], pool),
            s.frame(&self.sources, &views[1], pool),
        ]
    }

    fn settled(&self) -> bool {
        self.views.iter().all(Refinement::settled)
    }

    /// Moves the camera to `distance` over `frames` frames (geometrically), then holds it until
    /// every request is answered and obsolete products are released.
    pub fn move_to(
        &mut self,
        name: &str,
        distance: f64,
        frames: u32,
        pace: Pace,
        pool: &Workers,
    ) -> Step {
        self.fly(name, distance, frames, pace, pool, &mut |_, _| true)
    }

    /// A live route may be interrupted by another camera command. Its current
    /// distance and queued work carry directly into the reversal.
    pub fn fly(
        &mut self,
        name: &str,
        distance: f64,
        frames: u32,
        pace: Pace,
        pool: &Workers,
        present: &mut dyn FnMut(&Self, Instant) -> bool,
    ) -> Step {
        let from = self.distance.max(1e-3);
        let to = distance.max(1e-3);
        let mut acc = Acc::default();
        let start = match pace {
            Pace::RealTimeFrom(start) => start,
            Pace::RealTime | Pace::Settled => Instant::now(),
        };
        let mut n = 0u32;
        let mut quiet = 0u64;
        loop {
            let d = if n < frames {
                from * (to / from).powf((n + 1) as f64 / frames as f64)
            } else {
                to
            };
            let reports = self.frame(d, pool);
            n += 1;
            let busy = reports.iter().any(|r| {
                !r.resident_now.is_empty() || !r.obsolete_now.is_empty() || r.submitted > 0
            });
            acc.add(&reports);
            self.distance = d;
            if !present(self, start + FRAME * n) {
                break;
            }
            self.wait(pace, start, n, pool, &mut acc);
            if n >= frames {
                quiet = if self.settled() && !busy {
                    quiet + 1
                } else {
                    0
                };
                if quiet > GRACE_FRAMES + 2 || n >= frames + SETTLE_LIMIT {
                    break;
                }
            }
        }
        acc.finish(name, n, self)
    }

    /// Raises the ground under the point looked at, then holds the camera until the edited tiles
    /// are replaced.
    pub fn edit(&mut self, name: &str, pace: Pace, pool: &Workers) -> Step {
        self.raise_ground();
        let d = self.distance;
        self.move_to(name, d, 0, pace, pool)
    }

    pub fn raise_ground(&mut self) {
        let local = self
            .sources
            .layer(self.ground)
            .map_or(self.target, |l| self.target - l.origin);
        let _ = self
            .sources
            .patch(self.ground, [local.x, local.y], 40.0, 12.0);
    }

    fn wait(&self, pace: Pace, start: Instant, n: u32, pool: &Workers, acc: &mut Acc) {
        match pace {
            Pace::RealTime | Pace::RealTimeFrom(_) => {
                let deadline = start + FRAME * n;
                let now = Instant::now();
                if now > deadline {
                    acc.late += 1;
                } else {
                    std::thread::sleep(deadline - now);
                }
            }
            Pace::Settled => {
                let until = Instant::now() + Duration::from_secs(10);
                while !pool.idle() && Instant::now() < until {
                    if pool.threads() == 0 {
                        pool.run_here();
                    } else {
                        std::thread::sleep(Duration::from_micros(200));
                    }
                }
            }
        }
    }

    /// Sizes of every product built so far.
    pub fn sizes(&self) -> Sizes {
        let mut s = Sizes::default();
        for v in &self.views {
            s.add(&v.stats.sizes);
        }
        s
    }

    /// The payload sizes in words.
    pub fn payload_line(&self) -> String {
        let s = self.sizes();
        let mib = |b: usize| b as f64 / (1024.0 * 1024.0);
        let vertex_source = s.vertices * std::mem::size_of::<crate::gpu::Vertex>();
        let vertex_packed = s.vertices * super::payload::VERTEX_BYTES;
        format!(
            "Payloads built: {} products, {} vertices, {} triangles. Vertices at {} bytes against {} uncompressed: {:.2} MiB against {:.2} MiB. Textures as BC7 and BC5, one byte a texel: {:.2} MiB against {:.2} MiB of RGBA8 and RG8. Everything as uploaded {:.2} MiB against {:.2} MiB uncompressed, {:.2} MiB in the encoded cache.",
            s.products,
            s.vertices,
            s.triangles,
            super::payload::VERTEX_BYTES,
            std::mem::size_of::<crate::gpu::Vertex>(),
            mib(vertex_packed),
            mib(vertex_source),
            mib(s.texture_blocks),
            mib(s.texture_source),
            mib(s.packed),
            mib(s.source),
            mib(s.encoded),
        )
    }

    /// The pool in words.
    pub fn pool_line(pool: &Workers) -> String {
        let st = pool.stats();
        format!(
            "Admitted pool: {} workers; {} jobs admitted (edits {}, coarse coverage {}, refinement {}), {} coalesced, {} cancelled, {} results dropped; {:.0} ms of building, decoding and staging off the view's thread.",
            pool.threads(),
            st.admitted,
            st.by_class[Class::Edit as usize],
            st.by_class[Class::Coarse as usize],
            st.by_class[Class::Refine as usize],
            st.coalesced,
            st.cancelled,
            st.dropped,
            pool.busy_ns() as f64 / 1e6,
        )
    }
}

#[derive(Default)]
struct Acc {
    work: Vec<u64>,
    became_resident: usize,
    became_obsolete: usize,
    obsolete_by_level: Vec<usize>,
    submitted: usize,
    cancelled: usize,
    stale: usize,
    late: u32,
}

impl Acc {
    fn add(&mut self, reports: &[FrameReport; 2]) {
        self.work.push(reports.iter().map(|r| r.work_ns).sum());
        for r in reports {
            self.became_resident += r.resident_now.len();
            self.became_obsolete += r.obsolete_now.len();
            for t in &r.obsolete_now {
                let l = t.level() as usize;
                if self.obsolete_by_level.len() <= l {
                    self.obsolete_by_level.resize(l + 1, 0);
                }
                self.obsolete_by_level[l] += 1;
            }
            self.submitted += r.submitted;
            self.cancelled += r.cancelled;
            self.stale += r.stale;
        }
    }

    fn finish(mut self, name: &str, frames: u32, scene: &Scene) -> Step {
        #[cfg(feature = "measure")]
        let refinement_ns = self.work.clone();
        self.work.sort_unstable();
        let at = |q: f64| -> u64 {
            if self.work.is_empty() {
                0
            } else {
                self.work[((self.work.len() - 1) as f64 * q).round() as usize]
            }
        };
        let work_ns = [at(0.5), at(0.95), at(1.0)];
        let over = self.work.iter().filter(|&&w| w > WORK_BUDGET_NS).count() as u32;
        let [g, s] = &scene.views;
        Step {
            name: name.to_owned(),
            frames,
            resident: [g.products.by_level(), s.products.by_level()],
            became_resident: self.became_resident,
            became_obsolete: self.became_obsolete,
            obsolete_by_level: self.obsolete_by_level,
            submitted: self.submitted,
            cancelled: self.cancelled,
            stale: self.stale,
            deepest: [g.selection().deepest, s.selection().deepest],
            work_ns,
            #[cfg(feature = "measure")]
            refinement_ns,
            over_budget: over,
            late: self.late,
            settled: scene.settled(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tileset::pool::Limits;

    #[test]
    fn overdue_frames_keep_their_original_deadlines() {
        let pool = Workers::start(Limits::default());
        let mut scene = Scene::open().unwrap();
        let start = Instant::now() - FRAME * 3;
        let mut deadlines = Vec::new();
        let step = scene.fly(
            "overdue",
            FAR,
            2,
            Pace::RealTimeFrom(start),
            &pool,
            &mut |_, deadline| {
                deadlines.push(deadline);
                deadlines.len() < 2
            },
        );
        assert_eq!(deadlines, [start + FRAME, start + FRAME * 2]);
        // The second callback interrupts the flight before its wait.
        assert_eq!(step.late, 1);
    }

    fn check_stage_coverage(scene: &Scene) {
        let view = scene.stage_view();
        let mut tiles = view.tiles.iter();
        for refinement in &scene.views {
            for draw in &refinement.selection().draws {
                let submitted = tiles.next().expect("each selected tile reaches Stage");
                let product = &refinement.products.get(draw.tile).unwrap().product;
                assert_eq!(
                    (submitted.layer, submitted.tile, submitted.revision),
                    (product.layer, draw.tile.bits(), product.revision)
                );
                assert_eq!(submitted.ranges, product.ranges_masked(draw.mask));
                let geometry = &submitted.geometry;
                assert_eq!(&*geometry.indices, product.indices.as_slice());
                assert_eq!(geometry.vertices as usize, product.vertices.len());
                let texture_words = if refinement.layer == scene.ground {
                    512
                } else {
                    0
                };
                assert_eq!(
                    geometry.words.len(),
                    product.vertices.len() * 3 + texture_words
                );
                let bytes = geometry.words.iter().flat_map(|word| word.to_le_bytes());
                let vertices = bytemuck::cast_slice::<_, u8>(&product.vertices)
                    .iter()
                    .copied();
                let maps = product
                    .textures
                    .iter()
                    .flat_map(|t| t.blocks.iter().copied());
                assert!(
                    bytes.eq(vertices.chain(maps)),
                    "staged bytes match this revision"
                );
            }
        }
        assert!(tiles.next().is_none());
    }

    /// The completion check: open coarse, zoom in, reverse, and see what becomes resident and
    /// obsolete; then the payload sizes.
    #[test]
    fn open_coarse_zoom_in_reverse_and_edit_on_the_admitted_pool() {
        let pool = Workers::start(Limits::default());
        let mut scene = Scene::open().unwrap();
        let ground = scene.sources.layer(scene.ground).unwrap().tileset.count();
        let sculpture = scene
            .sources
            .layer(scene.sculpture)
            .unwrap()
            .tileset
            .count();
        assert!(ground >= 85 && sculpture > 1, "{ground} {sculpture}");

        let open = scene.move_to("Opened the coarse scene", FAR, 1, Pace::Settled, &pool);
        assert!(open.settled, "{}", open.line());
        // Only the covering roots are needed from far away.
        assert_eq!(open.resident[0], vec![1], "{}", open.line());
        assert_eq!(open.resident[1], vec![1], "{}", open.line());
        check_stage_coverage(&scene);

        let zoom = scene.move_to("Zoomed in", NEAR, MOVE_FRAMES, Pace::Settled, &pool);
        assert!(zoom.settled, "{}", zoom.line());
        assert!(zoom.deepest[0] >= 3, "{}", zoom.line());
        assert!(zoom.became_resident > 4, "{}", zoom.line());
        // Not every tile: only the visible ones near the point and their ancestors.
        let kept: usize = zoom.resident[0].iter().sum();
        assert!(kept < ground, "{}", zoom.line());
        // Nothing is released and asked for again (a decode from the encoded cache without a
        // build), so the step comes to rest after the grace instead of running to its limit.
        for v in &scene.views {
            assert!(
                v.stats.decoded <= v.stats.built,
                "{:?} {}",
                v.stats,
                zoom.line()
            );
        }
        assert!(zoom.frames < MOVE_FRAMES + SETTLE_LIMIT, "{}", zoom.line());
        check_stage_coverage(&scene);

        let back = scene.move_to("Reversed direction", FAR, MOVE_FRAMES, Pace::Settled, &pool);
        assert!(back.settled, "{}", back.line());
        assert!(back.became_obsolete > 0, "{}", back.line());
        assert!(back.obsolete_by_level.len() >= 3, "{}", back.line());
        assert_eq!(back.resident[0], vec![1], "{}", back.line());
        assert_eq!(back.deepest, [0, 0]);
        check_stage_coverage(&scene);

        // An edit seen from close up: the touched tiles are made again at edit priority and the
        // old products stay drawn until then.
        scene.move_to("Zoomed in", NEAR, MOVE_FRAMES, Pace::Settled, &pool);
        let edit = scene.edit("Edited the ground", Pace::Settled, &pool);
        assert!(edit.settled, "{}", edit.line());
        assert!(edit.became_resident > 0, "{}", edit.line());
        check_stage_coverage(&scene);
        assert!(pool.stats().by_class[Class::Edit as usize] > 0);
        let layer = scene.sources.layer(scene.ground).unwrap();
        for t in scene.views[0].products.tiles() {
            let rev = scene.views[0].products.revision(t).unwrap();
            if scene.views[0].selection().draws_tile(t) {
                assert!(layer.current(t, rev));
            }
        }

        // Payloads: at most 16 bytes a vertex, block-compressed textures, smaller than the source.
        let s = scene.sizes();
        assert!(s.products > 0);
        assert!(s.texture_blocks > 0 && s.texture_blocks * 2 < s.texture_source);
        assert!(s.packed * 2 < s.source, "{}", scene.payload_line());
        assert!(s.encoded < s.source, "{}", scene.payload_line());
        // Building and decoding ran on the pool's threads, not the view's.
        assert!(pool.busy_ns() > 0);
        assert!(pool.stats().admitted > 0);
        let stats = pool.stats();
        assert!(stats.pool_decodes > 0 && stats.pool_uploads > 0);
        assert!(stats.peak_running <= pool.limits().workers);
        assert!((1..=pool.limits().upload_bytes_per_frame).contains(&stats.peak_upload_bytes));
    }
}
