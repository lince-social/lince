pub const METHOD: &str = "study.film_growth/1";
use crate::study_input::*;
const A: f64 = 0.20;
const B: f64 = 0.01;
fn grow(mut x: f64, hours: f64, n: u32) -> f64 {
    let dt = hours / n as f64;
    for _ in 0..n {
        let mid = x + 0.5 * dt * B / (2. * x + A);
        x += dt * B / (2. * mid + A);
    }
    x
}
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(bytes, b"Oxide coupon revision 1")?;
    let [process, layer, x, h, n] = fields(p)?;
    if process != "planar oxidation" || layer != "oxide-top" {
        return Err("unsupported process or source layer".into());
    }
    let x = number(&x, "initial oxide µm", 0.0..=1.)?;
    let h = number(&h, "duration h", 0.0..=12.)?;
    let n = integer(&n, "intervals", 16..=8192)?;
    let exact = (-A + (A * A + 4. * (x * x + A * x + B * h)).sqrt()) / 2.;
    let coarse = grow(x, h, n);
    let fine = grow(x, h, 2 * n);
    Ok(format!("Coupon rev 1 · {layer} · top interface z=0 µm · 10 × 10 µm footprint\n{process} · A {A} µm · B {B} µm²/h · {h} h\nInitial {x:.8} µm · final {fine:.8} µm · volume added {:.8} µm³\nClosed-form {exact:.8} µm · coarse/fine absolute errors {:.3e} / {:.3e} µm",(fine-x)*100.,(coarse-exact).abs(),(fine-exact).abs()).into_bytes())
}
