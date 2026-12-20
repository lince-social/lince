//! A finite DC test fixture for an editable component, isolated from the study.
//! At each stimulus resolve all elements together and ask the actual solver.
use super::{Analysis, ControlSpec, Definition, Inputs, Limits, OccurrenceKey, Origin, Supplied};
use lince_network_solver::{Element, Model, groups};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stimulus {
    pub plus: String,
    pub minus: String,
    /// Optional third port carrying the meter. Without it read the supply current.
    pub tap: Option<String>,
    pub load_ohms: Option<f64>,
    pub source_ohms: f64,
    /// Sweep this control at fixed supply voltage, or the supply itself.
    pub control: Option<String>,
    pub supply_v: f64,
    pub range: [f64; 2],
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub x_unit: String,
    pub y_unit: String,
    pub points: Vec<[f64; 2]>,
}

impl Stimulus {
    pub fn solve(&self, d: &Definition, settings: &Inputs) -> Result<Response, String> {
        d.check(&Limits::default()).map_err(|e| e.to_string())?;
        if d.trigger.is_some() || settings.analysis != Analysis::Dc {
            return Err(
                "Choose a connected DC model. A trigger requires a timed experiment.".into(),
            );
        }
        if !(2..=129).contains(&self.count)
            || self.range.iter().any(|v| !v.is_finite())
            || self.range[0] >= self.range[1]
            || !(self.range[1] - self.range[0]).is_finite()
            || !self.supply_v.is_finite()
            || !self.source_ohms.is_finite()
            || self.source_ohms < 0.0
            || self
                .load_ohms
                .is_some_and(|v| !v.is_finite() || v <= 0.0 || self.tap.is_none())
        {
            return Err("Check the increasing range, 2–129 points, source resistance and optional meter load.".into());
        }
        if !d.missing().is_empty() {
            return Err("The test model has undeclared inputs".into());
        }
        if d.elements.len().saturating_add(d.private().len()) > 64 {
            return Err(
                "Use a full experiment for more than 64 elements and internal nodes.".into(),
            );
        }
        if self.plus == self.minus
            || !d.ports.contains(&self.plus)
            || !d.ports.contains(&self.minus)
            || self
                .tap
                .as_ref()
                .is_some_and(|t| !d.ports.contains(t) || t == &self.plus || t == &self.minus)
        {
            return Err(
                "Choose two distinct supply terminals and, optionally, a different meter terminal."
                    .into(),
            );
        }
        let ports = d
            .ports
            .iter()
            .map(|name| {
                if name == &self.minus {
                    Ok(0)
                } else if name == &self.plus {
                    Ok(1)
                } else if self.tap.as_ref() == Some(name) {
                    Ok(2)
                } else {
                    Err(format!(
                        "Unconnected port {name}. Wire it in a full experiment."
                    ))
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
        let occurrence = OccurrenceKey {
            occurrence: "response".into(),
            ports,
            first_private_node: 4,
            first_element: 4,
        };
        let (x_unit, boolean) = match self.control.as_deref() {
            None => ("volt", false),
            Some(name) => match d.controls.get(name) {
                Some(ControlSpec::Numeric { unit, .. }) => (unit.as_str(), false),
                Some(ControlSpec::Boolean { .. }) if self.count == 2 && self.range == [0., 1.] => {
                    ("1", true)
                }
                Some(ControlSpec::Boolean { .. }) => {
                    return Err("A switch uses two points, 0 and 1.".into());
                }
                None => return Err(format!("No control named {name} on this model")),
            },
        };
        let mut points = Vec::with_capacity(self.count);
        for i in 0..self.count {
            let x = if i + 1 == self.count {
                self.range[1]
            } else {
                self.range[0]
                    + (self.range[1] - self.range[0]) * (i as f64 / (self.count - 1) as f64)
            };
            let mut inputs = settings.clone();
            let volts = if let Some(name) = &self.control {
                inputs.values.insert(
                    name.clone(),
                    if boolean {
                        Supplied::flag(i == 1, Origin::Stimulus)
                    } else {
                        Supplied::number(x, Origin::Stimulus)
                    },
                );
                self.supply_v
            } else {
                x
            };
            let expanded = d
                .expand(&occurrence, &inputs)
                .map_err(|e| format!("Point {} · {e}", i + 1))?;
            if let Some(why) = expanded.refusals.first() {
                return Err(format!("{} · {}", why.object, why.reason));
            }
            let mut elements = expanded.elements;
            for node in &occurrence.ports {
                if !elements.iter().any(|e| e.a == *node || e.b == *node) {
                    return Err("An external terminal has no element connected to it".into());
                }
            }
            let driven = if self.source_ohms == 0.0 {
                1
            } else {
                elements.push(Element {
                    id: 2,
                    a: 3,
                    b: 1,
                    model: Model::Resistor {
                        ohms: self.source_ohms,
                    },
                });
                3
            };
            elements.push(Element {
                id: 1,
                a: driven,
                b: 0,
                model: Model::Voltage { volts },
            });
            if let Some(ohms) = self.load_ohms {
                elements.push(Element {
                    id: 3,
                    a: 2,
                    b: 0,
                    model: Model::Resistor { ohms },
                });
            }
            let solved =
                groups(1, 1, &elements, &[0]).map_err(|e| format!("Point {} · {e:?}", i + 1))?;
            let [group] = solved.as_slice() else {
                return Err("The stimulus must reach one coupled circuit.".into());
            };
            let y = if self.tap.is_some() {
                group.dc_across(2)
            } else {
                group.dc_amps(1).map(|a| a.map(|v| 0.0 - v))
            }
            .map_err(|e| format!("Point {} · {e:?}", i + 1))?
            .filter(|y| y.is_finite())
            .ok_or_else(|| format!("No finite DC operating point at {x} {x_unit}"))?;
            points.push([x, y]);
        }
        Ok(Response {
            x_unit: x_unit.into(),
            y_unit: if self.tap.is_some() { "volt" } else { "ampere" }.into(),
            points,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    pub maximum: f64,
    pub first_outside: Option<usize>,
}
impl Response {
    /// References are paired by stimulus, never by nearest value or row count alone.
    pub fn compare(&self, reference: &Self, tolerance: f64) -> Result<Difference, String> {
        if self.x_unit != reference.x_unit
            || self.y_unit != reference.y_unit
            || self.points.len() != reference.points.len()
            || self.points.is_empty()
            || !tolerance.is_finite()
            || tolerance < 0.0
        {
            return Err(
                "Match the reference units and sample count and provide an absolute tolerance."
                    .into(),
            );
        }
        let mut difference = Difference {
            maximum: 0.0,
            first_outside: None,
        };
        for (i, ([x, a], [xr, b])) in self.points.iter().zip(&reference.points).enumerate() {
            let delta = (a - b).abs();
            if !x.is_finite()
                || !xr.is_finite()
                || !delta.is_finite()
                || (x - xr).abs() > 8. * f64::EPSILON * x.abs().max(xr.abs()).max(f64::MIN_POSITIVE)
            {
                return Err(format!(
                    "Incompatible or missing reference at point {}",
                    i + 1
                ));
            }
            difference.maximum = difference.maximum.max(delta);
            if delta > tolerance {
                difference.first_outside.get_or_insert(i);
            }
        }
        Ok(difference)
    }
}
