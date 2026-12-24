pub mod compose;
pub mod curve;
pub mod sweep;
pub mod expand;
pub mod expression;
pub mod spice;

pub use expand::{
    EQUILIBRIUM, Expansion, Field, Initial, Inputs, OccurrenceKey, Origin, Primitive, Provenance2,
    REGISTRY, Refusal, Resolved, Setting, Sign, Supplied, aggregate_check, aggregate_check_with,
    primitive,
};
pub use curve::{Point, curve};
pub use expression::{Context, Dimension, Measure, NAMED_UNITS, Operator, Table, Value};

use crate::dialect::{EVALUATOR, NATIVE_DIALECT, SPICE_DIALECT};
use expression::referenced;
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub const SCHEMA: &str = "ailuros.behavior/1";
pub const EVALUATORS: [&str; 1] = [EVALUATOR];

pub const MAX_DOCUMENT_BYTES: usize = 128 * 1024;
pub const MAX_PORTS: usize = 32;
pub const MAX_INPUTS: usize = 8;
pub const MAX_ELEMENTS: usize = 256;
pub const MAX_PRIVATE_NODES: usize = 256;
pub const MAX_NESTING: usize = 16;
pub const MAX_GROUP_UNKNOWNS: usize = 512;
pub const MAX_GROUP_ELEMENTS: usize = 4096;
pub const MAX_NAME_BYTES: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub document_bytes: usize,
    pub ports: usize,
    pub inputs: usize,
    pub elements: usize,
    pub private_nodes: usize,
    pub nesting: usize,
    pub group_unknowns: usize,
    pub group_elements: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            document_bytes: MAX_DOCUMENT_BYTES,
            ports: MAX_PORTS,
            inputs: MAX_INPUTS,
            elements: MAX_ELEMENTS,
            private_nodes: MAX_PRIVATE_NODES,
            nesting: MAX_NESTING,
            group_unknowns: MAX_GROUP_UNKNOWNS,
            group_elements: MAX_GROUP_ELEMENTS,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ParameterSpec {
    pub unit: String,
    pub min: f64,
    pub max: f64,
    #[serde(default)]
    pub default: Option<f64>,
    #[serde(default)]
    pub field: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ControlSpec {
    Numeric {
        unit: String,
        min: f64,
        max: f64,
        initial: f64,
    },
    Boolean {
        initial: bool,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawControl {
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
    initial: serde_json::Value,
}

impl<'de> Deserialize<'de> for ControlSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawControl::deserialize(deserializer)?;
        match (raw.unit, raw.min, raw.max, &raw.initial) {
            (Some(unit), Some(min), Some(max), serde_json::Value::Number(number)) => {
                let initial = number
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| serde::de::Error::custom("a non-finite initial value"))?;
                Ok(Self::Numeric {
                    unit,
                    min,
                    max,
                    initial,
                })
            }
            (None, None, None, serde_json::Value::Bool(initial)) => {
                Ok(Self::Boolean { initial: *initial })
            }
            _ => Err(serde::de::Error::custom(
                "a control declares a unit, a range and a numeric initial value, \
                 or a boolean initial value alone",
            )),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ElementSpec {
    pub id: String,
    pub kind: String,
    pub pins: Vec<String>,
    #[serde(flatten)]
    pub fields: BTreeMap<String, Value>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Analysis {
    Dc,
    Transient,
}

const ANALYSES: [(&str, Analysis); 2] = [("dc", Analysis::Dc), ("transient", Analysis::Transient)];

impl Analysis {
    pub fn parse(name: &str) -> Result<Self, Error> {
        ANALYSES
            .iter()
            .find(|(text, _)| *text == name)
            .map(|&(_, analysis)| analysis)
            .ok_or_else(|| Error::UnsupportedAnalysis(name.to_string()))
    }
}

impl fmt::Display for Analysis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, _) = ANALYSES[*self as usize];
        f.write_str(name)
    }
}

impl<'de> Deserialize<'de> for Analysis {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::parse(&name).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub origin: String,
    pub validation: String,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub reuse_terms: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub schema: String,
    pub id: String,
    pub revision: String,
    pub interface: String,
    pub evaluator: String,
    pub ports: Vec<String>,
    #[serde(default)]
    pub private_nodes: Option<Vec<String>>,
    #[serde(default)]
    pub parameters: BTreeMap<String, ParameterSpec>,
    #[serde(default)]
    pub controls: BTreeMap<String, ControlSpec>,
    #[serde(default)]
    pub tables: BTreeMap<String, Table>,
    pub elements: Vec<ElementSpec>,
    #[serde(default)]
    pub trigger: Option<crate::trigger::Spec>,
    pub analyses: Vec<Analysis>,
    pub limits: BTreeMap<String, String>,
    pub provenance: Provenance,
}

pub fn admit(schema: &str, evaluator: &str) -> Result<(), Error> {
    if schema == NATIVE_DIALECT || schema == SPICE_DIALECT {
        return Err(Error::Schema(format!(
            "{schema:?} is read by the mixed-signal dialect reader, not by {SCHEMA:?}"
        )));
    }
    if schema != SCHEMA {
        return Err(Error::Schema(format!(
            "expected schema {SCHEMA:?}, found {schema:?}"
        )));
    }
    if !EVALUATORS.contains(&evaluator) {
        return Err(Error::UnsupportedEvaluator(evaluator.to_string()));
    }
    Ok(())
}

pub fn parse(bytes: &[u8]) -> Result<Definition, Error> {
    parse_with(bytes, &Limits::default())
}

pub fn parse_with(bytes: &[u8], limits: &Limits) -> Result<Definition, Error> {
    if bytes.len() > limits.document_bytes {
        return Err(Error::Budget {
            budget: "document bytes",
            limit: limits.document_bytes,
            found: bytes.len(),
        });
    }
    if let Err(invalid) = std::str::from_utf8(bytes) {
        return Err(Error::Schema(format!(
            "a definition is UTF-8 JSON: {invalid}"
        )));
    }
    unique_keys(bytes)?;
    let definition: Definition =
        serde_json::from_slice(bytes).map_err(|error| diagnose(bytes, &error))?;
    admit(&definition.schema, &definition.evaluator)?;
    Ok(definition)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Header {
    pub schema: Option<String>,
    pub id: Option<String>,
    pub revision: Option<String>,
    pub interface: Option<String>,
    pub evaluator: Option<String>,
}

impl Header {
    pub fn admitted(&self) -> Result<(), Error> {
        admit(
            self.schema.as_deref().unwrap_or_default(),
            self.evaluator.as_deref().unwrap_or_default(),
        )
    }
}

impl fmt::Display for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let said = |field: &Option<String>| field.clone().unwrap_or_else(|| "not stated".into());
        write!(
            f,
            "schema {}, model {} revision {}, interface {}, evaluator {}",
            said(&self.schema),
            said(&self.id),
            said(&self.revision),
            said(&self.interface),
            said(&self.evaluator)
        )
    }
}

pub fn inspect(bytes: &[u8]) -> Result<Header, Error> {
    inspect_with(bytes, &Limits::default())
}

pub fn inspect_with(bytes: &[u8], limits: &Limits) -> Result<Header, Error> {
    if bytes.len() > limits.document_bytes {
        return Err(Error::Budget {
            budget: "document bytes",
            limit: limits.document_bytes,
            found: bytes.len(),
        });
    }
    let document: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| Error::Schema(format!("a definition is UTF-8 JSON: {error}")))?;
    let serde_json::Value::Object(fields) = document else {
        return Err(Error::Schema("a definition is a JSON object".into()));
    };
    let text = |key: &str| {
        fields.get(key).map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        })
    };
    Ok(Header {
        schema: text("schema"),
        id: text("id"),
        revision: text("revision"),
        interface: text("interface"),
        evaluator: text("evaluator"),
    })
}

fn diagnose(bytes: &[u8], error: &serde_json::Error) -> Error {
    if let Ok(serde_json::Value::Object(fields)) =
        serde_json::from_slice::<serde_json::Value>(bytes)
        && let Some(serde_json::Value::Array(items)) = fields.get("analyses")
    {
        for item in items {
            if let Some(name) = item.as_str()
                && let Err(unsupported) = Analysis::parse(name)
            {
                return unsupported;
            }
        }
    }
    Error::Schema(error.to_string())
}

fn unique_keys(bytes: &[u8]) -> Result<(), Error> {
    Scan { bytes, at: 0 }.value(0, "").map(|_| ())
}

struct Scan<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Scan<'_> {
    fn space(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }
    fn string(&mut self) -> Option<String> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return None;
        }
        self.at += 1;
        let mut text = String::new();
        loop {
            let byte = *self.bytes.get(self.at)?;
            self.at += 1;
            match byte {
                b'"' => return Some(text),
                b'\\' => {
                    let escape = *self.bytes.get(self.at)?;
                    self.at += 1;
                    match escape {
                        b'"' => text.push('"'),
                        b'\\' => text.push('\\'),
                        b'/' => text.push('/'),
                        b'b' => text.push('\u{8}'),
                        b'f' => text.push('\u{c}'),
                        b'n' => text.push('\n'),
                        b'r' => text.push('\r'),
                        b't' => text.push('\t'),
                        b'u' => {
                            let hex = self.bytes.get(self.at..self.at + 4)?;
                            self.at += 4;
                            let point =
                                u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                            text.push(char::from_u32(point)?);
                        }
                        _ => return None,
                    }
                }
                _ => {
                    let start = self.at - 1;
                    let width = match byte {
                        0x00..=0x7f => 1,
                        0xc0..=0xdf => 2,
                        0xe0..=0xef => 3,
                        0xf0..=0xf7 => 4,
                        _ => return None,
                    };
                    self.at = start + width;
                    text.push_str(std::str::from_utf8(self.bytes.get(start..self.at)?).ok()?);
                }
            }
        }
    }
    fn value(&mut self, depth: usize, path: &str) -> Result<bool, Error> {
        if depth > expression::READER_DEPTH {
            return Ok(false);
        }
        self.space();
        match self.bytes.get(self.at) {
            Some(b'{') => {
                self.at += 1;
                let mut keys = BTreeSet::new();
                loop {
                    self.space();
                    match self.bytes.get(self.at) {
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(true);
                        }
                        Some(b',') => {
                            self.at += 1;
                            continue;
                        }
                        Some(b'"') => (),
                        _ => return Ok(false),
                    }
                    let Some(key) = self.string() else {
                        return Ok(false);
                    };
                    let here = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    if !keys.insert(key) {
                        return Err(Error::DuplicateKey(here));
                    }
                    self.space();
                    if self.bytes.get(self.at) != Some(&b':') {
                        return Ok(false);
                    }
                    self.at += 1;
                    if !self.value(depth + 1, &here)? {
                        return Ok(false);
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                loop {
                    self.space();
                    match self.bytes.get(self.at) {
                        Some(b']') => {
                            self.at += 1;
                            return Ok(true);
                        }
                        Some(b',') => self.at += 1,
                        _ => {
                            if !self.value(depth + 1, path)? {
                                return Ok(false);
                            }
                        }
                    }
                }
            }
            Some(b'"') => Ok(self.string().is_some()),
            Some(_) => {
                let start = self.at;
                while self
                    .bytes
                    .get(self.at)
                    .is_some_and(|byte| !b",}]".contains(byte) && !byte.is_ascii_whitespace())
                {
                    self.at += 1;
                }
                Ok(self.at > start)
            }
            None => Ok(false),
        }
    }
}

pub(crate) fn name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_NAME_BYTES
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

impl Definition {
    pub fn private(&self) -> &[String] {
        self.private_nodes.as_deref().unwrap_or_default()
    }

    pub fn check(&self, limits: &Limits) -> Result<(), Error> {
        self.check_structure(limits, false)
    }

    fn check_structure(&self, limits: &Limits, draft: bool) -> Result<(), Error> {
        admit(&self.schema, &self.evaluator)?;
        for (field, text) in [
            ("id", &self.id),
            ("revision", &self.revision),
            ("interface", &self.interface),
            ("provenance.origin", &self.provenance.origin),
            ("provenance.validation", &self.provenance.validation),
        ] {
            if text.trim().is_empty() {
                return Err(Error::Schema(format!("{field} is required")));
            }
        }
        if self.analyses.is_empty() {
            return Err(Error::Schema("analyses is required".into()));
        }
        if self.ports.len() > limits.ports {
            return Err(Error::Budget {
                budget: "external ports",
                limit: limits.ports,
                found: self.ports.len(),
            });
        }
        if self.private().len() > limits.private_nodes {
            return Err(Error::Budget {
                budget: "private nodes",
                limit: limits.private_nodes,
                found: self.private().len(),
            });
        }
        let inputs = self.parameters.len() + self.controls.len();
        if inputs > limits.inputs {
            return Err(Error::Budget {
                budget: "input parameters and controls",
                limit: limits.inputs,
                found: inputs,
            });
        }
        if self.elements.len() > limits.elements {
            return Err(Error::Budget {
                budget: "elements",
                limit: limits.elements,
                found: self.elements.len(),
            });
        }
        if self.ports.is_empty() || (!draft && self.elements.is_empty() && self.trigger.is_none()) {
            return Err(Error::Schema(
                "a model declares at least one external port and one element or a trigger".into(),
            ));
        }
        let mut nodes = BTreeSet::new();
        for (field, names) in [
            ("ports", self.ports.as_slice()),
            ("private_nodes", self.private()),
        ] {
            for node in names {
                if !name(node) {
                    return Err(Error::Schema(format!("{field}: {node:?} is not a name")));
                }
                if !nodes.insert(node.clone()) {
                    return Err(Error::DuplicateId(format!("{field}: {node}")));
                }
            }
        }
        let mut field_units = BTreeMap::new();
        for (key, spec) in &self.parameters {
            if !name(key) || key == EQUILIBRIUM {
                return Err(Error::Schema(format!(
                    "parameters: {key:?} is not an available name"
                )));
            }
            Dimension::parse(&format!("parameters.{key}.unit"), &spec.unit)?;
            bounds(&format!("parameters.{key}"), spec.min, spec.max)?;
            if let Some(field) = &spec.field
                && (field.trim().is_empty() || field.trim() != field || field.len() > 96 ||
                    field.chars().any(char::is_control))
            {
                return Err(Error::Schema(format!("parameters.{key}.field needs a sheet property name")));
            }
            if let Some(field) = &spec.field
                && field_units.insert(field, &spec.unit).is_some_and(|old| old != &spec.unit)
            {
                return Err(Error::Schema(format!("{field} cannot supply different units")));
            }
            if let Some(default) = spec.default
                && !(spec.min..=spec.max).contains(&default)
            {
                return Err(Error::OutOfRange {
                    input: format!("parameters.{key}.default"),
                    value: default,
                    min: spec.min,
                    max: spec.max,
                });
            }
        }
        for (key, spec) in &self.controls {
            if !name(key) || key == EQUILIBRIUM {
                return Err(Error::Schema(format!(
                    "controls: {key:?} is not an available name"
                )));
            }
            if self.parameters.contains_key(key) {
                return Err(Error::DuplicateId(format!("controls: {key}")));
            }
            if let ControlSpec::Numeric {
                unit,
                min,
                max,
                initial,
            } = spec
            {
                Dimension::parse(&format!("controls.{key}.unit"), unit)?;
                bounds(&format!("controls.{key}"), *min, *max)?;
                if !(min..=max).contains(&initial) {
                    return Err(Error::OutOfRange {
                        input: format!("controls.{key}.initial"),
                        value: *initial,
                        min: *min,
                        max: *max,
                    });
                }
            }
        }
        for (key, table) in &self.tables {
            if !name(key) {
                return Err(Error::Schema(format!("tables: {key:?} is not a name")));
            }
            table.check(key)?;
        }
        let context = Context {
            definition: self,
            inputs: None,
            limits,
        };
        let mut ids = BTreeSet::new();
        for spec in &self.elements {
            if !name(&spec.id) {
                return Err(Error::Schema(format!(
                    "elements: {:?} is not a name",
                    spec.id
                )));
            }
            if !ids.insert(spec.id.clone()) {
                return Err(Error::DuplicateId(format!("elements: {}", spec.id)));
            }
            for pin in &spec.pins {
                if !nodes.contains(pin) {
                    return Err(Error::DanglingPin {
                        element: spec.id.clone(),
                        pin: pin.clone(),
                    });
                }
            }
            self.inspect(spec, &context)?;
        }
        if let Some(trigger) = &self.trigger {
            if !ids.insert(trigger.id.clone()) {
                return Err(Error::DuplicateId(format!("trigger: {}", trigger.id)));
            }
            trigger.check(&nodes)?;
        }
        Ok(())
    }

    pub fn check_terminals(&self, terminals: &[&str]) -> Result<(), Error> {
        if terminals.len() != self.ports.len() {
            return Err(Error::PortOrder(format!(
                "the variant maps {} terminals for {} declared ports",
                terminals.len(),
                self.ports.len()
            )));
        }
        for (index, (declared, mapped)) in self.ports.iter().zip(terminals).enumerate() {
            if declared != mapped {
                return Err(Error::PortOrder(format!(
                    "port {index} is {declared:?} in the model and {mapped:?} in the variant"
                )));
            }
        }
        Ok(())
    }

    pub fn missing(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for spec in &self.elements {
            for value in spec.fields.values() {
                referenced(value, &mut names);
            }
        }
        names.remove(EQUILIBRIUM);
        names.retain(|key| !self.parameters.contains_key(key) && !self.controls.contains_key(key));
        names
    }
}

fn bounds(at: &str, min: f64, max: f64) -> Result<(), Error> {
    if !min.is_finite() || !max.is_finite() {
        return Err(Error::NonFinite(at.to_string()));
    }
    if min > max {
        return Err(Error::OutOfRange {
            input: at.to_string(),
            value: min,
            min,
            max,
        });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Schema(String),
    DuplicateKey(String),
    DuplicateId(String),
    DanglingPin {
        element: String,
        pin: String,
    },
    UnknownOperator(String),
    UnknownPrimitive(String),
    UnknownInput(String),
    UnknownTable(String),
    UnknownUnit {
        at: String,
        unit: String,
    },
    UnknownField {
        element: String,
        field: String,
    },
    DimensionMismatch {
        at: String,
        left: String,
        right: String,
    },
    OutOfRange {
        input: String,
        value: f64,
        min: f64,
        max: f64,
    },
    NonFinite(String),
    Unresolved(String),
    OutsideTable {
        table: String,
        at: f64,
    },
    PortOrder(String),
    Budget {
        budget: &'static str,
        limit: usize,
        found: usize,
    },
    Nesting(usize),
    UnsupportedEvaluator(String),
    UnsupportedAnalysis(String),
    NotNumeric(String),
    NotBoolean(String),
    DivideByZero(String),
    Stale {
        expected: String,
        found: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Schema(what) => write!(f, "schema: {what}"),
            Self::DuplicateKey(key) => write!(f, "duplicate key {key:?} in one object"),
            Self::DuplicateId(id) => write!(f, "duplicate identifier {id:?}"),
            Self::DanglingPin { element, pin } => {
                write!(
                    f,
                    "element {element:?} wires pin {pin:?} to no declared node"
                )
            }
            Self::UnknownOperator(operator) => write!(f, "unknown operator {operator:?}"),
            Self::UnknownPrimitive(kind) => write!(f, "unknown primitive {kind:?}"),
            Self::UnknownInput(input) => write!(f, "unknown input {input:?}"),
            Self::UnknownTable(table) => write!(f, "unknown table {table:?}"),
            Self::UnknownUnit { at, unit } => write!(f, "{at}: unknown unit {unit:?}"),
            Self::UnknownField { element, field } => {
                write!(f, "element {element:?} takes no field {field:?}")
            }
            Self::DimensionMismatch { at, left, right } => {
                write!(f, "{at}: {left} is not compatible with {right}")
            }
            Self::OutOfRange {
                input,
                value,
                min,
                max,
            } => write!(f, "{input}: {value} is outside {min}..={max}"),
            Self::NonFinite(at) => write!(f, "{at}: not a finite value"),
            Self::Unresolved(input) => write!(f, "input {input:?} is unresolved"),
            Self::OutsideTable { table, at } => {
                write!(f, "table {table:?} says nothing at {at}")
            }
            Self::PortOrder(what) => write!(f, "external terminal order: {what}"),
            Self::Budget {
                budget,
                limit,
                found,
            } => write!(f, "{budget}: {found} exceeds the budget of {limit}"),
            Self::Nesting(levels) => write!(f, "an expression nests past {levels} levels"),
            Self::UnsupportedEvaluator(evaluator) => {
                write!(f, "unsupported evaluator {evaluator:?}")
            }
            Self::UnsupportedAnalysis(analysis) => write!(f, "unsupported analysis {analysis:?}"),
            Self::NotNumeric(at) => write!(f, "{at}: expected a numeric value"),
            Self::NotBoolean(at) => write!(f, "{at}: expected a boolean value"),
            Self::DivideByZero(at) => write!(f, "{at}: division by zero"),
            Self::Stale { expected, found } => {
                write!(f, "stale inputs: resolved against {found}, not {expected}")
            }
        }
    }
}

impl std::error::Error for Error {}
