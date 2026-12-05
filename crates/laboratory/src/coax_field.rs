pub const METHOD: &str = "study.coax_field/1";
use crate::study_input::*;
use std::f64::consts::TAU;
struct Field {
    potential: Vec<f64>,
    charge: f64,
    max_error: f64,
}
fn solve(a: f64, b: f64, v: f64, eps: f64, n: usize) -> Field {
    let dr = (b - a) / n as f64;
    // Integrated Gauss law makes the radial flux identical at every face.
    let resistance = (0..n)
        .map(|i| dr / (a + (i as f64 + 0.5) * dr))
        .collect::<Vec<_>>();
    let flux = v / resistance.iter().sum::<f64>();
    let mut u = v;
    let mut potential = vec![u];
    let mut max_error: f64 = 0.;
    for (i, r) in resistance.into_iter().enumerate() {
        u -= flux * r;
        potential.push(u);
        let radial = a + (i + 1) as f64 * dr;
        let exact = v * (b / radial).ln() / (b / a).ln();
        max_error = max_error.max((u - exact).abs());
    }
    Field {
        potential,
        charge: TAU * eps * flux,
        max_error,
    }
}
pub fn run(data: &[u8], p: &[u8]) -> Answer {
    source(data, b"Concentric electrodes revision 1")?;
    let [a, b, v, eps, n] = fields(p)?;
    let a = number(&a, "inner radius mm", 0.1..=20.)? * 1e-3;
    let b = number(&b, "outer radius mm", 0.2..=100.)? * 1e-3;
    if b <= a || b / a > 12. {
        return Err("outer radius must exceed inner radius; maximum ratio 12".into());
    }
    let v = number(&v, "potential V", 0.0..=24.)?;
    let eps = number(&eps, "relative permittivity", 1.0..=12.)? * 8.8541878128e-12;
    let n = integer(&n, "radial intervals", 8..=2048)? as usize;
    let coarse = solve(a, b, v, eps, n);
    let fine = solve(a, b, v, eps, 2 * n);
    let exact = TAU * eps * v / (b / a).ln();
    let mut report = format!(
        "Inner conductor {v} V · outer conductor grounded · axial symmetry\nLine charge {:.9e} C/m · analytic {exact:.9e} C/m\nMax potential error at {n} and {} cells: {:.7e} and {:.7e} V",
        fine.charge,
        2 * n,
        coarse.max_error,
        fine.max_error
    );
    for k in 0..=4 {
        let i = 2 * n * k / 4;
        let r = a + (b - a) * i as f64 / (2 * n) as f64;
        report += &format!("\nr {:.5} mm · {:.7} V", 1000. * r, fine.potential[i]);
    }
    Ok(report.into_bytes())
}
