//! The Robertson well-mixed kinetics benchmark on the M6 implicit tableau and partial-pivot LU.
use crate::{Error, linear::Plan, step::sdirk2};
use std::collections::BTreeSet;
fn rate(y: &[f64]) -> [f64; 3] {
    let a = 0.04 * y[0];
    let b = 1e4 * y[1] * y[2];
    let c = 3e7 * y[1] * y[1];
    [-a + b, a - b - c, c]
}
fn stage(plan: &Plan, history: &[f64], h: f64, guess: &[f64]) -> Result<Vec<f64>, Error> {
    let mut y = guess.to_vec();
    for _ in 0..16 {
        let f = rate(&y);
        let residual: [f64; 3] = std::array::from_fn(|i| y[i] - history[i] - h * f[i]);
        if residual.iter().all(|v| v.abs() < 2e-13) {
            return Ok(y);
        }
        let mut sys = plan.system();
        for (i, &r) in residual.iter().enumerate() {
            sys.add(Some(i), Some(i), 1.);
            sys.rhs(Some(i), -r)
        }
        // Only the seven structural nonzeros are stamped.
        let b = 1e4 * y[2];
        let c = 1e4 * y[1];
        let d = 6e7 * y[1];
        for (i, j, v) in [
            (0, 0, -0.04),
            (0, 1, b),
            (0, 2, c),
            (1, 0, 0.04),
            (1, 1, -b - d),
            (1, 2, -c),
            (2, 1, d),
        ] {
            sys.add(Some(i), Some(j), -h * v)
        }
        let delta = sys.solve()?;
        for (i, v) in delta.into_iter().enumerate() {
            y[i] += v
        }
        if !y.iter().all(|v| v.is_finite()) {
            return Err(Error::NonConverged);
        }
    }
    Err(Error::NonConverged)
}
fn single(plan: &Plan, y: &[f64], dt: f64) -> Result<Vec<f64>, Error> {
    sdirk2(
        y.to_vec(),
        y,
        dt,
        |hist, h, x| stage(plan, hist, h, x),
        |hist, x, a| {
            for (v, r) in hist.iter_mut().zip(rate(x)) {
                *v += a * r
            }
        },
    )
}
pub struct Trajectory {
    pub fractions: Vec<[f64; 3]>,
    pub accepted: u32,
    pub rejected: u32,
}
pub fn robertson(
    times: &[f64],
    initial_step: f64,
    max_step: f64,
    tolerance: f64,
) -> Result<Trajectory, Error> {
    if !(1e-9..=0.01).contains(&initial_step)
        || !(0.001..=10.).contains(&max_step)
        || !(1e-9..=1e-3).contains(&tolerance)
        || times.len() > 100
        || times.is_empty()
        || times.iter().any(|v| !(0.00001..=40.).contains(v))
        || times.windows(2).any(|t| t[1] <= t[0])
    {
        return Err(Error::InvalidModel);
    }
    let plan = Plan::new(vec![
        BTreeSet::from([1, 2]),
        BTreeSet::from([0, 2]),
        BTreeSet::from([0, 1]),
    ]);
    let mut y = vec![1., 0., 0.];
    let mut t = 0.;
    let mut dt = initial_step.min(max_step);
    let mut result = Trajectory {
        fractions: vec![],
        accepted: 0,
        rejected: 0,
    };
    for &target in times {
        while t < target {
            if result.accepted + result.rejected >= 20000 {
                return Err(Error::ResourceLimit);
            }
            let h = dt.min(target - t);
            if t + h == t {
                return Err(Error::TimeResolution);
            }
            let trial = (|| -> Result<_, Error> {
                let coarse = single(&plan, &y, h)?;
                let mid = single(&plan, &y, h / 2.)?;
                let fine = single(&plan, &mid, h / 2.)?;
                if fine.iter().any(|v| *v < -1e-12 || !v.is_finite()) {
                    return Err(Error::NonConverged);
                }
                let err = (0..3)
                    .map(|i| {
                        (fine[i] - coarse[i]).abs()
                            / (3. * (1e-12 + tolerance * y[i].abs().max(fine[i].abs())))
                    })
                    .fold(0., f64::max);
                Ok((fine, err))
            })();
            match trial {
                Ok((fine, err)) if err <= 1. => {
                    y = fine;
                    t = if h == target - t { target } else { t + h };
                    result.accepted += 1;
                    dt = (h * (0.9 * err.max(1e-12).powf(-1. / 3.)).clamp(0.3, 3.)).min(max_step)
                }
                _ => {
                    dt = h / 2.;
                    result.rejected += 1;
                    if dt < 1e-14 {
                        return Err(Error::NonConverged);
                    }
                }
            }
        }
        result.fractions.push([y[0], y[1], y[2]])
    }
    Ok(result)
}
