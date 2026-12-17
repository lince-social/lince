//! The independent electrical check through `lince-worker`'s reviewed ngspice adapter (Ailuros
//! 13, "An independent electrical check" and "Use `lince-worker` for ngspice comparisons").
//!
//! Three rules, each enforced here rather than assumed:
//!
//! - **The deck is built locally.** [`deck`] writes the element cards from the circuit this
//!   project compiled and hands the control commands to
//!   [`lince_worker::tool::ngspice::deck`], which writes only the commands that crate authored.
//! - **An imported control section is never executed.** A deck a builder received is passed
//!   through [`lince_worker::tool::ngspice::refuses_imported_control`] first; if it carries one,
//!   the comparison is [`Outcome::Refused`] and the supplied deck is replaced, never patched.
//! - **An unavailable worker is an unverified comparison, not a failure.** [`availability`] and
//!   [`Comparison::outcome`] are two separate pieces of state, and `Unverified` is never reported
//!   as a disagreement.

use std::collections::BTreeMap;

use lince_network_instruments::experiment::Revision;
use lince_network_solver::Model;
use lince_worker::tool::ngspice::{self, Command};
use lince_worker::tool::profile::{Capability, Profile};

use super::circuit::Mapping;

/// The reviewed capability this comparison needs.
pub const CAPABILITY: &str = ngspice::BATCH.id;

/// Whether the reviewed ngspice invocation can run here, and why not.
///
/// Discovery never searches `PATH`: a builder selects the local installation through
/// [`Profile::select`], so with no profile at all the capability is simply unselected. That is a
/// reason, not a fault.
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

/// The element and model cards of a compiled circuit, without a title line.
///
/// Node names come from [`Mapping`] and the port table, so the deck names the same terminals the
/// builder selected; the reference node is written as SPICE's `0`. Values are plain decimals: the
/// SPICE dialect reads `1M` as one milliohm, which is not what the Lince value field means.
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
        // A card is named for its element's id, never for its position in the list: the printed
        // vector `i(v4)` must keep meaning the same source when another element is added.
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

/// The ngspice vector that prints the current through a source card.
pub fn current_vector(element: lince_network_solver::ElementId) -> String {
    format!("i(v{element})")
}

/// The ngspice vector that prints the voltage of a named node.
pub fn voltage_vector(port: &str) -> String {
    format!("v({})", port.to_ascii_lowercase())
}

/// The deck this project runs: locally written cards, then locally generated control commands.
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

/// What the independent comparison found. Separate from whether it could run at all.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Not run, because the worker is unavailable. An **unverified** comparison, never a failure.
    Unverified {
        /// Why it could not run.
        reason: String,
    },
    /// A supplied deck carries its own control section and is never executed as imported.
    Refused {
        /// Which of its lines reach outside the simulation.
        why: String,
    },
    /// Run, and every observation agreed within its tolerance.
    Agrees {
        /// What the tool printed.
        observed: BTreeMap<String, f64>,
    },
    /// Run, and at least one observation disagreed.
    Disagrees {
        /// What the tool printed.
        observed: BTreeMap<String, f64>,
        /// The observations outside tolerance, in words.
        outside: Vec<String>,
    },
}

impl Outcome {
    /// Whether this outcome is evidence of agreement. `Unverified` and `Refused` are not.
    #[allow(dead_code, reason = "only tests use it; no caller yet")]
    pub fn verified(&self) -> bool {
        matches!(self, Outcome::Agrees { .. })
    }

    /// The outcome in one line.
    #[allow(dead_code, reason = "no caller yet, not even a test")]
    pub fn words(&self) -> String {
        match self {
            Outcome::Unverified { reason } => format!("unverified · {reason}"),
            Outcome::Refused { why } => format!("refused · {why}"),
            Outcome::Agrees { observed } => format!("agrees · {}", printed(observed)),
            Outcome::Disagrees { observed, outside } => {
                format!("disagrees · {} · {}", printed(observed), outside.join("; "))
            }
        }
    }
}

fn printed(observed: &BTreeMap<String, f64>) -> String {
    observed
        .iter()
        .map(|(k, v)| format!("{k} = {v:.6}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One independent comparison: its availability, the deck it would run, and its outcome.
///
/// The two are kept apart deliberately. A builder must be able to see that the check was not
/// performed and why, without that reading as a circuit that failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    /// Whether the reviewed tool can run here.
    pub availability: Capability,
    /// The deck that was or would be run: generated locally, every time.
    pub deck: String,
    /// What the comparison found.
    pub outcome: Outcome,
}

/// One expected observation: a printed vector, its value and its absolute tolerance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Expected {
    /// The vector name the generated `print` asks for.
    pub vector: &'static str,
    /// What this project's own solver gives.
    pub value: f64,
    /// How far the independent evaluator may be from it.
    pub tolerance: f64,
}

/// Compare this project's circuit with ngspice.
///
/// `supplied` is a deck a builder received, if any: it is checked and then **replaced**, never
/// executed and never patched. `printed` is the captured standard output of a run, which is how
/// the Record's `print` block reaches this comparison — the launcher discards a foreign tool's
/// standard output, so a run that produced none is simply unverified.
#[allow(dead_code, reason = "only tests use it; no caller yet")]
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
