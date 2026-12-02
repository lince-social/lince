//! Mesh effects that move with the time, drawn again by the GPU (render's DR-117; gated:
//! `mesh-motion`). The CPU builds such a mesh once; from then on only its time changes.
//!
//! - **A picture on a flat canvas** is an effect view like any embedded preview (`effect::
//!   embedded`): its text is a recipe (`lince_world::effect::mesh::gpu`), which the effects worker
//!   makes into a mesh pipeline ([`picture_program`]); its ring has a depth image and its tiles are
//!   the mesh's triangles (`gpu::world::effect::mesh_tiles`). Its demand, cadence (once a frame of
//!   its output at most, while its item's row is in view; once for a program that never reads its
//!   time), budget and steps under pressure are the effect path's.
//! - **A body in 3D** ([`Motions`]): the geometry the Program hands `Stage::set_effect_mesh`
//!   carries its body's recipe (`Geometry::motion`). Its pipeline is made on a worker of its own;
//!   then each frame of a spatial view whose cull keeps the body's mesh redraws the view's layer,
//!   and before the layer's passes a compute pass writes the mesh's vertices at the frame's time
//!   and a copy brings them into the World's arena (`gpu::world::motion`). The view composes every
//!   vblank while it shows one ([`Motions::animates`]); a body out of view, or in a world no
//!   spatial view shows, costs nothing. Shadow maps are drawn when their own rules say (a moving
//!   body does not make them stale).
//!
//! With the gate closed nothing here runs: no recipe is compiled, a body is the mesh at its first
//! build, and the Program draws a moving picture on the CPU.

use super::{Spatial, WorldScene};
use crate::gpu::world::effect::EffectPipeline;
use crate::gpu::world::motion::{BodyGpu, record_body};
use crate::gpu::{GpuResult, Gpu};
use crate::host::Host;
use crate::stage::Stage;
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::{Ns, now_ns};
use lince_scene::Pid;
use lince_world::effect::Diagnostic;
use lince_world::effect::mesh::gpu::{Target, program};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

/// A body's time wraps at this many seconds (an `f32`), as an effect's does.
const T_WRAP_S: f64 = 3600.0;
/// The most bodies that move at once (the Program gives at most 64 items a body).
const MOST: usize = 64;

/// Whether mesh effects that move are drawn again by the GPU in this process.
pub fn mesh_motion() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::MESH_MOTION)
}

fn finding(message: String) -> Vec<Diagnostic> {
    vec![Diagnostic { line: None, column: None, message }]
}

/// The effects worker's job for a mesh picture's recipe: its program, then its pipeline on the
/// device (`None` on the null host), its bound per pixel and whether it reads its time.
pub(super) fn picture_program(gpu: Option<&Gpu>, source: &str) -> Result<(Option<EffectPipeline>, u32, bool), Vec<Diagnostic>> {
    if !mesh_motion() {
        return Err(finding("A mesh's picture is drawn by the GPU only behind the gate `mesh-motion`.".into()));
    }
    let p = program(source)?;
    if !matches!(p.target, Target::Picture { .. }) {
        return Err(finding("Not a picture's recipe.".into()));
    }
    match gpu {
        None => Ok((None, p.ops_bound, p.uses_time)),
        Some(gpu) => EffectPipeline::mesh(gpu, &p).map(|pipe| (Some(pipe), p.ops_bound, p.uses_time)).map_err(|e| finding(format!("The program could not be made on this device: {e}"))),
    }
}

/// What the bodies have done (tests, measurements).
#[derive(Debug, Default)]
pub struct MotionStats {
    /// Bodies asked for, whose pipeline is ready, whose recipe failed.
    pub asked: AtomicU64,
    pub ready: AtomicU64,
    pub failed: AtomicU64,
    /// Frames that drew a body again, and bodies drawn in all.
    pub frames: AtomicU64,
    pub drawn: AtomicU64,
    /// The worlds whose bodies were drawn again, a bit each (world `k` is bit `min(k, 63)`).
    pub worlds: AtomicU64,
}

/// One body that moves: the card of `placement` in world `world`.
struct Body {
    world: usize,
    placement: Pid,
    recipe: Arc<str>,
    ticket: u64,
    started: Ns,
    gpu: Option<Arc<BodyGpu>>,
}

struct Worker {
    tx: Option<mpsc::Sender<(u64, Arc<str>)>>,
    rx: Receiver<(u64, Result<BodyGpu, String>)>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// The `mesh-motion` worker: bodies' recipes made into pipelines, one at a time, never awaited.
fn worker_main(gpu: Gpu, rx: mpsc::Receiver<(u64, Arc<str>)>, mut tx: Sender<(u64, Result<BodyGpu, String>)>) {
    while let Ok((ticket, recipe)) = rx.recv() {
        let made = match program(&recipe) {
            Ok(p) if p.target == Target::Body => BodyGpu::new(&gpu, &p).map_err(|e| e.to_string()),
            Ok(_) => Err("not a body's recipe".to_string()),
            Err(found) => Err(found.into_iter().map(|d| d.message).collect::<Vec<_>>().join("; ")),
        };
        tx.send((ticket, made));
        tx.flush();
        while tx.spilled() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

/// The bodies that move, their worker, and what the frame being made draws.
#[derive(Default)]
pub(crate) struct Motions {
    bodies: Vec<Body>,
    worker: Option<Worker>,
    next: u64,
    /// Spatial views (by Stage view) whose last frame drew a body again: they compose every vblank.
    showing: Vec<u32>,
    /// What the frame being made draws: per body of the world it records, the time.
    due: Vec<(usize, Pid, f32)>,
    stats: Arc<MotionStats>,
}

impl Motions {
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    /// No body moves and no view still counts as showing one: a frame looks no further.
    pub(crate) fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.showing.is_empty()
    }

    /// Whether spatial view `v`'s last frame drew a body that moves.
    pub(crate) fn animates(&self, v: u32) -> bool {
        !self.showing.is_empty() && self.showing.contains(&v)
    }

    fn ask(&mut self, gpu: &Gpu, wake: &Arc<Wake>, ticket: u64, recipe: Arc<str>) {
        if self.worker.is_none() {
            let (job_tx, job_rx) = mpsc::channel::<(u64, Arc<str>)>();
            let (done_tx, done_rx) = mailbox::<(u64, Result<BodyGpu, String>)>(16, Some(wake.clone()));
            let gpu = gpu.clone();
            if let Ok(join) = std::thread::Builder::new().name("mesh-motion".into()).spawn(move || worker_main(gpu, job_rx, done_tx)) {
                self.worker = Some(Worker { tx: Some(job_tx), rx: done_rx, join: Some(join) });
            }
        }
        if let Some(tx) = self.worker.as_ref().and_then(|w| w.tx.as_ref()) {
            let _ = tx.send((ticket, recipe));
        }
    }
}

impl<H: Host> Stage<H> {
    /// The statistics of the bodies that move (tests, measurements).
    pub fn mesh_motion_stats(&self) -> Arc<MotionStats> {
        self.spatial.motion.stats.clone()
    }

    /// `placement`'s card in world `k` has a body that moves with `recipe` from now on (`None`:
    /// none; a still body, or the box). Called by `set_effect_mesh` with the body's geometry. The
    /// same recipe again keeps its pipeline and its time; another is made on the worker, the old
    /// one retired past the frames that may record it.
    pub(super) fn set_body_motion(&mut self, k: usize, placement: Pid, recipe: Option<Arc<str>>) {
        let recipe = recipe.filter(|_| mesh_motion() && self.gfx.gpu().is_some());
        let m = &mut self.spatial.motion;
        if m.bodies.is_empty() && recipe.is_none() {
            return;
        }
        if let Some(i) = m.bodies.iter().position(|b| b.world == k && b.placement == placement) {
            if recipe.as_ref().is_some_and(|r| *r == m.bodies[i].recipe) {
                return;
            }
            let gone = m.bodies.swap_remove(i);
            if let Some(g) = gone.gpu {
                self.spatial.retired.push((self.serial, Box::new(g)));
            }
        }
        let m = &mut self.spatial.motion;
        let (Some(recipe), Some(gpu)) = (recipe, self.gfx.gpu()) else {
            return;
        };
        if m.bodies.len() >= MOST {
            return;
        }
        m.next += 1;
        let ticket = m.next;
        m.stats.asked.fetch_add(1, Ordering::Relaxed);
        m.bodies.push(Body { world: k, placement, recipe: recipe.clone(), ticket, started: now_ns(), gpu: None });
        m.ask(gpu, &self.links.wake, ticket, recipe);
    }

    /// The worker's pipelines: each lands on its body if that body still wants it, and the world
    /// composes again. Whether any landed. Called with the other mail of a turn.
    pub(crate) fn on_motion_results(&mut self) -> bool {
        let mut done = Vec::new();
        if let Some(w) = self.spatial.motion.worker.as_mut() {
            while let Some(d) = w.rx.recv() {
                done.push(d);
            }
        }
        let mut worlds = Vec::new();
        for (ticket, made) in done {
            let m = &mut self.spatial.motion;
            let Some(b) = m.bodies.iter_mut().find(|b| b.ticket == ticket) else {
                // Its body went or changed meanwhile: nothing ever recorded it.
                continue;
            };
            match made {
                Ok(g) => {
                    b.gpu = Some(Arc::new(g));
                    b.started = now_ns();
                    m.stats.ready.fetch_add(1, Ordering::Relaxed);
                    worlds.push(b.world);
                }
                Err(why) => {
                    m.stats.failed.fetch_add(1, Ordering::Relaxed);
                    eprintln!("lince-stage: a mesh body that moves is drawn as it was built: {why}");
                }
            }
        }
        let any = !worlds.is_empty();
        for k in worlds {
            self.damage_world(k);
        }
        any
    }

    /// Compose step 3 for spatial view `vi` (index `k` of the spatial views) of world `world`: the
    /// bodies that move and that its cull keeps are drawn again by this frame, at its present
    /// time — its layer redrawn, the view composing every vblank. Whether any is.
    pub(super) fn motion_frame(&mut self, k: usize, world: usize, vi: u32, t_present: Ns) -> bool {
        let Spatial { motion, worlds, views, .. } = &mut self.spatial;
        motion.due.retain(|d| d.0 != world);
        let mut any = false;
        if let Some(scene) = worlds.get(world) {
            for b in motion.bodies.iter().filter(|b| b.world == world) {
                let Some(g) = &b.gpu else { continue };
                if shown(scene, b.placement, g.vertices).is_some() {
                    let t = ((t_present.saturating_sub(b.started) as f64 * 1e-9) % T_WRAP_S) as f32;
                    motion.due.push((world, b.placement, t));
                    any = true;
                }
            }
        }
        if any {
            if let Some(sv) = views.get_mut(k) {
                sv.redraw_layer = true;
            }
            if !motion.showing.contains(&vi) {
                motion.showing.push(vi);
            }
        } else {
            motion.showing.retain(|&v| v != vi);
        }
        any
    }
}

/// The arena vertex where `placement`'s body mesh starts in `scene`, if its cull keeps it, its
/// data is on the GPU and it has `vertices` vertices (the body's own count).
fn shown(scene: &WorldScene, placement: Pid, vertices: u32) -> Option<u32> {
    let mesh = scene.records.as_ref()?.sync.slab_mesh(placement)?;
    let m = scene.meshes.get(mesh)?;
    (m.ready && m.vertices.len() == vertices as usize && scene.culled.shows_mesh(mesh)).then_some(m.vertices.start)
}

/// Compose step 10 for world `world` (`scene`), after its staged copies and before its passes:
/// the bodies this frame draws again, each written at its time and copied into the arena.
pub(super) fn record_motion(enc: &mut crate::gpu::FrameEncoder<'_>, motion: &mut Motions, world: usize, scene: &WorldScene) -> GpuResult<()> {
    if motion.due.iter().all(|d| d.0 != world) {
        return Ok(());
    }
    let due: Vec<(Pid, f32)> = motion.due.iter().filter(|d| d.0 == world).map(|d| (d.1, d.2)).collect();
    motion.due.retain(|d| d.0 != world);
    let Some(wb) = scene.gpu.as_ref() else {
        return Ok(());
    };
    // No world pipelines yet: the world draws nothing this frame either.
    let Ok(rec) = enc.world_recorder() else {
        return Ok(());
    };
    let mut drawn = 0;
    for (placement, t) in due {
        let Some(b) = motion.bodies.iter().find(|b| b.world == world && b.placement == placement) else { continue };
        let Some(g) = &b.gpu else { continue };
        let Some(first) = shown(scene, placement, g.vertices) else { continue };
        if record_body(&rec, g, t, &wb.vertices, first) {
            drawn += 1;
        }
    }
    if drawn > 0 {
        motion.stats.frames.fetch_add(1, Ordering::Relaxed);
        motion.stats.drawn.fetch_add(drawn, Ordering::Relaxed);
        motion.stats.worlds.fetch_or(1 << world.min(63), Ordering::Relaxed);
    }
    Ok(())
}
