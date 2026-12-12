use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.soil_settlement/1";
    const TITLE: &'static str = "Corridor settlement";
    const LABELS: &'static str =
        "station_m  thickness_m  surcharge_kPa  mv_per_MPa  Tv  relative_uncertainty";
    const DEFAULT: &'static str = "20 2 50 0.5 0.2 0.1";
    const DOMAIN: &'static str = "CONS-157/1 · one uniform single-drained layer · instantaneous load · synthetic compressibility · Tv 0.01–1 · Terzaghi series, 48 terms";
    const SOURCE: &'static str = "corridor@1";
    fn admits_source(source: &str) -> bool {
        source == Self::SOURCE
            || source
                .strip_prefix("corridor-section@")
                .is_some_and(|v| v.len() == 16 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    }
    fn solve(s: &Specimen) -> Result<String, String> {
        if s.parameters.split_whitespace().any(|v| v == "?") {
            return Err(
                "Selected corridor section has no soil observation; settlement unavailable".into(),
            );
        }
        let [station, h, load, mv, t, uncertainty] = s.parse()?;
        range(station, 0., 1e5)?;
        range(h, 0.1, 20.)?;
        range(load, 1., 100.)?;
        range(mv, 0.01, 1.)?;
        range(t, 0.01, 1.)?;
        range(uncertainty, 0., 0.5)?;
        let n = s.resolution;
        let steps = (t * (n * n) as f64 / 0.45).ceil() as usize;
        let r = t * (n * n) as f64 / steps as f64;
        let mut u = vec![1.; n + 1];
        u[0] = 0.;
        let mut next = u.clone();
        for _ in 0..steps {
            for j in 1..n {
                next[j] = u[j] + r * (u[j - 1] - 2. * u[j] + u[j + 1]);
            }
            next[n] = u[n] + 2. * r * (u[n - 1] - u[n]);
            std::mem::swap(&mut u, &mut next);
        }
        let frac = 1. - (u[1..n].iter().sum::<f64>() + 0.5 * u[n]) / n as f64;
        let pi = std::f64::consts::PI;
        let exact = 1.
            - (0..48)
                .map(|k| {
                    let a = ((2 * k + 1) as f64 * pi).powi(2);
                    8. / a * (-a * t / 4.).exp()
                })
                .sum::<f64>();
        let full = h * mv * load;
        let observed = full * frac;
        // Numerical target relative to final settlement, separate from the
        // uncertainty of the input compressibility and valid near zero time.
        let comparison = crate::study_input::comparison(
            "Settlement (1% of full consolidation)",
            full * (frac - exact),
            0.01 * full,
            "mm",
        );
        Ok(format!(
            "Section {station:.2} m · t·cv/H² {t:.3} · settlement {observed:.4} mm · reference {:.4} mm · |error| {:.3e} mm\nCompressibility range {:.4}–{:.4} mm · {} time steps\n{comparison}",
            full * exact,
            full * (frac - exact).abs(),
            observed * (1. - uncertainty),
            observed * (1. + uncertainty),
            steps
        ))
    }
}
