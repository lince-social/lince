pub const METHOD: &str = "study.coax_field/1";
pub const SECTION: &str = "study.coax_field/1.section";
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
    evaluate(data, p, false)
}
pub fn section(data: &[u8], p: &[u8]) -> Answer {
    evaluate(data, p, true)
}
fn evaluate(data: &[u8], p: &[u8], draw: bool) -> Answer {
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
    let log_ratio = ((b - a) / a).ln_1p();
    let exact = TAU * eps * v / log_ratio;
    // Bound the midpoint quadrature of 1/r using its maximum second
    // derivative on each ring. Convert the resistance error to C/m via
    // |Q_h - Q| = |Q_h| |R_h - R| / R, allowing for roundoff in the sum.
    let cells = 2 * n;
    let dr = (b - a) / cells as f64;
    let bound = (0..cells)
        .map(|i| (dr / (a + i as f64 * dr)).powi(3) / 12.)
        .sum::<f64>();
    let tolerance = fine.charge.abs() * (bound / log_ratio + 8. * cells as f64 * f64::EPSILON);
    let check = comparison("Line charge", fine.charge - exact, tolerance, "C/m");
    let mut report = format!(
        "Inner conductor {v} V · outer conductor grounded · axial symmetry\nLine charge {:.9e} C/m · analytic {exact:.9e} C/m\nMax potential error at {n} and {} cells: {:.7e} and {:.7e} V",
        fine.charge,
        2 * n,
        coarse.max_error,
        fine.max_error
    );
    report += &format!(
        "\nHomogeneous dielectric · perfect conductors · 1 < b/a ≤ 12 · no fringing or axial variation\n2πεV/ln(b/a) · midpoint allowance on {cells} rings\n{check}"
    );
    for k in 0..=4 {
        let i = 2 * n * k / 4;
        let r = a + (b - a) * i as f64 / (2 * n) as f64;
        report += &format!("\nr {:.5} mm · {:.7} V", 1000. * r, fine.potential[i]);
    }
    if !draw {
        return Ok(report.into_bytes());
    }
    report.push_str("\nCross-section: inner metal in grey; dielectric potential rises from blue (ground) to yellow (inner voltage).");
    section_answer(report, |x, y| {
        let r = (x.hypot(y)) * b * 1.1;
        if r > b {
            return [35, 38, 42];
        }
        if r < a {
            return [165, 170, 176];
        }
        let i = (r - a) / (b - a) * (2 * n) as f64;
        let lower = (i.floor() as usize).min(2 * n);
        let high = (lower + 1).min(2 * n);
        let frac = i - lower as f64;
        let phi = fine.potential[lower] * (1. - frac) + fine.potential[high] * frac;
        let mix = if v > 0. { (phi / v).clamp(0., 1.) } else { 0. };
        [
            (30. + 215. * mix) as u8,
            (76. + 134. * mix) as u8,
            (157. - 114. * mix) as u8,
        ]
    })
}
