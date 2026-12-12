//! Sampling of dynamics snapshots at presentation time (design: `04c` C10 "Dynamics sampling").
//!
//! ```text
//! D   = max(1 tick, lead(o) + ½ tick);   t_r = t_present − D
//! s0, s1 = the two newest snapshots the Stage has seen
//! t_r ≤ s1.t:  interpolate between s0 and s1   (cubic Hermite with the velocities)
//! t_r > s1.t:  extrapolate from s1 by its velocity for at most one tick, then hold
//! ```
//!
//! The delay follows the lead, so a heavy frame that latches early still finds a snapshot to
//! interpolate toward. Motion is shown at each output's own refresh rate from a 120 Hz source.

use crate::shell::placements::{Pose, Row};
use crate::time::Ns;

/// The fixed step, velocities and snapshots cross from Dynamics through `lince-wire`.
pub use lince_wire::dynamics::{PoseSnapshot, TICK_NS, Vel};

/// `D = max(1 tick, lead + ½ tick)`.
#[inline]
pub fn render_delay(lead_ns: u64) -> u64 {
    TICK_NS.max(lead_ns + TICK_NS / 2)
}

/// How a render time relates to the two newest snapshots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blend {
    /// Interpolate between `s0` and `s1` at parameter `u` in `[0, 1]` over `dt` seconds.
    Hermite { u: f32, dt: f32 },
    /// Extrapolate from `s1` by its velocity for `secs` seconds (at most one tick).
    Extrapolate { secs: f32 },
    /// Hold `s1` exactly.
    Hold,
}

/// Chooses the blend for render time `t_r` given the times of the two newest snapshots
/// (`t0 < t1`), or only one snapshot (`t0 == None`).
pub fn blend_for(t_r: Ns, t0: Option<Ns>, t1: Ns, s1_settled: bool) -> Blend {
    if t_r > t1 {
        if s1_settled {
            return Blend::Hold;
        }
        let ahead = (t_r - t1).min(TICK_NS);
        return Blend::Extrapolate {
            secs: ahead as f32 * 1e-9,
        };
    }
    match t0 {
        Some(t0) if t1 > t0 => {
            let dt = (t1 - t0) as f32 * 1e-9;
            let u = if t_r <= t0 {
                0.0
            } else {
                (t_r - t0) as f32 / (t1 - t0) as f32
            };
            Blend::Hermite { u, dt }
        }
        _ => Blend::Hold,
    }
}

/// Cubic Hermite interpolation of one coordinate: positions `p0`, `p1`, velocities `v0`, `v1`
/// (per second) over an interval of `dt` seconds, at parameter `u`.
#[inline]
pub fn hermite(p0: f64, v0: f32, p1: f64, v1: f32, u: f32, dt: f32) -> f64 {
    interpolate(weights(u, dt), p0, v0, p1, v1)
}

#[inline]
fn weights(u: f32, dt: f32) -> [f64; 4] {
    let u = u as f64;
    let (u2, u3) = (u * u, u * u * u);
    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
    let h10 = u3 - 2.0 * u2 + u;
    let h01 = -2.0 * u3 + 3.0 * u2;
    let h11 = u3 - u2;
    let dt = dt as f64;
    [h00, h10 * dt, h01, h11 * dt]
}

#[inline]
fn interpolate([a, b, c, d]: [f64; 4], p0: f64, v0: f32, p1: f64, v1: f32) -> f64 {
    a * p0 + b * v0 as f64 + c * p1 + d * v1 as f64
}

/// Pose of one body at the chosen blend. `a` is its entry in `s0` (if present there), `b` its
/// entry in `s1`.
#[inline]
pub fn sample_pose(a: Option<&(Row, Pose, Vel)>, b: &(Row, Pose, Vel), blend: Blend) -> Pose {
    PoseSampler::new(blend).sample(a, b)
}

/// Shared by all rows of a frame. The time basis and velocity factors are
/// constant across positions, with the same f64 evaluation order as hermite.
pub(crate) struct PoseSampler {
    pub(crate) blend: Blend,
    weights: [f64; 4],
}

impl PoseSampler {
    #[inline]
    pub(crate) fn new(blend: Blend) -> Self {
        let weights = match blend {
            Blend::Hermite { u, dt } => weights(u, dt),
            _ => [0.; 4],
        };
        Self { blend, weights }
    }

    #[inline(always)]
    pub(crate) fn sample(&self, a: Option<&(Row, Pose, Vel)>, b: &(Row, Pose, Vel)) -> Pose {
        let (_, pb, vb) = b;
        match (self.blend, a) {
            (Blend::Hermite { u, .. }, Some((_, pa, va))) => {
                let mut p = *pb;
                for k in 0..3 {
                    p.pos[k] =
                        interpolate(self.weights, pa.pos[k], va.lin[k], pb.pos[k], vb.lin[k]);
                }
                if pa.rot != pb.rot {
                    p.rot = nlerp(pa.rot, pb.rot, u);
                }
                p.scale = pa.scale + (pb.scale - pa.scale) * u;
                p
            }
            (Blend::Extrapolate { secs }, _) => {
                let mut p = *pb;
                for k in 0..3 {
                    p.pos[k] += (vb.lin[k] * secs) as f64;
                }
                p
            }
            _ => *pb,
        }
    }
}

/// Normalised linear interpolation of unit quaternions along the shorter arc. Adequate between
/// two ticks 8.3 ms apart.
fn nlerp(a: [f32; 4], b: [f32; 4], u: f32) -> [f32; 4] {
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let s = if dot < 0.0 { -1.0 } else { 1.0 };
    let mut q = [0.0f32; 4];
    for k in 0..4 {
        q[k] = a[k] + (s * b[k] - a[k]) * u;
    }
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3])
        .sqrt()
        .max(1e-12);
    [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_follows_the_lead() {
        assert_eq!(
            render_delay(1_500_000),
            TICK_NS,
            "a short lead still renders one tick behind"
        );
        assert_eq!(render_delay(4_300_000), 4_300_000 + TICK_NS / 2);
        assert_eq!(render_delay(11_800_000), 11_800_000 + TICK_NS / 2);
    }

    #[test]
    fn blend_selection() {
        let (t0, t1) = (1_000_000_000u64, 1_000_000_000 + TICK_NS);
        match blend_for(t0 + TICK_NS / 4, Some(t0), t1, false) {
            Blend::Hermite { u, dt } => {
                assert!((u - 0.25).abs() < 1e-4);
                assert!((dt - 1.0 / 120.0).abs() < 1e-6);
            }
            b => panic!("{b:?}"),
        }
        match blend_for(t1 + 2_000_000, Some(t0), t1, false) {
            Blend::Extrapolate { secs } => assert!((secs - 0.002).abs() < 1e-7),
            b => panic!("{b:?}"),
        }
        match blend_for(t1 + 10 * TICK_NS, Some(t0), t1, false) {
            Blend::Extrapolate { secs } => assert!((secs - 1.0 / 120.0).abs() < 1e-6, "then hold"),
            b => panic!("{b:?}"),
        }
        assert_eq!(blend_for(t1 + 5, Some(t0), t1, true), Blend::Hold);
        assert_eq!(blend_for(t1 - 5, None, t1, false), Blend::Hold);
        assert_eq!(
            blend_for(t0 - 5, Some(t0), t1, false),
            Blend::Hermite {
                u: 0.0,
                dt: TICK_NS as f32 * 1e-9
            }
        );
    }

    #[test]
    fn hermite_hits_the_end_points_and_follows_constant_velocity() {
        let dt = 1.0 / 120.0;
        let (p0, p1, v) = (10.0, 10.5, 60.0);
        assert!((hermite(p0, v, p1, v, 0.0, dt) - p0).abs() < 1e-9);
        assert!((hermite(p0, v, p1, v, 1.0, dt) - p1).abs() < 1e-9);
        assert!((hermite(p0, v, p1, v, 0.5, dt) - 10.25).abs() < 1e-6);
        let a = 1200.0f64;
        let x = |t: f64| 0.5 * a * t * t;
        let got = hermite(x(0.0), 0.0, x(dt as f64), (a * dt as f64) as f32, 0.3, dt);
        assert!((got - x(0.3 * dt as f64)).abs() < 1e-6, "{got}");
    }

    #[test]
    fn shared_hermite_weights_match_the_scalar_expression_exactly() {
        for u in [0.0_f32, 0.03, 0.5, 0.9, 1.0] {
            let dt = 1.0_f32 / 120.0;
            let basis = PoseSampler::new(Blend::Hermite { u, dt });
            let (x, d) = (u as f64, dt as f64);
            let (x2, x3) = (x * x, x * x * x);
            for p in [-34_359_738_368.5, -0.0, 0.0, 63.99999, 128.1] {
                let a = (
                    4,
                    Pose::flat(p, 0.),
                    Vel {
                        lin: [-5.3, 0., 0.],
                        ..Vel::default()
                    },
                );
                let b = (
                    4,
                    Pose::flat(p + 0.3, 0.),
                    Vel {
                        lin: [15.2, 0., 0.],
                        ..Vel::default()
                    },
                );
                let expected = (2. * x3 - 3. * x2 + 1.) * p
                    + (x3 - 2. * x2 + x) * d * f64::from(a.2.lin[0])
                    + (-2. * x3 + 3. * x2) * (p + 0.3)
                    + (x3 - x2) * d * f64::from(b.2.lin[0]);
                assert_eq!(
                    basis.sample(Some(&a), &b).pos[0].to_bits(),
                    expected.to_bits()
                );
            }
        }
    }

    #[test]
    fn sample_pose_modes() {
        let a = (
            7u32,
            Pose::flat(0.0, 0.0),
            Vel {
                lin: [120.0, 0.0, 0.0],
                ang: [0.0; 3],
            },
        );
        let b = (
            7u32,
            Pose::flat(1.0, 0.0),
            Vel {
                lin: [120.0, 0.0, 0.0],
                ang: [0.0; 3],
            },
        );
        let mid = sample_pose(
            Some(&a),
            &b,
            Blend::Hermite {
                u: 0.5,
                dt: 1.0 / 120.0,
            },
        );
        assert!((mid.pos[0] - 0.5).abs() < 1e-6);
        let ahead = sample_pose(Some(&a), &b, Blend::Extrapolate { secs: 0.002 });
        assert!((ahead.pos[0] - 1.24).abs() < 1e-6);
        assert_eq!(sample_pose(Some(&a), &b, Blend::Hold).pos[0], 1.0);
        assert_eq!(
            sample_pose(
                None,
                &b,
                Blend::Hermite {
                    u: 0.5,
                    dt: 1.0 / 120.0
                }
            )
            .pos[0],
            1.0
        );
    }
}
