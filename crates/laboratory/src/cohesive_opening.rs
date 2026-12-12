use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.cohesive_opening/1";
    const TITLE: &'static str = "Cohesive opening";
    const LABELS: &'static str = "opening_mm  area_m2 [| prior maximum in m]";
    const DEFAULT: &'static str = "4 0.01";
    const DOMAIN: &'static str = "CZ-155/1 · mode I only · 0.01–4 mm · peak 1000 Pa at 1 mm · separation work 2 J/m² · secant unloading and reloading · no moving crack";
    const SOURCE: &'static str = "interface@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        let mut input = s.clone();
        let mut prior = 0.;
        if let Some((params, history)) = s.parameters.split_once('|') {
            input.parameters = params.trim().into();
            prior = serde_json::from_str::<Option<f64>>(history.trim())
                .map_err(|_| "invalid opening history")?
                .ok_or("transfer requires maximum opening")?;
            range(prior, 0., 0.004)?;
        }
        let [opening, area] = input.parse()?;
        range(opening, 0.01, 4.)?;
        range(area, 1e-6, 1.)?;
        let final_d = opening * 0.001;
        let peak = 0.001;
        let end = 0.004;
        let envelope = |d: f64| {
            if d <= peak {
                1000. * d / peak
            } else {
                1000. * (end - d) / (end - peak)
            }
        };
        let exact = |d: f64| {
            if d <= peak {
                500. * d * d / peak
            } else {
                0.5 + (d - peak) * (1000. + envelope(d)) / 2.
            }
        };
        let traction = |d: f64| {
            if prior > 0. && d <= prior {
                d * envelope(prior) / prior
            } else {
                envelope(d)
            }
        };
        let previous_loss = exact(prior) - 0.5 * prior * envelope(prior);
        let reference_work = if final_d < prior {
            0.5 * final_d * traction(final_d)
        } else {
            exact(final_d) - previous_loss
        };
        let mut work = 0.;
        let mut old = 0.;
        let mut dmax = prior;
        for i in 1..=s.resolution {
            let d = final_d * i as f64 / s.resolution as f64;
            work += (d - old) * (traction(old) + traction(d)) * 0.5;
            dmax = dmax.max(d);
            old = d;
        }
        let stiffness = envelope(dmax) / dmax;
        let dissipated = previous_loss + work - 0.5 * stiffness * final_d * final_d;
        let hist = serde_json::to_string(&Some(dmax)).map_err(|e| e.to_string())?;
        let restored: Option<f64> = serde_json::from_str(&hist).map_err(|e| e.to_string())?;
        let d = restored.ok_or("transfer requires maximum opening")?;
        // On the one panel straddling the kink the trapezoidal error is
        // at most the jump in slope times the panel width squared over eight.
        let width = final_d / s.resolution as f64;
        let slope_jump = 1000. / peak + 1000. / (end - peak);
        let limit = (slope_jump * width.powi(2) / 8. + 1e-12) * area;
        let comparison = crate::study_input::comparison(
            "Piecewise linear work",
            (work - reference_work) * area,
            limit,
            "J",
        );
        Ok(format!(
            "Peak opening {d:.6} m · end traction {:.3} Pa · half-opening unloading traction {:.3} Pa\nWork {:.7} J vs reference {:.7} J · |error| {:.4e} J · dissipated {:.7} J\nHistory maximum retained: {hist} m\n{comparison}",
            traction(final_d),
            0.5 * final_d * stiffness,
            work * area,
            reference_work * area,
            (work - reference_work).abs() * area,
            dissipated * area
        ))
    }
}
