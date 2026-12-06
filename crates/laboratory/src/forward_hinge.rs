use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.forward_hinge/1";
    const TITLE: &'static str = "Forward hinge motion";
    const LABELS: &'static str = "inertia_kg_m2  stiffness_Nm_per_rad  angle_rad  phase_cycles";
    const DEFAULT: &'static str = "0.05 2 0.2 0.25";
    const SOURCE: &'static str = "synthetic-hinge@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        let [inertia, k, theta0, cycles] = s.parse()?;
        range(inertia, 0.001, 5.)?;
        range(k, 0.01, 50.)?;
        range(theta0, -0.5, 0.5)?;
        range(cycles, 0.01, 2.)?;
        let om = (k / inertia).sqrt();
        let duration = 2. * std::f64::consts::PI * cycles / om;
        let steps = (s.resolution as f64 * cycles).ceil().max(4.) as usize;
        let dt = duration / steps as f64;
        if dt * om >= 2. {
            return Err("Step outside Verlet stability interval".into());
        }
        let mut e = theta0;
        let mut v = 0.;
        let mut max_angle_error = 0f64;
        let mut max_speed_error = 0f64;
        let initial = 0.5 * k * e * e;
        let mut samples = String::new();
        for i in 1..=steps {
            v -= 0.5 * dt * k * e / inertia;
            e += dt * v;
            v -= 0.5 * dt * k * e / inertia;
            let t = i as f64 * dt;
            let reference = theta0 * (om * t).cos();
            let reference_speed = -theta0 * om * (om * t).sin();
            max_angle_error = max_angle_error.max((e - reference).abs());
            max_speed_error = max_speed_error.max((v - reference_speed).abs());
            if i % (steps / 4).max(1) == 0 || i == steps {
                samples.push_str(&format!(
                    "\n{t:.5} s · {e:.7} rad · reference {reference:.7} rad"
                ));
            }
        }
        let energy = 0.5 * (inertia * v * v + k * e * e);
        Ok(format!(
            "Hinge about local z · from {theta0} rad and 0 rad/s · rest angle 0 · {} steps of {dt:.6} s\nMax angle error {max_angle_error:.4e} rad · max speed error {max_speed_error:.4e} rad/s · terminal angular speed {v:.6} rad/s · energy change {:.4e} J\nFrequency sensitivity dω/dI = {:.6} (rad/s)/(kg·m²) · dω/dk = {:.6} (rad/s)/(N·m/rad){samples}",
            steps,
            energy - initial,
            -0.5 * om / inertia,
            0.5 * om / k
        ))
    }
}
