//! Immutable v2 connection table shared by the editor, Cell and local drivers.
//! Ports are named on disk. A prepared schedule resolves all dependencies once.
use super::{Domain, Draft, Expr, Fields, Frame, numeric, stream::{Capacity, Delivery, Interval}};
use crate::DecimalValue;
pub use super::migration::{Migration,migrate};
pub use super::installation::{Group,Lifetime,Role,State,StateBoundary,Trigger,carriage};
use lince_karma::Rounding;
mod precision;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const FORMAT: &str = "geist.binding.v2";

/// Lossless for clients whose JSON number type cannot represent 64-bit ticks.
pub mod counter {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(n: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(n)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let text = String::deserialize(d)?;
        let n = text.parse::<u64>().map_err(serde::de::Error::custom)?;
        if n.to_string() != text { return Err(serde::de::Error::custom("Expected canonical counter")); }
        Ok(n)
    }
}

pub(super) fn elements(shape: &[u32]) -> Option<usize> {
    if shape.is_empty() || shape.len() > 8 || shape.contains(&0) { return None; }
    shape.iter().try_fold(1usize, |a, n| a.checked_mul(*n as usize)).filter(|&v| v <= 1 << 20)
}

fn key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.contains(['/', '~']) && !s.contains(char::is_control)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub domain: Domain,
    pub meaning: String,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub frame: Option<String>,
    pub delivery: Delivery,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag="from", rename_all="kebab-case", deny_unknown_fields)]
pub enum Source {
    Read { name: String, path: String },
    Event { path: String },
    Previous { name: String },
    Formula { expr: Expr },
    Literal { value: Value },
    Output { node: String, port: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    pub clock: String,
    #[serde(with="counter")]
    #[schemars(with="String")]
    pub max_age_ns: u64,
    #[serde(with="counter")]
    #[schemars(with="String")]
    pub max_span_ns: u64,
    #[serde(with="counter")]
    #[schemars(with="String")]
    pub skew_ns: u64,
    #[serde(default)]
    pub entire_window: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub source: Source,
    pub field: Field,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub fallback: Option<Value>,
    #[serde(default)]
    pub timing: Option<Timing>,
    #[serde(default)]
    pub queue: Option<Capacity>,
    /// Explicit disclosure to the runtime named by this node.
    #[serde(default)]
    pub disclose: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub enum Processor {
    /// Expressions see only the named inputs, under /event.
    Compute { fields: Fields<Expr> },
    Convert { conversion: Conversion },
    Model { artifact: String, inputs: Vec<String>, outputs: Vec<String> },
    Provider {
        name: String, persistent: bool, revision: String,
        #[serde(default)]
        read_only: bool,
        /// Maximum cost for this call in millionths of a US dollar.
        #[serde(default)]
        max_microusd: u32,
    },
    Command { uid: String, revision: i64, host: String },
    ServiceV1 { provider:String, inputs:Vec<String>, outputs:Vec<String> },
    StructuredV1 { provider:String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub enum Conversion {
    Identity,
    ParseJson { path: String },
    JsonText,
    Decimal { numerator: i64, denominator: i64, scale: u8, rounding: Option<Rounding> },
    Real { scale: f64, offset: f64 },
    /// Apply the signed change of convention, returning [lower, lower + period).
    Wrap { scale: f64, offset: f64, period: f64, lower: f64 },
    Count,
    Norm,
    Mean,
    RootMeanSquare,
    Component { index: usize },
    Flag,
    Vector { direction: [f64; 3] },
    Rotate { rotation: [[f64; 3]; 3], translation: [f64; 3] },
    Crossing { threshold: f64, rearm_below: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub version: u32,
    pub processor: Processor,
    pub inputs: Fields<Input>,
    pub outputs: Fields<Field>,
    /// A false guard skips the invocation, including every unneeded upstream call.
    #[serde(default)]
    pub guard: Option<Source>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub node: String,
    pub port: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub calls: u16,
    #[serde(default)]
    pub max_microusd: u32,
    pub bytes: u32,
    #[serde(with="counter")]
    #[schemars(with="String")]
    pub queue_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub format: String,
    pub nodes: Fields<Node>,
    /// Named fields available to the draft's ordinary slots, memory and result.
    pub exports: Fields<Port>,
    pub limits: Limits,
    #[serde(default)]
    pub retain: bool,
    /// Expose only these outputs as independent Signal producers.
    #[serde(default)]
    pub signals: Fields<crate::karma::GeistSignal>,
    /// Stable owner event key. None accepts explicit invocations.
    #[serde(default)]
    pub trigger: Option<Trigger>,
    /// Deliver an occurrence without disclosing the observed payload.
    #[serde(default)]
    pub channel: Option<Channel>,
    #[serde(default)]
    pub roles: Fields<Role>,
    #[serde(default)]
    pub state: Fields<State>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub parent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag="kind", rename_all="kebab-case", deny_unknown_fields)]
pub enum Channel {
    Owner { name:crate::karma::LocalId },
    Boundary { name:crate::karma::LocalId },
    Job { name:crate::karma::LocalId },
}

#[derive(Debug)]
pub struct Prepared {
    pub order: Vec<String>,
    pub digest: String,
    pub queue_bytes: u64,
    pub calls: usize,
    pub dependencies: Vec<Vec<usize>>,
    pub roots: Vec<usize>,
    index: Fields<usize>,
    graph: Graph,
}

impl Field {
    pub(super) fn validate(&self) -> Result<(), String> {
        self.domain.validate()?;
        if self.meaning.trim().is_empty() || self.meaning.len() > 256 ||
            [&self.unit, &self.frame].iter().any(|s| s.as_ref().is_some_and(|v|
                v.trim().is_empty() || v.len() > 256 || v.contains(char::is_control))) {
            return Err("Missing field meaning or invalid unit or frame".into());
        }
        let mut numeric = &self.domain;
        while let Domain::Nullable(element) | Domain::List {element,..}
            | Domain::Tensor {element,..} = numeric {
            numeric = element;
        }
        if let Domain::Number { unit, .. } = numeric
            && (matches!(&self.domain, Domain::Number {..}) || self.unit.is_some())
            && self.unit.as_ref() != Some(unit) {
            return Err("Conflicting unit in numeric field".into());
        }
        Ok(())
    }
}

fn ordered(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(ordered),
        Value::Object(map) => {
            map.values_mut().for_each(ordered);
            map.sort_keys();
        }
        _ => {}
    }
}

pub fn signature(draft: &Draft) -> Result<String, String> {
    let bytes = canonical_bytes(draft)?;
    Ok(format!("sha256:{}", crate::fact::sha256_hex(&bytes)))
}

pub fn canonical_bytes(draft: &Draft) -> Result<Vec<u8>, String> {
    let mut data = serde_json::to_value(draft).map_err(|e| e.to_string())?;
    if let Value::Object(map) = &mut data {
        map.remove("name");
        for set in ["karma","fiotes"] {
            if let Some(Value::Array(values)) = map.get_mut(set) {
                values.sort_by(|a,b| a.as_str().cmp(&b.as_str()));
                values.dedup();
            }
        }
    }
    ordered(&mut data);
    let mut bytes = FORMAT.as_bytes().to_owned();
    bytes.push(0);
    serde_json::to_writer(&mut bytes, &data).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn unique(names: &[String], available: impl Iterator<Item = String>) -> bool {
    let keys = names.iter().cloned().collect::<BTreeSet<_>>();
    !keys.is_empty() && keys.len() == names.len() && keys == available.collect()
}

impl Graph {
    pub fn prepare(&self, draft: &Draft) -> Result<Prepared, String> {
        if self.format != FORMAT || self.nodes.is_empty() || self.nodes.len() > 256
            || self.exports.is_empty() || self.exports.len() > 256
            || self.limits.bytes == 0 || self.limits.bytes > 8 << 20
            || self.limits.calls > 256 || self.limits.queue_bytes > 1 << 30
            || self.roles.len() > 256 || self.state.len() > 256 || self.groups.len() > 256 {
            return Err("Choose a supported binding format, named outputs and bounded work".into());
        }
        if !self.retain && (!draft.initial.is_empty() || !draft.memory.is_empty()
            || draft.actions.iter().any(|a| a.review) || draft.wake.is_some()) {
            return Err("Saved memory, scheduled reads and deferred review require retention".into());
        }
        self.validate_owners(draft)?;
        match &self.channel {
            None => (),
            Some(Channel::Owner { .. }) if self.trigger.is_some() => (),
            Some(Channel::Boundary { .. }) if draft.wake.is_some() => (),
            Some(Channel::Job { .. }) if draft.actions.iter().any(|a|
                a.call.owner=="laboratory" && a.call.member=="train") => (),
            _ => return Err("Select a matching event source, schedule or job before publishing".into()),
        }
        let mut dependencies = Fields::<BTreeSet<String>>::new();
        let mut dependents = Fields::<Vec<String>>::new();
        let mut calls = 0;
        let mut cost = 0u32;
        let mut queue_bytes = 0u64;
        for (name, node) in &self.nodes {
            if !key(name) || node.version != 1 || node.inputs.len() > 256 ||
                node.outputs.is_empty() || node.outputs.len() > 256 {
                return Err(format!("{name}: invalid node shape or unsupported version"));
            }
            let mut previous = BTreeSet::new();
            for (k, field) in &node.outputs {
                if !key(k) { return Err(format!("{name}: invalid output key")); }
                field.validate().map_err(|e| format!("{name}.{k}: {e}"))?;
            }
            let disclosing = node.processor.external();
            for (k, input) in &node.inputs {
                input.field.validate().map_err(|e| format!("{name}.{k}: {e}"))?;
                if !key(k) || disclosing && !input.disclose || input.fallback.as_ref()
                    .is_some_and(|v| !input.optional || !input.field.domain.accepts(v)) {
                    return Err(format!("{name}.{k}: invalid input, default or disclosure"));
                }
                if let Some(t) = &input.timing && (t.clock.trim().is_empty() || t.max_age_ns == 0
                    || input.fallback.is_some() || matches!(input.source, Source::Previous {..} | Source::Literal {..})) {
                    return Err(format!("{name}.{k}: choose a clock"));
                }
                if let Some(queue) = &input.queue {
                    queue.validate(input.field.delivery)?;
                    queue_bytes = queue_bytes.checked_add(queue.bytes).ok_or("Queue size overflow")?;
                } else if matches!(input.field.delivery, Delivery::Stream | Delivery::Window) {
                    return Err(format!("{name}.{k}: choose a bounded queue"));
                }
                self.source(draft, &input.source, Some(&input.field), &mut previous)
                    .map_err(|e| format!("{name}.{k}: {e}"))?;
            }
            if let Some(guard) = &node.guard {
                self.source(draft, guard, None, &mut previous)?;
            }
            match &node.processor {
                Processor::Compute { fields } if fields.keys().eq(node.outputs.keys()) => {
                    for (output,expr) in fields {
                        validate_expression(expr, &|path| {
                            path.strip_prefix("/event/").and_then(|p|p.split('/').next())
                                .is_some_and(|name| node.inputs.contains_key(name))
                        }).map_err(|e|format!("{name}.{output}: {e}"))?;
                        if let Expr::Literal(v) = expr && !node.outputs[output].domain.accepts(v) {
                            return Err(format!("{name}.{output}: invalid literal result"));
                        }
                    }
                }
                Processor::Convert { conversion } => {
                    if node.inputs.len() != 1 || node.outputs.len() != 1 {
                        return Err(format!("{name}: conversion needs one input and output"));
                    }
                    conversion.validate(&node.inputs.values().next().unwrap().field,
                        node.outputs.values().next().unwrap())?;
                }
                Processor::Model { artifact, inputs, outputs } if key(artifact)
                    && unique(inputs, node.inputs.keys().cloned())
                    && unique(outputs, node.outputs.keys().cloned())
                    && node.inputs.values().all(|e|scalar(&e.field.domain) && (!e.optional || e.fallback.is_some()))
                    && node.outputs.values().all(|e|scalar(&e.domain)) => calls += 1,
                Processor::Provider { name, revision, max_microusd, .. } if key(name) && key(revision) => {
                    cost = cost.checked_add(*max_microusd).ok_or("Provider budget overflow")?;
                    calls += 1;
                }
                Processor::ServiceV1 { provider, inputs, outputs } if key(provider)
                    && unique(inputs,node.inputs.keys().cloned()) && unique(outputs,node.outputs.keys().cloned())
                    && node.inputs.values().all(|e|scalar(&e.field.domain))
                    && node.outputs.values().all(|e|scalar(&e.domain)) => calls+=1,
                Processor::StructuredV1 { provider } if key(provider) => calls+=1,
                Processor::Command { uid, revision, host }
                    if key(uid) && *revision > 0 && key(host) => calls += 1,
                _ => return Err(format!("{name}: invalid processor or incomplete port mapping")),
            }
            for source in &previous {
                dependents.entry(source.clone()).or_default().push(name.clone());
            }
            dependencies.insert(name.clone(), previous);
        }
        if cost > self.limits.max_microusd { return Err("Provider cost exceeds the binding allowance".into()); }
        for expr in draft.memory.values().chain(&draft.result).chain(&draft.confidence_ppm)
            .chain(draft.actions.iter().flat_map(|a|a.when.iter().chain(a.slots.values().map(|s|&s.value)))) {
            validate_expression(expr,&|path| {
                let mut parts = path.split('/').skip(1);
                let root = parts.next();
                let first = parts.next();
                match root {
                    Some("event") => true,
                    Some("model") => first.is_some_and(|n|self.exports.contains_key(n)),
                    Some("reads") => first.is_none_or(|n|draft.reads.contains_key(n)),
                    Some("memory") => first.is_some_and(|n|draft.initial.contains_key(n)),
                    _ => false,
                }
            })?;
        }
        if calls > self.limits.calls as usize || queue_bytes > self.limits.queue_bytes {
            return Err("Graph exceeds the shared call or queue allowance".into());
        }
        let mut ready = dependencies.iter().filter(|(_,v)| v.is_empty())
            .map(|(k,_)| k.clone()).collect::<BTreeSet<_>>();
        let mut remaining = dependencies.clone();
        let mut order = vec![];
        let mut index = Fields::new();
        while let Some(k) = ready.pop_first() {
            if let Some(next) = dependents.get(&k) {
                for n in next {
                    let set = remaining.get_mut(n).unwrap();
                    set.remove(&k);
                    if set.is_empty() { ready.insert(n.clone()); }
                }
            }
            index.insert(k.clone(), order.len());
            order.push(k);
        }
        if order.len() != self.nodes.len() {
            return Err("Instantaneous cycle. Use an initialized previous value".into());
        }
        let mut roots = BTreeSet::new();
        let mut published = BTreeSet::new();
        for (alias, port) in &self.exports {
            if !key(alias) || !self.nodes.get(&port.node).is_some_and(|n| n.outputs.contains_key(&port.port)) {
                return Err(format!("{alias}: missing output"));
            }
            roots.insert(index[&port.node]);
        }
        for (i, action) in draft.actions.iter().enumerate() {
            for (path, slot) in &action.slots {
                if let Expr::Read(p) = &slot.value
                    && let Some(p) = p.strip_prefix("/model/") {
                    let mut keys = p.split('/');
                    let port = &self.exports[keys.next().ok_or("Missing result field")?];
                    let field = &self.nodes[&port.node].outputs[&port.port];
                    let from = keys.try_fold(&field.domain, |domain, k| {
                        let decoded = k.replace("~1", "/").replace("~0", "~");
                        let domain = match domain { Domain::Nullable(d) => d.as_ref(), d => d };
                        match domain {
                            Domain::Object(m) => m.get(&decoded),
                            Domain::List {max, element} if k.parse::<u32>().is_ok_and(|n|n < *max) => Some(element.as_ref()),
                            Domain::Tensor {shape, element} if k.parse::<usize>().is_ok_and(|n|
                                elements(shape).is_some_and(|len| n < len)) => Some(element.as_ref()),
                            _ => None,
                        }
                    }).ok_or_else(||format!("Action {i}{path}: no declared output at {p}"))?;
                    if !direct_domain(from, &slot.domain, field.unit.as_deref()) {
                        return Err(format!("Action {i}{path}: add a conversion to the receiving type and unit"));
                    }
                }
            }
        }
        for (name, signal) in &self.signals {
            let port = self.exports.get(name).ok_or("Unknown Signal output")?;
            let field = &self.nodes[&port.node].outputs[&port.port];
            if !matches!(field.domain, Domain::Decimal {..} | Domain::DecimalText {..} | Domain::Integer {..} | Domain::Unsigned {..})
                || !published.insert(&signal.uid)
                || !crate::valid_uid(&signal.uid, "r") || signal.ttl_ms == 0
                || signal.minimum_confidence_ppm > 1_000_000
                || signal.unit.as_ref().is_some_and(|s| !crate::valid_uid(s, "c"))
                || signal.unit.as_deref() != field.unit.as_deref().filter(|u| *u != "1") || !self.retain {
                return Err(format!("Invalid authorized scalar Signal {name}"));
            }
        }
        let dependencies = order.iter().map(|k| dependencies[k].iter().map(|n| index[n]).collect())
            .collect();
        Ok(Prepared { graph: self.clone(), order, index, dependencies, calls, queue_bytes, roots: roots.into_iter().collect(),
            digest: signature(draft)? })
    }

    fn source(&self, draft: &Draft, link: &Source, field: Option<&Field>, prior: &mut BTreeSet<String>)
        -> Result<(), String> {
        match link {
            Source::Read { name, path } if draft.reads.contains_key(name) && valid_pointer(path) => {}
            Source::Event { path } if valid_pointer(path) => {}
            Source::Formula { expr } if field.is_some() => validate_expression(expr,&|path|{
                let mut names=path.split('/').skip(1);
                match names.next() {
                    Some("event") => true,
                    Some("reads") => names.next().is_some_and(|k| draft.reads.contains_key(k)),
                    Some("memory") => names.next().is_some_and(|k| draft.initial.contains_key(k)),
                    _ => false,
                }
            })?,
            Source::Previous { name } if key(name) && draft.initial.get(name).is_some_and(|v|
                field.map_or_else(|| v.is_boolean(), |f| f.domain.accepts(v)
                    && self.state.get(name).is_some_and(|s|s.domain==f.domain))) => {}
            Source::Literal { value } if field.map_or_else(|| value.is_boolean(), |f| f.domain.accepts(value)) => {}
            Source::Output { node, port } => {
                let out = self.nodes.get(node).and_then(|n| n.outputs.get(port)).ok_or("Unknown source")?;
                if !field.map_or_else(|| out.domain == Domain::Boolean, |f| f == out) {
                    return Err("Incompatible field, units, frame or delivery. Add a conversion".into());
                }
                prior.insert(node.clone());
            }
            _ => return Err("Unknown observation, invalid path or missing initial value".into()),
        }
        Ok(())
    }
}
fn validate_expression(expr:&Expr, declared:&impl Fn(&str)->bool) -> Result<(),String> {
    use Expr::*;
    let child = |e:&Expr| validate_expression(e,declared);
    match expr {
        Read(p) | Exists(p) if !valid_pointer(p) || !declared(p) => Err(format!("Undeclared source {p}")),
        Literal(_) | Read(_) | Exists(_) => Ok(()),
        Record(entries) => entries.values().try_for_each(child),
        Sequence(xs) | Any(xs) | All(xs) => xs.iter().try_for_each(child),
        If(t,x,y) => { child(t)?; child(x)?; child(y) }
        Equal(x,y) | Less(x,y) | Add(x,y) | Sub(x,y) | Mul(x,y) | Div(x,y)
        | SumExact(x,y) | DifferenceExact(x,y) | EqualExact(x,y) => { child(x)?; child(y) }
        Not(x) | Exact(x) | ExactText(x) | Round(x) | ToReal(x) | Clamp(x,..) | Choose(x,_) => child(x),
    }
}

/// Bounds are checked against the actual selected value at invocation. Narrower
/// receiver limits are legitimate, silently changing units or wire types is not.
pub(super) fn direct_domain(from:&Domain, to:&Domain, unit:Option<&str>) -> bool {
    use Domain::*;
    match (from, to) {
        (Nullable(a), Nullable(b)) => direct_domain(a,b,unit),
        (d, Nullable(b)) => direct_domain(d,b,unit),
        (Number {unit:a,..}, Number {unit:b,..}) => a == b,
        (Real32 {..}, Number {unit:b,..}) =>
            unit.unwrap_or("1") == b,
        (Integer {..} | Unsigned {..}, Integer {..} | Unsigned {..})
        | (Text {..}, Text {..}) | (Decimal {..}, Decimal {..})
        | (DecimalText {..}, DecimalText {..}) | (Real32 {..}, Real32 {..}) => true,
        (List {element:a,..}, List {element:b,..}) => direct_domain(a,b,unit),
        (Tensor {shape:s,element:a}, Tensor {shape:t,element:b}) => s==t && direct_domain(a,b,unit),
        (Object(a), Object(b)) => a.len()==b.len() && a.iter().all(|(k,x)|
            b.get(k).is_some_and(|y|direct_domain(x,y,None))),
        (Choice(items), Choice(allowed)) => {
            let (short, long) = if items.len() < allowed.len() { (items, allowed) } else { (allowed, items) };
            if short.len() <= 4 {
                return long.iter().any(|v| short.contains(v));
            }
            let options = short.iter().collect::<std::collections::HashSet<_>>();
            long.iter().any(|v| options.contains(v))
        }
        (Choice(items), d) | (d, Choice(items)) => {
            // A fixed choice may narrow a scalar domain. It cannot erase
            // units or stand in for a native identity or media capability.
            matches!(d, Text {..} | Boolean | Integer {..} | Unsigned {..})
                && items.iter().all(|v|d.accepts(v))
        }
        _ => from == to,
    }
}

fn scalar(d:&Domain) -> bool {
    matches!(d,Domain::Number{..} | Domain::Real32{..} | Domain::Integer{..} | Domain::Unsigned{..})
}

fn vector(d:&Domain) -> Option<(&Domain,usize)> {
    match d {
        Domain::Tensor { shape,element } => Some((element, elements(shape)?)),
        Domain::List { max,element } => Some((element,*max as usize)),
        _ => None,
    }
}

fn valid_pointer(s: &str) -> bool {
    s.len() <= 4096 && (s.is_empty() || s.starts_with('/')) && {
        let mut iter = s.bytes();
        iter.all(|c| c >= 32) && s.split('~').skip(1).all(|suffix| suffix.starts_with(['0','1']))
    }
}

impl Conversion {
    fn validate(&self, input: &Field, output: &Field) -> Result<(), String> {
        use Conversion::*;
        let same_axes = input.frame == output.frame;
        let same_quantity = input.meaning == output.meaning;
        let real = |d:&Domain| matches!(d,Domain::Number{..}|Domain::Real32{..});
        let vec3 = |d:&Domain| vector(d).is_some_and(|(v,n)|n==3 && real(v));
        if input.delivery != output.delivery { return Err("Select a delivery adapter".into()); }
        let valid = match self {
            Identity => input == output,
            Decimal { denominator, scale, .. } => *denominator != 0 && *scale <= 18 && same_axes && same_quantity
                && matches!(output.domain,Domain::Decimal{..}) && (scalar(&input.domain)
                    || matches!(input.domain,Domain::Decimal{..}|Domain::DecimalText{..}|Domain::Text{..})),
            Real { scale, offset } => scale.is_finite() && offset.is_finite() && same_axes && same_quantity
                && real(&output.domain) && (scalar(&input.domain) || matches!(input.domain,Domain::Decimal{..})) ,
            Wrap { scale, offset, period, lower } => same_quantity && input.frame.is_some()
                && output.frame.is_some() && real(&input.domain) && real(&output.domain)
                && scale.is_finite() && *scale != 0. && offset.is_finite() && lower.is_finite()
                && period.is_finite() && *period > 0. && (lower + period).is_finite()
                && lower + period > *lower,
            ParseJson { path } => valid_pointer(path) && matches!(input.domain, Domain::Text { .. }),
            JsonText => matches!(output.domain, Domain::Text { .. }),
            Flag => matches!(input.domain, Domain::Boolean) && scalar(&output.domain),
            Vector { direction } => (direction.iter().map(|v| v*v).sum::<f64>() - 1.).abs() <= 1e-9
                && input.unit == output.unit && output.frame.is_some() && scalar(&input.domain) && vec3(&output.domain),
            Rotate { rotation, translation } => {
                let [x,y,z] = rotation.map(glam::DVec3::from_array);
                input.frame.is_some() && output.frame.is_some() && same_quantity && input.unit == output.unit
                    && vec3(&input.domain) && vec3(&output.domain)
                    && translation.iter().all(|v| v.is_finite()) && x.is_normalized()
                    && y.is_normalized() && z.is_normalized() && (x.cross(y)-z).length() <= 1e-9
                    && x.dot(y).abs() <= 1e-9
            }
            Crossing { threshold, rearm_below } => threshold.is_finite() && rearm_below.is_finite()
                && rearm_below < threshold
                && matches!(&input.domain,Domain::Object(m) if ["previous","armed","current"].iter().all(|k|m.contains_key(*k)))
                && matches!(&output.domain,Domain::Object(m) if ["previous","armed","crossed"].iter().all(|k|m.contains_key(*k))),
            Count => vector(&input.domain).is_some() && scalar(&output.domain),
            Component { index } => input.unit == output.unit && same_axes
                && vector(&input.domain).is_some_and(|(d,n)|*index<n && d==&output.domain),
            Mean | Norm | RootMeanSquare => input.unit == output.unit && same_axes
                && real(&output.domain) && vector(&input.domain).is_some_and(|(d,_)|scalar(d)),
        };
        if !valid { return Err("Invalid conversion, frame, quantity kind or units".into()); }
        Ok(())
    }

    pub fn apply(&self, value: &Value) -> Result<Value, String> {
        use Conversion::*;
        let real = |v: f64| if v.is_finite() { Ok(Value::from(v)) } else { Err("Non-finite result".to_owned()) };
        let list = || value.as_array().ok_or_else(|| "Expected a list or tensor".to_owned());
        match self {
            Identity => Ok(value.clone()),
            JsonText => serde_json::to_string(value).map(Value::String).map_err(|e| e.to_string()),
            ParseJson { path } => {
                let raw = value.as_str().ok_or("Expected JSON text")?;
                let parsed = decode(raw.as_bytes())?;
                parsed.pointer(path).cloned().ok_or("Missing typed field".into())
            }
            Decimal { numerator, denominator, scale, rounding } => {
                precision::decimal(value,*numerator,*denominator,*scale,*rounding).map(|q| json!(q))
            }
            Real { scale, offset } => {
                let raw = if value.is_object() {
                    serde_json::from_value::<DecimalValue>(value.clone()).map_err(|e|e.to_string())?.to_f64()
                } else { numeric(value)? };
                real(raw * scale + offset)
            }
            Wrap { scale, offset, period, lower } => {
                let x = numeric(value)? * scale;
                let residue = ((x % period) + ((offset - lower) % period)).rem_euclid(*period);
                real(if residue >= *period { *lower } else { lower + residue })
            }
            Flag => Ok(Value::from(u8::from(value.as_bool().ok_or("Expected a boolean")?))),
            Count => Ok(Value::from(list()?.len() as u64)),
            Component { index } => list()?.get(*index).cloned().ok_or("Missing component".into()),
            Norm | Mean | RootMeanSquare => {
                let a = list()?;
                if a.is_empty() { return Err("Cannot reduce an empty sample".into()); }
                let mut x = 0f64;
                for v in a {
                    let v = numeric(v)?;
                    x = if matches!(self, Mean) { x + v } else { x.hypot(v) };
                }
                real(match self {
                    RootMeanSquare => x/(a.len() as f64).sqrt(),
                    Mean => x/a.len() as f64,
                    _ => x,
                })
            }
            Vector { direction } => {
                let v = numeric(value)?;
                direction.iter().map(|d| real(v * d)).collect::<Result<Vec<_>,_>>().map(Value::Array)
            }
            Rotate { rotation, translation } => {
                let a = list()?;
                if a.len() != 3 { return Err("Expected a three-axis value".into()); }
                let v = glam::DVec3::new(numeric(&a[0])?, numeric(&a[1])?, numeric(&a[2])?);
                rotation.iter().zip(translation).map(|(r, t)| real(glam::DVec3::from_array(*r).dot(v) + t))
                    .collect::<Result<Vec<_>,_>>().map(Value::Array)
            }
            Crossing { threshold, rearm_below } => {
                let previous = value.get("previous").filter(|v| !v.is_null()).map(numeric).transpose()?;
                let armed = value.get("armed").filter(|v| !v.is_null()).map(|v| v.as_bool().ok_or("Invalid latch")).transpose()?;
                let x = value.get("current").filter(|v| !v.is_null()).map(numeric).transpose()?;
                let crossed = armed.unwrap_or(false) && previous.is_some_and(|p| p < *threshold)
                    && x.is_some_and(|p| p >= *threshold);
                let next = x.map(|p| !crossed && (p < *rearm_below || armed.unwrap_or(p < *threshold))).or(armed);
                Ok(json!({"previous":x, "armed":next, "crossed":crossed}))
            }
        }
    }
}

/// Deserialize before constructing a map so repeated fields cannot silently
/// replace permissions, arguments or parts of a provider response.
pub fn decode(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > 8 << 20 { return Err("Oversized control payload".into()); }
    struct Strict(Value);
    struct Visitor;
    impl<'de> serde::de::Visitor<'de> for Visitor {
        type Value = Strict;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("a typed value") }
        fn visit_bool<E>(self, v: bool) -> Result<Strict,E> { Ok(Strict(v.into())) }
        fn visit_i64<E>(self, v: i64) -> Result<Strict,E> { Ok(Strict(v.into())) }
        fn visit_u64<E>(self, v: u64) -> Result<Strict,E> { Ok(Strict(v.into())) }
        fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Strict,E> {
            if !v.is_finite() { return Err(E::custom("Non-finite payload")); }
            Ok(Strict(v.into()))
        }
        fn visit_unit<E>(self) -> Result<Strict,E> { Ok(Strict(Value::Null)) }
        fn visit_str<E>(self, v: &str) -> Result<Strict,E> { Ok(Strict(v.into())) }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Strict,A::Error> {
            let mut a = Vec::new();
            while let Some(Strict(v)) = seq.next_element::<Strict>()? {
                if a.len() == 1 << 20 { return Err(serde::de::Error::custom("Too many values")); }
                a.push(v);
            }
            Ok(Strict(Value::Array(a)))
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Strict,A::Error> {
            let mut m = serde_json::Map::new();
            while let Some(key) = map.next_key::<String>()? {
                if m.len() >= 65536 || m.contains_key(&key) {
                    return Err(serde::de::Error::custom("Duplicate field or oversized object"));
                }
                m.insert(key, map.next_value::<Strict>()?.0);
            }
            Ok(Strict(Value::Object(m)))
        }
    }
    impl<'de> Deserialize<'de> for Strict {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_any(Visitor)
        }
    }
    serde_json::from_slice::<Strict>(bytes).map(|s|s.0).map_err(|e|e.to_string())
}

impl Processor {
    pub fn external(&self)->bool {
        matches!(self, Self::Provider {..}|Self::Command {..}|Self::StructuredV1{..}|Self::ServiceV1{..})
    }
    pub fn observation_only(&self)->bool {
        !self.external() || matches!(self,Self::Provider{read_only:true,..})
    }
}

/// A fixed-size summary of every contributing sample, including through
/// calculations and guards. The oldest end governs freshness. Skew compares
/// different samples only, including both uncertainties exactly once.
#[derive(Clone, Copy)]
struct Window {
    epoch: u64,
    start: u64,
    end: u64,
    earliest_start: i128,
    earliest_end: i128,
    latest_end: i128,
    spread: i128,
    skew: u64,
}

impl Window {
    fn sample(t: Interval) -> Result<Self, String> {
        t.validate()?;
        let u = i128::from(t.uncertainty_ns);
        Ok(Self {
            epoch: t.epoch, start:t.start_ns, end:t.end_ns,
            earliest_start: i128::from(t.start_ns) - u, earliest_end: i128::from(t.end_ns) - u,
            latest_end: i128::from(t.end_ns) + u, spread: 0, skew: u64::MAX,
        })
    }

    fn join(self, rhs: Self) -> Result<Self, String> {
        let skew = self.skew.min(rhs.skew);
        let spread = self.spread.max(rhs.spread)
            .max(self.latest_end - rhs.earliest_end).max(rhs.latest_end - self.earliest_end);
        if self.epoch != rhs.epoch || spread > i128::from(skew) {
            return Err("Misaligned samples across graph inputs".into());
        }
        Ok(Self {
            epoch:self.epoch, start:self.start.min(rhs.start), end:self.end.max(rhs.end),
            earliest_start:self.earliest_start.min(rhs.earliest_start),
            earliest_end:self.earliest_end.min(rhs.earliest_end),
            latest_end:self.latest_end.max(rhs.latest_end), spread, skew,
        })
    }

    fn bound(&mut self, t: &Timing, epoch: u64, now: u64) -> Option<u64> {
        self.skew = self.skew.min(t.skew_ns);
        let at = if t.entire_window { self.earliest_start } else { self.earliest_end };
        let until = at + i128::from(t.max_age_ns);
        (self.epoch == epoch && self.end - self.start <= t.max_span_ns
            && self.spread <= i128::from(self.skew) && self.latest_end <= i128::from(now)
            && i128::from(now) <= until).then_some(until.min(i128::from(u64::MAX)) as u64)
    }
}

pub struct Evaluation<'a> {
    plan: &'a Prepared,
    graph: &'a Graph,
    frame: &'a Frame,
    expressions: Option<Frame>,
    pending: Vec<usize>,
    values: Vec<Option<Fields<Value>>>,
    intervals: Vec<Option<Window>>,
    awaiting: Option<usize>,
    samples: Option<Fields<Value>>,
    expires_ns: Option<u64>,
    bytes: usize,
    now_ns: u64,
    epoch: u64,
    clock: &'a str,
}

impl Prepared {
    pub fn graph(&self) -> &Graph { &self.graph }

    pub fn start<'a>(&'a self, frame: &'a Frame, clock: &'a str, epoch: u64, now_ns: u64)
        -> Evaluation<'a> {
        let graph = &self.graph;
        Evaluation { plan: self, graph, frame, clock, epoch, now_ns, expressions:None, awaiting:None, samples:None,
            pending: self.roots.iter().rev().copied().collect(),
            values: vec![None; self.order.len()], intervals: vec![None;self.order.len()],
            expires_ns:None, bytes: graph.limits.bytes as usize }
    }
}

impl Evaluation<'_> {
    /// A downstream conversion or slow provider never refreshes its input.
    pub fn expires_ns(&self) -> Option<u64> { self.expires_ns }
    pub fn bytes_used(&self) -> usize { self.graph.limits.bytes as usize - self.bytes }
    pub fn advance(&mut self, now_ns:u64)->Result<(),String> {
        if now_ns < self.now_ns || self.expires_ns.is_some_and(|t|now_ns>t) {
            return Err("Source expired or observation clock moved backwards".into());
        }
        self.now_ns = now_ns;
        Ok(())
    }
    fn get(&self, source: &Source) -> Option<&Value> {
        match source {
            Source::Read { name, path } => self.frame.field("/reads")?.get(name.as_str())?.pointer(path),
            Source::Event { path } => self.frame.field("/event")?.pointer(path),
            Source::Previous { name } => self.frame.field("/memory")?.get(name.as_str()),
            Source::Output { node, port } => self.values.get(*self.plan.index.get(node)?)?.as_ref()?.get(port),
            Source::Literal { .. } | Source::Formula { .. } => None,
        }
    }

    fn value(&self, source: &Source) -> Option<Value> {
        if let Source::Literal { value } = source { Some(value.clone()) } else { self.get(source).cloned() }
    }

    fn charge(&mut self, value: &Fields<Value>) -> Result<(),String> {
        let len = crate::json::encoded_len(value).map_err(|e|e.to_string())?;
        self.bytes = self.bytes.checked_sub(len).ok_or("Graph exceeded byte allowance")?;
        Ok(())
    }

    /// Request only the nodes reachable through true guards. Multiple roots
    /// can depend on one computation. Each node completes at most once.
    pub fn next_call(&mut self) -> Result<Option<(usize, Fields<Value>)>, String> {
        if self.awaiting.is_some() { return Err("Resolve the pending call first".into()); }
        while let Some(&index) = self.pending.last() {
            if self.values[index].is_some() { self.pending.pop(); continue; }
            let graph = self.graph;
            let node = &graph.nodes[&self.plan.order[index]];
            if let Some(guard) = &node.guard {
                if let Source::Output { node, .. } = guard {
                    let id = self.plan.index[node];
                    if self.values[id].is_none() { self.pending.push(id); continue; }
                }
                match self.value(guard).and_then(|v| v.as_bool()) {
                    Some(true) => {}
                    Some(false) => {
                        self.values[index] = Some(Fields::new());
                        self.pending.pop();
                        continue;
                    }
                    None => return Err("Unavailable processor guard".into()),
                }
            }
            if let Some(&need) = self.plan.dependencies[index].iter().find(|&&i|self.values[i].is_none()) {
                self.pending.push(need);
                continue;
            }
            let mut inputs = Fields::new();
            let mut interval: Option<Window> = match &node.guard {
                Some(Source::Output { node, .. }) => self.intervals[self.plan.index[node]],
                _ => None,
            };
            for (name, edge) in &node.inputs {
                let selected = if let Source::Formula{expr}=&edge.source {
                    let original=self.frame;
                    let frame=self.expressions.get_or_insert_with(||original.expression_view());
                    Some(frame.eval(expr)?)
                } else { self.value(&edge.source) };
                let Some(mut value) = selected else {
                    if !edge.optional { return Err(format!("Missing input {name}")); }
                    if let Some(default) = &edge.fallback {
                        let mut v = default.clone();
                        edge.field.domain.normalize(&mut v)?;
                        inputs.insert(name.clone(), v);
                    }
                    continue;
                };
                let mut inherited = match &edge.source {
                    Source::Output { node, .. } => self.intervals[self.plan.index[node]],
                    _ => None,
                };
                if let Some(timing) = &edge.timing {
                    let mut stamp = if matches!(edge.source, Source::Output{..}) {
                        inherited.ok_or_else(||format!("Unstamped output for {name}"))?
                    } else {
                        if value["clock"] != self.clock || value["validity"] != "present" {
                            return Err(format!("Invalid observation {name}"));
                        }
                        let s:Interval = serde_json::from_value(value["interval"].clone())
                            .map_err(|_|format!("Missing interval on {name}"))?;
                        value = value.get_mut("payload").ok_or("Missing timed payload")?.take();
                        Window::sample(s)?
                    };
                    if timing.clock != self.clock { return Err(format!("Wrong clock for {name}")); }
                    let until = stamp.bound(timing, self.epoch, self.now_ns)
                        .ok_or_else(||format!("Stale, invalid or misaligned input {name}"))?;
                    self.expires_ns = Some(self.expires_ns.map_or(until,|end|end.min(until)));
                    inherited = Some(stamp);
                }
                if let Some(s) = inherited {
                    interval = Some(match interval {
                        Some(a) => a.join(s)?,
                        None => s,
                    });
                }
                edge.field.domain.normalize(&mut value).map_err(|why|format!("Invalid input {name}: {why}"))?;
                inputs.insert(name.clone(), value);
            }
            self.intervals[index] = interval;
            self.charge(&inputs)?;
            if let Some(samples) = &mut self.samples {
                let age = interval.map(|s|(i128::from(self.now_ns)-s.earliest_end).to_string());
                samples.insert(self.plan.order[index].clone(), json!({
                    "before":sample(&inputs),"maximum_age_ns":age,
                }));
            }
            let local = match &node.processor {
                Processor::Compute { fields } => {
                    let mut frame = Frame::new(Fields::new(), json!(inputs), Fields::new());
                    fields.iter().map(|(name,expr)|frame.eval(expr).map(|v|(name.clone(),v)))
                        .collect::<Result<Fields<_>,String>>()?
                }
                Processor::Convert { conversion } => {
                    Fields::from([(node.outputs.keys().next().unwrap().clone(),
                        conversion.apply(inputs.values().next().ok_or("Missing conversion operand")?)?)])
                }
                _ => {
                    self.awaiting = Some(index);
                    return Ok(Some((index, inputs)));
                }
            };
            self.commit_output(index, local)?;
        }
        Ok(None)
    }
    pub fn supply(&mut self, index: usize, outputs: Fields<Value>) -> Result<(), String> {
        if self.awaiting != Some(index) { return Err("No matching call in flight".into()); }
        self.commit_output(index, outputs)?;
        self.awaiting = None;
        Ok(())
    }

    fn commit_output(&mut self, index: usize, mut outputs: Fields<Value>) -> Result<(), String> {
        if self.pending.last() != Some(&index) || self.values[index].is_some() {
            return Err("Unexpected processor response".into());
        }
        let plan = self.plan;
        let key = &plan.order[index];
        let node = &self.graph.nodes[key];
        if outputs.len() != node.outputs.len() {
            return Err(format!("{key}: malformed or undeclared output"));
        }
        for (port,field) in &node.outputs {
            let value = outputs.get_mut(port).ok_or_else(|| format!("{key}: missing output {port}"))?;
            field.domain.normalize(value).map_err(|why| format!("{key}.{port}: malformed or undeclared output: {why}"))?;
        }
        self.charge(&outputs)?;
        if let Some(samples)=&mut self.samples {
            if let Some(observation)=samples.get_mut(key) { observation["after"]=sample(&outputs); }
        }
        self.values[index] = Some(outputs);
        self.pending.pop();
        Ok(())
    }
    pub fn finish(self) -> Result<Fields<Value>,String> {
        if !self.pending.is_empty() { return Err("Unfinished graph".into()); }
        let mut out = Fields::new();
        for (key, port) in &self.graph.exports {
            if let Some(v) = self.values[self.plan.index[&port.node]].as_ref().and_then(|x| x.get(&port.port)) {
                out.insert(key.clone(), v.clone());
            }
        }
        Ok(out)
    }
}

/// Run entirely on a caller-supplied snapshot. Missing recorded results are
/// explicit. A rehearsal cannot fall back to an actual owner or provider.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Snapshot {
    pub reads: Fields<Value>,
    pub event: Value,
    pub memory: Fields<Value>,
    pub replies: Fields<Fields<Value>>,
    pub clock: String,
    #[serde(with="counter")]
    #[schemars(with="String")]
    pub epoch: u64,
    #[serde(with="counter")]
    #[schemars(with="String")]
    pub now_ns: u64,
}

// Only caller-supplied recordings can enter this view. Bound expansion of
// nested arrays independently of the graph's execution budget.
fn sample(fields:&Fields<Value>) -> Value {
    if crate::json::encoded_len(fields).is_ok_and(|size|size<=2048) {
        json!(fields)
    } else {
        json!({"omitted_large_sample":true,"field_count":fields.len()})
    }
}

pub fn rehearse(draft: &Draft, snapshot: Snapshot) -> Result<Value,String> {
    draft.validate_routes()?;
    if crate::json::encoded_len(&snapshot).map_err(|e|e.to_string())? > 8 << 20 {
        return Err("Bound the rehearsal to eight MiB".into());
    }
    if snapshot.reads.keys().any(|k|!draft.reads.contains_key(k)) ||
        snapshot.memory.keys().any(|k|!draft.initial.contains_key(k)) {
        return Err("Unknown reading or previous state".into());
    }
    let mut memory = draft.initial.clone();
    memory.extend(snapshot.memory);
    let mut frame = Frame::new(snapshot.reads,snapshot.event,memory);
    let mut used = vec![];
    let mut samples=Fields::new();
    let outputs = match &draft.runtime {
        super::Runtime::Graph(g) => {
            let plan = g.prepare(draft)?;
            let mut run = plan.start(&frame,&snapshot.clock,snapshot.epoch,snapshot.now_ns);
            run.samples=Some(Fields::new());
            while let Some((index, _)) = run.next_call()? {
                let name = &plan.order[index];
                let reply = snapshot.replies.get(name).ok_or_else(||format!("Supply a recorded response for {name}"))?;
                run.supply(index,reply.clone())?;
                used.push(name.clone());
            }
            samples=run.samples.take().unwrap_or_default();
            run.finish()?
        }
        super::Runtime::Rule => Fields::new(),
        runtime => {
            let result = snapshot.replies.get("model").ok_or("Supply a recorded model result")?;
            let valid = match runtime {
                super::Runtime::Model { outputs,.. } | super::Runtime::Service { outputs,.. } =>
                    unique(outputs,result.keys().cloned()) && result.values().all(|v|numeric(v).is_ok()),
                super::Runtime::Structured { outputs,.. } => result.len()==outputs.len()
                    && outputs.iter().all(|(name,d)|result.get(name).is_some_and(|v|d.accepts(v))),
                _ => false,
            };
            if !valid { return Err("Recorded results do not match the runtime".into()); }
            used.push("model".into());
            result.clone()
        }
    };
    frame.model(outputs.clone());
    let decision = frame.resolve(draft)?;
    Ok(json!({"mode":"rehearsal","recorded":used,"external_calls":0,"applied":false,
        "outputs":outputs,"samples":samples,"decision":decision,"digest":signature(draft)?}))
}

pub fn explain(draft:&Draft) -> Result<Value,String> {
    draft.validate_routes()?;
    let super::Runtime::Graph(g) = &draft.runtime else {
        return Ok(json!({"format":"legacy","digest":crate::json::sha256_hex(draft).map_err(|e|e.to_string())?,
            "actions":draft.actions,"reads":draft.reads,"live_access":false}));
    };
    let plan = g.prepare(draft)?;
    if crate::json::encoded_len(draft).map_err(|e|e.to_string())? > 4 << 20 {
        return Err("Bound the plan to four MiB".into());
    }
    let mut connections = vec![];
    let mut definitions = Fields::new();
    let mut disclosures = vec![];
    // Compute the transitive input and guard dependencies once, in plan
    // order. A bit references a definition without repeating its fields or
    // values at every external destination.
    let mut lineage=Vec::<[u64;4]>::with_capacity(plan.order.len());
    for (index,name) in plan.order.iter().enumerate() {
        let mut ancestors=[0u64;4];
        for &dependency in &plan.dependencies[index] {
            for (dst,word) in ancestors.iter_mut().zip(lineage[dependency]) { *dst|=word; }
            ancestors[dependency/64]|=1u64<<(dependency%64);
        }
        lineage.push(ancestors);
        let n = &g.nodes[name];
        let descriptor = crate::json::sha256_hex(&(FORMAT,n)).map_err(|e|e.to_string())?;
        definitions.insert(name.clone(), json!({"processor":n.processor, "definition":descriptor,
            "outputs":n.outputs, "guard":n.guard}));
        for (input,edge) in &n.inputs {
            connections.push(json!({"node":name, "field":input, "edge":edge}));
        }
        if n.processor.external() {
            let via=(0..index).filter(|&i|ancestors[i/64] & (1u64<<(i%64))!=0).collect::<Vec<_>>();
            disclosures.push(json!({"node":name,"upstream":via,
                "processor":n.processor,"fields":n.inputs.keys().collect::<Vec<_>>(),
                "system_access":matches!(n.processor,Processor::Command{..}),"retain":g.retain}));
        }
    }
    Ok(json!({"format":FORMAT,"digest":plan.digest,"order":plan.order,
        "dependencies":plan.dependencies, "entry":plan.roots,"calls":plan.calls,
        "queue_bytes":plan.queue_bytes.to_string(), "deadline_ms":draft.budget_ms,
        "limits":g.limits, "retain":g.retain,
        "roles":g.roles,"state":g.state,"groups":g.groups,"trigger":g.trigger,"channel":g.channel,
        "connections":connections,"definitions":definitions,"exports":g.exports,"signals":g.signals,"actions":draft.actions,
        "disclosures":disclosures,"live_access":false}))
}

impl Graph {
    /// A direct connection still has one explicit result and a named entry.
    /// Keeping the surrounding Draft preserves action predicates and ordering.
    pub fn direct() -> Self {
        let ready = Field { domain:Domain::Boolean, meaning:"Eligible".into(),
            unit:None, frame:None, delivery:Delivery::Value };
        let node = Node { version:1, guard:None, inputs: Fields::new(),
            processor:Processor::Compute { fields:Fields::from([("ready".into(),Expr::Literal(true.into()))]) },
            outputs:Fields::from([("ready".into(),ready)]) };
        Self { format:FORMAT.into(), nodes: Fields::from([("activation".into(),node)]),
            exports:Fields::from([("ready".into(),Port{node:"activation".into(),port:"ready".into()})]),
            limits:Limits{calls:8,bytes:8<<20,queue_bytes:0,max_microusd:0},retain:false,
            signals:Fields::new(),trigger:None,channel:None,roles:Fields::new(),state:Fields::new(),
            groups:vec![],parent:None }
    }
}

pub fn import(bytes:&[u8]) -> Result<Draft,String> {
    let document = decode(bytes)?;
    if document["runtime"]["graph"]["format"] != FORMAT {
        return Err("Select a geist.binding.v2 document".into());
    }
    let draft: Draft = serde_json::from_value(document).map_err(|e|e.to_string())?;
    draft.validate()?;
    Ok(draft)
}

