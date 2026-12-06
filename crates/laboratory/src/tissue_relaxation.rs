use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.tissue_relaxation/1";
    const TITLE: &'static str = "Synthetic tissue relaxation";
    const LABELS: &'static str = "traction_Pa  length_mm  time_s  modulus_uncertainty";
    const DEFAULT: &'static str = "51.25 10 1 0.05";
    const SOURCE: &'static str = "synthetic-phantom@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        use crate::synthetic_viscoelastic::History;
        let [stress, l, time, unc] = s.parse()?;
        range(stress, 1., 95.)?;
        range(l, 1., 100.)?;
        range(time, 0.01, 3.)?;
        range(unc, 0., 0.2)?;
        let n = s.resolution;
        let predict = |p: f64, n: usize| {
            let dt = time / n as f64;
            let mut z = 0.;
            let mut e = History::strain_for(p, 0.);
            for _ in 0..n {
                let (mut lo, mut hi) = (0., 0.2);
                for _ in 0..54 {
                    let m = 0.5 * (lo + hi);
                    let znext = (z + dt * m) / (1. + dt);
                    let residual = (History {
                        strain: m,
                        viscous: znext,
                    })
                    .stress()
                        - p;
                    if residual < 0. { lo = m } else { hi = m }
                }
                e = (lo + hi) * 0.5;
                z = (z + dt * e) / (1. + dt);
            }
            e
        };
        let coarse = predict(stress, n);
        let fine_steps = n * 2;
        let e = predict(stress, fine_steps);
        let initial = History::strain_for(stress, 0.);
        let mut lo = initial;
        let mut hi = 0.2;
        for _ in 0..64 {
            let m = 0.5 * (lo + hi);
            if 1000. * m + 10000. * m * m * m < stress {
                lo = m
            } else {
                hi = m
            }
        }
        let equilibrium = 0.5 * (lo + hi);
        lo = initial;
        hi = equilibrium;
        // Integrate the independently separated ODE using Simpson quadrature, then invert elapsed time.
        for _ in 0..54 {
            let trial = 0.5 * (lo + hi);
            let dx = (trial - initial) / 128.;
            let mut sum = 0.;
            for j in 0..=128 {
                let x = initial + dx * j as f64;
                let w = if j == 0 || j == 128 {
                    1.
                } else if j % 2 == 0 {
                    2.
                } else {
                    4.
                };
                sum += w * (1400. + 30000. * x * x) / (stress - 1000. * x - 10000. * x * x * x);
            }
            if sum * dx / 3. < time {
                lo = trial
            } else {
                hi = trial
            }
        }
        let reference = (lo + hi) * 0.5;
        Ok(format!(
            "NSM-154/1 · synthetic coupon {} · creep at {time:.4} s\n{n} to {fine_steps} time steps · coarse error {:.3e} mm · refined extension {:.7} mm · reference {:.7} mm · error {:.3e} mm · relaxed limit {:.7} mm\nModulus range gives {:.7}–{:.7} mm. Source permission: public synthetic coupon.",
            s.source,
            (coarse - reference).abs() * l,
            e * l,
            reference * l,
            (e - reference).abs() * l,
            equilibrium * l,
            l * predict(stress / (1. + unc), fine_steps),
            l * predict(stress / (1. - unc), fine_steps)
        ))
    }
}
