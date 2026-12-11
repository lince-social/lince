use crate::scalar_study::{Specimen, Study, range};
pub struct Method;

const K: f64 = 10_000.;
const BETA: f64 = 20.;
const CAPACITY: f64 = 50.;
const INITIAL_K: f64 = 300.;
#[derive(Clone, Copy)]
struct State {
    strain: f64,
    temperature_change: f64,
}
impl State {
    fn advance(self, load: f64, cap: usize, tol: f64) -> Option<(Self, usize)> {
        let mut guess = self.temperature_change;
        for iter in 1..=cap {
            let strain = (load + BETA * guess) / K;
            let temperature_change =
                self.temperature_change - BETA * INITIAL_K * (strain - self.strain) / CAPACITY;
            if (temperature_change - guess).abs() < tol {
                return Some((
                    Self {
                        strain,
                        temperature_change,
                    },
                    iter,
                ));
            }
            guess = temperature_change;
        }
        None
    }
}
impl Study for Method {
    const METHOD: &'static str = "science.thermoelastic_step/1";
    const TITLE: &'static str = "Coupled thermoelastic bar";
    const LABELS: &'static str =
        "final stress_Pa iterations tolerance [| step to interrupt and retry]";
    const DEFAULT: &'static str = "100 32 0.0000000001";
    const DOMAIN: &'static str = "TC-159/1 · one reversible axial element, no heat flux · K 10000 Pa, β 20 Pa/K, C 50 J/m³K, T₀ 300 K · ±100 Pa";
    const SOURCE: &'static str = "thermoelastic@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        let mut spec = s.clone();
        let mut interrupt = None;
        if let Some((p, failed_step)) = s.parameters.split_once('|') {
            spec.parameters = p.to_owned();
            let step = failed_step
                .trim()
                .parse::<usize>()
                .map_err(|_| "invalid recovery step")?;
            if !(1..=s.resolution).contains(&step) {
                return Err("recovery step outside ramp".into());
            }
            interrupt = Some(step);
        }
        let [force, cap, tol] = spec.parse()?;
        range(force, -100., 100.)?;
        range(cap, 1., 64.)?;
        if cap.fract() != 0. {
            return Err("iteration cap must be whole".into());
        }
        range(tol, 1e-13, 1e-5)?;
        let mut accepted = State {
            strain: 0.,
            temperature_change: 0.,
        };
        let mut iters = 0;
        let mut max_balance = 0f64;
        let mut recovery = String::new();
        for i in 1..=s.resolution {
            let load = force * i as f64 / s.resolution as f64;
            let first_limit = if interrupt == Some(i) {
                0
            } else {
                cap as usize
            };
            let mut candidate = accepted.advance(load, first_limit, tol);
            if candidate.is_none() && interrupt == Some(i) {
                recovery = format!(
                    "\nStep {i} rejected at iteration quota. Retried from strain {:.8}, ΔT {:.8} K.",
                    accepted.strain, accepted.temperature_change
                );
                candidate = accepted.advance(load, cap as usize, tol);
            }
            let Some((next, count)) = candidate else {
                return Err(format!(
                    "Step {i} did not converge. Both domains remain at strain {:.8} and ΔT {:.8} K",
                    accepted.strain, accepted.temperature_change
                ));
            };
            iters += count;
            max_balance = max_balance.max(
                (CAPACITY * (next.temperature_change - accepted.temperature_change)
                    + BETA * INITIAL_K * (next.strain - accepted.strain))
                    .abs(),
            );
            accepted = next;
        }
        let exact = force / (K + BETA * BETA * INITIAL_K / CAPACITY);
        // The accepted temperature mismatch bounds the constitutive stress
        // error by beta * tol. Use the smaller uncoupled modulus for the bound.
        let strain_check = crate::study_input::comparison(
            "Axial strain",
            accepted.strain - exact,
            BETA * tol / K + 1e-14,
            "",
        );
        let comparison =
            format!("Convergence below {tol:.3e} K · cap {cap} iterations\n{strain_check}");
        Ok(format!(
            "Ramp duration 1 s · final stress {force:.3} Pa · strain {:.8} · ΔT {:.8} K\nIndependent strain {exact:.8} · error {:.3e} · interface balance {max_balance:.3e} J/m³ · {iters} iterations{recovery}\n{comparison}",
            accepted.strain,
            accepted.temperature_change,
            (accepted.strain - exact).abs()
        ))
    }
}
