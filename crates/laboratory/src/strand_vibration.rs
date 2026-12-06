use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.strand_vibration/1";
    const TITLE: &'static str = "Attached strand vibration";
    const LABELS: &'static str = "length_m  tension_N  mass_per_m  amplitude_m  phase_cycles";
    const DEFAULT: &'static str = "0.1 0.1 0.001 0.0001 0.25";
    const SOURCE: &'static str = "rig-strand@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        let [l, tension, mu, amp, cycles] = s.parse()?;
        range(l, 0.02, 1.)?;
        range(tension, 0.01, 1.)?;
        range(mu, 1e-4, 0.05)?;
        range(amp / l, 1e-5, 0.01)?;
        range(cycles, 0.01, 1.)?;
        let n = s.resolution;
        let pi = std::f64::consts::PI;
        let dx = l / n as f64;
        let ea = 10. * tension;
        let rest = dx / (1. + tension / ea);
        let mass = mu * dx;
        let duration = 2. * l * (mu / tension).sqrt() * cycles;
        let steps = (duration / (0.2 * dx * (mu / ea).sqrt())).ceil() as usize;
        let dt = duration / steps as f64;
        let mut x = (0..=n)
            .map(|i| [i as f64 * dx, amp * (pi * i as f64 / n as f64).sin()])
            .collect::<Vec<_>>();
        x[n][1] = 0.;
        let mut last = x.clone();
        let compliance = rest / (ea * dt * dt);
        let mut lambda = vec![0.; n];
        for _ in 0..steps {
            lambda.fill(0.);
            for i in 1..n {
                let old = x[i];
                for k in 0..2 {
                    x[i][k] += old[k] - last[i][k]
                }
                last[i] = old;
            }
            for sweep in 0..4 {
                for k in 0..n {
                    let j = if sweep % 2 == 0 { k } else { n - k - 1 };
                    let a = x[j];
                    let b = x[j + 1];
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let len = d[0].hypot(d[1]);
                    if len < 1e-12 {
                        return Err("collapsed strand edge".into());
                    }
                    let w0 = if j == 0 { 0. } else { 1. / mass };
                    let w1 = if j + 1 == n { 0. } else { 1. / mass };
                    let change = (-(len - rest) - compliance * lambda[j]) / (w0 + w1 + compliance);
                    lambda[j] += change;
                    for axis in 0..2 {
                        x[j][axis] -= w0 * d[axis] / len * change;
                        x[j + 1][axis] += w1 * d[axis] / len * change;
                    }
                }
            }
        }
        let mid = n / 2;
        let pos = mid as f64 / n as f64;
        let exact = amp * (pi * pos).sin() * (2. * pi * cycles).cos();
        let ei = 1e-4 * tension * l * l / (pi * pi);
        let q = pi / l;
        let kd = 2. * (pi / (2. * n as f64)).sin() / dx;
        let omega = ((tension * kd * kd + ei * kd.powi(4)) / mu).sqrt();
        let mut amplitude = amp;
        let mut v = 0.;
        for _ in 0..steps {
            v -= 0.5 * dt * omega * omega * amplitude;
            amplitude += dt * v;
            v -= 0.5 * dt * omega * omega * amplitude;
        }
        let rod = amplitude * (pi * pos).sin();
        let rod_ref = amp
            * (pi * pos).sin()
            * (duration * ((tension * q * q + ei * q.powi(4)) / mu).sqrt()).cos();
        let strand_bytes = (x.capacity() + last.capacity()) * std::mem::size_of::<[f64; 2]>()
            + lambda.capacity() * std::mem::size_of::<f64>();
        Ok(format!(
            "One strand · anchor A (0,0) m · anchor B ({l},0) m · {n} edges · {steps} steps of {dt:.5e} s · {strand_bytes} strand buffer bytes\nXPBD ordinate {:.7e} m · string reference {exact:.7e} · error {:.3e} m\nLinear tensioned rod one-mode ordinate {rod:.7e} m · rod reference {rod_ref:.7e} · error {:.3e} m · EI {ei:.3e} N·m²",
            x[mid][1],
            (x[mid][1] - exact).abs(),
            (rod - rod_ref).abs()
        ))
    }
}
