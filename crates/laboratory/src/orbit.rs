pub const METHOD: &str = "study.orbit/1";
use crate::study_input::*;
use std::f64::consts::TAU;
type State = [f64; 4];
fn deriv(q: State) -> State {
    let r = q[0].hypot(q[1]);
    [q[2], q[3], -q[0] / r.powi(3), -q[1] / r.powi(3)]
}
fn plus(q: State, h: f64, k: State) -> State {
    std::array::from_fn(|i| q[i] + h * k[i])
}
fn rk4(q: State, h: f64) -> State {
    let a = deriv(q);
    let b = deriv(plus(q, h / 2., a));
    let c = deriv(plus(q, h / 2., b));
    let d = deriv(plus(q, h, c));
    std::array::from_fn(|i| q[i] + h / 6. * (a[i] + 2. * b[i] + 2. * c[i] + d[i]))
}
fn advance(mut q: State, end: f64, mut h: f64) -> Result<(State, usize), String> {
    let mut t = 0.;
    for eval in 0..65536 {
        if t >= end {
            return Ok((q, eval));
        }
        h = h.min(end - t);
        let full = rk4(q, h);
        let halves = rk4(rk4(q, h / 2.), h / 2.);
        let delta: State = std::array::from_fn(|i| (halves[i] - full[i]) / 15.);
        let err = delta.iter().map(|v| v.abs()).fold(0., f64::max);
        if !err.is_finite() {
            return Err("nonfinite orbit estimate".into());
        }
        if err <= 1e-10 {
            q = plus(halves, 1., delta);
            t += h;
        }
        h *= if err == 0. {
            2.
        } else {
            (0.9 * (1e-10 / err).powf(0.2)).clamp(0.2, 2.)
        };
    }
    Err("orbit step quota reached".into())
}
// Exact Kepler drift of the unperturbed WH split. The perturbation kick vanishes here.
fn drift(e: f64, mean: f64) -> Result<State, String> {
    let mean = mean.rem_euclid(TAU);
    let mut anomaly = mean;
    for _ in 0..32 {
        let (s, c) = anomaly.sin_cos();
        let delta = (anomaly - e * s - mean) / (1. - e * c);
        if delta.abs() < 1e-14 {
            let b = (1. - e * e).sqrt();
            let rate = 1. / (1. - e * c);
            return Ok([c - e, b * s, -s * rate, b * c * rate]);
        }
        anomaly -= delta;
    }
    Err("Kepler drift did not converge".into())
}
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(
        bytes,
        b"Planar bound Kepler orbit in canonical units revision 1",
    )?;
    let [e, t, n] = fields(p)?;
    let e = number(&e, "eccentricity", 0.0..=0.8)?;
    let periods = number(&t, "periods", 0.0..=8.)?;
    let n = integer(&n, "starting steps", 8..=256)?;
    let start = [1. - e, 0., 0., ((1. + e) / (1. - e)).sqrt()];
    let end = TAU * periods;
    let (coarse, attempts) = advance(start, end, TAU / n as f64)?;
    let (fine, refined) = advance(start, end, TAU / (2 * n) as f64)?;
    let reference = drift(e, end)?;
    let dist = |p: State, q: State| (p[0] - q[0]).hypot(p[1] - q[1]);
    let energy = (fine[2] * fine[2] + fine[3] * fine[3]) / 2. - 1. / fine[0].hypot(fine[1]);
    let angular = fine[0] * fine[3] - fine[1] * fine[2];
    let aps = advance(start, TAU / 2., TAU / n as f64)?.0;
    Ok(format!("Planar heliocentric inertial frame · GM=a=1 in canonical units\nInitial {start:?} · t={end:.9} · adaptive extrapolated RK state {fine:?}\nKepler drift {reference:?} · coarse/fine position error {:.3e} and {:.3e} · attempts {attempts}/{refined}\nSpecific energy {energy:.10} (exact −0.5) · angular momentum {angular:.10} (exact {:.10})\nHalf-period apocentre x {:.10}, reference {:.10} · half-period y {:.3e} (reference 0)",dist(coarse,reference),dist(fine,reference),(1.-e*e).sqrt(),aps[0],-1.-e,aps[1]).into_bytes())
}
