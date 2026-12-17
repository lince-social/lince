//! Values, SI dimensions and sampled laws of `ailuros.behavior/1`.
//!
//! A primitive field carries a bare number (dimensionless), a quantity
//! `{"value":100,"unit":"ohm"}`, an input name read by exact key, or a typed
//! expression `["add"|"sub"|"mul"|"div", a, b]` and `["lookup","<table>", a]`.
//! Dimensions are inferred through the expression: `add` and `sub` require
//! compatible operands, `mul` adds exponents and `div` subtracts them. Every
//! result must be finite and must fit its destination range.
//!
//! An expression reads parameters, controls and tables only. A node voltage or
//! a branch current is not an input here: an equation that depends on an unknown
//! circuit voltage belongs in a solver that can solve it.
use super::{ControlSpec, Definition, Error, Limits, expand::Resolved};
use serde::{Deserialize, Deserializer};
use std::collections::BTreeSet;
use std::fmt;

/// Exponents of the four SI base units this profile needs. Everything the
/// registry admits is a product of metre, kilogram, second and ampere:
/// ohm = kg·m²·s⁻³·A⁻², farad = kg⁻¹·m⁻²·s⁴·A², henry = kg·m²·s⁻²·A⁻²,
/// volt = kg·m²·s⁻³·A⁻¹, ampere = A, second = s and `1` = all zero.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Dimension {
    pub metre: i8,
    pub kilogram: i8,
    pub second: i8,
    pub ampere: i8,
}

/// The unit spellings admitted on disk. Anything else is refused by name.
pub const NAMED_UNITS: [(&str, Dimension); 7] = [
    ("1", Dimension::ONE),
    ("ohm", Dimension::OHM),
    ("farad", Dimension::FARAD),
    ("henry", Dimension::HENRY),
    ("volt", Dimension::VOLT),
    ("ampere", Dimension::AMPERE),
    ("second", Dimension::SECOND),
];

impl Dimension {
    const fn new(metre: i8, kilogram: i8, second: i8, ampere: i8) -> Self {
        Self {
            metre,
            kilogram,
            second,
            ampere,
        }
    }
    pub const ONE: Self = Self::new(0, 0, 0, 0);
    pub const OHM: Self = Self::new(2, 1, -3, -2);
    pub const FARAD: Self = Self::new(-2, -1, 4, 2);
    pub const HENRY: Self = Self::new(2, 1, -2, -2);
    pub const VOLT: Self = Self::new(2, 1, -3, -1);
    pub const AMPERE: Self = Self::new(0, 0, 0, 1);
    pub const SECOND: Self = Self::new(0, 0, 1, 0);

    /// The dimension of a declared unit string. `at` names the field carrying
    /// the spelling, so an undeclared unit is reported with its own location.
    pub fn parse(at: &str, unit: &str) -> Result<Self, Error> {
        NAMED_UNITS
            .iter()
            .find(|(name, _)| *name == unit)
            .map(|&(_, dimension)| dimension)
            .ok_or_else(|| Error::UnknownUnit {
                at: at.to_string(),
                unit: unit.to_string(),
            })
    }
    /// Exponent-wise sum (`mul`) or difference (`div`). An exponent past the
    /// one-byte range is reported as the exceeded budget, never wrapped.
    fn combine(self, other: Self, sign: i16) -> Result<Self, Error> {
        let axis = |a: i8, b: i8| {
            let value = i16::from(a) + sign * i16::from(b);
            i8::try_from(value).map_err(|_| Error::Budget {
                budget: "dimension exponent",
                limit: i8::MAX as usize,
                found: value.unsigned_abs() as usize,
            })
        };
        Ok(Self {
            metre: axis(self.metre, other.metre)?,
            kilogram: axis(self.kilogram, other.kilogram)?,
            second: axis(self.second, other.second)?,
            ampere: axis(self.ampere, other.ampere)?,
        })
    }
    pub fn times(self, other: Self) -> Result<Self, Error> {
        self.combine(other, 1)
    }
    pub fn over(self, other: Self) -> Result<Self, Error> {
        self.combine(other, -1)
    }
}

impl fmt::Display for Dimension {
    /// The declared spelling when one exists, otherwise the base-unit product,
    /// so a mismatch report always states a readable unit on both sides.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((name, _)) = NAMED_UNITS.iter().find(|(_, d)| d == self) {
            return f.write_str(name);
        }
        let mut first = true;
        for (symbol, exponent) in [
            ("m", self.metre),
            ("kg", self.kilogram),
            ("s", self.second),
            ("A", self.ampere),
        ] {
            if exponent == 0 {
                continue;
            }
            if !std::mem::take(&mut first) {
                f.write_str("·")?;
            }
            write!(f, "{symbol}^{exponent}")?;
        }
        Ok(())
    }
}

/// The most sampled points one table may carry.
pub const MAX_TABLE_POINTS: usize = 4096;

/// A sampled law: declared input and output units, strictly increasing
/// abscissas, linear interpolation between neighbours and no extrapolation.
/// A value beyond either end is outside the model, so it is refused rather
/// than clamped to an endpoint.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub input_unit: String,
    pub output_unit: String,
    pub points: Vec<[f64; 2]>,
}

impl Table {
    /// Declared units, at least two finite points and increasing abscissas.
    pub fn check(&self, name: &str) -> Result<(), Error> {
        self.input_dimension(name)?;
        self.output_dimension(name)?;
        if !(2..=MAX_TABLE_POINTS).contains(&self.points.len()) {
            return Err(Error::Budget {
                budget: "table points",
                limit: MAX_TABLE_POINTS,
                found: self.points.len(),
            });
        }
        let mut previous = f64::NEG_INFINITY;
        for [x, y] in &self.points {
            if !x.is_finite() || !y.is_finite() {
                return Err(Error::NonFinite(format!("tables.{name}.points")));
            }
            if *x <= previous {
                return Err(Error::OutsideTable {
                    table: name.to_string(),
                    at: *x,
                });
            }
            previous = *x;
        }
        Ok(())
    }
    pub fn input_dimension(&self, name: &str) -> Result<Dimension, Error> {
        Dimension::parse(&format!("tables.{name}.input_unit"), &self.input_unit)
    }
    pub fn output_dimension(&self, name: &str) -> Result<Dimension, Error> {
        Dimension::parse(&format!("tables.{name}.output_unit"), &self.output_unit)
    }
    /// Linear interpolation inside the sampled span. Outside it the model has
    /// nothing to say, so the request is refused with the offending abscissa.
    pub fn interpolate(&self, name: &str, at: f64) -> Result<f64, Error> {
        self.check(name)?;
        let outside = || Error::OutsideTable {
            table: name.to_string(),
            at,
        };
        let span = self
            .points
            .windows(2)
            .find(|w| at >= w[0][0] && at <= w[1][0])
            .ok_or_else(outside)?;
        let ([x0, y0], [x1, y1]) = (span[0], span[1]);
        let value = y0 + (at - x0) * (y1 - y0) / (x1 - x0);
        value
            .is_finite()
            .then_some(value)
            .ok_or_else(|| Error::NonFinite(format!("tables.{name}")))
    }
}

/// The admitted operators. Each takes exactly two operands; `lookup` reads a
/// table name first and interpolates its second operand in that table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operator {
    Add,
    Sub,
    Mul,
    Div,
    Lookup,
}

impl Operator {
    pub fn parse(name: &str) -> Result<Self, Error> {
        match name {
            "add" => Ok(Self::Add),
            "sub" => Ok(Self::Sub),
            "mul" => Ok(Self::Mul),
            "div" => Ok(Self::Div),
            "lookup" => Ok(Self::Lookup),
            _ => Err(Error::UnknownOperator(name.to_string())),
        }
    }
}

/// One primitive field exactly as written on disk.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A bare number. Literals are dimensionless.
    Number(f64),
    /// A boolean literal, for a boolean field only.
    Flag(bool),
    /// An SI quantity with its declared unit.
    Quantity { value: f64, unit: String },
    /// A parameter, a control, a table (first in a `lookup`) or the
    /// `equilibrium` initialization marker, by exact key.
    Input(String),
    /// A typed expression. Its operator is resolved against the registry.
    Call {
        operator: String,
        operands: Vec<Value>,
    },
}

/// The deepest JSON nesting the reader will even build. The per-definition
/// expression cap in [`Limits`] is smaller and is what a document is held to;
/// this one only keeps a hostile file from recursing through the reader.
pub const READER_DEPTH: usize = 64;

impl Value {
    fn read(json: &serde_json::Value, depth: usize) -> Result<Self, String> {
        if depth > READER_DEPTH {
            return Err(format!("a value nests past {READER_DEPTH} levels"));
        }
        match json {
            serde_json::Value::Bool(flag) => Ok(Self::Flag(*flag)),
            serde_json::Value::Number(number) => number
                .as_f64()
                .filter(|v| v.is_finite())
                .map(Self::Number)
                .ok_or_else(|| format!("{number} is not a finite SI value")),
            serde_json::Value::String(name) => Ok(Self::Input(name.clone())),
            serde_json::Value::Array(items) => {
                let [serde_json::Value::String(operator), operands @ ..] = items.as_slice() else {
                    return Err("an expression starts with an operator name".into());
                };
                Ok(Self::Call {
                    operator: operator.clone(),
                    operands: operands
                        .iter()
                        .map(|item| Self::read(item, depth + 1))
                        .collect::<Result<_, _>>()?,
                })
            }
            serde_json::Value::Object(fields) => {
                let value = fields.get("value").and_then(serde_json::Value::as_f64);
                let unit = fields.get("unit").and_then(serde_json::Value::as_str);
                match (value, unit, fields.len()) {
                    (Some(value), Some(unit), 2) if value.is_finite() => Ok(Self::Quantity {
                        value,
                        unit: unit.to_string(),
                    }),
                    _ => Err("a quantity is exactly a finite value and a unit".into()),
                }
            }
            serde_json::Value::Null => Err("a field has no null value".into()),
        }
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::read(&serde_json::Value::deserialize(deserializer)?, 0)
            .map_err(serde::de::Error::custom)
    }
}

/// A value and its inferred dimension. The number is absent on the static pass,
/// where only dimensions, operators, units and names are being checked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measure {
    pub value: Option<f64>,
    pub dimension: Dimension,
}

/// What an expression may read. Without resolved inputs only the declarations
/// are consulted, which is what [`Definition::check`] needs; with them the same
/// traversal also produces the number.
pub struct Context<'a> {
    pub definition: &'a Definition,
    pub inputs: Option<&'a Resolved>,
    pub limits: &'a Limits,
}

impl Context<'_> {
    /// Measure one field. `at` is the inspectable path of that field, such as
    /// `elements.upper.ohms`, and appears in every error raised below it.
    pub fn measure(&self, at: &str, value: &Value) -> Result<Measure, Error> {
        self.walk(at, value, 0)
    }

    /// One traversal for both passes. `depth` counts the call levels already
    /// entered, so a leaf sits at level 0 and the outermost operator at 1.
    fn walk(&self, at: &str, value: &Value, depth: usize) -> Result<Measure, Error> {
        let Value::Call { operator, operands } = value else {
            return self.leaf(at, value);
        };
        let level = depth + 1;
        if level > self.limits.nesting {
            return Err(Error::Nesting(self.limits.nesting));
        }
        let operator = Operator::parse(operator)?;
        let [left, right] = operands.as_slice() else {
            return Err(Error::Schema(format!(
                "{at}: an operator takes two operands"
            )));
        };
        if operator == Operator::Lookup {
            return self.lookup(at, left, right, level);
        }
        let (a, b) = (self.walk(at, left, level)?, self.walk(at, right, level)?);
        let pair = a.value.zip(b.value);
        let (value, dimension) = match operator {
            Operator::Add | Operator::Sub if a.dimension != b.dimension => {
                return Err(Error::DimensionMismatch {
                    at: at.to_string(),
                    left: a.dimension.to_string(),
                    right: b.dimension.to_string(),
                });
            }
            Operator::Add => (pair.map(|(a, b)| a + b), a.dimension),
            Operator::Sub => (pair.map(|(a, b)| a - b), a.dimension),
            Operator::Mul => (pair.map(|(a, b)| a * b), a.dimension.times(b.dimension)?),
            Operator::Div if pair.is_some_and(|(_, b)| b == 0.) => {
                return Err(Error::DivideByZero(at.to_string()));
            }
            Operator::Div => (pair.map(|(a, b)| a / b), a.dimension.over(b.dimension)?),
            Operator::Lookup => unreachable!("a lookup returned above"),
        };
        if value.is_some_and(|v| !v.is_finite()) {
            return Err(Error::NonFinite(at.to_string()));
        }
        Ok(Measure { value, dimension })
    }

    /// A number, a quantity or an input reference.
    fn leaf(&self, at: &str, value: &Value) -> Result<Measure, Error> {
        match value {
            Value::Number(number) => Ok(Measure {
                value: Some(*number),
                dimension: Dimension::ONE,
            }),
            Value::Quantity { value, unit } => Ok(Measure {
                value: Some(*value),
                dimension: Dimension::parse(at, unit)?,
            }),
            Value::Input(name) => self.input(at, name),
            Value::Flag(_) => Err(Error::NotNumeric(at.to_string())),
            Value::Call { .. } => unreachable!("a call is walked, not read as a leaf"),
        }
    }

    /// `["lookup","<table>", operand]`. The first operand is always read as a
    /// table name, never as an input, so a table and a control may share a key.
    fn lookup(
        &self,
        at: &str,
        table: &Value,
        operand: &Value,
        level: usize,
    ) -> Result<Measure, Error> {
        let Value::Input(name) = table else {
            return Err(Error::Schema(format!(
                "{at}: a lookup names its table first"
            )));
        };
        let table = self
            .definition
            .tables
            .get(name)
            .ok_or_else(|| Error::UnknownTable(name.clone()))?;
        table.check(name)?;
        let input = self.walk(at, operand, level)?;
        let declared = table.input_dimension(name)?;
        if input.dimension != declared {
            return Err(Error::DimensionMismatch {
                at: at.to_string(),
                left: input.dimension.to_string(),
                right: declared.to_string(),
            });
        }
        Ok(Measure {
            value: input
                .value
                .map(|v| table.interpolate(name, v))
                .transpose()?,
            dimension: table.output_dimension(name)?,
        })
    }

    /// A parameter or a numeric control, read by exact key.
    fn input(&self, at: &str, name: &str) -> Result<Measure, Error> {
        let dimension = match (
            self.definition.parameters.get(name),
            self.definition.controls.get(name),
        ) {
            (Some(spec), _) => Dimension::parse(&format!("parameters.{name}.unit"), &spec.unit)?,
            (None, Some(ControlSpec::Numeric { unit, .. })) => {
                Dimension::parse(&format!("controls.{name}.unit"), unit)?
            }
            (None, Some(ControlSpec::Boolean { .. })) => {
                return Err(Error::NotNumeric(format!("{at}: {name}")));
            }
            (None, None) => return Err(Error::UnknownInput(name.to_string())),
        };
        let value = match self.inputs {
            None => None,
            Some(resolved) => Some(resolved.number(name)?),
        };
        Ok(Measure { value, dimension })
    }

    /// A boolean field: a boolean literal or a boolean control, never arithmetic.
    pub fn flag(&self, at: &str, value: &Value) -> Result<Option<bool>, Error> {
        let Value::Input(name) = value else {
            return match value {
                Value::Flag(flag) => Ok(Some(*flag)),
                _ => Err(Error::NotBoolean(at.to_string())),
            };
        };
        match self.definition.controls.get(name) {
            Some(ControlSpec::Boolean { .. }) => match self.inputs {
                None => Ok(None),
                Some(resolved) => resolved.flag(name).map(Some),
            },
            Some(ControlSpec::Numeric { .. }) => Err(Error::NotBoolean(format!("{at}: {name}"))),
            None if self.definition.parameters.contains_key(name) => {
                Err(Error::NotBoolean(format!("{at}: {name}")))
            }
            None => Err(Error::UnknownInput(name.to_string())),
        }
    }
}

/// Every input name a field reads, for the missing-dependency report. A table
/// name in a `lookup` is not an input and is left out.
pub fn referenced(value: &Value, into: &mut BTreeSet<String>) {
    match value {
        Value::Input(name) => {
            into.insert(name.clone());
        }
        Value::Call { operator, operands } => {
            let skip = usize::from(operator.as_str() == "lookup");
            for operand in operands.iter().skip(skip) {
                referenced(operand, into);
            }
        }
        _ => (),
    }
}
