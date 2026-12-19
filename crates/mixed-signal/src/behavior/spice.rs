//! The separate adapter from the existing `spice-passive/1` import subset to `ailuros.behavior/1`
//! (Behavior, "Use a separate adapter for the existing `spice-passive/1` import subset. Record the
//! supported subset for each backend. Never interpret arbitrary SPICE commands as expressions.").
//!
//! The SPICE text is read only by [`crate::dialect::PassiveModel::parse`], the existing reader,
//! against the ordered ports the selected variant's terminal map supplies. This adapter then
//! writes what that reader took: one registry primitive per R, C or L line, every value a numeric
//! literal with its SI unit, the ports in their order and every other node a private node. No
//! word of the SPICE text becomes an expression, an input or a name the reader did not admit, so a
//! `.param`, a brace expression or a control card is refused by the reader, never translated.
//!
//! [`SUBSETS`] records what each backend supports, so the editor can say it before an import.

use serde_json::{Value, json};

use super::{Error, SCHEMA};
use crate::dialect::{EVALUATOR, PassiveModel, SPICE_DIALECT};
use lince_network_solver::Model;

/// What one backend reads and runs, and what it refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subset {
    /// The profile or dialect it reads.
    pub profile: &'static str,
    /// The engine it runs on.
    pub backend: &'static str,
    pub supports: &'static [&'static str],
    pub refuses: &'static [&'static str],
}

/// The supported subset of each backend this installation has.
pub const SUBSETS: [Subset; 2] = [
    Subset {
        profile: SCHEMA,
        backend: EVALUATOR,
        supports: &[
            "resistor (ohms)",
            "capacitor (farads, initial_volts)",
            "inductor (henries, initial_amps)",
            "finite-resistance switch (on_ohms, off_ohms, closed)",
            "native diode (saturation_amps, thermal_volts)",
            "the Schmitt trigger as a separate mixed-signal capability",
            "bounded add, sub, mul and div of declared inputs",
            "sampled curves with linear interpolation and no extrapolation",
        ],
        refuses: &[
            "any other primitive",
            "scripts, dynamic libraries, network access and unbounded loops",
            "equations of an unknown circuit voltage",
        ],
    },
    Subset {
        profile: SPICE_DIALECT,
        backend: EVALUATOR,
        supports: &[
            "one .SUBCKT with its terminals in the variant's order and its .ENDS",
            "R, C and L lines of two nodes and one SI value with an optional SPICE scale suffix",
            "zero initial storage",
        ],
        refuses: &[
            "includes, .PARAM and brace expressions",
            "nested definitions, global node 0 and control cards",
            "sources, semiconductors, models and any other device letter",
        ],
    },
];

/// The subsets in one line each, for the editor.
pub fn subsets_lines() -> Vec<String> {
    SUBSETS
        .iter()
        .map(|s| {
            format!(
                "{} on {}: supports {}; refuses {}",
                s.profile,
                s.backend,
                s.supports.join(", "),
                s.refuses.join(", ")
            )
        })
        .collect()
}

/// The `ailuros.behavior/1` document of what the passive SPICE reader admitted, as `id`
/// revision `1` on `evaluator`, and its pinned source `digest`. `ports` are the ordered ports
/// the variant's terminal map gave the reader, spelled as the variant spells them (the reader
/// matches them without regard to case). The document is written, then read back through
/// [`super::parse`] and checked by the caller like any other.
pub fn document(
    model: &PassiveModel,
    ports: &[&str],
    id: &str,
    evaluator: &str,
    digest: &str,
) -> Result<Value, Error> {
    if ports.len() != model.ports().len() {
        return Err(Error::PortOrder(format!(
            "the variant maps {} terminals for the subcircuit's {}",
            ports.len(),
            model.ports().len()
        )));
    }
    // A port as the variant spells it; an internal node as the subcircuit first wrote it.
    let named = |node: &str| -> String {
        model
            .ports()
            .iter()
            .position(|p| p.eq_ignore_ascii_case(node))
            .map_or_else(|| node.to_owned(), |i| ports[i].to_owned())
    };
    let mut elements = Vec::new();
    for (label, [a, b], element) in model.elements() {
        let (a, b) = (named(a), named(b));
        let body = match element {
            Model::Resistor { ohms } => json!({
                "id": label, "kind": "resistor", "pins": [a, b],
                "ohms": {"value": ohms, "unit": "ohm"}
            }),
            Model::Capacitor {
                farads,
                initial_volts,
            } => json!({
                "id": label, "kind": "capacitor", "pins": [a, b],
                "farads": {"value": farads, "unit": "farad"},
                "initial_volts": {"value": initial_volts, "unit": "volt"}
            }),
            Model::Inductor {
                henries,
                initial_amps,
            } => json!({
                "id": label, "kind": "inductor", "pins": [a, b],
                "henries": {"value": henries, "unit": "henry"},
                "initial_amps": {"value": initial_amps, "unit": "ampere"}
            }),
            other => {
                return Err(Error::Schema(format!(
                    "{label}: the passive SPICE reader took {other:?}, which this adapter does \
                     not write"
                )));
            }
        };
        elements.push(body);
    }
    let provenance = model.provenance();
    let mut document = json!({
        "schema": SCHEMA,
        "id": id,
        "revision": "1",
        "interface": format!("{SPICE_DIALECT} {}", model.name()),
        "evaluator": evaluator,
        "ports": ports,
        "elements": elements,
        "analyses": ["dc", "transient"],
        "limits": {
            "import": format!("{SPICE_DIALECT} subset: R, C and L at zero initial storage"),
            "temperature": "unmodeled",
            "parasitics": "only what the subcircuit states"
        },
        "provenance": {
            "origin": format!("imported from {} ({SPICE_DIALECT}), revision {}",
                              provenance.origin, provenance.revision),
            "validation": "none beyond the passive SPICE reader's admission",
            "digest": digest,
            "reuse_terms": provenance.reuse_terms
        },
    });
    if !model.internal_node_names().is_empty() {
        document["private_nodes"] = json!(model.internal_node_names());
    }
    Ok(document)
}
