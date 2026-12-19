//! A two-port model's response to a test stimulus: an ideal voltage held across two of its
//! ports, the DC operating point solved by `lince-network-solver`, and the current that enters
//! the first port (Behavior, "Plot a response against a selected test stimulus").
//!
//! The model is expanded as one occurrence exactly as a sheet would place it, so the answer is
//! the solver's own for the elements the document declares, never a formula restated here. A
//! model with any port left out of the stimulus is refused: an unconnected port would leave its
//! node undetermined, and a curve that silently grounded it would describe another circuit.

use super::{Definition, Inputs, OccurrenceKey};
use lince_network_solver::{Element, Model, groups};

/// The solver node the first stimulated port sits on; the second is the reference, node 0.
const DRIVEN: u64 = 1;
/// The stimulus source's element; the model's elements start after it.
const SOURCE: u64 = 1;

/// One point of a response: the volts held from the first port to the second, and the amperes
/// entering the model at the first port.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub volts: f64,
    pub amps: f64,
}

/// The response of `definition`, with `inputs`, to each of `volts` held from port `plus` to
/// port `minus`: the current into `plus` at the DC operating point. The ports are the model's
/// own names; every port the model declares must be one of the two.
pub fn curve(
    definition: &Definition,
    inputs: &Inputs,
    (plus, minus): (&str, &str),
    volts: &[f64],
) -> Result<Vec<Point>, String> {
    if plus == minus {
        return Err(format!("{plus} against itself holds no voltage"));
    }
    let nodes = definition
        .ports
        .iter()
        .map(|port| match port.as_str() {
            p if p == plus => Ok(DRIVEN),
            p if p == minus => Ok(0),
            other => Err(format!(
                "{}: port {other} is outside the stimulus between {plus} and {minus}; a curve \
                 drives every port of a two-port model",
                definition.id
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    for named in [plus, minus] {
        if !definition.ports.iter().any(|p| p == named) {
            return Err(format!("{}: no port {named}", definition.id));
        }
    }
    let key = OccurrenceKey {
        occurrence: "curve".to_owned(),
        ports: nodes,
        first_private_node: DRIVEN + 1,
        first_element: SOURCE + 1,
    };
    volts
        .iter()
        .map(|&v| {
            if !v.is_finite() {
                return Err(format!("a stimulus of {v} V is not a number of volts"));
            }
            let expansion = definition
                .expand(&key, inputs)
                .map_err(|e| format!("{}: {e}", definition.id))?;
            if let Some(refusal) = expansion.refusals.first() {
                return Err(format!(
                    "{}: {} refused: {}",
                    definition.id, refusal.object, refusal.reason
                ));
            }
            let mut elements = expansion.elements;
            elements.push(Element {
                id: SOURCE,
                a: DRIVEN,
                b: 0,
                model: Model::Voltage { volts: v },
            });
            let group = groups(1, 1, &elements, &[0])
                .map_err(|e| format!("{}: the solver refused it: {e:?}", definition.id))?
                .into_iter()
                .find(|g| g.elements().iter().any(|e| e.id == SOURCE))
                .ok_or_else(|| format!("{}: the stimulus reaches no element", definition.id))?;
            let through = group
                .dc_amps(SOURCE)
                .map_err(|e| format!("{}: {e:?}", definition.id))?
                .ok_or_else(|| {
                    format!(
                        "{}: the solver found no operating point at {v} V",
                        definition.id
                    )
                })?;
            // The source's current runs from its + terminal through it to its − terminal; what
            // leaves its + terminal enters the model at `plus`. Subtracting from +0 keeps a zero
            // current +0, never −0.
            Ok(Point {
                volts: v,
                amps: 0. - through,
            })
        })
        .collect()
}
