use super::{Spatial, WorldScene};
use crate::gpu::world::effect::EffectPipeline;
use crate::gpu::world::motion::{BodyGpu, record_body};
use crate::gpu::{Gpu, GpuResult};
use crate::host::Host;
use crate::stage::Stage;
use crate::sync::{Receiver, Sender, Wake, mailbox};
use crate::time::{Ns, now_ns};
use lince_scene::Pid;
use lince_world::effect::Diagnostic;
use lince_world::effect::mesh::gpu::{Target, program};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

const T_WRAP_S: f64 = 3600.0;
const MOST: usize = 64;

pub fn mesh_motion() -> bool {
    lince_wire::unvalidated::allows(lince_wire::unvalidated::path::MESH_MOTION)
}

fn finding(message: String) -> Vec<Diagnostic> {
    vec![Diagnostic {
        line: None,
        column: None,
        message,
    }]
}

pub(super) fn picture_program(
    gpu: Option<&Gpu>,
    source: &str,
) -> Result<(Option<EffectPipeline>, u32, bool), Vec<Diagnostic>> {
    if !mesh_motion() {
        return Err(finding(
            "A mesh's picture is drawn by the GPU only behind the gate `mesh-motion`.".into(),
        ));
    }
    let p = program(source)?;
    if !matches!(p.target, Target::Picture { .. }) {
        return Err(finding("Not a picture's recipe.".into()));
    }
    match gpu {
        None => Ok((None, p.ops_bound, p.uses_time)),
        Some(gpu) => EffectPipeline::mesh(gpu, &p)
            .map(|pipe| (Some(pipe), p.ops_bound, p.uses_time))
            .map_err(|e| finding(format!("The program could not be made on this device: {e}"))),
    }
}

#[derive(Debug, Default)]
pub struct MotionStats {
    pub asked: AtomicU64,
    pub ready: AtomicU64,
    pub failed: AtomicU64,
    pub frames: AtomicU64,
    pub drawn: AtomicU64,
    pub worlds: AtomicU64,
}

struct Body {
    world: usize,
    placement: Pid,
    recipe: Arc<str>,
    ticket: u64,
    started: Ns,
    gpu: Option<Arc<BodyGpu>>,
    next: Ns,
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

fn worker_main(
    gpu: Gpu,
    rx: mpsc::Receiver<(u64, Arc<str>)>,
    mut tx: Sender<(u64, Result<BodyGpu, String>)>,
) {
    while let Ok((ticket, recipe)) = rx.recv() {
        let made = match program(&recipe) {
            Ok(p) if p.target == Target::Body => BodyGpu::new(&gpu, &p).map_err(|e| e.to_string()),
            Ok(_) => Err("not a body's recipe".to_string()),
            Err(found) => Err(found
                .into_iter()
                .map(|d| d.message)
                .collect::<Vec<_>>()
                .join("; ")),
        };
        tx.send((ticket, made));
        tx.flush();
        while tx.spilled() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            tx.flush();
        }
    }
}

#[derive(Default)]
pub(crate) struct Motions {
    bodies: Vec<Body>,
    worker: Option<Worker>,
    next: u64,
    showing: Vec<(u32, Ns)>,
    due: Vec<(usize, Pid, f32)>,
    stats: Arc<MotionStats>,
}

impl Motions {
    pub(crate) fn has_mail(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.rx.is_empty())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.showing.is_empty()
    }

    pub(crate) fn animates(&self, v: u32) -> bool {
        !self.showing.is_empty() && self.showing.iter().any(|&(s, at)| s == v && at <= now_ns())
    }

    fn ask(&mut self, gpu: &Gpu, wake: &Arc<Wake>, ticket: u64, recipe: Arc<str>) {
        if self.worker.is_none() {
            let (job_tx, job_rx) = mpsc::channel::<(u64, Arc<str>)>();
            let (done_tx, done_rx) =
                mailbox::<(u64, Result<BodyGpu, String>)>(16, Some(wake.clone()));
            let gpu = gpu.clone();
            if let Ok(join) = std::thread::Builder::new()
                .name("mesh-motion".into())
                .spawn(move || worker_main(gpu, job_rx, done_tx))
            {
                self.worker = Some(Worker {
                    tx: Some(job_tx),
                    rx: done_rx,
                    join: Some(join),
                });
            }
        }
        if let Some(tx) = self.worker.as_ref().and_then(|w| w.tx.as_ref()) {
            let _ = tx.send((ticket, recipe));
        }
    }
}

impl<H: Host> Stage<H> {
    pub fn mesh_motion_stats(&self) -> Arc<MotionStats> {
        self.spatial.motion.stats.clone()
    }

    pub(super) fn set_body_motion(&mut self, k: usize, placement: Pid, recipe: Option<Arc<str>>) {
        let recipe = recipe.filter(|_| mesh_motion() && self.gfx.gpu().is_some());
        let m = &mut self.spatial.motion;
        if m.bodies.is_empty() && recipe.is_none() {
            return;
        }
        if let Some(i) = m
            .bodies
            .iter()
            .position(|b| b.world == k && b.placement == placement)
        {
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
        m.bodies.push(Body {
            world: k,
            placement,
            recipe: recipe.clone(),
            ticket,
            started: now_ns(),
            gpu: None,
            next: 0,
        });
        m.ask(gpu, &self.links.wake, ticket, recipe);
    }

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
                    eprintln!(
                        "lince-stage: a mesh body that moves is drawn as it was built: {why}"
                    );
                }
            }
        }
        let any = !worlds.is_empty();
        for k in worlds {
            self.damage_world(k);
        }
        any
    }

    pub(super) fn motion_frame(&mut self, k: usize, world: usize, vi: u32, t_present: Ns) -> bool {
        let ppl = self
            .shell
            .views
            .get(vi as usize)
            .map_or(1.0, |v| v.px_per_logical);
        let period = (1e9 / f64::from(lince_world::effect::mesh::moving_rate(ppl))) as Ns;
        let Spatial {
            motion,
            worlds,
            views,
            ..
        } = &mut self.spatial;
        motion.due.retain(|d| d.0 != world);
        let (mut any, mut soonest) = (false, None::<Ns>);
        if let Some(scene) = worlds.get(world) {
            for b in motion.bodies.iter_mut().filter(|b| b.world == world) {
                let Some(g) = &b.gpu else { continue };
                if shown(scene, b.placement, g.vertices).is_none() {
                    continue;
                }
                if t_present >= b.next {
                    let t = ((t_present.saturating_sub(b.started) as f64 * 1e-9) % T_WRAP_S) as f32;
                    motion.due.push((world, b.placement, t));
                    b.next = t_present.saturating_add(period);
                    any = true;
                }
                soonest = Some(soonest.map_or(b.next, |s| s.min(b.next)));
            }
        }
        if any && let Some(sv) = views.get_mut(k) {
            sv.redraw_layer = true;
        }
        motion.showing.retain(|&(v, _)| v != vi);
        if let Some(at) = soonest {
            motion.showing.push((vi, at));
            if let Some(o) = self
                .shell
                .views
                .get(vi as usize)
                .map(|v| v.output as usize)
                .filter(|&o| o < self.outputs.len())
            {
                let action = self.outputs[o].clock.request_wake(now_ns(), at);
                self.apply_timer(o, action);
            }
        }
        any
    }

    pub(crate) fn motion_wake(&mut self, o: usize, now: Ns) {
        let mine = |v: u32| {
            self.shell
                .views
                .get(v as usize)
                .is_some_and(|view| view.output as usize == o)
        };
        if self
            .spatial
            .motion
            .showing
            .iter()
            .any(|&(v, at)| at <= now && mine(v))
        {
            self.outputs[o].dirty = true;
        }
        let later = self
            .spatial
            .motion
            .showing
            .iter()
            .filter(|&&(v, at)| at > now && mine(v))
            .map(|&(_, at)| at)
            .min();
        if let Some(at) = later {
            let action = self.outputs[o].clock.request_wake(now, at);
            self.apply_timer(o, action);
        }
    }
}

fn shown(scene: &WorldScene, placement: Pid, vertices: u32) -> Option<u32> {
    let mesh = scene.records.as_ref()?.sync.slab_mesh(placement)?;
    let m = scene.meshes.get(mesh)?;
    (m.ready && m.vertices.len() == vertices as usize && scene.culled.shows_mesh(mesh))
        .then_some(m.vertices.start)
}

pub(super) fn record_motion(
    enc: &mut crate::gpu::FrameEncoder<'_>,
    motion: &mut Motions,
    world: usize,
    scene: &WorldScene,
) -> GpuResult<()> {
    if motion.due.iter().all(|d| d.0 != world) {
        return Ok(());
    }
    let due: Vec<(Pid, f32)> = motion
        .due
        .iter()
        .filter(|d| d.0 == world)
        .map(|d| (d.1, d.2))
        .collect();
    motion.due.retain(|d| d.0 != world);
    let Some(wb) = scene.gpu.as_ref() else {
        return Ok(());
    };
    let Ok(rec) = enc.world_recorder() else {
        return Ok(());
    };
    let mut drawn = 0;
    for (placement, t) in due {
        let Some(b) = motion
            .bodies
            .iter()
            .find(|b| b.world == world && b.placement == placement)
        else {
            continue;
        };
        let Some(g) = &b.gpu else { continue };
        let Some(first) = shown(scene, placement, g.vertices) else {
            continue;
        };
        if record_body(&rec, g, t, &wb.vertices, first) {
            drawn += 1;
        }
    }
    if drawn > 0 {
        motion.stats.frames.fetch_add(1, Ordering::Relaxed);
        motion.stats.drawn.fetch_add(drawn, Ordering::Relaxed);
        motion
            .stats
            .worlds
            .fetch_or(1 << world.min(63), Ordering::Relaxed);
    }
    Ok(())
}
