use super::{Action, Call, Domain, Draft, Expr, Fields, Runtime};
use crate::DecimalValue;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Resolved {
    pub actions: Vec<(Call, bool)>,
    pub memory: Fields<Value>,
    pub result: Value,
    pub confidence_ppm: Option<u32>,
}

pub struct Frame {
    data: Value,
    left: usize,
    bytes: usize,
}

fn exact(value: Value) -> Result<DecimalValue, String> {
    if let Value::String(s) = &value {
        let x = DecimalValue::parse_inferred(s).map_err(|e| e.to_string())?;
        if x.to_string() != *s {
            return Err("Use canonical decimal text".into());
        }
        return Ok(x);
    }
    if let Some(n) = value.as_i64() {
        return Ok(DecimalValue::from_integer(i128::from(n)));
    }
    if let Some(n) = value.as_u64() {
        return Ok(DecimalValue::from_integer(i128::from(n)));
    }
    serde_json::from_value(value).map_err(|e| format!("Expected an exact decimal: {e}"))
}

pub fn numeric(value: &Value) -> Result<f64, String> {
    if let Some(number) = value.as_number() {
        if number.as_u64().is_some_and(|v| v > (1 << 53))
            || number
                .as_i64()
                .is_some_and(|v| v.unsigned_abs() > (1 << 53))
        {
            return Err("An exact integer cannot go through a real channel".into());
        }
        if let Some(x) = number.as_f64().filter(|x| x.is_finite()) {
            return Ok(x);
        }
    }
    Err("Expected a finite real value".into())
}

fn real(n: f64) -> Result<Value, String> {
    serde_json::Number::from_f64(n)
        .map(Value::Number)
        .ok_or("Non-finite result".into())
}

fn pointer(path: &str) -> bool {
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'~' && !matches!(bytes.next(), Some(b'0' | b'1')) {
            return false;
        }
    }
    true
}

fn key(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.contains(char::is_control)
}

impl Domain {
    pub fn validate(&self) -> Result<(), String> {
        let valid = match self {
            Self::Number { min, max, unit } => {
                min.is_finite() && max.is_finite() && min <= max && key(unit)
            }
            Self::Integer { min, max } => min <= max,
            Self::Decimal { min, max } | Self::DecimalText { min, max } => {
                !min.exact_numeric_cmp(*max).is_gt()
            }
            Self::Boolean => true,
            Self::Nullable(domain) => !matches!(**domain, Self::Nullable(_)) && domain.validate().is_ok(),
            Self::Unsigned { min, max } => min <= max,
            Self::Real32 { min, max } => min.is_finite() && max.is_finite() && min <= max,
            Self::Tensor { shape, element } => {
                super::graph::elements(shape).is_some() && matches!(element.as_ref(),
                    Self::Real32 { .. } | Self::Number { .. } | Self::Integer { .. } |
                    Self::Unsigned { .. } | Self::Boolean) && element.validate().is_ok()
            }
            Self::Media(format) => format.layout().is_ok(),
            Self::Variant(choices) => !choices.is_empty() && choices.len() <= 256
                && choices.iter().all(|(k, d)| key(k) && d.validate().is_ok()),
            Self::Reference { owner, kind } => key(owner) && key(kind),
            Self::Choice(set) => !set.is_empty() && set.len() <= 65536,
            Self::Text { bytes } => *bytes <= 4 << 20,
            Self::Object(shape) => {
                shape.len() <= 65536 && shape.iter().all(|(k, v)| key(k) && v.validate().is_ok())
            }
            Self::List { max, element } => *max <= 65536 && element.validate().is_ok(),
        };
        if valid {
            Ok(())
        } else {
            Err("Invalid channel domain or bounds".into())
        }
    }
    pub fn accepts(&self, value: &Value) -> bool {
        match self {
            Self::Number { min, max, .. } => {
                numeric(value).is_ok_and(|n| (*min..=*max).contains(&n))
            }
            Self::Integer { min, max } => {
                value.as_i64().is_some_and(|n| (*min..=*max).contains(&n))
            }
            Self::Decimal { min, max } | Self::DecimalText { min, max } => {
                let shape = if matches!(self, Self::DecimalText { .. }) {
                    value.is_string()
                } else {
                    value.is_object()
                };
                shape
                    && exact(value.clone()).is_ok_and(|d| {
                        !min.exact_numeric_cmp(d).is_gt() && !max.exact_numeric_cmp(d).is_lt()
                    })
            }
            Self::Boolean => value.is_boolean(),
            Self::Nullable(domain) => value.is_null() || domain.accepts(value),
            Self::Unsigned { min, max } => value.as_u64().is_some_and(|n| (*min..=*max).contains(&n)),
            Self::Real32 { min, max } => numeric(value).is_ok_and(|x|
                x >= f64::from(*min) && x <= f64::from(*max) && (x == 0. || x as f32 != 0.)),
            Self::Tensor { shape, element } => value.as_array().is_some_and(|a|
                super::graph::elements(shape) == Some(a.len()) && a.iter().all(|v| element.accepts(v))),
            Self::Media(format) => serde_json::from_value::<super::stream::Reference>(value.clone())
                .is_ok_and(|r| r.format == *format && r.validate().is_ok()),
            Self::Variant(choices) => value.as_object().is_some_and(|m| m.len() == 1 &&
                m.iter().all(|(k,v)| choices.get(k).is_some_and(|d| d.accepts(v)))),
            Self::Reference { owner, kind } => value.as_object().is_some_and(|m| m.len() == 3 &&
                value["owner"].as_str() == Some(owner.as_str()) &&
                value["kind"].as_str() == Some(kind.as_str()) && value["id"].as_str().is_some_and(key)),
            Self::Text { bytes } => value.as_str().is_some_and(|s| s.len() <= *bytes as usize),
            Self::Choice(set) => set.contains(value),
            Self::List { max, element } => value
                .as_array()
                .is_some_and(|a| a.len() <= *max as usize && a.iter().all(|v| element.accepts(v))),
            Self::Object(shape) => value.as_object().is_some_and(|map| {
                map.len() == shape.len()
                    && shape
                        .iter()
                        .all(|(k, t)| map.get(k).is_some_and(|v| t.accepts(v)))
            }),
        }
    }
}

impl Call {
    pub fn validate(&self) -> Result<(), String> {
        if !key(&self.owner)
            || !key(&self.member)
            || self.version == 0
            || self.subject.len() > 1024
            || self.part.len() > 128
            || self.part.iter().any(|s| !key(s))
        {
            return Err("Invalid operation address or version".into());
        }
        Ok(())
    }
}

impl Draft {
    pub fn validate(&self) -> Result<(), String> {
        self.validate_routes()?;
        if let Runtime::Graph(graph) = &self.runtime { graph.prepare(self)?; }
        Ok(())
    }

    /// Hosts retaining a compiled graph validate its surrounding owner routes
    /// separately. The compiled key includes every field of the draft.
    pub fn validate_routes(&self) -> Result<(), String> {
        if !key(&self.name)
            || !(1..=300_000).contains(&self.budget_ms)
            || self.reads.len() > 256
            || self.actions.len() > 256
            || self.karma.len() > 256
            || self.fiotes.len() > 256
            || self.memory.len() > 256
            || self.initial.len() > 256
            || self
                .reads
                .keys()
                .chain(self.memory.keys())
                .chain(self.initial.keys())
                .chain(&self.karma)
                .chain(&self.fiotes)
                .any(|s| !key(s))
            || (self.actions.is_empty() && self.result.is_none() && self.memory.is_empty()
                && !matches!(&self.runtime, Runtime::Graph(g) if !g.signals.is_empty()))
        {
            return Err("Choose a named, bounded behavior with a result or change".into());
        }
        if let Some(wake) = &self.wake
            && (!(50..=86_400_000).contains(&wake.period_ms)
                || !(1..=1_000_000).contains(&wake.limit)
                || wake.changes.len() > self.reads.len()
                || wake.changes.iter().any(|key| !self.reads.contains_key(key)))
        {
            return Err("Choose known readings, a period of 50 ms to one day and a finite activation budget".into());
        }
        for call in self.reads.values() {
            call.validate()?;
        }
        for action in &self.actions {
            action.call.validate()?;
            if action.slots.len() > 256 {
                return Err("Too many command parameters".into());
            }
            for (path, slot) in &action.slots {
                slot.domain.validate()?;
                if !pointer(path) || path.len() > 4096 {
                    return Err("Use a canonical JSON pointer for each slot".into());
                }
                if !path.starts_with('/')
                    || action.call.args.pointer(path).is_none()
                    || action
                        .slots
                        .keys()
                        .any(|other| other.strip_prefix(path).is_some_and(|s| s.starts_with('/')))
                {
                    return Err(format!("Missing or overlapping command slot {path}"));
                }
            }
            super::mechanics::validate(action,None)?;
            super::mechanics::validate_sources(action,&self.runtime)?;
        }
        let (name, inputs, outputs) = match &self.runtime {
            Runtime::Rule => return Ok(()),
            Runtime::Graph(_) => return Ok(()),
            Runtime::Model {
                artifact,
                inputs,
                outputs,
            }
            | Runtime::Service {
                provider: artifact,
                inputs,
                outputs,
            } => {
                let names = outputs.iter().collect::<std::collections::BTreeSet<_>>();
                if names.len() != outputs.len() || outputs.iter().any(|n| !key(n)) {
                    return Err("Use unique output names".into());
                }
                (artifact, inputs.len(), outputs.len())
            }
            Runtime::Structured {
                provider,
                inputs,
                outputs,
            } => {
                for domain in outputs.values() {
                    domain.validate()?;
                }
                if inputs.keys().chain(outputs.keys()).any(|n| !key(n)) {
                    return Err("Invalid structured channel".into());
                }
                (provider, inputs.len(), outputs.len())
            }
        };
        if !key(name) || !(1..=65536).contains(&inputs) || !(1..=65536).contains(&outputs) {
            return Err("Specify a runtime and bounded input and output channels".into());
        }
        Ok(())
    }
}
fn copy(bytes: &mut usize, data: &Value) -> Result<Value, String> {
    let n = match data {
        Value::Null | Value::Bool(_) | Value::Number(_) => 32,
        Value::String(s) => s.len(),
        _ => crate::json::encoded_len(data).map_err(|e| e.to_string())?,
    };
    *bytes = bytes.checked_sub(n).ok_or("Observation budget exceeded")?;
    Ok(data.clone())
}

impl Frame {
    pub fn new(reads: Fields<Value>, event: Value, memory: Fields<Value>) -> Self {
        Self {
            data: json!({"reads":reads,"event":event,"memory":memory,"model":{}}),
            left: 65536,
            bytes: 8 << 20,
        }
    }

    pub fn model(&mut self, values: Fields<Value>) {
        self.data["model"] = Value::Object(values.into_iter().collect());
    }

    pub(super) fn expression_view(&self) -> Self {
        Self { data:self.data.clone(),left:self.left,bytes:self.bytes }
    }

    pub(super) fn field(&self, pointer: &str) -> Option<&Value> {
        self.data.pointer(pointer)
    }

    fn flag(&mut self, e: &Expr) -> Result<bool, String> {
        self.eval(e)?
            .as_bool()
            .ok_or("Expected a boolean condition".into())
    }

    fn number(&mut self, e: &Expr) -> Result<f64, String> {
        numeric(&self.eval(e)?)
    }

    pub fn eval(&mut self, expr: &Expr) -> Result<Value, String> {
        self.left = self.left.checked_sub(1).ok_or("Decision budget exceeded")?;
        use Expr::*;
        match expr {
            Literal(x) => copy(&mut self.bytes, x),
            Record(fields) => fields.iter().map(|(name, value)| {
                self.bytes = self.bytes.checked_sub(name.len()).ok_or("Record budget exhausted")?;
                Ok((name.clone(), self.eval(value)?))
            }).collect::<Result<_,String>>().map(Value::Object),
            Sequence(items) => items.iter().map(|item| self.eval(item))
                .collect::<Result<_,String>>().map(Value::Array),
            Read(p) => {
                let v = self
                    .data
                    .pointer(p)
                    .ok_or_else(|| format!("Unavailable input {p}"))?;
                copy(&mut self.bytes, v)
            }
            Exists(p) => Ok(Value::Bool(self.data.pointer(p).is_some())),
            If(test, yes, no) => {
                if self.flag(test)? {
                    self.eval(yes)
                } else {
                    self.eval(no)
                }
            }
            Equal(a, b) => Ok(Value::Bool(self.eval(a)? == self.eval(b)?)),
            EqualExact(a, b) => {
                let (x, y) = (exact(self.eval(a)?)?, exact(self.eval(b)?)?);
                Ok(Value::Bool(x.exact_numeric_cmp(y).is_eq()))
            }
            Less(a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                let less = if a.is_object() || b.is_object() {
                    exact(a)?.exact_numeric_cmp(exact(b)?).is_lt()
                } else if let (Some(a), Some(b)) = (a.as_u64(), b.as_u64()) {
                    a < b
                } else if let (Some(a), Some(b)) = (a.as_i64(), b.as_i64()) {
                    a < b
                } else {
                    numeric(&a)? < numeric(&b)?
                };
                Ok(Value::Bool(less))
            }
            All(items) | Any(items) => {
                let stop = matches!(expr, Any(_));
                for item in items {
                    if self.flag(item)? == stop {
                        return Ok(Value::Bool(stop));
                    }
                }
                Ok(Value::Bool(!stop))
            }
            Not(a) => Ok(Value::Bool(!self.flag(a)?)),
            Add(a, b) => real(self.number(a)? + self.number(b)?),
            Sub(a, b) => real(self.number(a)? - self.number(b)?),
            Mul(a, b) => real(self.number(a)? * self.number(b)?),
            Div(a, b) => real(self.number(a)? / self.number(b)?),
            Exact(a) => Ok(json!(exact(self.eval(a)?)?)),
            ExactText(a) => Ok(Value::String(exact(self.eval(a)?)?.to_string())),
            SumExact(a, b) | DifferenceExact(a, b) => {
                let (a, b) = (exact(self.eval(a)?)?, exact(self.eval(b)?)?);
                let result = if matches!(expr, SumExact(..)) {
                    a.aligned_add(b)
                } else {
                    a.aligned_sub(b)
                };
                Ok(json!(result.ok_or("Decimal overflow")?))
            }
            Round(a) => {
                let n = self.number(a)?.round();
                if n.abs() > (1u64 << 53) as f64 {
                    return Err("Rounded value exceeds the exact range".into());
                }
                Ok(json!(n as i64))
            }
            Clamp(a, lo, hi) => {
                if !lo.is_finite() || !hi.is_finite() || lo > hi {
                    return Err("Invalid bounds".into());
                }
                real(self.number(a)?.clamp(*lo, *hi))
            }
            Choose(a, choices) => {
                let i = self
                    .eval(a)?
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("Expected a choice index")?;
                copy(&mut self.bytes, choices.get(i).ok_or("Choice unavailable")?)
            }
            ToReal(a) => {
                let v = self.eval(a)?;
                if let Some(x) = v.as_bool() {
                    return real(if x { 1.0 } else { 0.0 });
                }
                if v.is_object() || v.is_string() {
                    return real(exact(v)?.to_f64());
                }
                real(numeric(&v)?)
            }
        }
    }

    pub fn resolve(&mut self, draft: &Draft) -> Result<Resolved, String> {
        self.resolve_indexed(draft).map(|(result, _)| result)
    }

    /// Route identity follows the declared action, even when an earlier
    /// predicate was false. The compact result itself stays wire-compatible.
    pub fn resolve_indexed(&mut self, draft: &Draft) -> Result<(Resolved, Vec<usize>), String> {
        let mut actions = Vec::with_capacity(draft.actions.len());
        let mut indices = Vec::new();
        for (index, Action {
            call,
            when,
            slots,
            review,
        }) in draft.actions.iter().enumerate()
        {
            if let Some(test) = when
                && !self.flag(test)?
            {
                continue;
            }
            let mut call = call.clone();
            for (path, slot) in slots {
                let mut value = self.eval(&slot.value)?;
                slot.domain.normalize(&mut value)
                    .map_err(|why|format!("Outside the delegated domain for {path}: {why}"))?;
                *call.args.pointer_mut(path).ok_or("Missing command slot")? = value;
            }
            indices.push(index);
            actions.push((call, *review));
        }
        let mut memory: Fields<Value> =
            serde_json::from_value(self.data["memory"].clone()).map_err(|e| e.to_string())?;
        for (name, expr) in &draft.memory {
            let mut value = self.eval(expr)?;
            if let Runtime::Graph(g) = &draft.runtime {
                let cell = g.state.get(name).ok_or_else(||format!("Unknown state {name}"))?;
                cell.domain.normalize(&mut value).map_err(|why|format!("Invalid state update for {name}: {why}"))?;
            }
            memory.insert(name.clone(), value);
        }
        let result = draft
            .result
            .as_ref()
            .map(|e| self.eval(e))
            .transpose()?
            .unwrap_or_default();
        let confidence_ppm = if let Some(e) = &draft.confidence_ppm {
            Some(
                self.eval(e)?
                    .as_u64()
                    .filter(|n| *n <= 1_000_000)
                    .ok_or("Invalid confidence")? as u32,
            )
        } else {
            None
        };
        Ok((Resolved { actions, memory, result, confidence_ppm }, indices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_channels_do_not_round_and_implicit_real_conversion_fails() {
        let x = DecimalValue::parse_inferred("9007199254740993.125").unwrap();
        let y = DecimalValue::parse_inferred("0.875").unwrap();
        let mut frame = Frame::new(Fields::new(), Value::Null, Fields::new());
        let sum = Expr::SumExact(
            Box::new(Expr::Literal(json!(x))),
            Box::new(Expr::Literal(json!(y))),
        );
        let value = exact(frame.eval(&sum).unwrap()).unwrap();
        assert!(
            value
                .exact_numeric_cmp(DecimalValue::from_integer(9007199254740994))
                .is_eq()
        );
        assert!(numeric(&json!(9007199254740993u64)).is_err());
        assert!(Domain::Integer { min: 3, max: 2 }.validate().is_err());
    }

    #[test]
    fn protein_decimal_strings_keep_their_scale_and_require_an_explicit_real_projection() {
        let mut frame = Frame::new(
            Fields::from([("part".into(), json!([{"quantity":"9007199254740993.125"}]))]),
            json!({"small":"0.25"}),
            Fields::new(),
        );
        let expression = |value| serde_json::from_value::<Expr>(value).unwrap();
        let amount = frame
            .eval(&expression(json!({"exact-text":{"sum-exact":[
                {"read":"/reads/part/0/quantity"}, {"literal":"0.875"}
            ]}})))
            .unwrap();
        assert_eq!(amount, "9007199254740994.000");
        let min = DecimalValue::from_integer(9007199254740993);
        let max = DecimalValue::from_integer(9007199254740994);
        let grant = Domain::DecimalText { min, max };
        assert!(grant.accepts(&amount));
        assert!(!grant.accepts(&json!("9007199254740994.001")));
        assert!(!grant.accepts(&json!(max)));
        assert!(!(Domain::Decimal { min, max }).accepts(&amount));
        assert!(numeric(&amount).is_err());
        assert_eq!(
            frame
                .eval(&expression(json!({"equal-exact":[
                    {"literal":amount},{"literal":max}
                ]})))
                .unwrap(),
            true
        );
        assert_eq!(
            frame
                .eval(&expression(json!({"to-real":{"read":"/event/small"}})))
                .unwrap(),
            0.25
        );
        for text in ["NaN", "2.0kg", "1e18", "--0", " 2"] {
            assert!(
                frame
                    .eval(&expression(json!({"exact":{"literal":text}})))
                    .is_err()
            );
        }
    }

    #[test]
    fn pass_is_distinct_from_zero_and_memory_updates_are_simultaneous() {
        let draft:Draft=serde_json::from_value(json!({"name":"test","budget_ms":1,"runtime":"rule","reads":{},
            "initial":{"a":2,"b":3},"memory":{"a":{"read":"/memory/b"},"b":{"read":"/memory/a"}},
            "actions":[{"call":{"owner":"next","member":"set","version":1,"args":{"step":3}},
                "when":{"read":"/event/run"},"slots":{"/step":{"value":{"literal":0},"domain":{"integer":{"min":0,"max":3}}}}}]
        })).unwrap();
        draft.validate().unwrap();
        for run in [false, true] {
            let mut frame = Frame::new(Fields::new(), json!({"run":run}), draft.initial.clone());
            let output = frame.resolve(&draft).unwrap();
            assert_eq!(output.memory["a"], 3);
            assert_eq!(output.memory["b"], 2);
            assert_eq!(output.actions.len(), usize::from(run));
            if run {
                assert_eq!(output.actions[0].0.args["step"], 0);
            }
        }
    }
}
