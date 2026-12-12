//! The Laboratory's trail bench (Workspace stage 056): a bounded transient visual effect, the
//! World's sampled trail (`lince_world::effect::trail`), driven the way a Scene drives it.
//!
//! Two occurrences of one trail style (a unit box, capacity 4, lifetime 50 ms, a sample every
//! 10 ms) follow one captured sequence of frames, each frame with its share of the shared emission
//! budget: a frame too soon after the last sample emits nothing, a full ring emits nothing, and at
//! 50 ms the budget runs out for the second occurrence. After the last sample every row expires on
//! its own deadline; the slots of the removed World objects come back only after the frame fence,
//! and new rows then reuse them (the World does not grow). Capture ten full rings before
//! cancelling them. Stage redraws that snapshot through the World pass on each output flip.

use super::spatial_sample::{Scene, cube};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::{TimerId, World as Content},
};
use lince_controls::look;
use lince_wire::scale::{ScaleDeadline, ScaleRun, ScaleView};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use lince_world::effect::trail::{Outcome, Trail, TrailStyle};
use lince_world::math::DVec3;
use lince_world::mesh::Meshes;
use lince_world::world::World;

/// The panel's button that runs the bench.
pub const BENCH: &str = "Trail effect";

const MS: u64 = 1_000_000;
/// The 60 Hz frame, ns.
const FRAME_NS: u64 = 16_667_000;
const FRAMES: u32 = 120;
const SIZE: [u32; 2] = [960, 256];

fn word(o: Outcome) -> &'static str {
    match o {
        Outcome::Emitted => "emitted",
        Outcome::TooSoon => "too soon",
        Outcome::Full => "full",
        Outcome::Budget => "over budget",
        Outcome::Stale => "stale",
        Outcome::Invalid => "invalid",
    }
}

fn live(world: &World) -> usize {
    world.objects().count()
}

/// The sampling and expiry checks alone. Only the panel runs a GPU measurement.
#[cfg(test)]
pub fn bench() -> (String, Vec<String>) {
    let (status, lines, _) = capture();
    (status, lines)
}

fn capture() -> (String, Vec<String>, Option<Arc<ScaleView>>) {
    let mut out = Vec::new();
    let mut meshes = Meshes::default();
    let mesh = meshes.add_unit_box();
    let mut world = World::new();
    let style = TrailStyle {
        mesh,
        material: 0,
        tint: 0xFFD0_8040,
        capacity: 4,
        lifetime_ns: 50 * MS,
        sample_ns: 10 * MS,
    };
    let (Some(mut a), Some(mut b)) = (Trail::new(style), Trail::new(style)) else {
        return (
            "Trail effect: the trail style was refused".into(),
            out,
            None,
        );
    };
    out.push(
        "Two occurrences · capacity 4 · lifetime 50 ms · a sample every 10 ms · one shared budget per frame"
            .to_string(),
    );

    // The captured sequence: each frame's time and its emission budget, shared by both.
    let captured: [(u64, usize); 8] = [
        (0, 2),
        (5, 2),
        (10, 2),
        (20, 2),
        (30, 2),
        (40, 2),
        (50, 1),
        (60, 0),
    ];
    let mut serial = 0u64;
    let mut exhausted = None;
    let mut emitted = 0usize;
    for (ms, share) in captured {
        serial += 1;
        let now = ms * MS;
        let mut budget = share;
        let x = ms as f64 * 0.01;
        let oa = a.sample(
            now,
            DVec3::new(x, 0.0, 0.0),
            &mut budget,
            &mut world,
            &meshes,
            serial,
        );
        let ob = b.sample(
            now,
            DVec3::new(x, 1.0, 0.0),
            &mut budget,
            &mut world,
            &meshes,
            serial,
        );
        emitted += [oa, ob].iter().filter(|o| **o == Outcome::Emitted).count();
        if exhausted.is_none() && [oa, ob].contains(&Outcome::Budget) {
            exhausted = Some(ms);
        }
        out.push(format!(
            "{ms} ms · budget {share} · A {} · B {} · rows {} + {} · objects {}",
            word(oa),
            word(ob),
            a.live(),
            b.live(),
            live(&world)
        ));
    }

    // After the last sample: each row expires on its own deadline.
    let mut last = 0u64;
    while let Some(t) = [a.next_expiry(), b.next_expiry()]
        .into_iter()
        .flatten()
        .min()
    {
        serial += 1;
        a.expire(t, &mut world, serial);
        b.expire(t, &mut world, serial);
        last = t / MS;
        out.push(format!(
            "Expired at {last} ms · rows {} + {} · objects {}",
            a.live(),
            b.live(),
            live(&world)
        ));
    }
    let slots = world.len();

    // The frame fence passed: new rows take the released slots, the World does not grow.
    world.frames_completed(serial);
    let reuse = TrailStyle {
        capacity: 16,
        sample_ns: 1,
        lifetime_ns: 1_000 * MS,
        ..style
    };
    let mut reused = 0usize;
    if let Some(mut c) = Trail::new(reuse) {
        serial += 1;
        let mut budget = emitted;
        for k in 0..emitted as u64 {
            let at = (last + 1) * MS + k;
            if c.sample(
                at,
                DVec3::new(k as f64, 2.0, 0.0),
                &mut budget,
                &mut world,
                &meshes,
                serial,
            ) == Outcome::Emitted
            {
                reused += 1;
            }
        }
        c.cancel(&mut world, serial);
    }
    let released = live(&world) == 0 && world.len() == slots;
    out.push(format!(
        "Released: {emitted} objects emitted, 0 live after {last} ms; after the frame fence {reused} new rows reuse the {slots} slots"
    ));

    // Ten trails at capacity: one more frame for all of them.
    let full = TrailStyle {
        capacity: 64,
        sample_ns: MS,
        lifetime_ns: 1_000 * MS,
        ..style
    };
    // A unit cube needs more than one unit between centres. Disjoint rows
    // in the XZ plane face a camera looking down -Y.
    let point = |i: usize, k: u64| DVec3::new((k as f64 - 31.5) * 1.25, 0., (i as f64 - 4.5) * 2.);
    let mut ten: Vec<Trail> = (0..10).filter_map(|_| Trail::new(full)).collect();
    for k in 0..64u64 {
        serial += 1;
        let mut budget = 640usize;
        for (i, t) in ten.iter_mut().enumerate() {
            t.sample(
                k * MS,
                point(i, k),
                &mut budget,
                &mut world,
                &meshes,
                serial,
            );
        }
    }
    let held: usize = ten.iter().map(Trail::live).sum();
    serial += 1;
    let mut budget = 640usize;
    let start = Instant::now();
    let mut all_full = true;
    for (i, t) in ten.iter_mut().enumerate() {
        all_full &= t.sample(
            64 * MS,
            point(i, 64),
            &mut budget,
            &mut world,
            &meshes,
            serial,
        ) == Outcome::Full;
        t.expire(64 * MS, &mut world, serial);
    }
    let took = start.elapsed().as_nanos();
    all_full &= ten.len() == 10 && ten.iter().all(|t| t.live() == 64) && live(&world) == 640;
    out.push(format!(
        "Ten trails at capacity 64 · {held} rows · CPU sample and expiry {:.1} µs",
        took as f64 / 1_000.0
    ));
    let picture = all_full.then(|| {
        let mut scene = Scene::default();
        let shape = cube();
        for (_, object) in world.objects() {
            scene.place(shape.clone(), object.pose, object.tint);
        }
        scene.view(SIZE, [0., 50., 0.], [0.; 3], 0.52)
    });
    for t in &mut ten {
        t.cancel(&mut world, serial);
    }

    let status = match (exhausted, released && reused == emitted, all_full) {
        (Some(at), true, true) => format!(
            "Trail effect: two occurrences on one captured sequence, the shared budget exhausted at {at} ms, every object released after the final expiry at {last} ms and its slot reused; ten trails at capacity"
        ),
        _ => "Trail effect: outside its checks (see the lines)".to_string(),
    };
    (status, out, picture)
}

/// Leave the frame loop to Stage. A single read after the expected finish
/// avoids measuring the cost of polling and repainting a live status line.
pub(super) fn show(w: &mut Content, body: NodeIdx) -> String {
    let (status, lines, picture) = capture();
    if let Some(view) = picture {
        let layer = w.scale_layer(body, SIZE);
        let run = Arc::new(ScaleRun {
            frames: FRAMES,
            budget_ns: FRAME_NS,
            ..Default::default()
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        w.update_timed_scale_view(
            layer,
            view,
            Some(Arc::new(ScaleDeadline {
                run: Some(run.clone()),
                deadline,
                on_time: Default::default(),
                counted: Default::default(),
            })),
        );
        let label = w.signal(Arc::<str>::from(
            "Measuring 120 frames of 10 × 64 instances…",
        ));
        look::status(w, body, "Trail GPU frames", move |w| w.get(label));
        let timer = Rc::new(Cell::new(None));
        let cleanup = timer.clone();
        w.on_cleanup(move |w| {
            if let Some(id) = cleanup.take() {
                w.cancel_timer(id);
            }
        });
        Report {
            run,
            deadline,
            timer,
            label,
        }
        .schedule(w, 3_000 * MS);
    }
    for line in lines {
        look::paragraph(w, body, look::SMALL, look::INK, &line);
    }
    status
}

struct Report {
    run: Arc<ScaleRun>,
    deadline: Instant,
    timer: Rc<Cell<Option<TimerId>>>,
    label: Signal<Arc<str>>,
}

impl Report {
    fn schedule(self, w: &mut Content, delay: u64) {
        let timer = self.timer.clone();
        timer.set(Some(w.after(delay, move |w| self.read(w))));
    }

    fn read(self, w: &mut Content) {
        self.timer.set(None);
        let c = &self.run;
        let frames = u64::from(c.frames);
        let shown = c.presented.load(Ordering::Acquire);
        let discarded = c.discarded.load(Ordering::Acquire);
        let gpu = c.gpu_frames.load(Ordering::Acquire);
        if (shown + discarded < frames || gpu < frames) && Instant::now() < self.deadline {
            self.schedule(w, 250 * MS);
            return;
        }
        let submitted = c.submitted.load(Ordering::Acquire);
        let drawn = c.drawn_instances.load(Ordering::Relaxed);
        let incomplete = c.incomplete_draws.load(Ordering::Relaxed);
        let late = c.late.load(Ordering::Relaxed);
        let unknown = c.unknown.load(Ordering::Relaxed);
        let missed = c.missed_intervals.load(Ordering::Relaxed);
        let slow = c.over_budget.load(Ordering::Relaxed);
        let gpu_slow = c.gpu_over_budget.load(Ordering::Relaxed);
        let gpu_max = c.max_gpu_ns.load(Ordering::Relaxed) as f64 / MS as f64;
        let frame_max = c.max_frame_ns.load(Ordering::Relaxed) as f64 / MS as f64;
        let interval = c.max_interval_ns.load(Ordering::Relaxed);
        let gap = interval as f64 / MS as f64;
        let verdict =
            if submitted != frames || gpu != frames || shown + discarded != frames || unknown > 0 {
                "Incomplete measurement"
            } else if interval > c.budget_ns
                || drawn != frames * 640
                || incomplete + discarded + missed + late + slow + gpu_slow != 0
            {
                "Outside the frame budget or missing draws"
            } else {
                "All draws and frames within budget"
            };
        w.set(self.label, format!(
            "{verdict} · {drawn} instances over {submitted}/{frames} submissions · {incomplete} incomplete draws · {gpu} GPU timings, max {gpu_max:.3} ms ({gpu_slow} over) · {shown} presented, latch to screen max {frame_max:.3} ms ({slow} over 16.667 ms) · longest interval {gap:.3} ms · {missed} skipped vblanks · {discarded} discarded · {late} late · {unknown} unknown"
        ).into());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bench_passes_its_checks() {
        let (status, lines) = super::bench();
        assert!(
            status.starts_with("Trail effect: two occurrences"),
            "{status}\n{}",
            lines.join("\n")
        );
    }
}
