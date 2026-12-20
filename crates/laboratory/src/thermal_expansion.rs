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

/// Free expansion along the same through-thickness coordinate used by the
/// slab solver. Piecewise linear temperature, constant alpha. The coefficient
/// and temperature intervals are systematic over the full length.
pub fn transfer_mm(length_mm:f64, field_k:&[f64], reference_k:f64, alpha_per_k:[f64;2],
    temperature_error_k:f64)->Result<(f64,f64),String>{
    if !(2..=4097).contains(&field_k.len()) || !(0.001..=10000.).contains(&length_mm)
        || !(1.0..=5000.).contains(&reference_k) || field_k.iter().any(|t|!(1.0..=5000.).contains(t))
        || !(0.0..=5000.).contains(&temperature_error_k) {
        return Err("Review the thermal field, free length and temperature uncertainty".into())
    }
    let [alpha,uncertainty]=alpha_per_k;
    if !alpha.is_finite() || !uncertainty.is_finite() || uncertainty<0.
        || field_k.iter().any(|t|((t-reference_k).abs()+temperature_error_k)*(alpha.abs()+uncertainty)>0.01){
        return Err("Outside the one percent linear expansion range".into())
    }
    let dx=length_mm/(field_k.len()-1) as f64;
    let integral=field_k.windows(2).map(|v|((v[0]+v[1])*0.5-reference_k)*dx).sum::<f64>();
    let nominal=alpha*integral;
    let bound=integral.abs()*uncertainty+length_mm*temperature_error_k*(alpha.abs()+uncertainty);
    Ok((nominal,bound))
}

#[cfg(test)]
mod transfer_tests{
    #[test]
    fn gradient_and_systematic_uncertainty(){
        // 50 K mean rise on 100 mm at 12 ppm/K.
        let (travel,u)=super::transfer_mm(100.,&[300.,325.,350.,375.,400.],300.,[12e-6,1e-6],1.).unwrap();
        assert!((travel-0.060).abs()<1e-10);
        assert!((u-0.0063).abs()<1e-10);
        assert!(super::transfer_mm(100.,&[300.],300.,[12e-6,1e-6],0.).is_err());
    }
}
