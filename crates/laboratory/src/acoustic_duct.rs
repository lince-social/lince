use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.acoustic_duct/1";
    const TITLE: &'static str = "Acoustic duct response";
    const LABELS: &'static str = "length_m  receiver_fraction  phase_cycles";
    const DEFAULT: &'static str = "1 0.25 0.375";
    const DOMAIN: &'static str = "AD-161/1 · rigid lossless 1-D duct · single longitudinal mode · c 343 m/s · length 0.1–10 m · 0.001–2 periods";
    const SOURCE: &'static str = "duct@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        let [l, pos, cycles] = s.parse()?;
        range(l, 0.1, 10.)?;
        range(pos, 0., 1.)?;
        range(cycles, 0.001, 2.)?;
        let n = s.resolution;
        let (value, steps) = receiver(l, pos, cycles, n);
        let (coarse, coarse_steps) = receiver(l, pos, cycles, n / 2);
        let c = 343.;
        let duration = 2. * l / c * cycles;
        let pi = std::f64::consts::PI;
        let exact = (pi * pos).cos() * (2. * pi * cycles).cos();
        // The discrete cosine mode advances by 2 asin(CFL sin(pi/2n)).
        // Bound pressure error by phase lag plus linear interpolation error.
        let cfl = c * duration * n as f64 / (l * steps as f64);
        let phase = 2. * steps as f64 * (cfl * (pi / (2. * n as f64)).sin()).asin();
        let limit = (phase - 2. * pi * cycles).abs() + pi.powi(2) / (8. * (n * n) as f64) + 1e-10;
        let comparison =
            crate::study_input::comparison("Receiver pressure", value - exact, limit, "Pa");
        Ok(format!(
            "Rigid ends · cosine initial pressure 1 Pa · f {:.4} Hz · receiver x={:.5} m\nPressure {value:.8} Pa at {duration:.6} s · reference {exact:.8} Pa · error {:.3e} Pa\n{steps} time steps · {} pressure values in three layers\nCoarser {} cells, {coarse_steps} steps: error {:.3e} Pa\n{comparison}",
            c / (2. * l),
            l * pos,
            (value - exact).abs(),
            3 * (n + 1),
            n / 2,
            (coarse - exact).abs()
        ))
    }
}

fn receiver(l: f64, pos: f64, cycles: f64, n: usize) -> (f64, usize) {
    let pi = std::f64::consts::PI;
    let c = 343.;
    let dx = l / n as f64;
    let duration = 2. * l / c * cycles;
    let steps = (duration * c / (0.75 * dx)).ceil() as usize;
    let r = (c * duration / (steps as f64 * dx)).powi(2);
    let mut p = (0..=n)
        .map(|j| (pi * j as f64 / n as f64).cos())
        .collect::<Vec<_>>();
    let lap = |a: &[f64], j: usize| {
        a[if j == 0 { 1 } else { j - 1 }] + a[if j == n { n - 1 } else { j + 1 }] - 2. * a[j]
    };
    let mut old = (0..=n)
        .map(|j| p[j] + 0.5 * r * lap(&p, j))
        .collect::<Vec<_>>();
    let mut next = vec![0.; n + 1];
    for _ in 0..steps {
        for (j, v) in next.iter_mut().enumerate() {
            *v = 2. * p[j] - old[j] + r * lap(&p, j)
        }
        std::mem::swap(&mut p, &mut old);
        std::mem::swap(&mut p, &mut next);
    }
    let grid = pos * n as f64;
    let j = (grid as usize).min(n - 1);
    let value = p[j] + (grid - j as f64) * (p[j + 1] - p[j]);
    (value, steps)
}
