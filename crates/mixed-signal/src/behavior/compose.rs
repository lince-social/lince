//! A visual edit changes a complete data document. Keep its original expressions,
//! including fields the palette leaves alone. Only an admitted graph can run.
use super::{Definition, Dimension, Limits, MAX_DOCUMENT_BYTES, SCHEMA, name, parse, primitive};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Draft(Value);

#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    Constant(f64),
    Input(String),
    /// Multiply an SI value by a ratio, optionally the complementary fraction.
    Scale {
        value: String,
        ratio: String,
        invert: bool,
    },
    Taper {
        value: String,
        table: String,
        input: String,
        invert: bool,
    },
    Table {
        table: String,
        input: String,
    },
}

impl Term {
    fn encode(self, unit: &str) -> Result<Value, String> {
        Ok(match self {
            Self::Constant(value) if value.is_finite() => json!({"value":value,"unit":unit}),
            Self::Constant(_) => return Err("Use a finite SI value.".into()),
            Self::Input(key) => Value::String(key),
            Self::Scale {
                value,
                ratio,
                invert: false,
            } => json!(["mul", value, ratio]),
            Self::Scale {
                value,
                ratio,
                invert: true,
            } => json!(["mul", value, ["sub", 1, ratio]]),
            Self::Taper {
                value,
                table,
                input,
                invert,
            } => {
                let ratio = json!(["lookup", table, input]);
                let ratio = if invert {
                    json!(["sub", 1, ratio])
                } else {
                    ratio
                };
                json!(["mul", value, ratio])
            }
            Self::Table { table, input } => json!(["lookup", table, input]),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Parameter {
        key: String,
        unit: String,
        range: [f64; 2],
        default: Option<f64>,
    },
    BindField {
        key: String,
        field: Option<String>,
    },
    Knob {
        key: String,
        unit: String,
        range: [f64; 2],
        initial: f64,
    },
    Toggle {
        key: String,
        initial: bool,
    },
    Table {
        key: String,
        units: [String; 2],
        points: Vec<[f64; 2]>,
    },
    /// Explicitly revise the human-readable scope inherited from a source model.
    Limit { key: String, statement: String },
    AddNode(String),
    Element {
        key: String,
        kind: String,
        pins: [String; 2],
        values: Vec<Term>,
        gate: Option<String>,
    },
    Reconnect {
        key: String,
        pins: [String; 2],
    },
    Disconnect(String),
    RemoveInput(String),
    RemoveCurve(String),
    RemoveNode(String),
}

fn key(s: &str) -> Result<(), String> {
    if !name(s) {
        return Err(format!(
            "Choose a short name for {s:?} using letters, digits or underscores."
        ));
    }
    Ok(())
}

fn identity(id: &str, rev: &str) -> Result<(), String> {
    for (limit, value) in [(64, id), (24, rev)] {
        if value.is_empty()
            || value.len() > limit
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(format!(
                "Use 1–{limit} letters, digits, underscores or hyphens for the model name or revision."
            ));
        }
    }
    Ok(())
}

impl Draft {
    pub fn new(id: &str, rev: &str, ports: Vec<String>, evaluator: &str) -> Result<Self, String> {
        identity(id, rev)?;
        Self::checked(
            json!({"schema":SCHEMA,"id":id,"revision":rev,"interface":format!("{id}/1"),
            "evaluator":evaluator,"ports":ports,"elements":[],"analyses":["dc","transient"],
            "limits":{"coverage":"declared primitives only"},
            "provenance":{"origin":"Behavior editor","validation":"unverified draft"}}),
        )
    }
    fn checked(document: Value) -> Result<Self, String> {
        let draft = Self(document);
        let d = draft.definition()?;
        d.check_structure(&Limits::default(), true)
            .map_err(|e| e.to_string())?;
        if !d.missing().is_empty() {
            return Err(format!(
                "Declare the inputs used by the graph · {:?}",
                d.missing()
            ));
        }
        Ok(draft)
    }
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        // Parse the original bytes before JSON normalization, including duplicate checks.
        parse(bytes).map_err(|e| e.to_string())?;
        Self::checked(serde_json::from_slice(bytes).map_err(|e| e.to_string())?)
    }
    pub fn definition(&self) -> Result<Definition, String> {
        parse(&self.bytes()?).map_err(|e| e.to_string())
    }
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let mut bytes = serde_json::to_vec_pretty(&self.0).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err("The edited model exceeds 128 KiB.".into());
        }
        Ok(bytes)
    }
    pub fn document(&self) -> &Value {
        &self.0
    }
    pub fn revision(&self, id: &str, rev: &str) -> Result<Self, String> {
        identity(id, rev)?;
        let mut next = self.0.clone();
        next["id"] = json!(id);
        next["revision"] = json!(rev);
        if next != self.0 {
            next["provenance"]["validation"] = json!("renamed · awaiting comparison");
        }
        Self::checked(next)
    }

    pub fn apply(&self, edit: Edit) -> Result<Self, String> {
        let mut next = self.0.clone();
        let put = |doc: &mut Value, section: &str, k: &str, v: Value| -> Result<(), String> {
            key(k)?;
            doc[section][k] = v;
            Ok(())
        };
        let range = |unit: &str, [low, high]: [f64; 2], start: Option<f64>| -> Result<(), String> {
            Dimension::parse("input", unit).map_err(|e| e.to_string())?;
            if !low.is_finite()
                || !high.is_finite()
                || low > high
                || start.is_some_and(|v| !(low..=high).contains(&v))
            {
                return Err(
                    "Use finite bounds and an initial or default value inside them.".into(),
                );
            }
            Ok(())
        };
        match edit {
            Edit::Parameter {
                key: k,
                unit,
                range: r,
                default,
            } => {
                range(&unit, r, default)?;
                let mut parameter = json!({"unit":unit,"min":r[0],"max":r[1]});
                if let Some(v) = default {
                    parameter["default"] = json!(v);
                }
                if let Some(field) = next["parameters"][&k].get("field") {
                    parameter["field"] = field.clone();
                }
                put(&mut next, "parameters", &k, parameter)?;
            }
            Edit::BindField { key: k, field } => {
                let parameter = next["parameters"]
                    .get_mut(&k)
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| format!("No parameter named {k}"))?;
                match field {
                    Some(s) => {
                        parameter.insert("field".into(), json!(s));
                    }
                    None => {
                        parameter.remove("field");
                    }
                }
            }
            Edit::Knob {
                key: k,
                unit,
                range: r,
                initial,
            } => {
                range(&unit, r, Some(initial))?;
                put(
                    &mut next,
                    "controls",
                    &k,
                    json!({"unit":unit,"min":r[0],"max":r[1],"initial":initial}),
                )?;
            }
            Edit::Toggle { key: k, initial } => {
                put(&mut next, "controls", &k, json!({"initial":initial}))?
            }
            Edit::Table {
                key: k,
                units,
                points,
            } => {
                if points.len() > 1024 || points.iter().flatten().any(|x| !x.is_finite()) {
                    return Err("Use a finite curve of at most 1024 points.".into());
                }
                put(
                    &mut next,
                    "tables",
                    &k,
                    json!({"input_unit":units[0],"output_unit":units[1],"points":points}),
                )?;
            }
            Edit::Limit { key: k, statement } => {
                key(&k)?;
                let statement = statement.trim();
                if statement.is_empty() || statement.len() > 320 || statement.chars().any(char::is_control) {
                    return Err("Give the limit a short description without control characters.".into());
                }
                next["limits"][&k] = json!(statement);
            }
            Edit::AddNode(k) => {
                key(&k)?;
                if next["private_nodes"].is_null() {
                    next["private_nodes"] = json!([]);
                }
                next["private_nodes"]
                    .as_array_mut()
                    .ok_or("Invalid private nodes")?
                    .push(json!(k));
            }
            Edit::Element {
                key: k,
                kind,
                pins,
                values,
                gate,
            } => {
                key(&k)?;
                let p = primitive(&kind).map_err(|e| e.to_string())?;
                if values.len() != p.numeric.len()
                    || p.boolean.len() != usize::from(gate.is_some())
                    || pins[0] == pins[1]
                {
                    return Err(format!(
                        "Check both terminals and the required fields of {kind}."
                    ));
                }
                let mut part = json!({"id":k,"kind":kind,"pins":pins});
                for (field, value) in p.numeric.iter().zip(values) {
                    part[field.name] = value.encode(&field.dimension.to_string())?;
                }
                if let Some(gate) = gate {
                    key(&gate)?;
                    part["closed"] = json!(gate);
                }
                let elements = next["elements"]
                    .as_array_mut()
                    .ok_or("Missing element list")?;
                if let Some(old) = elements.iter_mut().find(|e| e["id"] == k) {
                    *old = part;
                } else {
                    elements.push(part);
                }
            }

            Edit::Reconnect { key: k, pins } => {
                if pins[0] == pins[1] {
                    return Err("Pick two distinct terminals.".into());
                }
                let list = next["elements"]
                    .as_array_mut()
                    .ok_or("Missing element list")?;
                let element = list
                    .iter_mut()
                    .find(|e| e["id"] == k)
                    .ok_or_else(|| format!("No element named {k}"))?;
                element["pins"] = json!(pins);
            }
            Edit::Disconnect(k) => {
                let elements = next["elements"]
                    .as_array_mut()
                    .ok_or("Missing element list")?;
                let row = elements
                    .iter()
                    .position(|e| e["id"] == k)
                    .ok_or_else(|| format!("No element named {k}"))?;
                elements.remove(row);
            }
            Edit::RemoveInput(k) => {
                if !["parameters", "controls"]
                    .into_iter()
                    .any(|s| next[s].as_object_mut().and_then(|m| m.remove(&k)).is_some())
                {
                    return Err(format!("No input named {k}"));
                }
            }
            Edit::RemoveCurve(k) => {
                next["tables"]
                    .as_object_mut()
                    .and_then(|m| m.remove(&k))
                    .ok_or_else(|| format!("No curve named {k}"))?;
            }
            Edit::RemoveNode(k) => {
                let nodes = next["private_nodes"]
                    .as_array_mut()
                    .ok_or("No private nodes")?;
                let index = nodes
                    .iter()
                    .position(|n| n == &k)
                    .ok_or_else(|| format!("No private node named {k}"))?;
                nodes.remove(index);
            }
        }
        // Keep the pinned source and rights, never inherit its validation.
        next["provenance"]["validation"] = json!("edited · awaiting comparison");
        Self::checked(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behavior::{Analysis, Inputs, Origin, Supplied, sweep::Stimulus};

    #[test]
    fn a_curved_contact_and_a_switch_are_wired_by_name() {
        let d = Draft::new(
            "contact",
            "1",
            vec!["A".into(), "B".into()],
            crate::behavior::EVALUATORS[0],
        )
        .unwrap();
        assert!(d.definition().unwrap().check(&Limits::default()).is_err());
        let d = d
            .apply(Edit::AddNode("tip".into()))
            .unwrap()
            .apply(Edit::Knob {
                key: "angle".into(),
                unit: "1".into(),
                range: [0., 1.],
                initial: 0.,
            })
            .unwrap()
            .apply(Edit::Toggle {
                key: "pressed".into(),
                initial: false,
            })
            .unwrap()
            .apply(Edit::Table {
                key: "taper".into(),
                units: ["1".into(), "ohm".into()],
                points: vec![[0., 100.], [0.5, 200.], [1., 500.]],
            })
            .unwrap()
            .apply(Edit::Element {
                key: "track".into(),
                kind: "resistor".into(),
                pins: ["A".into(), "tip".into()],
                values: vec![Term::Table {
                    table: "taper".into(),
                    input: "angle".into(),
                }],
                gate: None,
            })
            .unwrap()
            .apply(Edit::Element {
                key: "contact".into(),
                kind: "switch".into(),
                pins: ["tip".into(), "B".into()],
                values: vec![Term::Constant(1.), Term::Constant(1e9)],
                gate: Some("pressed".into()),
            })
            .unwrap();
        assert!(d.apply(Edit::RemoveNode("tip".into())).is_err());
        assert!(d.apply(Edit::RemoveCurve("taper".into())).is_err());
        let loaded = Draft::read(&d.bytes().unwrap())
            .unwrap()
            .definition()
            .unwrap();
        let inputs = Inputs::new(&loaded, 1, Analysis::Dc)
            .with("pressed", Supplied::flag(true, Origin::Stimulus));
        let sweep = Stimulus {
            plus: "A".into(),
            minus: "B".into(),
            tap: None,
            load_ohms: None,
            source_ohms: 0.,
            control: Some("angle".into()),
            supply_v: 1.,
            range: [0., 1.],
            count: 3,
        };
        let graph = sweep.solve(&loaded, &inputs).unwrap();
        assert!((graph.points[1][1] - 1. / 201.).abs() < 1e-10);
        assert_ne!(d, d.revision("contact", "2").unwrap());
    }
}
