//! Stand-in for the Dynamics thread: a fake pose source at a fixed 120 Hz.
//!
//! The real thread steps a rigid-body world. This one evaluates a closed-form motion for every
//! body — each orbits its home position on its own Lissajous path — and behaves like the real
//! one towards the Stage (`02f` §12, `04c` C10):
//!
//! - the step is always 1/120 s; a snapshot carries the tick, its time, and pose and velocity of
//!   every awake body, in a stable order;
//! - snapshots are handed over whole and nobody waits: a ring of pooled buffers, recycled
//!   through a return ring (DECISIONS.md D-15);
//! - when told to settle it publishes one last snapshot with `settled` and parks; a parked
//!   source does no work and holds no timer (Y3);
//! - when it leaves rest it tells the Stage once.

use crate::present::sampling::{PoseSnapshot, TICK_NS, Vel};
use crate::shell::placements::{Pose, Row};
use crate::stage::proto::{DynCmd, DynEvent};
use crate::sync::{Receiver, Sender, ThreadStats, Wake};
use crate::time::{NS_PER_SEC, Ns, now_ns};
use rustix::thread::{ClockId, clock_nanosleep_absolute};
use rustix::time::Timespec;
use std::sync::Arc;

/// One body of the fake world.
#[derive(Clone, Copy, Debug)]
pub struct BodySeed {
    pub row: Row,
    pub home: [f64; 2],
    /// Amplitude of the orbit along x and y, in units.
    pub amp: [f32; 2],
    /// Angular frequency along x and y, in radians per second.
    pub omega: [f32; 2],
    pub phase: [f32; 2],
}

/// The Dynamics thread's ends of its rings.
#[derive(Debug)]
pub struct DynLinks {
    pub wake: Arc<Wake>,
    pub cmd_rx: Receiver<DynCmd>,
    pub evt_tx: Sender<DynEvent>,
    pub snap_tx: rtrb::Producer<Box<PoseSnapshot>>,
    pub snap_ret: Receiver<Box<PoseSnapshot>>,
}

/// What the thread returns when it stops.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct DynReport {
    pub ticks: u64,
    pub snapshots_published: u64,
    /// Snapshots not published because the Stage was not consuming.
    pub snapshots_dropped: u64,
    /// Ticks that started more than half a tick late.
    pub late_ticks: u64,
    pub step_ns_total: u64,
}

/// Pose and velocity of a body at simulation time `t` seconds.
#[inline]
pub fn body_at(b: &BodySeed, t: f64) -> (Pose, Vel) {
    let (sx, cx) = ((b.omega[0] as f64) * t + b.phase[0] as f64).sin_cos();
    let (sy, cy) = ((b.omega[1] as f64) * t + b.phase[1] as f64).sin_cos();
    let pose = Pose::flat(b.home[0] + b.amp[0] as f64 * sx, b.home[1] + b.amp[1] as f64 * sy);
    let vel = Vel { lin: [(b.amp[0] as f64 * b.omega[0] as f64 * cx) as f32, (b.amp[1] as f64 * b.omega[1] as f64 * cy) as f32, 0.0], ang: [0.0; 3] };
    (pose, vel)
}

fn sleep_until(t: Ns) {
    let ts = Timespec { tv_sec: (t / NS_PER_SEC) as i64, tv_nsec: (t % NS_PER_SEC) as i64 };
    // Interrupted sleeps are simply resumed: the deadline is absolute.
    while clock_nanosleep_absolute(ClockId::Monotonic, &ts).is_err() {
        if now_ns() >= t {
            break;
        }
    }
}

/// Runs the fake pose source until `DynCmd::Stop`.
pub fn run(bodies: Vec<BodySeed>, mut links: DynLinks, stats: Arc<ThreadStats>) -> DynReport {
    stats.register();
    let mut report = DynReport::default();
    let mut pool: Vec<Box<PoseSnapshot>> = Vec::new();
    let mut awake = false;
    // Simulation time continues across rests, so bodies resume where they stopped.
    let mut tick: u64 = 0;
    let mut epoch: Ns = 0;
    loop {
        if !awake {
            // Parked: no work and no timer until a command arrives.
            links.wake.arm();
            if links.cmd_rx.is_empty() {
                std::thread::park();
                stats.woke();
            }
            links.wake.disarm();
        }
        let mut settle = false;
        while let Some(cmd) = links.cmd_rx.recv() {
            match cmd {
                DynCmd::Wake => {
                    if !awake {
                        awake = true;
                        // Tick `tick` happens now; later ticks follow on an absolute grid.
                        epoch = now_ns().saturating_sub(tick * TICK_NS);
                        links.evt_tx.send(DynEvent::Awake);
                    }
                }
                DynCmd::Settle => settle = awake,
                DynCmd::Stop => return report,
            }
        }
        if !awake {
            continue;
        }

        // One fixed step.
        let t0 = now_ns();
        let t_tick = epoch + tick * TICK_NS;
        if t0 > t_tick + TICK_NS / 2 {
            report.late_ticks += 1;
        }
        while let Some(b) = links.snap_ret.recv() {
            if pool.len() < 16 {
                pool.push(b);
            }
        }
        let mut snap = pool.pop().unwrap_or_default();
        snap.tick = tick;
        snap.t_ns = t_tick;
        snap.settled = settle;
        snap.poses.clear();
        let t = tick as f64 * (TICK_NS as f64 * 1e-9);
        for b in &bodies {
            let (pose, vel) = body_at(b, t);
            // A body at rest reports no velocity.
            snap.poses.push((b.row, pose, if settle { Vel::default() } else { vel }));
        }
        report.step_ns_total += now_ns() - t0;
        match links.snap_tx.push(snap) {
            Ok(()) => report.snapshots_published += 1,
            Err(rtrb::PushError::Full(s)) => {
                // The Stage is not consuming (nothing shows this world): keep the buffer.
                report.snapshots_dropped += 1;
                pool.push(s);
            }
        }
        report.ticks += 1;
        stats.worked();
        if settle {
            // At rest. The final snapshot is out; park.
            awake = false;
            continue;
        }
        tick += 1;
        sleep_until(epoch + tick * TICK_NS);
        stats.woke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn velocity_is_the_derivative_of_the_pose() {
        let b = BodySeed { row: 0, home: [100.0, -50.0], amp: [60.0, 40.0], omega: [1.3, 0.9], phase: [0.4, 2.0] };
        let (t, h) = (3.7, 1e-4);
        let (p0, v) = body_at(&b, t);
        let (p1, _) = body_at(&b, t + h);
        for k in 0..2 {
            let numeric = (p1.pos[k] - p0.pos[k]) / h;
            assert!((numeric - v.lin[k] as f64).abs() < 0.05, "axis {k}: {numeric} vs {}", v.lin[k]);
        }
        // The orbit stays within its amplitude of home.
        assert!((p0.pos[0] - 100.0).abs() <= 60.0 && (p0.pos[1] + 50.0).abs() <= 40.0);
    }
}
