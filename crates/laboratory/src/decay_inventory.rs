pub const METHOD: &str = "study.decay_inventory/1";
use crate::study_input::*;
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(
        bytes,
        b"I-131 parent inventory, EPA 2021 archived half-life table",
    )?;
    let [atoms, t, n] = fields(p)?;
    let atoms = f64::from(integer(&atoms, "initial atoms", 1..=1_000_000_000)?);
    let t = number(&t, "elapsed days", 0.0..=80.2)?;
    let n = integer(&n, "intervals", 16..=4096)?;
    let lambda = std::f64::consts::LN_2 / 8.02;
    // The independent [1/1] Padé update conserves the parent + daughter count.
    let numerical = |steps: u32| {
        let h = lambda * t / (2. * f64::from(steps));
        atoms * ((1. - h) / (1. + h)).powi(steps as i32)
    };
    let surv = (-lambda * t).exp();
    let parent = atoms * surv;
    let daughters = atoms * (-lambda * t).exp_m1().abs();
    let sigma = (atoms * surv * (1. - surv)).sqrt();
    let mut out = format!(
        "I-131 · parent plus cumulative decays · t={t} d\nBateman parent {parent:.7} atoms · cumulative daughters {daughters:.7} · population σ {sigma:.6} atoms\nClosure {:.3e} atoms · Padé errors at {n} and {} intervals: {:.3e} / {:.3e} atoms",
        parent + daughters - atoms,
        2 * n,
        numerical(n) - parent,
        numerical(2 * n) - parent
    );
    for k in 0..=3 {
        let day = 8.02 * k as f64;
        out += &format!(
            "\n{day:.2} d · {:.6} parent atoms (half-life reference {:.6})",
            atoms * (-lambda * day).exp(),
            atoms / 2_f64.powi(k)
        );
    }
    Ok(out.into_bytes())
}
