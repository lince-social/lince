use crate::scalar_study::{Specimen, Study, range};
pub struct Method;
pub mod vents;

struct Profile {
    u: Vec<f64>,
    flux: f64,
    residual: f64,
}

fn solve_channel(h: f64, mu: f64, g: f64, cells: usize) -> Profile {
    let dx = h / cells as f64;
    let mut diag = vec![2.; cells - 1];
    let mut rhs = vec![g * dx * dx / mu; cells - 1];
    for j in 1..cells - 1 {
        let m = -1. / diag[j - 1];
        diag[j] += m;
        rhs[j] -= m * rhs[j - 1];
    }
    let mut u = vec![0.; cells + 1];
    for i in (1..cells).rev() {
        u[i] = (rhs[i - 1] + u[i + 1]) / diag[i - 1];
    }
    let flux = dx * u.iter().sum::<f64>();
    let residual = u
        .windows(3)
        .map(|v| (mu * (v[2] - 2. * v[1] + v[0]) / dx.powi(2) + g).abs())
        .fold(0., f64::max);
    Profile { u, flux, residual }
}

impl Study for Method {
    const METHOD: &'static str = "science.laminar_channel/1";
    const TITLE: &'static str = "Laminar channel flow";
    const LABELS: &'static str =
        "gap_m viscosity_Pa_s gradient_Pa/m density_kg/m³ [| no-slip relative_residual_limit]";
    const DEFAULT: &'static str = "0.002 0.01 100 1000";
    const DOMAIN: &'static str = "PF-160/1 · fully developed incompressible flow · parallel no-slip plates · unit width · Re below 1000";
    const SOURCE: &'static str = "channel@1";
    fn solve(s: &Specimen) -> Result<String, String> {
        let mut input = s.clone();
        let mut tol = 1e-9;
        if let Some((p, conditions)) = s.parameters.split_once('|') {
            input.parameters = p.to_owned();
            let mut words = conditions.split_whitespace();
            if words.next() != Some("no-slip") {
                return Err("This channel requires two stationary no-slip walls and a constant pressure gradient".into());
            }
            if let Some(value) = words.next() {
                tol = range(
                    value
                        .parse()
                        .map_err(|_| "invalid relative residual limit")?,
                    1e-20,
                    1e-4,
                )?;
            }
            if words.next().is_some() {
                return Err("unknown channel boundary condition".into());
            }
        }
        let [h, mu, g, rho] = input.parse()?;
        range(h, 1e-4, 0.02)?;
        range(mu, 0.001, 0.1)?;
        range(g, 0.1, 1000.)?;
        range(rho, 1., 2000.)?;
        let re = rho * g * h.powi(3) / (6. * mu * mu);
        if re >= 1000. {
            return Err(format!(
                "Re {re:.1} exceeds admitted fully developed laminar range"
            ));
        }
        let n = s.resolution;
        let fine = solve_channel(h, mu, g, n);
        let coarse = solve_channel(h, mu, g, n / 2);
        if fine.residual > g * tol {
            return Err(format!(
                "Momentum residual {:.3e} Pa/m exceeds requested {:.3e} Pa/m; profile rejected",
                fine.residual,
                g * tol
            ));
        }
        let exact = g * h.powi(3) / (12. * mu);
        let peak = fine.u.iter().copied().fold(0., f64::max);
        let mass = rho * fine.flux;
        let profile_error = fine
            .u
            .iter()
            .enumerate()
            .map(|(i, &value)| {
                let x = h * i as f64 / n as f64;
                (value - g * x * (h - x) / (2. * mu)).abs()
            })
            .fold(0., f64::max);
        // Uniform trapezoidal integration of the parabola loses 1/n²
        // of the exact flux. The momentum residual bounds the nodal error.
        let comparison = [
            crate::study_input::comparison("Momentum", fine.residual, g * tol, "Pa/m"),
            crate::study_input::comparison(
                "Profile",
                profile_error,
                g * h * h * (tol + 1e-12) / (8. * mu),
                "m/s",
            ),
            crate::study_input::comparison(
                "Flux",
                fine.flux - exact,
                exact * (1. / (n * n) as f64 + tol + 1e-12),
                "m²/s",
            ),
        ]
        .join("\n");
        Ok(format!(
            "Unit-width flux {:.8e} m²/s · Poiseuille reference {exact:.8e} · peak {peak:.6} m/s\nFlux error at {} and {n} cells: {:.4e}, {:.4e} m²/s\nFully developed inlet and outlet mass flux both {mass:.8e} kg/(m·s), net 0 · momentum residual {:.3e} Pa/m · Re {re:.2}\nWall to wall velocities (m/s): {:?}\n{comparison}",
            fine.flux,
            n / 2,
            (coarse.flux - exact).abs(),
            (fine.flux - exact).abs(),
            fine.residual,
            (0..=4).map(|i| fine.u[i * n / 4]).collect::<Vec<_>>()
        ))
    }
}
