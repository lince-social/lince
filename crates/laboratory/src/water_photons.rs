pub const METHOD: &str = "study.water_photons/1";
use crate::study_input::*;
const MU: f64 = 0.1707;
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(bytes, b"NIST liquid water attenuation table, 100 keV row")?;
    let [energy, depth, n, seed] = fields(p)?;
    number(&energy, "tabulated energy keV", 100.0..=100.)?;
    let depth = number(&depth, "water thickness cm", 0.0..=15.)?;
    let n = integer(&n, "histories", 1024..=1_000_000)?;
    let mut state = u64::from(integer(&seed, "seed", 0..=u32::MAX)?);
    let mut transmitted = 0u32;
    for _ in 0..n {
        // SplitMix64's fixed, published mixing sequence yields one independent-path sample per history.
        state = state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^= z >> 31;
        let uniform = ((z >> 12) as f64 + 0.5) / 4503599627370496.;
        if -uniform.ln() / MU >= depth {
            transmitted += 1;
        }
    }
    let expected = (-MU * depth).exp();
    let observed = f64::from(transmitted) / f64::from(n);
    let se = (expected * (1. - expected) / f64::from(n)).sqrt();
    Ok(format!("NIST water · 100 keV · ρ=1 g/cm³ · μ/ρ=0.1707 cm²/g\n{transmitted}/{n} uncollided · transmission {observed:.7} · Beer–Lambert {expected:.7}\nResidual {:.7} · expected sampling standard error {se:.7}\nCollided photons excluded; transmission only.",observed-expected).into_bytes())
}
