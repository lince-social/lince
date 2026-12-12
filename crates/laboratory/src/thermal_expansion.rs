use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.thermal_expansion/1";
    const TITLE: &'static str = "Thermal bar expansion";
    const LABELS: &'static str =
        "length_m  left_K  right_K  reference_K  expansion_per_K  structural_length_m";
    const DEFAULT: &'static str = "1 300 400 300 0.000012 1";
    const DOMAIN: &'static str = "TE-158/1 · matching 1-D axes of 0.01–10 m · 200–500 K · free expansion from one fixed datum · linear temperature profile";
    const SOURCE: &'static str = "slab@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        use lince_world::steady_heat::{Face, solve};
        let [l, tl, tr, t0, alpha, target] = s.parse()?;
        range(l, 0.01, 10.)?;
        range(tl, 200., 500.)?;
        range(tr, 200., 500.)?;
        range(t0, 200., 500.)?;
        range(alpha, 1e-7, 1e-4)?;
        if (l - target).abs() > 1e-12 * l {
            return Err("Structural axis extent differs from source; extrapolation refused".into());
        }
        let n = s.resolution;
        let field = solve(l, 0.01, 15., [Face::Fixed(tl), Face::Fixed(tr)], 8)?;
        let mut expansion = 0.;
        let mut interp = 0f64;
        for i in 0..n {
            let x = target * (i as f64 + 0.5) / n as f64;
            let pair = field
                .samples
                .windows(2)
                .find(|a| a[0].0 <= x && x <= a[1].0)
                .ok_or("thermal mesh does not cover structural integration point")?;
            let [(x0, t_a), (x1, t_b)] = [pair[0], pair[1]];
            let temp = t_a + (x - x0) * (t_b - t_a) / (x1 - x0);
            interp = interp.max((temp - (tl + (tr - tl) * x / l)).abs());
            expansion += alpha * (temp - t0) * target / n as f64;
        }
        let exact = alpha * l * ((tl + tr) / 2. - t0);
        // Linear interpolation and midpoint integration are exact for this
        // profile. Allow roundoff and the admitted 1e-12 relative axis mismatch.
        let comparison = [
            crate::study_input::comparison("Transfer", interp, 1e-9, "K"),
            crate::study_input::comparison("Displacement", expansion - exact, 1e-11 * l, "m"),
        ]
        .join("\n");
        Ok(format!(
            "Common local X (m), kelvin; midpoint interpolation · {} thermal nodes → {} structural cells\nFree axial expansion {expansion:.9} m · reference {exact:.9} m · |error| {:.3e} m · max field transfer error {interp:.3e} K\n{comparison}",
            field.samples.len(),
            n,
            (expansion - exact).abs()
        ))
    }
}
