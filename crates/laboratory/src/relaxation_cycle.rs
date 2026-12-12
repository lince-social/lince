use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
impl Study for Method {
    const METHOD: &'static str = "science.relaxation_cycle/1";
    const TITLE: &'static str = "Relaxation cycle";
    const LABELS: &'static str = "strain hold_s [| restart JSON]";
    const DEFAULT: &'static str = "0.05 1";
    const DOMAIN: &'static str = "NSM-154/1 · one isothermal coupon · strain 0.0001–0.1 · hold 0.01–3 s · E 1000 Pa, B 10000 Pa, H 400 Pa, τ 1 s";
    const SOURCE: &'static str = "coupon@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        use crate::synthetic_viscoelastic::History;
        let mut spec = s.clone();
        let mut z = 0.;
        if let Some((params, restart)) = s.parameters.split_once('|') {
            spec.parameters = params.trim().into();
            let state: History = serde_json::from_str(restart.trim())
                .map_err(|_| "incompatible NSM-154/1 history")?;
            range(state.strain, -0.1, 0.1)?;
            z = range(state.viscous, -0.1, 0.1)?;
        }
        let [e, t] = spec.parse()?;
        range(e, 0.0001, 0.1)?;
        range(t, 0.01, 3.)?;
        let dt = t / s.resolution as f64;
        let mut h = History {
            strain: e,
            viscous: z,
        };
        let initial = h.stress();
        let peak = h.energy();
        let mut checkpoint = String::new();
        let mut uninterrupted = h;
        for i in 0..s.resolution {
            h.hold(dt);
            uninterrupted.hold(dt);
            if i + 1 == s.resolution / 2 {
                checkpoint = serde_json::to_string(&h).map_err(|e| e.to_string())?;
                h = serde_json::from_str(&checkpoint).map_err(|e| e.to_string())?;
            }
        }
        let held = h.stress();
        let after = h.energy();
        let restart_delta = (h.viscous - uninterrupted.viscous).abs();
        let restart_energy = (after - uninterrupted.energy()).abs();
        let reference = 1000. * e + 10000. * e.powi(3) + 400. * (e - z) * (-t).exp();
        let exact_loss = 200. * (e - z).powi(2) * (1. - (-2. * t).exp());
        h.strain = 0.;
        let unloading = h.stress();
        for _ in 0..s.resolution {
            h.hold(dt);
        }
        // Backward Euler decays by (1 + dt)^(-n). The log discrepancy is
        // bounded by n·dt²/2. Compare stress and energy to continuous decay.
        let lag = 0.5 * t * dt;
        let jump = (e - z).abs();
        let comparison = [
            crate::study_input::comparison(
                "Hold stress",
                held - reference,
                400. * jump * lag + 1e-10,
                "Pa",
            ),
            crate::study_input::comparison(
                "Hold loss",
                peak - after - exact_loss,
                400. * jump * jump * lag + 1e-12,
                "J/m³",
            ),
            crate::study_input::comparison("Restart strain", restart_delta, 1e-14, ""),
            crate::study_input::comparison("Restart energy", restart_energy, 1e-12, "J/m³"),
        ]
        .join("\n");
        Ok(format!(
            "Step {initial:.5} Pa · hold {held:.5} Pa · reference {reference:.5} Pa · error {:.3e} Pa\nUnload {unloading:.5} Pa · final {:.5} Pa · hold energy loss {:.6} J/m³ (exact {exact_loss:.6})\nRestart NSM-154/1 {checkpoint} · restored hold history difference {restart_delta:.3e}, energy difference {restart_energy:.3e} J/m³\n{comparison}",
            (held - reference).abs(),
            h.stress(),
            peak - after
        ))
    }
}
