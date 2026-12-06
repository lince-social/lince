//! The Laboratory's trail bench (Workspace stage 056): a bounded transient visual effect, the
//! World's sampled trail (`lince_world::effect::trail`), driven the way a Scene drives it.
//!
//! Two occurrences of one trail style (a unit box, capacity 4, lifetime 50 ms, a sample every
//! 10 ms) follow one captured sequence of frames, each frame with its share of the shared emission
//! budget: a frame too soon after the last sample emits nothing, a full ring emits nothing, and at
//! 50 ms the budget runs out for the second occurrence. After the last sample every row expires on
//! its own deadline; the slots of the removed World objects come back only after the frame fence,
//! and new rows then reuse them (the World does not grow). Ten trails held at capacity are sampled
//! once more and that frame's cost is compared with the 60 Hz frame.

use std::time::Instant;

use lince_world::effect::trail::{Outcome, Trail, TrailStyle};
use lince_world::math::DVec3;
use lince_world::mesh::Meshes;
use lince_world::world::World;

/// The panel's button that runs the bench.
pub const BENCH: &str = "Trail effect";

const MS: u64 = 1_000_000;
/// The 60 Hz frame, ns.
const FRAME_NS: u128 = 16_666_667;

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

/// "Trail effect": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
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
        return ("Trail effect: the trail style was refused".into(), out);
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
    let mut ten: Vec<Trail> = (0..10).filter_map(|_| Trail::new(full)).collect();
    for k in 0..64u64 {
        serial += 1;
        let mut budget = 640usize;
        for (i, t) in ten.iter_mut().enumerate() {
            t.sample(
                k * MS,
                DVec3::new(i as f64, k as f64 * 0.01, 3.0),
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
            DVec3::new(i as f64, 0.64, 3.0),
            &mut budget,
            &mut world,
            &meshes,
            serial,
        ) == Outcome::Full;
        t.expire(64 * MS, &mut world, serial);
    }
    let took = start.elapsed().as_nanos();
    let inside = took < FRAME_NS;
    out.push(format!(
        "Ten trails at capacity 64 · {held} rows · the next frame {} in {:.1} µs, {} the 16.667 ms frame",
        if all_full { "full for all ten" } else { "not full" },
        took as f64 / 1_000.0,
        if inside { "inside" } else { "outside" }
    ));
    for t in &mut ten {
        t.cancel(&mut world, serial);
    }

    let status = match (exhausted, released && reused == emitted, all_full && inside) {
        (Some(at), true, true) => format!(
            "Trail effect: two occurrences on one captured sequence, the shared budget exhausted at {at} ms, every object released after the final expiry at {last} ms and its slot reused; ten trails at capacity inside the frame"
        ),
        _ => "Trail effect: outside its checks (see the lines)".to_string(),
    };
    (status, out)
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
