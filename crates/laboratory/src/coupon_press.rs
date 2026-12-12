use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.coupon_press/1";
    const TITLE: &'static str = "Press and release a coupon";
    const LABELS: &'static str =
        "thickness_mm  width_mm  length_mm  shortening_fraction  hold_s [| prior viscous strain]";
    const DEFAULT: &'static str = "10 20 35 0.05 1";
    const DOMAIN: &'static str = "PRESS-156/1 · isothermal flat blank, frictionless parallel platens · shortening 0.1–10 % · hold 0.01–3 s · excludes tooling contact and plastic set";
    const SOURCE: &'static str = "blank@1";
    fn admits_source(source: &str) -> bool {
        source == Self::SOURCE
            || source
                .strip_prefix("drawing/")
                .and_then(|s| s.split_once('@'))
                .is_some_and(|(id, revision)| {
                    [id, revision].iter().all(|part| {
                        !part.is_empty()
                            && part
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    })
                })
    }
    fn solve(s: &Specimen) -> Result<String, String> {
        use crate::synthetic_viscoelastic::History;
        let mut spec = s.clone();
        let mut prior = 0.;
        if let Some((parameters, history)) = s.parameters.split_once('|') {
            prior = range(
                history
                    .trim()
                    .parse()
                    .map_err(|_| "invalid prior viscous strain")?,
                -0.1,
                0.1,
            )?;
            spec.parameters = parameters.trim().to_owned();
        }
        let [h, w, l, short, t] = spec.parse()?;
        range(h, 0.1, 50.)?;
        range(w, 1., 500.)?;
        range(l, 1., 500.)?;
        range(short, 0.001, 0.1)?;
        range(t, 0.01, 3.)?;
        let mut mat = History {
            strain: -short,
            viscous: prior,
        };
        for _ in 0..s.resolution {
            mat.hold(t / s.resolution as f64);
        }
        let pressure = -mat.stress();
        let force = pressure * w * l * 1e-6;
        let free_e = History::strain_for(0., mat.viscous);
        let exact_z = -short + (prior + short) * (-t).exp();
        let mut exact = 0.;
        for _ in 0..10 {
            exact -= (1400. * exact + 10000. * f64::powi(exact, 3) - 400. * exact_z)
                / (1400. + 30000. * exact * exact);
        }
        // At zero stress the release strain changes by at most 400/1400
        // times the internal strain error. Bound the backward Euler lag.
        let lag = t.powi(2) / (2. * s.resolution as f64);
        let limit = h * (400. / 1400.) * (prior + short).abs() * lag + 1e-11;
        let comparison =
            crate::study_input::comparison("Release height", h * (free_e - exact), limit, "mm");
        Ok(format!(
            "Blank {} · {:.3} × {:.3} × {:.3} mm · prior viscous strain {prior}\nPress height {:.6} mm · end load {:.6} N · release height {:.6} mm\nIndependent release {:.6} mm · |error| {:.4e} mm · exported viscous strain {:.7}\n{comparison}",
            s.source,
            l,
            w,
            h,
            h * (1. - short),
            force,
            h * (1. + free_e),
            h * (1. + exact),
            h * (free_e - exact).abs(),
            mat.viscous
        ))
    }
}
