//! Independent DC evaluator for the pinned 113 catalogue's unloaded dual VCVS fixture.
//! Its grammar accepts only that model revision. It runs as a sealed-input M8 method.
use std::collections::BTreeMap;
pub const METHOD: &str = "electronics.spice-vcvs-dc/1";
pub const SOURCE: &[u8] = include_bytes!("../../ecad/fixtures/parts/spice/OpAmp_Dual.lib");
const SYMBOL: &str = include_str!("../../ecad/fixtures/parts/symbols/Lince_Active.kicad_sym");

/// Pin voltages follow the catalogue package numbering (1–8). Output pins are measured.
pub fn method(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if input != SOURCE {
        return Err("unrecognized OPA2-DIP8 model revision".into());
    }
    let swap: bool = serde_json::from_slice(parameters).map_err(|e| e.to_string())?;
    let bindings = SYMBOL
        .lines()
        .find_map(|l| l.trim().strip_prefix("(property \"Sim.Pins\" \""))
        .and_then(|s| s.split('"').next())
        .ok_or("missing catalogue model mapping")?;
    let volts = [0., 0.00001, 0.00003, -5., 0.00001, 0.00002, 0., 5.];
    let mut nodes = BTreeMap::new();
    for pair in bindings.split_whitespace() {
        let (pin, node) = pair.split_once('=').ok_or("invalid pin mapping")?;
        let mut pin = pin.parse::<usize>().map_err(|e| e.to_string())?;
        if swap {
            pin = match pin {
                2 => 3,
                3 => 2,
                i => i,
            };
        }
        let v = pin
            .checked_sub(1)
            .and_then(|i| volts.get(i))
            .ok_or("unknown terminal")?;
        if nodes.insert(node, *v).is_some() {
            return Err("duplicate model pin".into());
        }
    }
    let mut outputs = BTreeMap::new();
    for line in std::str::from_utf8(input)
        .map_err(|e| e.to_string())?
        .lines()
        .filter(|l| l.starts_with('E'))
    {
        let tokens: Vec<_> = line.split_whitespace().collect();
        let [_, out, "0", plus, minus, gain] = tokens.as_slice() else {
            return Err("unsupported E source".into());
        };
        let gain = gain
            .strip_suffix('k')
            .ok_or("unsupported gain unit")?
            .parse::<f64>()
            .map_err(|e| e.to_string())?
            * 1000.;
        let diff = nodes.get(plus).ok_or("unknown positive input")?
            - nodes.get(minus).ok_or("unknown negative input")?;
        outputs.insert(*out, gain * diff);
    }
    serde_json::to_vec(&[
        outputs.get("OUTA").ok_or("missing OUTA")?,
        outputs.get("OUTB").ok_or("missing OUTB")?,
    ])
    .map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repaired_pins_match_independent_dc_values() {
        for (swap, a) in [(false, 2.), (true, -2.)] {
            let bytes = method(SOURCE, if swap { b"true" } else { b"false" }).unwrap();
            let volts: [f64; 2] = serde_json::from_slice(&bytes).unwrap();
            assert!((volts[0] - a).abs() < 1e-12 && (volts[1] + 1.).abs() < 1e-12);
        }
        assert!(method(b"unknown", b"false").is_err());
    }
}
