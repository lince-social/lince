use crate::scalar_study::{Specimen, Study, range};
pub struct Method;

struct Balance {
    torque: f64,
    flexor_arm: f64,
    extensor_arm: f64,
    min_flexor: f64,
    max_flexor: f64,
    max_extensor: f64,
}
impl Balance {
    fn projection(&self) -> String {
        format!(
            "Synthetic isometric force ranges: flexor {:.4}–{:.4} N, extensor 0–{:.4} N",
            self.min_flexor, self.max_flexor, self.max_extensor
        )
    }
}
pub fn observer_projection(s: &Specimen) -> Option<String> {
    if !Method::admits_source(&s.source)
        || s.parameters.len() > 800
        || !(4..=128).contains(&s.resolution)
    {
        return None;
    }
    Some(balance(s).ok()?.projection())
}

impl Study for Method {
    const METHOD: &'static str = "science.isometric_force/1";
    const TITLE: &'static str = "Isometric cable force";
    const LABELS: &'static str =
        "external_N  lever_m  flexor_arm_m  extensor_arm_m  flexor_max_N  extensor_max_N";
    const DEFAULT: &'static str = "10 0.2 0.04 0.03 150 80";
    const SOURCE: &'static str = "synthetic-hinge@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        let Balance {
            torque,
            flexor_arm: rf,
            extensor_arm: re,
            min_flexor: minf,
            max_flexor: hi_f,
            max_extensor: hi_e,
        } = balance(s)?;
        let mut worst = 0f64;
        for j in 0..=s.resolution {
            let ext = hi_e * j as f64 / s.resolution as f64;
            let flex = (torque + ext * re) / rf;
            worst = worst.max((flex * rf - ext * re - torque).abs());
        }
        let ref_ext = 40f64.min(hi_e);
        let ref_f = (torque + ref_ext * re) / rf;
        Ok(format!(
            "Synthetic force-gauge and geometry inputs · external moment {torque:.4} N·m\nIsometric flexor force {minf:.4}–{hi_f:.4} N · extensor 0–{hi_e:.4} N · linear force–activation at optimum length\nSilent antagonist: {minf:.3} N; alternative at {ref_ext:.2} N antagonist: {ref_f:.3} N · residual {worst:.3e} N·m\nProjected report contains synthetic forces and ranges only."
        ))
    }
}

fn balance(s: &Specimen) -> Result<Balance, String> {
    let [load, lever, rf, re, maxf, maxe] = s.parse()?;
    range(load, 0., 100.)?;
    range(lever, 0.01, 1.)?;
    range(rf, 0.002, 0.2)?;
    range(re, 0.002, 0.2)?;
    range(maxf, 1., 500.)?;
    range(maxe, 1., 500.)?;
    let torque = load * lever;
    let minf = torque / rf;
    if minf > maxf {
        return Err("External torque exceeds allowable actuator capacities".into());
    }
    let hi_e = maxe.min((maxf * rf - torque) / re);
    let hi_f = (torque + hi_e * re) / rf;
    Ok(Balance {
        torque,
        flexor_arm: rf,
        extensor_arm: re,
        min_flexor: minf,
        max_flexor: hi_f,
        max_extensor: hi_e,
    })
}
