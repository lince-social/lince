use super::{Definition, Inputs, OccurrenceKey};
use lince_network_solver::{Element, Model, groups};

const DRIVEN: u64 = 1;
const SOURCE: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub volts: f64,
    pub amps: f64,
}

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
            Ok(Point {
                volts: v,
                amps: 0. - through,
            })
        })
        .collect()
}
