//! The confined, pinned SPICE E-source subset. Build the MNA equations from
//! the imported model and resolve each node through the physical Sim.Pins map.
use lince_network_solver::vcvs::{Source, unloaded_dc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub const METHOD: &str = "electronics.spice-e-mna/1";

#[derive(Serialize, Deserialize)]
pub struct Fixture {
    pub nodes: [String; 8],
    pub drives: [Option<f64>; 8],
}

pub fn method(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if input != crate::opamp::SOURCE || parameters.len() > 4096 {
        return Err("unrecognized OPA2-DIP8 revision or oversized mapping".into());
    }
    let fixture: Fixture = serde_json::from_slice(parameters).map_err(|e| e.to_string())?;
    let mut index = BTreeMap::new();
    for (i, node) in fixture.nodes.iter().enumerate() {
        if index.insert(node.as_str(), i).is_some() {
            return Err(format!("duplicate Sim.Pins node {node}"));
        }
    }
    for name in ["VCC", "VEE", "INA+", "INA-", "INB+", "INB-", "OUTA", "OUTB"] {
        if !index.contains_key(name) {
            return Err(format!("missing Sim.Pins node {name}"));
        }
    }
    let mut sources = vec![];
    for line in std::str::from_utf8(input)
        .map_err(|e| e.to_string())?
        .lines()
        .filter(|l| l.starts_with('E'))
    {
        let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
        let [_, output, "0", positive, negative, scale] = fields.as_slice() else {
            return Err("unsupported controlled source".into());
        };
        let gain = scale
            .strip_suffix('k')
            .ok_or("unsupported E-source gain")?
            .parse::<f64>()
            .map_err(|e| e.to_string())?
            * 1e3;
        sources.push(Source {
            output: index[*output],
            positive: index[*positive],
            negative: index[*negative],
            gain,
        });
    }
    let volts = unloaded_dc(
        fixture.drives,
        sources.try_into().map_err(|_| "expected two E sources")?,
    )
    .map_err(|e| format!("native VCVS DC stamp refused fixture: {e:?}"))?;
    serde_json::to_vec(&[volts[0], volts[6]]).map_err(|e| e.to_string())
}
