use std::collections::BTreeMap;

use lince_network_instruments::experiment::Revision;
use lince_network_solver::Model;
use lince_worker::tool::ngspice::{self, Command};
use lince_worker::tool::profile::{Capability, Profile};

use super::circuit::Mapping;

pub const CAPABILITY: &str = ngspice::BATCH.id;

pub fn availability(profile: Option<&Profile>) -> Capability {
    let empty = Profile::empty();
    let profile = profile.unwrap_or(&empty);
    profile
        .report()
        .into_iter()
        .find(|c| c.id == CAPABILITY)
        .unwrap_or(Capability {
            id: CAPABILITY,
            versions: ngspice::BATCH.reviewed,
            provider: None,
            version: None,
            rights: ngspice::BATCH.rights,
            self_tested: None,
            available: false,
            unavailable: Some("the reviewed ngspice adapter is not registered".to_string()),
        })
}

pub fn cards(
    circuit: &Revision,
    mapping: &Mapping,
    ports: &[(&str, lince_ecad::Pin)],
) -> Result<String, String> {
    let mut names: BTreeMap<u64, String> = BTreeMap::from([(circuit.reference, "0".to_string())]);
    for (port, pin) in ports {
        let node = mapping
            .node_of(*pin)
            .ok_or_else(|| format!("the port {port} is on no group"))?;
        names.entry(node).or_insert_with(|| (*port).to_string());
    }
    let mut lines = Vec::new();
    for e in &circuit.elements {
        let name_of = |node: u64| {
            names
                .get(&node)
                .cloned()
                .unwrap_or_else(|| format!("N{node}"))
        };
        let (a, b) = (name_of(e.a), name_of(e.b));
        let card = match e.model {
            Model::Resistor { ohms } => format!("R{} {a} {b} {ohms}", e.id),
            Model::Voltage { volts } => format!("V{} {a} {b} DC {volts}", e.id),
            Model::Capacitor { farads, .. } => format!("C{} {a} {b} {farads}", e.id),
            Model::Inductor { henries, .. } => format!("L{} {a} {b} {henries}", e.id),
            other => {
                return Err(format!(
                    "element {} is {other:?}, which this generator does not write as a card",
                    e.id
                ));
            }
        };
        lines.push(card);
    }
    Ok(lines.join("\n"))
}

pub fn current_vector(element: lince_network_solver::ElementId) -> String {
    format!("i(v{element})")
}

pub fn voltage_vector(port: &str) -> String {
    format!("v({})", port.to_ascii_lowercase())
}

pub fn deck(cards: &str, print: &[&str]) -> String {
    ngspice::deck(
        cards,
        &[
            Command::Op,
            Command::Print(print.iter().map(|v| (*v).to_string()).collect()),
            Command::Quit,
        ],
    )
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Unverified {
        reason: String,
    },
    Refused {
        why: String,
    },
    Agrees {
        observed: BTreeMap<String, f64>,
    },
    Disagrees {
        observed: BTreeMap<String, f64>,
        outside: Vec<String>,
    },
}

#[cfg(test)]
impl Outcome {
    pub fn verified(&self) -> bool {
        matches!(self, Outcome::Agrees { .. })
    }
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub availability: Capability,
    pub deck: String,
    pub outcome: Outcome,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Expected {
    pub vector: &'static str,
    pub value: f64,
    pub tolerance: f64,
}

#[cfg(test)]
pub fn compare(
    cards: &str,
    expected: &[Expected],
    supplied: Option<&str>,
    profile: Option<&Profile>,
    captured: Option<&str>,
) -> Comparison {
    let availability = availability(profile);
    let vectors: Vec<&str> = expected.iter().map(|e| e.vector).collect();
    let deck = deck(cards, &vectors);
    if let Some(why) = supplied.and_then(ngspice::refuses_imported_control) {
        return Comparison {
            availability,
            deck,
            outcome: Outcome::Refused { why },
        };
    }
    let Some(text) = captured.filter(|_| availability.available) else {
        let reason = availability
            .unavailable
            .clone()
            .unwrap_or_else(|| "the run produced no printed output".to_string());
        return Comparison {
            availability,
            deck,
            outcome: Outcome::Unverified { reason },
        };
    };
    let observed = match ngspice::read_print(text) {
        Ok(values) => values,
        Err(reason) => {
            return Comparison {
                availability,
                deck,
                outcome: Outcome::Unverified { reason },
            };
        }
    };
    let mut outside = Vec::new();
    for e in expected {
        match observed.get(e.vector) {
            Some(&found) if (found - e.value).abs() <= e.tolerance => (),
            Some(&found) => outside.push(format!(
                "{} is {found:.6}, {:.6} from the native {:.6} (tolerance {:.6})",
                e.vector,
                (found - e.value).abs(),
                e.value,
                e.tolerance
            )),
            None => outside.push(format!("{} was not printed", e.vector)),
        }
    }
    let outcome = if outside.is_empty() {
        Outcome::Agrees { observed }
    } else {
        Outcome::Disagrees { observed, outside }
    };
    Comparison {
        availability,
        deck,
        outcome,
    }
}
