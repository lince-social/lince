pub const METHOD: &str = "study.led_curve/1";
use crate::study_input::*;
const FIXTURE: &[u8] = include_bytes!("../../ecad/fixtures/parts/spice/LED_Red.lib");
fn current(volts: f64, iph: f64, nvt: f64, rs: f64) -> f64 {
    let (mut lo, mut hi) = (0., volts / rs);
    for _ in 0..96 {
        let i = (lo + hi) / 2.;
        let at = nvt * (i / iph).ln_1p() + rs * i;
        if at > volts { hi = i } else { lo = i }
    }
    (lo + hi) / 2.
}
fn terminal_map() -> Result<String, String> {
    use lince_ecad::{Document, Pin};
    let board = include_bytes!("../../ecad/tests/fixtures/b43.json");
    let doc = Document::reopen(board)?;
    let design = doc.design();
    let instance = design
        .instances
        .iter()
        .find(|(_, instance)| instance.label == "D1")
        .map(|(&id, _)| id)
        .ok_or("B43 indicator missing")?;
    let mut details = format!(
        "B43 D1 · board rev {} · {}",
        doc.revision(),
        crate::specimen::identity(board)
    );
    for (terminal, model_role, expected_net) in [(1, "anode", "DRIVE"), (2, "cathode", "GND")] {
        let selected = design
            .select(Pin { instance, terminal })
            .ok_or("unmapped D1 terminal")?;
        let net = selected
            .net
            .and_then(|id| design.nets.get(&id))
            .ok_or("unconnected D1 terminal")?;
        if net.name != expected_net {
            return Err(format!(
                "D1 terminal {terminal} expected {expected_net} but is wired to {}",
                net.name
            ));
        }
        details.push_str(&format!(
            "\n{model_role} · pin {} → pad {} · {} · position {:?} nm",
            selected.symbol_pin, selected.footprint_pad, net.name, selected.board_at
        ));
    }
    Ok(details)
}
pub fn run(bytes: &[u8], p: &[u8]) -> Answer {
    source(bytes, FIXTURE)?;
    let [v, t] = fields(p)?;
    let v = number(&v, "forward voltage V", 0.0..=2.1)?;
    let t = number(&t, "temperature K", 300.0..=300.)?;
    let model = std::str::from_utf8(bytes)
        .map_err(|_| "malformed SPICE")?
        .lines()
        .find(|l| l.starts_with(".model LED_RED D("))
        .ok_or("LED_RED missing")?;
    let params = model
        .split_once('(')
        .and_then(|(_, s)| s.strip_suffix(')'))
        .ok_or("invalid model parameters")?;
    let param = |name: &str| -> Result<f64, String> {
        params
            .split_whitespace()
            .filter_map(|s| s.split_once('='))
            .find(|(k, _)| *k == name)
            .ok_or("parameter missing")?
            .1
            .parse()
            .map_err(|_| "invalid diode parameter".into())
    };
    let sat = param("IS")?;
    let nvt = param("N")? * 8.617333262145e-5 * t;
    let rs = param("RS")?;
    let mut text = format!(
        "{}\nLED_RED model · forward DC\n{v:.6} V · {:.9e} A · temperature {t} K\nReference current sweep (requested and recovered amperes)",
        terminal_map()?,
        current(v, sat, nvt, rs)
    );
    for i in [1e-6, 1e-4, 1e-3, 5e-3, 10e-3] {
        let voltage = nvt * (1_f64 + i / sat).ln() + rs * i;
        let solved = current(voltage, sat, nvt, rs);
        text += &format!(
            "\n{i:.6e} · {voltage:.8} V · {solved:.6e} · error {:.3e} A",
            solved - i
        );
    }
    Ok(text.into_bytes())
}
