use super::expression::{Context, Dimension, Measure, Value, referenced};
use super::{Analysis, ControlSpec, Definition, ElementSpec, Error, Limits};
use lince_network_solver::{Element, ElementId, Model, Node};
use std::collections::{BTreeMap, BTreeSet};

pub const EQUILIBRIUM: &str = "equilibrium";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sign {
    Positive,
    Finite,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub dimension: Dimension,
    pub sign: Sign,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Primitive {
    pub kind: &'static str,
    pub terminals: [&'static str; 2],
    pub numeric: &'static [Field],
    pub boolean: &'static [&'static str],
    pub initial: Option<&'static str>,
    pub principal: &'static str,
}

pub const REGISTRY: [Primitive; 5] = [
    Primitive {
        kind: "resistor",
        terminals: ["a", "b"],
        numeric: &[Field {
            name: "ohms",
            dimension: Dimension::OHM,
            sign: Sign::Positive,
        }],
        boolean: &[],
        initial: None,
        principal: "ohms",
    },
    Primitive {
        kind: "capacitor",
        terminals: ["positive", "negative"],
        numeric: &[
            Field {
                name: "farads",
                dimension: Dimension::FARAD,
                sign: Sign::Positive,
            },
            Field {
                name: "initial_volts",
                dimension: Dimension::VOLT,
                sign: Sign::Finite,
            },
        ],
        boolean: &[],
        initial: Some("initial_volts"),
        principal: "farads",
    },
    Primitive {
        kind: "inductor",
        terminals: ["a", "b"],
        numeric: &[
            Field {
                name: "henries",
                dimension: Dimension::HENRY,
                sign: Sign::Positive,
            },
            Field {
                name: "initial_amps",
                dimension: Dimension::AMPERE,
                sign: Sign::Finite,
            },
        ],
        boolean: &[],
        initial: Some("initial_amps"),
        principal: "henries",
    },
    Primitive {
        kind: "switch",
        terminals: ["a", "b"],
        numeric: &[
            Field {
                name: "on_ohms",
                dimension: Dimension::OHM,
                sign: Sign::Positive,
            },
            Field {
                name: "off_ohms",
                dimension: Dimension::OHM,
                sign: Sign::Positive,
            },
        ],
        boolean: &["closed"],
        initial: None,
        principal: "on_ohms",
    },
    Primitive {
        kind: "diode",
        terminals: ["anode", "cathode"],
        numeric: &[
            Field {
                name: "saturation_amps",
                dimension: Dimension::AMPERE,
                sign: Sign::Positive,
            },
            Field {
                name: "thermal_volts",
                dimension: Dimension::VOLT,
                sign: Sign::Positive,
            },
        ],
        boolean: &[],
        initial: None,
        principal: "saturation_amps",
    },
];

pub fn primitive(kind: &str) -> Result<&'static Primitive, Error> {
    REGISTRY
        .iter()
        .find(|entry| entry.kind == kind)
        .ok_or_else(|| Error::UnknownPrimitive(kind.to_string()))
}

impl Primitive {
    pub fn fields(&self) -> impl Iterator<Item = &'static str> {
        self.numeric
            .iter()
            .map(|field| field.name)
            .chain(self.boolean.iter().copied())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Initial {
    Volts(f64),
    Amps(f64),
    Equilibrium,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Origin {
    Component,
    Override,
    Stimulus,
    Default,
    Measured { source: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    Number(f64),
    Flag(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Supplied {
    pub setting: Setting,
    pub origin: Origin,
}

impl Supplied {
    pub fn number(value: f64, origin: Origin) -> Self {
        Self {
            setting: Setting::Number(value),
            origin,
        }
    }
    pub fn flag(value: bool, origin: Origin) -> Self {
        Self {
            setting: Setting::Flag(value),
            origin,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inputs {
    pub definition: String,
    pub model_revision: String,
    pub revision: u64,
    pub analysis: Analysis,
    pub overrides: bool,
    pub component: BTreeMap<String, f64>,
    pub values: BTreeMap<String, Supplied>,
}

impl Inputs {
    pub fn new(definition: &Definition, revision: u64, analysis: Analysis) -> Self {
        Self {
            definition: definition.id.clone(),
            model_revision: definition.revision.clone(),
            revision,
            analysis,
            overrides: false,
            component: BTreeMap::new(),
            values: BTreeMap::new(),
        }
    }
    pub fn bind_fields(
        &mut self,
        definition: &Definition,
        mut read: impl FnMut(&str, &str) -> Result<f64, String>,
    ) -> Result<(), String> {
        if definition.id != self.definition || definition.revision != self.model_revision {
            return Err("Resolve the fields against the selected model revision.".into());
        }
        let mut fields = BTreeMap::new();
        for (name, spec) in &definition.parameters {
            let Some(field) = &spec.field else { continue };
            let value = read(field, &spec.unit).map_err(|e| format!("{name} from {field} · {e}"))?;
            range(name, value, spec.min, spec.max).map_err(|e| format!("{field} · {e}"))?;
            fields.insert(name.clone(), value);
        }
        for (name, value) in fields {
            if self.values.get(&name).is_some_and(|v| matches!(v.origin, Origin::Component)) {
                self.values.remove(&name);
            }
            self.component.insert(name, value);
        }
        Ok(())
    }

    pub fn with(mut self, name: &str, supplied: Supplied) -> Self {
        if let (Origin::Component, Setting::Number(value)) = (&supplied.origin, supplied.setting) {
            self.component.insert(name.to_owned(), value);
            if self.values.get(name).is_some_and(|v| matches!(v.origin, Origin::Component)) {
                self.values.remove(name);
            }
        } else {
            self.values.insert(name.to_string(), supplied);
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub revision: u64,
    pub analysis: Analysis,
    pub effective: BTreeMap<String, Supplied>,
    pub refusals: Vec<Refusal>,
}

impl Resolved {
    pub fn origin(&self, name: &str) -> Option<&Origin> {
        self.effective.get(name).map(|supplied| &supplied.origin)
    }
    pub fn number(&self, name: &str) -> Result<f64, Error> {
        match self.effective.get(name).map(|supplied| supplied.setting) {
            Some(Setting::Number(value)) => Ok(value),
            Some(Setting::Flag(_)) => Err(Error::NotNumeric(name.to_string())),
            None => Err(Error::Unresolved(name.to_string())),
        }
    }
    pub fn flag(&self, name: &str) -> Result<bool, Error> {
        match self.effective.get(name).map(|supplied| supplied.setting) {
            Some(Setting::Flag(value)) => Ok(value),
            Some(Setting::Number(_)) => Err(Error::NotBoolean(name.to_string())),
            None => Err(Error::Unresolved(name.to_string())),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub object: String,
    pub reason: Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OccurrenceKey {
    pub occurrence: String,
    pub ports: Vec<Node>,
    pub first_private_node: Node,
    pub first_element: ElementId,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Provenance2 {
    pub occurrence: String,
    pub element_id: String,
    pub field: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expansion {
    pub elements: Vec<Element>,
    pub initial: BTreeMap<ElementId, Initial>,
    pub back_map: BTreeMap<ElementId, Provenance2>,
    pub nodes: BTreeMap<String, Node>,
    pub effective: BTreeMap<String, Supplied>,
    pub refusals: Vec<Refusal>,
    pub trigger: Option<crate::trigger::Bound>,
}

impl Definition {
    pub fn resolve(&self, inputs: &Inputs) -> Result<Resolved, Error> {
        if inputs.definition != self.id || inputs.model_revision != self.revision {
            return Err(Error::Stale {
                expected: format!("{}@{}", self.id, self.revision),
                found: format!("{}@{}", inputs.definition, inputs.model_revision),
            });
        }
        if !self.analyses.contains(&inputs.analysis) {
            return Err(Error::UnsupportedAnalysis(inputs.analysis.to_string()));
        }
        for (name, &value) in &inputs.component {
            let spec = self.parameters.get(name).ok_or_else(|| Error::UnknownInput(name.clone()))?;
            range(name, value, spec.min, spec.max)?;
        }
        for name in inputs.values.keys() {
            if !self.parameters.contains_key(name) && !self.controls.contains_key(name) {
                return Err(Error::UnknownInput(name.clone()));
            }
        }
        let mut resolved = Resolved {
            revision: inputs.revision,
            analysis: inputs.analysis,
            effective: BTreeMap::new(),
            refusals: Vec::new(),
        };
        for (name, spec) in &self.parameters {
            let fallback = inputs.component.get(name)
                .map(|&value| Supplied::number(value, Origin::Component))
                .or_else(|| spec.default.map(|value| Supplied::number(value, Origin::Default)));
            let supplied = self.admitted(inputs, name, fallback, &mut resolved.refusals)?;
            let supplied = supplied.ok_or_else(|| Error::Unresolved(name.clone()))?;
            let Setting::Number(value) = supplied.setting else {
                return Err(Error::NotNumeric(name.clone()));
            };
            range(name, value, spec.min, spec.max)?;
            resolved.effective.insert(name.clone(), supplied);
        }
        for (name, spec) in &self.controls {
            let fallback = Some(match spec {
                ControlSpec::Numeric { initial, .. } => Supplied::number(*initial, Origin::Default),
                ControlSpec::Boolean { initial } => Supplied::flag(*initial, Origin::Default),
            });
            let supplied = self.admitted(inputs, name, fallback, &mut resolved.refusals)?;
            let supplied = supplied.ok_or_else(|| Error::Unresolved(name.clone()))?;
            match (spec, supplied.setting) {
                (ControlSpec::Numeric { min, max, .. }, Setting::Number(value)) => {
                    range(name, value, *min, *max)?;
                }
                (ControlSpec::Numeric { .. }, Setting::Flag(_)) => {
                    return Err(Error::NotNumeric(name.clone()));
                }
                (ControlSpec::Boolean { .. }, Setting::Flag(_)) => (),
                (ControlSpec::Boolean { .. }, Setting::Number(_)) => {
                    return Err(Error::NotBoolean(name.clone()));
                }
            }
            resolved.effective.insert(name.clone(), supplied);
        }
        Ok(resolved)
    }

    fn admitted(
        &self,
        inputs: &Inputs,
        name: &str,
        fallback: Option<Supplied>,
        refusals: &mut Vec<Refusal>,
    ) -> Result<Option<Supplied>, Error> {
        let Some(supplied) = inputs.values.get(name) else {
            return Ok(fallback);
        };
        if matches!(supplied.origin, Origin::Default)
            || (matches!(supplied.origin, Origin::Stimulus) && !self.controls.contains_key(name))
            || (matches!(supplied.origin, Origin::Component) && !self.parameters.contains_key(name))
        {
            return Err(Error::Schema(format!("The declared input {name:?} cannot take a value from {:?}", supplied.origin)));
        }
        if let Origin::Measured { source } = &supplied.origin
            && (source.trim().is_empty() || source.len() > 512 || source.chars().any(char::is_control))
        {
            return Err(Error::Schema(format!(
                "input {name:?}: a measured override must name its source"
            )));
        }
        let overriding = matches!(supplied.origin, Origin::Override | Origin::Measured { .. });
        if overriding && !inputs.overrides {
            refusals.push(Refusal {
                object: name.to_string(),
                reason: Error::Schema(format!(
                    "input {name:?}: this study does not enable occurrence overrides"
                )),
            });
            return Ok(fallback);
        }
        Ok(Some(supplied.clone()))
    }

    pub fn expand(&self, occurrence: &OccurrenceKey, inputs: &Inputs) -> Result<Expansion, Error> {
        let limits = Limits::default();
        self.check(&limits)?;
        let resolved = self.resolve(inputs)?;
        if occurrence.ports.len() != self.ports.len() {
            return Err(Error::PortOrder(format!(
                "{}: {} external nodes for {} declared ports",
                occurrence.occurrence,
                occurrence.ports.len(),
                self.ports.len()
            )));
        }
        let external: BTreeSet<Node> = occurrence.ports.iter().copied().collect();
        let mut local = BTreeMap::new();
        let mut nodes = BTreeMap::new();
        for (name, &node) in self.ports.iter().zip(&occurrence.ports) {
            local.insert(name.clone(), node);
            nodes.insert(format!("{}/{name}", occurrence.occurrence), node);
        }
        for (index, name) in self.private().iter().enumerate() {
            let node = occurrence
                .first_private_node
                .checked_add(index as Node)
                .ok_or(Error::Budget {
                    budget: "solver node numbers",
                    limit: Node::MAX as usize,
                    found: index,
                })?;
            if external.contains(&node) {
                return Err(Error::DuplicateId(format!(
                    "{}/{name} aliases external node {node}",
                    occurrence.occurrence
                )));
            }
            local.insert(name.clone(), node);
            nodes.insert(format!("{}/{name}", occurrence.occurrence), node);
        }
        let context = Context {
            definition: self,
            inputs: Some(&resolved),
            limits: &limits,
        };
        let mut expansion = Expansion {
            elements: Vec::new(),
            initial: BTreeMap::new(),
            back_map: BTreeMap::new(),
            nodes,
            effective: resolved.effective.clone(),
            refusals: resolved.refusals.clone(),
            trigger: None,
        };
        for (index, spec) in self.elements.iter().enumerate() {
            let entry = primitive(&spec.kind)?;
            let id = occurrence
                .first_element
                .checked_add(index as ElementId)
                .ok_or(Error::Budget {
                    budget: "solver element identifiers",
                    limit: ElementId::MAX as usize,
                    found: index,
                })?;
            let mut pins = [0; 2];
            for (slot, pin) in pins.iter_mut().zip(&spec.pins) {
                *slot = *local.get(pin).ok_or_else(|| Error::DanglingPin {
                    element: spec.id.clone(),
                    pin: pin.clone(),
                })?;
            }
            let (model, initial) = self.build(spec, &context)?;
            if let Some(initial) = initial {
                expansion.initial.insert(id, initial);
            }
            expansion.back_map.insert(
                id,
                Provenance2 {
                    occurrence: occurrence.occurrence.clone(),
                    element_id: spec.id.clone(),
                    field: entry.principal.to_string(),
                },
            );
            expansion.elements.push(Element {
                id,
                a: pins[0],
                b: pins[1],
                model,
            });
        }
        if let Some(spec) = &self.trigger {
            let first = occurrence
                .first_element
                .checked_add(self.elements.len() as ElementId)
                .ok_or(Error::Budget {
                    budget: "solver element identifiers",
                    limit: ElementId::MAX as usize,
                    found: self.elements.len(),
                })?;
            let (bound, drive) = spec.lower(&occurrence.occurrence, &local, first)?;
            for (element, field) in drive.iter().zip(["drive", "supply"]) {
                expansion.back_map.insert(
                    element.id,
                    Provenance2 {
                        occurrence: occurrence.occurrence.clone(),
                        element_id: spec.id.clone(),
                        field: field.to_owned(),
                    },
                );
            }
            expansion.elements.extend(drive);
            expansion.trigger = Some(bound);
        }
        aggregate_check_with(&expansion.elements, 0, 0, &limits)?;
        Ok(expansion)
    }

    pub fn evaluate(&self, inputs: &Inputs) -> Result<BTreeMap<String, Model>, Error> {
        let limits = Limits::default();
        self.check(&limits)?;
        let resolved = self.resolve(inputs)?;
        let context = Context {
            definition: self,
            inputs: Some(&resolved),
            limits: &limits,
        };
        let mut batch = BTreeMap::new();
        for spec in &self.elements {
            let (model, _) = self.build(spec, &context)?;
            batch.insert(spec.id.clone(), model);
        }
        Ok(batch)
    }

    pub(super) fn inspect(&self, spec: &ElementSpec, context: &Context) -> Result<(), Error> {
        let entry = primitive(&spec.kind)?;
        if spec.pins.len() != entry.terminals.len() {
            return Err(Error::Schema(format!(
                "elements.{}: {} takes terminals {:?}",
                spec.id, entry.kind, entry.terminals
            )));
        }
        for name in spec.fields.keys() {
            if !entry.fields().any(|allowed| allowed == name) {
                return Err(Error::UnknownField {
                    element: spec.id.clone(),
                    field: name.clone(),
                });
            }
        }
        for field in entry.numeric {
            self.read(spec, context, *field)?;
        }
        for &name in entry.boolean {
            let at = format!("elements.{}.{name}", spec.id);
            let value = field_of(spec, name, &at)?;
            context.flag(&at, value)?;
        }
        Ok(())
    }

    fn read(
        &self,
        spec: &ElementSpec,
        context: &Context,
        field: Field,
    ) -> Result<Option<Measure>, Error> {
        let at = format!("elements.{}.{}", spec.id, field.name);
        let value = field_of(spec, field.name, &at)?;
        if let (Some(initial), Value::Input(name)) = (primitive(&spec.kind)?.initial, value)
            && initial == field.name
            && name == EQUILIBRIUM
        {
            return Ok(None);
        }
        let measure = context.measure(&at, value)?;
        if measure.dimension != field.dimension {
            return Err(Error::DimensionMismatch {
                at,
                left: measure.dimension.to_string(),
                right: field.dimension.to_string(),
            });
        }
        if let Some(number) = measure.value {
            if !number.is_finite() {
                return Err(Error::NonFinite(at));
            }
            if field.sign == Sign::Positive && number <= 0. {
                return Err(Error::OutOfRange {
                    input: at,
                    value: number,
                    min: f64::MIN_POSITIVE,
                    max: f64::MAX,
                });
            }
        }
        Ok(Some(measure))
    }

    fn build(
        &self,
        spec: &ElementSpec,
        context: &Context,
    ) -> Result<(Model, Option<Initial>), Error> {
        self.inspect(spec, context)?;
        let entry = primitive(&spec.kind)?;
        let mut numbers = Vec::new();
        let mut initial = None;
        for field in entry.numeric {
            let at = format!("elements.{}.{}", spec.id, field.name);
            match self.read(spec, context, *field)? {
                None => {
                    initial = Some(Initial::Equilibrium);
                    numbers.push(0.);
                }
                Some(measure) => {
                    let number = measure.value.ok_or_else(|| Error::Unresolved(at))?;
                    if entry.initial == Some(field.name) {
                        initial = Some(if field.dimension == Dimension::AMPERE {
                            Initial::Amps(number)
                        } else {
                            Initial::Volts(number)
                        });
                    }
                    numbers.push(number);
                }
            }
        }
        let model = match entry.kind {
            "resistor" => Model::Resistor { ohms: numbers[0] },
            "capacitor" => Model::Capacitor {
                farads: numbers[0],
                initial_volts: numbers[1],
            },
            "inductor" => Model::Inductor {
                henries: numbers[0],
                initial_amps: numbers[1],
            },
            "switch" => {
                let at = format!("elements.{}.closed", spec.id);
                let closed = context
                    .flag(&at, field_of(spec, "closed", &at)?)?
                    .ok_or_else(|| Error::Unresolved(at.clone()))?;
                if numbers[1] < numbers[0] {
                    return Err(Error::OutOfRange {
                        input: format!("elements.{}.off_ohms", spec.id),
                        value: numbers[1],
                        min: numbers[0],
                        max: f64::MAX,
                    });
                }
                Model::Switch {
                    closed,
                    on_ohms: numbers[0],
                    off_ohms: numbers[1],
                }
            }
            "diode" => Model::Diode {
                saturation_amps: numbers[0],
                thermal_volts: numbers[1],
            },
            kind => return Err(Error::UnknownPrimitive(kind.to_string())),
        };
        Ok((model, initial))
    }

    pub fn dependencies(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for spec in &self.elements {
            for value in spec.fields.values() {
                referenced(value, &mut names);
            }
        }
        names.remove(EQUILIBRIUM);
        names
    }
}

fn field_of<'a>(spec: &'a ElementSpec, name: &str, at: &str) -> Result<&'a Value, Error> {
    spec.fields
        .get(name)
        .ok_or_else(|| Error::Schema(format!("{at} is required by a {}", spec.kind)))
}

fn range(input: &str, value: f64, min: f64, max: f64) -> Result<(), Error> {
    if !value.is_finite() {
        return Err(Error::NonFinite(input.to_string()));
    }
    if !(min..=max).contains(&value) {
        return Err(Error::OutOfRange {
            input: input.to_string(),
            value,
            min,
            max,
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Tally {
    nodes: usize,
    elements: usize,
    branches: usize,
}

fn branch(model: &Model) -> bool {
    matches!(
        model,
        Model::Voltage { .. } | Model::Capacitor { .. } | Model::Inductor { .. }
    )
}

pub fn aggregate_check(
    elements: &[Element],
    extra_unknowns: usize,
    extra_elements: usize,
) -> Result<(), Error> {
    aggregate_check_with(elements, extra_unknowns, extra_elements, &Limits::default())
}

pub fn aggregate_check_with(
    elements: &[Element],
    extra_unknowns: usize,
    extra_elements: usize,
    limits: &Limits,
) -> Result<(), Error> {
    let index: BTreeMap<Node, usize> = elements
        .iter()
        .flat_map(|e| [e.a, e.b])
        .collect::<BTreeSet<_>>()
        .into_iter()
        .enumerate()
        .map(|(i, node)| (node, i))
        .collect();
    let mut parent: Vec<usize> = (0..index.len()).collect();
    fn root(parent: &mut [usize], mut node: usize) -> usize {
        while parent[node] != node {
            parent[node] = parent[parent[node]];
            node = parent[node];
        }
        node
    }
    for e in elements {
        let (a, b) = (index[&e.a], index[&e.b]);
        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
        parent[a] = b;
    }
    let mut counts: BTreeMap<usize, Tally> = BTreeMap::new();
    for &i in index.values() {
        let group = root(&mut parent, i);
        counts.entry(group).or_default().nodes += 1;
    }
    for e in elements {
        let group = root(&mut parent, index[&e.a]);
        let tally = counts.entry(group).or_default();
        tally.elements += 1;
        tally.branches += usize::from(branch(&e.model));
    }
    let unknowns = counts
        .values()
        .map(|tally| tally.nodes.saturating_sub(1) + tally.branches)
        .max()
        .unwrap_or(0)
        + extra_unknowns;
    let count = counts
        .values()
        .map(|tally| tally.elements)
        .max()
        .unwrap_or(0)
        + extra_elements;
    if unknowns > limits.group_unknowns {
        return Err(Error::Budget {
            budget: "group unknowns",
            limit: limits.group_unknowns,
            found: unknowns,
        });
    }
    if count > limits.group_elements {
        return Err(Error::Budget {
            budget: "group elements",
            limit: limits.group_elements,
            found: count,
        });
    }
    Ok(())
}
