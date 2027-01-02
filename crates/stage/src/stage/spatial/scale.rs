use super::{Stage, WorldBuffers, WorldLayerGpu, memory};
use crate::gpu::world::OpaquePass;
use crate::gpu::{CopyRegion, FrameEncoder, GpuResult};
use crate::host::Host;
use crate::scene::table::Table;
use crate::scene::types::SurfaceGpu;
use lince_wire::gpu::slots;
use lince_wire::scale::{AtomCloud, ScaleDeadline, ScaleRun, ScaleView, atom_radius};
use lince_world::camera::Camera;
use lince_world::gpu::{DrawIndexed, ObjectGpu, Vertex};
use lince_world::math::{DVec3, Vec3};
use lince_world::shaders::ATOMS_PER_INSTANCE;
use lince_world::world::{Light, Material, ViewParams, World};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

pub(super) const CAP: [u64; 4] = [300000, 1048576, 16384, 2];

#[derive(Clone, Default)]
enum SurfaceSource {
    #[default]
    Empty,
    Meshes(Weak<[lince_wire::scale::ScaleInstance]>),
    View(Weak<ScaleView>),
}

impl SurfaceSource {
    fn of(view: &Arc<ScaleView>) -> Self {
        if view.atoms.is_none() && view.tiles.is_empty() {
            Self::Meshes(Arc::downgrade(&view.instances))
        } else {
            Self::View(Arc::downgrade(view))
        }
    }

    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Meshes(a), Self::Meshes(b)) => a.ptr_eq(b),
            (Self::View(a), Self::View(b)) => a.ptr_eq(b),
            _ => false,
        }
    }
}

#[derive(Default)]
pub(crate) struct Layers {
    pub(super) floors: HashMap<usize, Arc<lince_wire::scale::WorkspaceSurface>>,
    pub(super) observers: HashMap<usize, Arc<[lince_wire::scale::SurfaceObserver]>>,
    pub(super) secondary: HashMap<u32, Arc<lince_wire::scale::WorkspaceSurface>>,
    pub(super) reported: HashMap<u32, lince_wire::scale::SurfacePose>,
    pub(super) bytes: u64,
    pub(super) allocations: u64,
    uploaded: Vec<(u64, usize)>,
    recorded_bytes: usize,
    run_count: usize,
    run_damage: Vec<(crate::shell::placements::Row, crate::geom::Rect)>,
    lighting: Option<Box<World>>,
    pub(crate) views: HashMap<u32, Entry>,
    pub(super) gpu: Option<WorldBuffers>,
    pub(super) wait: Option<memory::Wait>,
    batch: Batch,
    atoms: Option<Arc<[[u32; 2]]>>,
    recorded_atoms: Option<Arc<[[u32; 2]]>>,
    submitted_surface: SurfaceSource,
    recorded_surface: SurfaceSource,
    prepared_surface: SurfaceSource,
    submitted_pages: Arc<[MapPage]>,
    recorded_pages: Arc<[MapPage]>,
}

pub(crate) struct Entry {
    pub(super) target_bytes: u64,
    pub(super) layer: Option<WorldLayerGpu>,
    pub(super) wait: Option<memory::Wait>,
    target: Arc<ScaleView>,
    timing: Option<Arc<ScaleDeadline>>,
    run: Option<Box<Run>>,
    submitted: Option<Arc<ScaleView>>,
    submitted_atom_indices: u64,
    recorded_atom_indices: u64,
    recording: Option<u64>,
    serial: u64,
    frames: u64,
    dirty: bool,
}

#[derive(Default)]
struct Run {
    counters: Arc<ScaleRun>,
    output: Option<usize>,
    drawn: usize,
    submitted: u32,
    gpu: Vec<u64>,
    pending: Vec<(u64, u64)>,
    previous: Option<u64>,
    camera: u32,
    held: Option<u64>,
}

impl Run {
    fn valid(c: &ScaleRun, view: &ScaleView) -> bool {
        let Some(orbit) = &c.orbit else {
            return c.frames > 0 && !view.instances.is_empty();
        };
        let Some(cloud) = &view.atoms else {
            return false;
        };
        (1..=600).contains(&c.frames)
            && c.budget_ns != 0
            && orbit.cameras.len() == c.frames as usize
            && orbit.cameras.iter().all(|v| {
                v.size == view.size
                    && v.instances.is_empty()
                    && v.tiles.is_empty()
                    && v.atoms
                        .as_ref()
                        .is_some_and(|a| Arc::ptr_eq(&a.rows, &cloud.rows))
            })
    }

    fn more(&self) -> bool {
        let c = &self.counters;
        match &c.orbit {
            Some(o) => self.camera < c.frames && !o.cancelled.load(Ordering::Acquire),
            None => self.submitted < c.frames.min(600),
        }
    }

    fn orbit_due(&self, o: usize) -> bool {
        self.output.is_none_or(|p| p == o) && self.counters.orbit.is_some() && self.more()
    }

    fn prepare(&mut self, target: &mut Arc<ScaleView>, serial: u64, now: Instant) -> bool {
        let c = &self.counters;
        let Some(orbit) = &c.orbit else { return true };
        self.held = None;
        if orbit.cancelled.load(Ordering::Acquire) {
            return false;
        }
        let elapsed = now.saturating_duration_since(orbit.start).as_nanos();
        let index = (elapsed / u128::from(c.budget_ns)).min(u128::from(c.frames - 1)) as u32;
        if index < orbit.current.load(Ordering::Acquire) {
            self.held = Some(serial);
            return false;
        }
        self.camera = index + 1;
        *target = orbit.cameras[index as usize].clone();
        true
    }

    fn score(&self, timing: &ScaleDeadline, now: Instant) {
        let c = &self.counters;
        let Some(orbit) = &c.orbit else { return };
        let elapsed = now.saturating_duration_since(orbit.start);
        if orbit.current.fetch_max(self.camera, Ordering::AcqRel) < self.camera
            && !orbit.cancelled.load(Ordering::Acquire)
            && elapsed <= Duration::from_nanos(c.budget_ns).saturating_mul(self.camera)
        {
            timing.on_time.fetch_add(1, Ordering::Release);
        }
    }

    fn commit(&mut self, serial: u64, latch: u64, expected: usize) {
        let c = &self.counters;
        self.submitted += 1;
        self.gpu.push(serial);
        self.pending.push((serial, latch));
        c.drawn_instances
            .fetch_add(self.drawn as u64, Ordering::Relaxed);
        if self.drawn != expected {
            c.incomplete_draws.fetch_add(1, Ordering::Relaxed);
        }
        c.submitted.fetch_add(1, Ordering::Release);
    }
}

impl Layers {
    pub(crate) fn completed(&mut self, serial: u64, ns: Option<u32>) {
        if self.run_count == 0 {
            return;
        }
        for run in self.views.values_mut().filter_map(|e| e.run.as_mut()) {
            let Some(i) = run.gpu.iter().position(|&s| s == serial) else {
                continue;
            };
            run.gpu.swap_remove(i);
            if let Some(ns) = ns {
                let c = &run.counters;
                let ns = u64::from(ns);
                c.max_gpu_ns.fetch_max(ns, Ordering::Relaxed);
                if ns > c.budget_ns {
                    c.gpu_over_budget.fetch_add(1, Ordering::Relaxed);
                }
                c.gpu_frames.fetch_add(1, Ordering::Release);
            }
        }
    }

    pub(crate) fn presented(&mut self, serial: u64, ts: u64, late: Option<bool>, period: u64) {
        if self.run_count == 0 {
            return;
        }
        for run in self.views.values_mut().filter_map(|e| e.run.as_mut()) {
            let Some(i) = run.pending.iter().position(|&(s, _)| s == serial) else {
                continue;
            };
            let (_, latch) = run.pending.swap_remove(i);
            let c = &run.counters;
            if late.is_none() || ts < latch {
                c.unknown.fetch_add(1, Ordering::Relaxed);
            } else if late == Some(true) {
                c.late.fetch_add(1, Ordering::Relaxed);
            }
            let ns = ts.saturating_sub(latch);
            c.max_frame_ns.fetch_max(ns, Ordering::Relaxed);
            if ns > c.budget_ns {
                c.over_budget.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(last) = run.previous.replace(ts) {
                let interval = ts.saturating_sub(last);
                c.max_interval_ns.fetch_max(interval, Ordering::Relaxed);
                if interval == 0 || period == 0 {
                    c.unknown.fetch_add(1, Ordering::Relaxed);
                } else {
                    let periods = interval.saturating_add(period / 2) / period;
                    c.missed_intervals
                        .fetch_add(periods.saturating_sub(1), Ordering::Relaxed);
                }
            }
            c.presented.fetch_add(1, Ordering::Release);
        }
    }
}

impl<H: Host> Stage<H> {
    pub(crate) fn bind_scale_runs(&mut self, o: usize) {
        if self.spatial.scale.run_count == 0 {
            return;
        }
        for (&slot, e) in &mut self.spatial.scale.views {
            let Some(run) = &mut e.run else { continue };
            if run.output.is_some() {
                continue;
            }
            let mut chunks = Vec::new();
            crate::stage::images::chunks_naming(
                &mut self.surfaces.images.chunks,
                &self.items,
                slot,
                &mut chunks,
            );
            let pl = &self.shell.placements;
            if chunks.into_iter().any(|(row, bounds)| {
                if pl.hidden(row) {
                    return false;
                }
                let world = crate::stage::owner_world_rect(pl, row, &bounds);
                self.outputs[o].views.iter().any(|&v| {
                    let view = &self.shell.views[v as usize];
                    view.workspace == pl.workspace[row as usize]
                        && !view
                            .device_rect(&world, 0)
                            .intersect(&view.target)
                            .is_empty()
                })
            }) {
                run.output = Some(o);
            }
        }
    }

    pub(crate) fn scale_flipped(&mut self, o: usize, serial: u64, discarded: bool) {
        if self.spatial.scale.run_count == 0 {
            return;
        }
        let mut damage = std::mem::take(&mut self.spatial.scale.run_damage);
        for (&slot, e) in &mut self.spatial.scale.views {
            let Some(run) = &mut e.run else { continue };
            if run.output != Some(o) || (e.serial != serial && run.held != Some(serial)) {
                continue;
            }
            if discarded && let Some(i) = run.pending.iter().position(|&(s, _)| s == serial) {
                run.pending.swap_remove(i);
                run.counters.discarded.fetch_add(1, Ordering::Release);
            }
            if run.more() {
                e.dirty = true;
                crate::stage::images::chunks_naming(
                    &mut self.surfaces.images.chunks,
                    &self.items,
                    slot,
                    &mut damage,
                );
            }
        }
        for (row, bounds) in damage.drain(..) {
            if !self.shell.placements.hidden(row) {
                self.damage_row(row, &bounds);
            }
        }
        self.spatial.scale.run_damage = damage;
    }
}

impl Layers {
    pub(crate) fn has_buffers(&self) -> bool {
        self.gpu.is_some()
    }

    pub(crate) fn first_upload(&self) -> bool {
        (self.gpu.is_some() || self.wait.is_some())
            && self.views.values().any(|e| {
                e.dirty
                    && e.submitted.is_none()
                    && e.run.is_none()
                    && (e.layer.is_some() || e.wait.is_some())
            })
    }

    pub(super) fn needs_pass(&self, o: usize) -> bool {
        self.gpu.is_some()
            && self.views.values().any(|e| {
                e.dirty
                    && e.layer.is_some()
                    && e.run.as_ref().and_then(|r| r.output).is_none_or(|p| p == o)
            })
    }

    pub(crate) fn orbit_phase(&self, o: usize, period: u64) -> Option<u64> {
        if self.run_count == 0 || self.gpu.is_none() || period == 0 {
            return None;
        }
        self.views
            .values()
            .filter_map(|e| {
                if !e.dirty || e.layer.is_none() || e.timing.is_none() || e.target.atoms.is_none() {
                    return None;
                }
                let r = e.run.as_ref()?;
                if !r.orbit_due(o) || r.counters.budget_ns != period {
                    return None;
                }
                let orbit = r.counters.orbit.as_ref()?;
                Some((orbit.start.elapsed().as_nanos() % u128::from(period)) as u64)
            })
            .max()
    }

    pub(crate) fn committed(&mut self, serial: u64, latch: u64) {
        self.submitted_surface = std::mem::take(&mut self.recorded_surface);
        self.submitted_pages = std::mem::take(&mut self.recorded_pages);
        self.atoms = self.recorded_atoms.take();
        if self.recorded_bytes != 0 {
            if self.uploaded.len() == 4096 {
                self.uploaded.drain(..1024);
            }
            self.uploaded.push((serial, self.recorded_bytes));
            self.recorded_bytes = 0;
        }
        for e in self.views.values_mut() {
            if e.recording.take() == Some(serial) {
                e.dirty = false;
                e.submitted = Some(e.target.clone());
                e.submitted_atom_indices = e.recorded_atom_indices;
                e.serial = serial;
                e.frames += 1;
                if let Some(atoms) = &e.target.atoms {
                    let _ = atoms.submitted.set(serial);
                }
                if let Some(run) = &mut e.run {
                    let expected = e
                        .target
                        .atoms
                        .as_ref()
                        .map_or_else(|| e.target.instances.len(), |a| a.rows.len());
                    run.commit(serial, latch, expected);
                    if run.counters.orbit.is_some()
                        && let Some(t) = &e.timing
                    {
                        if run.drawn == expected {
                            run.score(t, Instant::now());
                        }
                        continue;
                    }
                }
                if let Some(t) = e.timing.take()
                    && std::time::Instant::now() <= t.deadline
                    && !t.counted.swap(true, Ordering::AcqRel)
                {
                    t.on_time.fetch_add(1, Ordering::Release);
                }
            }
        }
    }
}

impl<H: Host> Stage<H> {
    pub fn submitted_atoms(&self) -> impl Iterator<Item = (u32, u32, u64, u64)> {
        let bytes = self.spatial.scale.gpu.as_ref().map_or(0, |g| {
            [
                &g.vertices,
                &g.indices,
                &g.objects,
                &g.materials,
                &g.holes,
                &g.instances,
            ]
            .iter()
            .map(|b| b.allocation_bytes)
            .sum()
        });
        self.spatial
            .scale
            .views
            .iter()
            .filter_map(move |(&slot, entry)| {
                let a = entry.submitted.as_ref()?.atoms.as_ref()?;
                Some((slot, a.positioned, entry.submitted_atom_indices, bytes))
            })
    }

    pub fn tile_uploads(&self) -> &[(u64, usize)] {
        &self.spatial.scale.uploaded
    }

    pub fn submitted_scale_views(&self) -> impl Iterator<Item = (u32, u64, u64, &ScaleView)> {
        self.spatial
            .scale
            .views
            .iter()
            .filter_map(|(&slot, e)| Some((slot, e.serial, e.frames, e.submitted.as_deref()?)))
    }

    pub(crate) fn show_scale_view(
        &mut self,
        slot: u32,
        view: Arc<ScaleView>,
        timing: Option<Arc<ScaleDeadline>>,
    ) {
        let size = view.size;
        let replay = timing.as_ref().and_then(|t| t.run.as_ref());
        let valid = replay.is_some_and(|c| Run::valid(c, &view));
        if !(slots::SURFACE..slots::SURFACE_END).contains(&slot)
            || size.iter().any(|&x| !(1..=4096).contains(&x))
            || view.instances.len() > CAP[2] as usize
            || !(view.metres_per_unit.is_finite() && view.metres_per_unit > 0.)
            || (!valid && replay.is_some_and(|c| c.orbit.is_some()))
        {
            self.counters.requests_ignored += 1;
            return;
        }
        if self
            .spatial
            .scale
            .views
            .get(&slot)
            .is_some_and(|e| e.target.size != size)
        {
            self.hide_scale_view(slot);
        }
        self.gfx.want_world_pipelines();
        let layers = &mut self.spatial.scale;
        if !layers.views.contains_key(&slot) {
            self.tables.surfaces.write(slot, SurfaceGpu::default());
        }
        let e = layers.views.entry(slot).or_insert_with(|| Entry {
            target_bytes: 0,
            layer: None,
            wait: None,
            target: view.clone(),
            submitted: None,
            submitted_atom_indices: 0,
            recorded_atom_indices: 0,
            timing: None,
            run: None,
            recording: None,
            serial: 0,
            frames: 0,
            dirty: true,
        });
        if timing.is_none() && e.run.is_none() && Arc::ptr_eq(&view, &e.target) && !e.dirty {
            return;
        }
        e.target = view;
        layers.run_count -= usize::from(e.run.is_some());
        e.run = replay.filter(|_| valid).map(|counters| {
            Box::new(Run {
                counters: counters.clone(),
                gpu: Vec::with_capacity(1),
                pending: Vec::with_capacity(1),
                ..Run::default()
            })
        });
        layers.run_count += usize::from(e.run.is_some());
        e.timing = timing;
        e.dirty = true;
        if matches!(self.gfx, crate::stage::gfx::Gfx::Vulkan(_)) {
            let memory = &mut self.spatial.memory;
            let now = crate::time::now_ns();
            if layers.gpu.is_none() && layers.wait.is_none() {
                memory.want_ring();
                layers.wait = Some(memory.ask(memory::Job::World(CAP), now));
            }
            if e.layer.is_none() && e.wait.is_none() {
                e.wait = Some(memory.ask(memory::Job::Layer(size), now));
            }
            if !memory::worker_on() {
                self.make_queued_now();
            }
        }
        self.damage_image_slot(slot);
    }

    pub(super) fn damage_new_scale_layers(&mut self) {
        if self.spatial.scale.gpu.is_none() {
            return;
        }
        for s in &mut self.spatial.views {
            if self.spatial.scale.floors.contains_key(&s.world) {
                s.layer_shows = None;
                s.over_shows = None;
                let output = self.shell.views[s.view as usize].output as usize;
                self.outputs[output].damage.add_full();
                self.outputs[output].dirty = true;
            }
        }
        let mut damage = Vec::new();
        for (&slot, e) in &self.spatial.scale.views {
            if e.layer.is_some() && e.submitted.is_none() {
                damage.push(slot);
            }
        }
        for slot in damage {
            self.damage_image_slot(slot);
        }
    }

    pub(crate) fn hide_scale_view(&mut self, slot: u32) {
        let Some(e) = self.spatial.scale.views.remove(&slot) else {
            return;
        };
        self.spatial.scale.run_count -= usize::from(e.run.is_some());
        if e.target.atoms.is_some() {
            self.spatial.scale.atoms = None;
            self.spatial.scale.recorded_atoms = None;
        }
        self.tables.surfaces.write(slot, SurfaceGpu::default());
        if let Some(layer) = e.layer {
            if let crate::stage::gfx::Gfx::Vulkan(vk) = &mut self.gfx {
                for tex in [layer.tex_colour, layer.tex_depth, layer.tex_over] {
                    vk.bindings.textures.drop_texture(tex, self.serial);
                }
            }
            self.spatial.retired.push((self.serial, Box::new(layer)));
        }
        if self.spatial.scale.views.is_empty() && self.spatial.scale.floors.is_empty() {
            let old = std::mem::take(&mut self.spatial.scale);
            if let Some(gpu) = old.gpu {
                self.spatial.retired.push((self.serial, Box::new(gpu)));
            }
        }
        self.damage_image_slot(slot);
    }
}

#[derive(Clone)]
struct MapPage {
    start: usize,
    pixels: Arc<[u32]>,
}

impl MapPage {
    fn end(&self) -> usize {
        self.start + self.pixels.len().div_ceil(7)
    }
}

#[derive(Default)]
struct Batch {
    atom_layout: Option<AtomLayout>,
    vertices: Vec<Vertex>,
    pages: Vec<MapPage>,
    packed: Vec<u32>,
    short: Vec<u16>,
    indices: Vec<u32>,
    objects: Vec<ObjectGpu>,
    commands: Vec<DrawIndexed>,
    opaque: u32,
    texel_offsets: HashMap<usize, u32>,
    vertex_offsets: HashMap<usize, (i32, usize)>,
    index_offsets: HashMap<usize, (u32, u32)>,
}

const ATOM_TAG: u32 = 1 << 29;
const ATOM_QUAD: [u16; 6] = [0, 1, 2, 0, 2, 3];

struct AtomLayout {
    rows: Weak<[[u32; 2]]>,
    bands: Option<AtomBands>,
}

struct AtomBands {
    width: usize,
    complete: usize,
    min_gap: u32,
    max_radius: f32,
}

impl AtomBands {
    fn scan(rows: &[[u32; 2]]) -> Option<Self> {
        let y0 = rows.first()?[0] >> 16;
        let width = rows.iter().position(|r| r[0] >> 16 != y0)?;
        let block = width * ATOMS_PER_INSTANCE as usize;
        if width < 2 || rows.len() < block {
            return None;
        }
        let complete = rows.len() / block * block;
        let mut min_gap = u32::MAX;
        let mut max_radius = 0_f32;
        for sites in rows[..complete].chunks_exact(block) {
            let mut ys = [0; ATOMS_PER_INSTANCE as usize];
            for (y, band) in ys.iter_mut().zip(sites.chunks_exact(width)) {
                *y = band[0][0] >> 16;
                for &[xy, data] in band {
                    if xy >> 16 != *y {
                        return None;
                    }
                    max_radius = max_radius.max(atom_radius((data >> 16) as u8));
                }
            }
            ys.sort_unstable();
            for pair in ys.windows(2) {
                min_gap = min_gap.min(pair[1] - pair[0]);
            }
            if min_gap == 0 {
                return None;
            }
        }
        Some(Self {
            width,
            complete,
            min_gap,
            max_radius,
        })
    }

    fn disjoint(&self, view: &ScaleView, atoms: &AtomCloud, cell_y: i32, origin_y: f32) -> bool {
        let m = &view.projection;
        let sy = m[1][1].abs();
        if [m[0][3], m[1][3], m[2][3], m[3][3]] != [0., 0., 0., 1.]
            || m[0][1] != 0.
            || m[2][1] != 0.
            || !(sy * sy).is_normal()
            || !m
                .iter()
                .flatten()
                .chain(&atoms.origin)
                .chain(&atoms.extent)
                .chain(&view.off)
                .all(|v| v.abs() <= f32::EPSILON.recip())
        {
            return false;
        }
        let Some(delta) = cell_y.checked_sub(view.cell[1]) else {
            return false;
        };
        let extent = f64::from(atoms.extent[1]);
        let half_height = 0.5 * f64::from(view.size[1]);
        let gap = extent * f64::from(self.min_gap) / 65535. - 2. * f64::from(self.max_radius);
        let magnitude = f64::from(delta).abs() * lince_world::coords::CELL
            + f64::from(origin_y.abs())
            + extent
            + f64::from(view.off[1].abs())
            + f64::from(self.max_radius);
        let clip_bound = 1. + f64::from(m[3][1].abs()) + f64::from(sy) * magnitude;
        let rounding = 32. * f64::from(f32::EPSILON) * clip_bound * half_height;
        gap * f64::from(sy) * half_height > 0.25 + rounding
    }
}

impl Batch {
    fn atom_quads(&mut self, rows: u32) {
        const { assert!(ATOMS_PER_INSTANCE > 0 && ATOMS_PER_INSTANCE <= 65536 / 4) };
        for i in 0..rows.min(ATOMS_PER_INSTANCE) {
            self.short
                .extend(ATOM_QUAD.map(|corner| (4 * i) as u16 + corner));
        }
        let groups = rows / ATOMS_PER_INSTANCE;
        let tail = rows % ATOMS_PER_INSTANCE;
        for (quads, instances, first) in [(ATOMS_PER_INSTANCE, groups, 0), (tail, 1, groups)] {
            if instances != 0 && quads != 0 {
                self.commands.push(DrawIndexed {
                    index_count: 6 * quads,
                    instance_count: instances,
                    first_index: 0,
                    vertex_offset: 0,
                    first_instance: ATOM_TAG + first,
                });
            }
        }
        self.opaque = self.commands.len() as u32;
    }

    fn drawn_atoms(&self) -> usize {
        let mut rows = 0usize;
        for cmd in &self.commands {
            let quads = cmd.index_count / 6;
            let Some(first) = cmd.first_instance.checked_sub(ATOM_TAG) else {
                return 0;
            };
            if cmd.first_index != 0
                || cmd.vertex_offset != 0
                || cmd.index_count as usize > self.short.len()
                || cmd.index_count % 6 != 0
                || quads == 0
                || quads > ATOMS_PER_INSTANCE
                || cmd.instance_count == 0
                || (quads < ATOMS_PER_INSTANCE && cmd.instance_count != 1)
                || first as usize * ATOMS_PER_INSTANCE as usize != rows
            {
                return 0;
            }
            rows += quads as usize * cmd.instance_count as usize;
        }
        rows
    }

    fn prepare(&mut self, view: &ScaleView) -> bool {
        self.pack(view, false)
    }

    fn geometry_start(&self) -> usize {
        self.pages.last().map_or(0, MapPage::end)
    }

    fn changed_pages<'a>(&'a self, previous: &'a [MapPage]) -> impl Iterator<Item = &'a MapPage> {
        self.pages.iter().enumerate().filter_map(|(i, page)| {
            previous
                .get(i)
                .is_none_or(|old| {
                    old.start != page.start || !Arc::ptr_eq(&old.pixels, &page.pixels)
                })
                .then_some(page)
        })
    }

    fn pack(&mut self, view: &ScaleView, separate_pages: bool) -> bool {
        self.vertices.clear();
        self.pages.clear();
        self.packed.clear();
        self.short.clear();
        self.indices.clear();
        self.objects.clear();
        self.commands.clear();
        self.texel_offsets.clear();
        self.vertex_offsets.clear();
        self.index_offsets.clear();
        self.opaque = 0;
        if let Some(a) = &view.atoms {
            if a.rows.len() > 1_000_000 || !view.instances.is_empty() || !view.tiles.is_empty() {
                return false;
            }
            let (cell, [x, y, z]) =
                lince_world::coords::split3(Vec3::from_array(a.origin).as_dvec3());
            let [w, h, d] = a.extent;
            if self
                .atom_layout
                .as_ref()
                .is_none_or(|old| !std::ptr::eq(old.rows.as_ptr(), Arc::as_ptr(&a.rows)))
            {
                self.atom_layout = Some(AtomLayout {
                    rows: Arc::downgrade(&a.rows),
                    bands: AtomBands::scan(&a.rows),
                });
            }
            let (width, complete) = self
                .atom_layout
                .as_ref()
                .and_then(|layout| layout.bands.as_ref())
                .filter(|bands| bands.disjoint(view, a, cell[1], y))
                .map_or((1., 0.), |b| (b.width as f32, b.complete as f32));
            self.objects.push(ObjectGpu {
                model: [
                    w,
                    a.selected.start as f32,
                    a.selected.end as f32,
                    x,
                    width,
                    h,
                    complete,
                    y,
                    0.,
                    0.,
                    d,
                    z,
                ],
                cell,
                material_flags: lince_world::gpu::object_flags::ATOMS,
                lights: 0xffffff00,
                tint: u32::MAX,
            });
            self.atom_quads(a.rows.len() as u32);
            return true;
        }
        if !view.tiles.is_empty() {
            if !view.instances.is_empty() || view.tiles.len() > CAP[2] as usize {
                return false;
            }
            let short = view.tiles.iter().all(|t| t.geometry.vertices <= 65536);
            for tile in view.tiles.iter() {
                let m = &tile.geometry;
                let n = m.vertices as usize * 3;
                let Some(extra) = m.words.len().checked_sub(n) else {
                    return false;
                };
                if !matches!(extra, 0 | 512)
                    || (self.packed.len() + m.words.len() + 2) * 4
                        > CAP[0] as usize * size_of::<Vertex>()
                    || self.indices.len() + self.short.len() + m.indices.len() > CAP[1] as usize
                    || m.indices.iter().any(|&i| i >= m.vertices)
                {
                    return false;
                }
                let vertex_offset = (self.packed.len() / 3) as i32;
                let texture = if extra == 0 {
                    -1.
                } else {
                    (self.packed.len() + n) as f32
                };
                self.packed.extend_from_slice(&m.words);
                self.packed.resize(self.packed.len().div_ceil(3) * 3, 0);
                let first = (self.indices.len() + self.short.len()) as u32;
                if short {
                    self.short.extend(m.indices.iter().map(|&i| i as u16));
                } else {
                    self.indices.extend_from_slice(&m.indices);
                }
                for range in &tile.ranges {
                    if range.is_empty() {
                        continue;
                    }
                    if range.end > m.indices.len() as u32 {
                        return false;
                    }
                    self.commands.push(DrawIndexed {
                        index_count: range.end - range.start,
                        instance_count: 1,
                        first_index: first + range.start,
                        vertex_offset,
                        first_instance: self.objects.len() as u32,
                    });
                }
                let [x, y, z] = tile.extent;
                let [a, b, c] = tile.off;
                self.objects.push(ObjectGpu {
                    model: [x, texture, 0., a, 0., y, 0., b, 0., 0., z, c],
                    cell: tile.cell,
                    material_flags: lince_world::gpu::object_flags::PACKED_TILE,
                    lights: 0xffffff00,
                    tint: 0xffc8b2ff,
                });
            }
            if self.short.len() % 2 != 0 {
                self.short.push(0);
            }
            self.opaque = self.commands.len() as u32;
            return true;
        }
        for transparent in [false, true] {
            for instance in view
                .instances
                .iter()
                .filter(|i| (i.tint >> 24 < 255) == transparent)
            {
                if !transparent {
                    self.opaque += 1;
                }
                let m = &instance.mesh;
                let (vertex_offset, count) = *self
                    .vertex_offsets
                    .entry(m.vertices.as_ptr() as usize)
                    .or_insert_with(|| {
                        let start = self.vertices.len();
                        if m.vertices.len() <= CAP[0] as usize - start {
                            self.vertices.extend_from_slice(&m.vertices);
                        }
                        (start as i32, self.vertices.len() - start)
                    });
                if count == 0 || count != m.vertices.len() {
                    return false;
                }
                let (first_index, max) = *self
                    .index_offsets
                    .entry(m.indices.as_ptr() as usize)
                    .or_insert_with(|| {
                        let start = self.indices.len();
                        if m.indices.len() > CAP[1] as usize - start {
                            return (0, u32::MAX);
                        }
                        self.indices.extend_from_slice(&m.indices);
                        (
                            start as u32,
                            m.indices.iter().copied().max().unwrap_or(u32::MAX),
                        )
                    });
                if max as usize >= count {
                    return false;
                }
                self.commands.push(DrawIndexed {
                    index_count: m.indices.len() as u32,
                    instance_count: 1,
                    first_index,
                    vertex_offset,
                    first_instance: self.objects.len() as u32,
                });
                let mut flags = u32::from(instance.unlit);
                let mut lights = 0xffffff00;
                if !instance.texels.is_empty() {
                    let len = instance.texels.len();
                    let code: u32 = match len {
                        37636 | 9604 | 2500 | 676 => (4 << 29) | ((len.isqrt() as u32) << 21),
                        1024 => 3 << 29,
                        4096 => 2 << 29,
                        16384 => 1 << 29,
                        65536 => 0,
                        513 | 2049 | 8193 | 32769 | 131073 => {
                            (5 << 29) | (((len * 2).ilog2() / 2) << 24)
                        }
                        598 | 1622 | 5718 | 22102 | 87638 => {
                            (7 << 29) | ((((len - 256) * 4).ilog2() / 2) << 24)
                        }
                        n if transparent && n % 384 == 0 && n <= 1016 * 48 => {
                            (6 << 29) | (((n / 384) as u32) << 22)
                        }
                        _ => return false,
                    };
                    if !instance.unlit || transparent != (code >> 29 == 6) {
                        return false;
                    }
                    flags |= lince_world::gpu::object_flags::SURFACE_MAP;
                    let key = instance.texels.as_ptr() as usize;
                    if let Some(&base) = self.texel_offsets.get(&key) {
                        lights = base;
                    } else if separate_pages {
                        let start = self.geometry_start();
                        let page = MapPage {
                            start,
                            pixels: instance.texels.clone(),
                        };
                        if page.end() + self.vertices.len() > CAP[0] as usize {
                            return false;
                        }
                        self.pages.push(page);
                        lights = (start * 7) as u32 | code;
                        self.texel_offsets.insert(key, lights);
                    } else {
                        let start = self.vertices.len();
                        let end = start + instance.texels.len().div_ceil(7);
                        if end > CAP[0] as usize {
                            return false;
                        }
                        self.vertices.resize(end, Vertex::default());
                        let data: &mut [u32] =
                            bytemuck::cast_slice_mut(&mut self.vertices[start..]);
                        data[..instance.texels.len()].copy_from_slice(&instance.texels);
                        lights = (start * 7) as u32 | code;
                        self.texel_offsets.insert(key, lights);
                    }
                }
                self.objects.push(ObjectGpu {
                    model: instance.model,
                    cell: instance.cell,
                    material_flags: flags
                        | if transparent {
                            lince_world::gpu::object_flags::TRANSLUCENT
                        } else {
                            0
                        },
                    lights,
                    tint: instance.tint,
                });
            }
        }
        let prefix = self.geometry_start();
        if prefix != 0 {
            if prefix + self.vertices.len() > CAP[0] as usize {
                return false;
            }
            for cmd in &mut self.commands {
                cmd.vertex_offset += prefix as i32;
            }
        }
        true
    }
}

fn align_surface(
    view: &ScaleView,
    pose: &lince_wire::scale::SurfacePose,
    camera: Camera,
) -> ([[f32; 4]; 4], [f32; 3]) {
    let mut projection = view.projection;
    let mut offset = view.off;
    let unit = 100. * view.metres_per_unit;
    projection[3][2] = (f64::from(camera.near) / unit).max(1e-38) as f32;
    if view.projection[2][3] == -1. && view.projection[1][1] < 0. {
        let basis = lince_world::math::Quat::from_array(pose.rotation).normalize();
        let delta = basis
            .conjugate()
            .rotate_d(camera.pos - DVec3::from_array(pose.position))
            / unit;
        offset = (Vec3::from_array(offset) + DVec3::new(delta.x, -delta.y, delta.z).as_vec3())
            .to_array();
        let orient = camera.orient.conjugate() * basis;
        for (column, axis) in projection.iter_mut().zip([Vec3::X, -Vec3::Y, Vec3::Z]) {
            let p = orient.rotate(axis);
            *column = [
                camera.focal() * p.x / camera.aspect,
                camera.focal() * p.y,
                0.,
                -p.z,
            ];
        }
    }
    (projection, offset)
}

pub(super) fn ground(
    enc: &mut FrameEncoder<'_>,
    layers: &mut Layers,
    world: usize,
    observer: u32,
    camera: Camera,
    extent: [u32; 2],
    clip: [f32; 4],
) -> GpuResult<Option<OpaquePass>> {
    let Some(frame) = layers
        .secondary
        .get(&observer)
        .or_else(|| layers.floors.get(&world))
    else {
        return Ok(None);
    };
    let Some(wb) = layers.gpu.as_mut() else {
        return Ok(None);
    };
    let view = &frame.view;
    let b = &mut layers.batch;
    let key = SurfaceSource::of(view);
    if !layers.prepared_surface.matches(&key) {
        layers.prepared_surface = SurfaceSource::Empty;
        if !b.pack(view, true) || b.commands.is_empty() {
            return Ok(None);
        }
        layers.prepared_surface = key.clone();
    }
    let lighting = layers
        .lighting
        .get_or_insert_with(|| Box::new(World::new()));
    let mut params = ViewParams::new(camera, [0., 0., view.size[0] as f32, view.size[1] as f32]);
    params.shadows_on = false;
    params.ground = false;
    let mut block = lighting.view_gpu(&params);
    block.door = clip;
    block.viewport = [0., 0., extent[0] as f32, extent[1] as f32];
    block.cell = view.cell;
    block.off = view.off;
    block.rel_to_clip = view.projection;
    if !frame.samples.is_empty() {
        (block.rel_to_clip, block.off) = align_surface(view, &frame.pose, camera);
    }
    let view_off = enc.staging().push_pod(&[block], 256)?;
    let material = [
        Material::lit([1.; 3], 0.8).gpu(),
        Material {
            lit: false,
            ..Material::lit([1.; 3], 0.8)
        }
        .gpu(),
    ];
    if !layers.recorded_surface.matches(&key) {
        let mut regions = Vec::with_capacity(b.pages.len() + 1);
        for page in b.changed_pages(&layers.recorded_pages) {
            let len = size_of_val(&*page.pixels);
            regions.push(CopyRegion {
                src: enc.staging().push_pod(&page.pixels, 16)?,
                dst: (page.start * size_of::<Vertex>()) as u64,
                len: len as u32,
            });
            layers.recorded_bytes += len;
        }
        if !b.vertices.is_empty() {
            regions.push(CopyRegion {
                src: enc.staging().push_pod(&b.vertices, 16)?,
                dst: (b.geometry_start() * size_of::<Vertex>()) as u64,
                len: size_of_val(b.vertices.as_slice()) as u32,
            });
        }
        enc.copy_into(&wb.vertices, &regions)?;
        layers.recorded_pages = b.pages.as_slice().into();
        for (dst, bytes) in [
            (&wb.indices, bytemuck::cast_slice::<_, u8>(&b.indices)),
            (&wb.objects, bytemuck::cast_slice(&b.objects)),
            (&wb.materials, bytemuck::cast_slice(&material)),
        ] {
            if !bytes.is_empty() {
                let src = enc.staging().push_pod(bytes, 16)?;
                enc.copy_into(
                    dst,
                    &[CopyRegion {
                        src,
                        dst: 0,
                        len: bytes.len() as u32,
                    }],
                )?;
            }
        }
        layers.recorded_bytes += b.vertices.len() * size_of::<lince_world::gpu::Vertex>()
            + b.indices.len() * size_of::<u32>()
            + b.objects.len() * size_of::<ObjectGpu>()
            + std::mem::size_of_val(&material);
        layers.recorded_surface = key;
    }
    layers.recorded_atoms = None;
    let commands = enc.staging().push_pod(&b.commands, 4)?;
    if !wb.shadows_ready {
        let rec = enc.world_recorder()?;
        crate::gpu::world::shadow_maps_init(&rec, wb);
    }
    Ok(Some(OpaquePass::Surface {
        set: wb.set,
        indices: wb.indices.handle,
        view: view_off,
        commands,
        opaque: b.opaque,
        count: b.commands.len() as u32,
    }))
}

pub(crate) fn record(
    enc: &mut FrameEncoder<'_>,
    layers: &mut Layers,
    surfaces: &mut Table<SurfaceGpu>,
    o: usize,
) -> GpuResult<()> {
    let Some(wb) = &mut layers.gpu else {
        return Ok(());
    };
    let b = &mut layers.batch;
    layers.recorded_bytes = 0;
    layers.recorded_atoms = layers.atoms.clone();
    layers.recorded_surface = layers.submitted_surface.clone();
    layers.recorded_pages = layers.submitted_pages.clone();
    for (&slot, entry) in layers.views.iter_mut().filter(|(_, e)| e.dirty) {
        if entry.submitted.is_none() && entry.recording.is_some() {
            surfaces.write(slot, SurfaceGpu::default());
        }
        entry.recording = None;
        if entry.run.as_ref().is_some_and(|run| run.output != Some(o)) {
            continue;
        }
        let Some(layer) = &mut entry.layer else {
            continue;
        };
        if let Some(run) = &mut entry.run
            && run.counters.orbit.is_some()
            && !run.prepare(&mut entry.target, enc.serial(), Instant::now())
        {
            continue;
        }
        let view = &entry.target;
        layers.prepared_surface = SurfaceSource::Empty;
        layers.recorded_surface = SurfaceSource::Empty;
        layers.recorded_pages = Arc::default();
        if !b.prepare(view) {
            eprintln!("lince-stage: invalid mesh or scale layer capacity exceeded");
            continue;
        }
        let indices = if b.short.is_empty() {
            bytemuck::cast_slice::<_, u8>(&b.indices)
        } else {
            bytemuck::cast_slice(&b.short)
        };
        let old = layers.recorded_atoms.take();
        let geometry: &[u8] = if let Some(a) = &view.atoms {
            layers.recorded_atoms = Some(a.rows.clone());
            if old.is_some_and(|rows| Arc::ptr_eq(&rows, &a.rows)) {
                &[]
            } else {
                bytemuck::cast_slice(&a.rows)
            }
        } else if b.packed.is_empty() {
            bytemuck::cast_slice::<_, u8>(&b.vertices)
        } else {
            let size = b.packed.len() * 4 + indices.len();
            if layers.recorded_bytes + size
                > lince_world::tileset::pool::Limits::default().upload_bytes_per_frame
            {
                continue;
            }
            layers.recorded_bytes += size;
            bytemuck::cast_slice(&b.packed)
        };
        let [w, h] = layer.size;
        let world = layers.lighting.get_or_insert_with(|| {
            let mut world = Box::new(World::new());
            world.set_light(
                0,
                Some(Light::directional(Vec3::new(0.3, 0.4, -0.85), [1.; 3], 1.8)),
            );
            world
        });
        let camera =
            Camera::from_yaw_pitch(DVec3::ZERO, 0., 0., 1., view.near, w as f32 / h as f32);
        let mut params = ViewParams::new(camera, [0., 0., w as f32, h as f32]);
        params.shadows_on = false;
        params.ground = false;
        let mut block = world.view_gpu(&params);
        block.cell = view.cell;
        block.off = view.off;
        block.rel_to_clip = view.projection;
        let view_off = enc.staging().push_pod(&[block], 256)?;
        let material = [
            Material::lit([1.; 3], 0.8).gpu(),
            Material {
                lit: false,
                ..Material::lit([1.; 3], 0.8)
            }
            .gpu(),
        ];
        for (dst, bytes) in [
            (&wb.vertices, geometry),
            (&wb.indices, indices),
            (&wb.objects, bytemuck::cast_slice(&b.objects)),
            (&wb.materials, bytemuck::cast_slice(&material)),
        ] {
            if bytes.is_empty() {
                continue;
            }
            let src = enc.staging().push_pod(bytes, 16)?;
            enc.copy_into(
                dst,
                &[CopyRegion {
                    src,
                    dst: 0,
                    len: bytes.len() as u32,
                }],
            )?;
        }
        let cmds = if b.commands.is_empty() {
            0
        } else {
            enc.staging().push_pod(&b.commands, 4)?
        };
        if !wb.shadows_ready {
            let rec = enc.world_recorder()?;
            crate::gpu::world::shadow_maps_init(&rec, wb);
        }
        let pass = if view.atoms.is_some() {
            OpaquePass::Atoms
        } else if b.opaque as usize == b.commands.len() {
            OpaquePass::Scale
        } else {
            OpaquePass::World
        };
        enc.world_pass_with_overlay(
            wb,
            layer,
            view_off,
            cmds,
            b.commands.len() as u32,
            b.opaque,
            !b.short.is_empty(),
            [w, h],
            pass,
        )?;
        if entry.submitted.is_none() {
            surfaces.write(
                slot,
                SurfaceGpu::new(layer.tex_colour, 0, layer.size, 1, SurfaceGpu::UV_IDENTITY),
            );
        }
        if let Some(run) = &mut entry.run {
            run.drawn = if view.atoms.is_some() {
                b.drawn_atoms()
            } else {
                b.commands
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| {
                        c.index_count > 0
                            && c.instance_count == 1
                            && c.first_instance as usize == *i
                    })
                    .count()
            };
        }
        if view.atoms.is_some() {
            entry.recorded_atom_indices = b
                .commands
                .iter()
                .map(|c| u64::from(c.index_count) * u64::from(c.instance_count))
                .sum();
        }
        entry.recording = Some(enc.serial());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::scale::ScaleOrbit;

    fn band_view(width: u32) -> ScaleView {
        let positioned = (2 * ATOMS_PER_INSTANCE + 5) * width;
        let rows = (0..positioned)
            .map(|i| {
                let y = ((i / width) % 100) * 65535 / 99;
                [y << 16, 6 << 16]
            })
            .collect();
        ScaleView {
            atoms: Some(AtomCloud {
                rows,
                positioned,
                origin: [0.; 3],
                extent: [99.; 3],
                selected: 62..69,
                submitted: Arc::default(),
            }),
            tiles: Arc::default(),
            instances: Arc::default(),
            root: 0,
            metres_per_unit: 1e-10,
            cell: [0, 0, 3],
            off: [49.5, 49.5, 0.],
            projection: [
                [0., 0., 0.003, 0.],
                [0., 1. / 86., 0., 0.],
                [-0.006, 0., 0., 0.],
                [0., 0., 1., 1.],
            ],
            near: 0.05,
            size: [960, 480],
        }
    }

    #[test]
    fn pending_earth_mesh_tracks_the_latest_camera_until_streaming_catches_up() {
        use lince_wire::scale::SurfacePose;
        let mut view = band_view(1);
        view.atoms = None;
        view.cell = [0; 3];
        view.off = [0.; 3];
        view.metres_per_unit = 0.5;
        view.projection = [
            [1., 0., 0., 0.],
            [0., -1., 0., 0.],
            [0., 0., 0., -1.],
            [0., 0., view.near, 0.],
        ];
        let mut camera =
            Camera::from_yaw_pitch(DVec3::new(-2.3e8, 9.1e8, 155.), 0.35, -0.6, 1., 1., 1.6);
        let pose = SurfacePose {
            position: camera.pos.to_array(),
            rotation: camera.orient.to_array(),
            fov: camera.fov_y,
            travel: Default::default(),
            speed: 1.,
        };
        let point = Vec3::new(2., 1., -9.);
        let world = camera.pos + camera.orient.rotate_d(DVec3::new(2., -1., -9.)) * 50.;
        camera.pos += DVec3::new(12., 44., -15.);
        camera.orient = lince_world::camera::yaw_pitch_orient(0.18, -0.31);
        let (m, off) = align_surface(&view, &pose, camera);
        let v = point - Vec3::from_array(off);
        let clip = |i: usize| m[0][i] * v.x + m[1][i] * v.y + m[2][i] * v.z + m[3][i];
        let check = camera.to_view((world - camera.pos).as_vec3());
        assert!(
            (clip(0) / clip(3) - camera.focal() * check.x / (check.z * camera.aspect)).abs() < 1e-5
        );
        assert!((clip(1) / clip(3) - camera.focal() * check.y / check.z).abs() < 1e-5);
        assert!((clip(2) / clip(3) - camera.near / check.z).abs() < 1e-5);
    }

    #[test]
    fn camera_motion_reuses_meshes_but_new_pixels_and_atom_views_invalidate_them() {
        let mut view = Arc::new(band_view(1));
        let atoms = SurfaceSource::of(&view);
        assert!(atoms.matches(&SurfaceSource::of(&view)));
        Arc::make_mut(&mut view).off[0] = 10.;
        assert!(!atoms.matches(&SurfaceSource::of(&view)));
        let frame = Arc::make_mut(&mut view);
        frame.atoms = None;
        frame.instances = vec![sample_tile()].into();
        let key = SurfaceSource::of(&view);
        let mut moved = Arc::new((*view).clone());
        Arc::make_mut(&mut moved).off[0] += 5.;
        drop(view);
        assert!(key.matches(&SurfaceSource::of(&moved)));
        let instances = &mut Arc::make_mut(&mut moved).instances;
        let mesh = &mut Arc::make_mut(instances)[0];
        Arc::make_mut(&mut mesh.texels)[0] = 0xff445566;
        assert!(!key.matches(&SurfaceSource::of(&moved)));
    }

    fn sample_tile() -> lince_wire::scale::ScaleInstance {
        use lince_wire::scale::{ScaleInstance, ScaleMesh};
        ScaleInstance {
            texels: vec![u32::MAX; 256 * 256].into(),
            unlit: true,
            frame: 0,
            index: 0,
            cell: [0; 3],
            model: [0.; 12],
            tint: u32::MAX,
            mesh: Arc::new(ScaleMesh {
                vertices: vec![Default::default(); 3].into(),
                indices: vec![0, 1, 2].into(),
            }),
        }
    }

    #[test]
    fn revised_geometry_keeps_map_pages_until_their_content_or_offset_changes() {
        let mut view = band_view(1);
        view.atoms = None;
        let mut tiles = vec![sample_tile(), sample_tile(), sample_tile()];
        tiles[2].texels = tiles[1].texels.clone();
        view.instances = tiles.into();
        let mut batch = Batch::default();
        assert!(batch.pack(&view, true));
        let old = batch.pages.clone();
        assert_eq!(old.len(), 2);
        let pitch = 65536usize.div_ceil(7);
        assert_eq!(batch.geometry_start(), 2 * pitch);
        assert_eq!(batch.vertices.len(), 9);
        assert_eq!(batch.objects[0].lights, 0);
        assert_eq!(batch.objects[1].lights, (pitch * 7) as u32);
        assert_eq!(batch.objects[1].lights, batch.objects[2].lights);
        assert_eq!(batch.commands[2].vertex_offset, (2 * pitch + 6) as i32);
        Arc::make_mut(&mut view.instances)[0].mesh = sample_tile().mesh;
        assert!(batch.pack(&view, true));
        assert_eq!(batch.changed_pages(&old).count(), 0);
        Arc::make_mut(&mut view.instances)[0].texels = vec![0; 65536].into();
        assert!(batch.pack(&view, true));
        assert_eq!(batch.changed_pages(&old).count(), 1);
        Arc::make_mut(&mut view.instances)[0].texels = vec![0; 1024].into();
        assert!(batch.pack(&view, true));
        assert_eq!(batch.changed_pages(&old).count(), 2);
        assert!(batch.prepare(&view));
        assert_eq!(batch.geometry_start(), 0);
    }

    #[test]
    fn a_fallback_tile_shared_by_many_patches_is_uploaded_once_per_frame() {
        let mut view = band_view(1);
        view.atoms = None;
        let mut instances = vec![sample_tile(); 40];
        instances[39].texels = vec![0xff112233; 256 * 256].into();
        view.instances = instances.into();
        let mut batch = Batch::default();
        for _ in 0..2 {
            assert!(batch.prepare(&view));
            assert_eq!(batch.vertices.len(), 3 + 2 * (256usize * 256).div_ceil(7));
            assert_eq!(batch.objects[0].lights, batch.objects[38].lights);
            assert_ne!(batch.objects[0].lights, batch.objects[39].lights);
        }
        let mut instances = view.instances.to_vec();
        for (i, len) in [65536, 16384, 4096, 1024, 37636].into_iter().enumerate() {
            instances[i].texels = vec![0xffee1122; len].into();
        }
        view.instances = instances.into();
        assert!(batch.prepare(&view));
        for i in 0..5 {
            assert_eq!(batch.objects[i].lights >> 29, i as u32);
        }
        let mut instances = view.instances.to_vec();
        instances[0].texels = vec![0; 131073].into();
        instances[1].texels = vec![0; 48 * 128].into();
        instances[1].tint = 0xfeffffff;
        instances[2].texels = vec![0; 87638].into();
        view.instances = instances.into();
        assert!(batch.prepare(&view));
        assert_eq!(batch.objects[0].lights >> 24, (5 << 5) | 9);
        assert_eq!(batch.objects.last().unwrap().lights >> 22, (6 << 7) | 16);
        assert_eq!(batch.objects[1].lights >> 24, (7 << 5) | 9);
        assert_eq!(batch.opaque, 39);
    }

    fn bands(batch: &mut Batch, view: &ScaleView) -> (u32, u32) {
        assert!(batch.prepare(view));
        let m = batch.objects[0].model;
        assert_eq!([m[1], m[2]], [62., 69.]);
        assert_eq!(batch.drawn_atoms(), view.atoms.as_ref().unwrap().rows.len());
        (m[4] as u32, m[6] as u32)
    }

    #[test]
    fn interleaving_preserves_order_within_each_band_and_the_entire_tail() {
        let mut batch = Batch::default();
        let view = band_view(100);
        let (width, complete) = bands(&mut batch, &view);
        assert_eq!((width, complete), (100, 12_800));
        let cloud = view.atoms.as_ref().unwrap();
        let mut next = [0; 100];
        for site in 0..cloud.positioned {
            let group = site / ATOMS_PER_INSTANCE;
            let lane = site % ATOMS_PER_INSTANCE;
            let row = if site < complete {
                let column = group % width;
                (group - column) * ATOMS_PER_INSTANCE + lane * width + column
            } else {
                site
            };
            let y = (row / width % 100) as usize;
            assert_eq!(
                row,
                (next[y] / width * 100 + y as u32) * width + next[y] % width
            );
            next[y] += 1;
        }
    }

    #[test]
    fn cached_bands_recheck_each_camera_scale_and_reject_overlapping_rows() {
        let mut batch = Batch::default();
        let view = band_view(3);
        let enabled = (3, 384);
        assert_eq!(bands(&mut batch, &view), enabled);
        let mut camera = view.clone();
        camera.projection[2][1] = 0.00001;
        assert_eq!(bands(&mut batch, &camera), (1, 0));
        camera = view.clone();
        camera.projection[0][3] = 0.01;
        assert_eq!(bands(&mut batch, &camera), (1, 0));
        camera = view.clone();
        camera.size[1] = 100;
        assert_eq!(bands(&mut batch, &camera), (1, 0));
        camera = view.clone();
        camera.cell[1] = i32::MAX;
        assert_eq!(bands(&mut batch, &camera), (1, 0));
        camera = view.clone();
        camera.atoms.as_mut().unwrap().extent[1] = 70.;
        assert_eq!(bands(&mut batch, &camera), (1, 0));
        assert_eq!(bands(&mut batch, &view), enabled);
        for n in 0..3 {
            let mut changed = view.clone();
            let rows = Arc::make_mut(&mut changed.atoms.as_mut().unwrap().rows);
            match n {
                0 => rows[200][0] = 0,
                1 => rows.copy_within(192..195, 195),
                _ => rows[200][1] = 0,
            }
            assert_eq!(bands(&mut batch, &changed), (1, 0));
        }
        assert_eq!(bands(&mut batch, &band_view(1)), (1, 0));
    }

    #[test]
    fn atom_batches_keep_every_ordered_quad_including_the_tail() {
        let n = ATOMS_PER_INSTANCE;
        for rows in [0, 1, n - 1, n, n + 1, 2 * n - 1, 2 * n, 999_999, 1_000_000] {
            let mut b = Batch::default();
            b.atom_quads(rows);
            assert_eq!(b.drawn_atoms(), rows as usize);
            assert_eq!(b.opaque as usize, b.commands.len());
            assert_eq!(b.short.len(), 6 * rows.min(n) as usize);
            assert!(b.indices.is_empty());
            let mut next = 0;
            for cmd in &b.commands {
                assert_eq!((cmd.first_index, cmd.vertex_offset), (0, 0));
                assert_eq!((cmd.first_instance - ATOM_TAG) * n, next);
                let indices = &b.short[..cmd.index_count as usize];
                let (quads, remainder) = indices.as_chunks::<6>();
                assert!(remainder.is_empty());
                for (i, quad) in quads.iter().enumerate() {
                    assert_eq!(quad.map(|v| v & 3), [0, 1, 2, 0, 2, 3]);
                    assert_eq!(quad.map(|v| v >> 2), [i as u16; 6]);
                }
                if cmd.instance_count > 1 {
                    assert_eq!(quads.len(), n as usize);
                }
                next += cmd.instance_count * quads.len() as u32;
            }
            assert_eq!(next, rows);
        }
    }

    #[test]
    fn incomplete_or_repeated_atom_batches_cannot_score_a_camera() {
        let mut b = Batch::default();
        b.atom_quads(ATOMS_PER_INSTANCE + 1);
        let tail = b.commands[1];
        for bad in [
            DrawIndexed {
                first_instance: tail.first_instance - 1,
                ..tail
            },
            DrawIndexed {
                first_instance: tail.first_instance + 1,
                ..tail
            },
            DrawIndexed {
                index_count: 5,
                ..tail
            },
            DrawIndexed {
                instance_count: 2,
                ..tail
            },
            DrawIndexed {
                vertex_offset: 1,
                ..tail
            },
        ] {
            b.commands[1] = bad;
            assert_eq!(b.drawn_atoms(), 0);
        }
    }

    #[test]
    fn orbit_scores_submitted_slots_once_without_retiming_missed_frames() {
        let start = Instant::now();
        let period = Duration::from_nanos(16_666_667);
        let rows: Arc<[[u32; 2]]> = Arc::from([[0, 0]]);
        let cameras = (0..360)
            .map(|n| {
                Arc::new(ScaleView {
                    atoms: Some(AtomCloud {
                        submitted: Arc::default(),
                        rows: rows.clone(),
                        origin: [0.; 3],
                        extent: [1.; 3],
                        selected: 0..0,
                        positioned: 1,
                    }),
                    tiles: Arc::default(),
                    root: 0,
                    metres_per_unit: 1e-10,
                    cell: [n, 0, 0],
                    off: [0.; 3],
                    projection: [[0.; 4]; 4],
                    near: 0.05,
                    size: [960, 480],
                    instances: Arc::default(),
                })
            })
            .collect();
        let counters = Arc::new(ScaleRun {
            frames: 360,
            budget_ns: period.as_nanos() as u64,
            orbit: Some(ScaleOrbit {
                start,
                cameras,
                current: Default::default(),
                cancelled: Default::default(),
            }),
            ..Default::default()
        });
        let orbit = counters.orbit.as_ref().unwrap();
        let mut target = orbit.cameras[0].clone();
        assert!(Run::valid(&counters, &target));
        let mut run = Run {
            counters: counters.clone(),
            ..Default::default()
        };
        assert!(run.orbit_due(0) && run.orbit_due(1));
        run.output = Some(1);
        assert!(run.orbit_due(1) && !run.orbit_due(0));
        let timing = ScaleDeadline {
            run: Some(counters.clone()),
            deadline: start + period,
            on_time: Default::default(),
            counted: Default::default(),
        };
        orbit.cancelled.store(true, Ordering::Release);
        assert!(!run.more());
        assert!(!run.orbit_due(1));
        assert!(!run.prepare(&mut target, 1, start));
        orbit.cancelled.store(false, Ordering::Release);
        assert!(run.prepare(&mut target, 1, start));
        run.score(&timing, start + period / 2);
        run.score(&timing, start + period / 2);
        assert!(!run.prepare(&mut target, 2, start + period / 2));
        assert_eq!(run.held, Some(2));
        assert!(run.prepare(&mut target, 3, start + period * 2));
        assert_eq!(target.cell[0], 2);
        assert!(run.prepare(&mut target, 4, start + period * 3));
        run.score(&timing, start + period * 4 + Duration::from_nanos(1));
        assert_eq!(orbit.current.load(Ordering::Acquire), 4);
        assert_eq!(timing.on_time.load(Ordering::Acquire), 1);
        for n in 5u32..=360 {
            assert!(run.prepare(
                &mut target,
                u64::from(n),
                start + period * (n - 1) + period / 2
            ));
            assert!(Arc::ptr_eq(&target, &orbit.cameras[n as usize - 1]));
            run.score(&timing, start + period * n);
        }
        assert!(!run.more());
        assert!(!run.orbit_due(1));
        assert_eq!(timing.on_time.load(Ordering::Acquire), 357);
    }
}
