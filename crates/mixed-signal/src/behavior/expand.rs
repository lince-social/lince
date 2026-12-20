//! The primitive registry, input resolution and occurrence expansion.
//!
//! Expansion is the only step that allocates a graph: it namespaces the private
//! nodes and element identifiers of one occurrence, connects the external ports
//! to caller-supplied node numbers in the declared order, and lowers each
//! element to one [`lince_network_solver::Element`]. Every solver element keeps
//! a way back to its occurrence and model field, so a refusal, a probe or a
//! rating check can name what produced it.
//!
//! Positive voltage is the first terminal of an element relative to the second,
//! and positive current flows from the first to the second. A diode's anode is
//! its first terminal.
use super::expression::{Context, Dimension, Measure, Value, referenced};
use super::{Analysis, ControlSpec, Definition, ElementSpec, Error, Limits};
use lince_network_solver::{Element, ElementId, Model, Node};
use std::collections::{BTreeMap, BTreeSet};

/// The explicit alternative to a number in an initialization field: solve the
/// DC operating point first and carry that value in. Reserved as an input name.
pub const EQUILIBRIUM: &str = "equilibrium";

/// Whether a field admits any finite value or only a positive one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sign {
    Positive,
    Finite,
}

/// One named field of a primitive, with the dimension it must carry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub dimension: Dimension,
    pub sign: Sign,
}

/// One admitted primitive: its terminal roles, the fields it takes, the field
/// that holds its stored state and the field a back-map entry points at.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Primitive {
    pub kind: &'static str,
    /// Terminal roles in pin order; always two.
    pub terminals: [&'static str; 2],
    pub numeric: &'static [Field],
    pub boolean: &'static [&'static str],
    /// The initialization field, when this primitive carries state.
    pub initial: Option<&'static str>,
    /// The field named in the back map for every element of this kind.
    pub principal: &'static str,
}

/// The fixed registry. Nothing outside it is a primitive, and no field outside
/// a primitive's own lists is read from a document.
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

/// The registry entry for a declared kind.
pub fn primitive(kind: &str) -> Result<&'static Primitive, Error> {
    REGISTRY
        .iter()
        .find(|entry| entry.kind == kind)
        .ok_or_else(|| Error::UnknownPrimitive(kind.to_string()))
}

impl Primitive {
    /// Every field name this primitive takes, numeric first.
    pub fn fields(&self) -> impl Iterator<Item = &'static str> {
        self.numeric
            .iter()
            .map(|field| field.name)
            .chain(self.boolean.iter().copied())
    }
}

/// The stored state one expanded element starts from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Initial {
    Volts(f64),
    Amps(f64),
    /// The document asked for equilibrium initialization. The expanded model
    /// carries a placeholder of zero; the caller solves the DC operating point
    /// and applies the result before trusting any transient answer.
    Equilibrium,
}

/// Which source supplied the effective value of one input. The Inspector shows
/// this next to the value, so a component value is never confused with an
/// occurrence override or with a measurement on an identified unit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Origin {
    /// The typed value field on the sheet.
    Component,
    /// An occurrence override, admitted only for an explicitly enabled study.
    Override,
    /// A timed control event, holding until the next accepted setting.
    Stimulus,
    /// The declared default of a parameter or the initial value of a control.
    Default,
    /// A measured override, which must name the unit or run it came from.
    Measured { source: String },
}

/// One concrete setting of one input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    Number(f64),
    Flag(bool),
}

/// A setting together with the source that supplied it.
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

/// One revision of the inputs of one occurrence. Everything an evaluation reads
/// comes from a single one of these, so two resistances of one potentiometer
/// always move together.
#[derive(Clone, Debug, PartialEq)]
pub struct Inputs {
    /// The definition these settings were resolved against; a mismatch is stale.
    pub definition: String,
    pub model_revision: String,
    /// The revision of the input set itself, carried into the result.
    pub revision: u64,
    /// The requested study.
    pub analysis: Analysis,
    /// Whether an occurrence override is admitted for this study.
    pub overrides: bool,
    /// The SI values resolved on this occurrence before enabling any study
    /// overrides. Keep them when the study is disabled or a setting removed.
    pub component: BTreeMap<String, f64>,
    pub values: BTreeMap<String, Supplied>,
}

impl Inputs {
    /// An input set for one study with no supplied values: every parameter
    /// falls back to its default and every control to its initial value.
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
    /// Read each required reference against the current sheet occurrence.
    /// Resolve all references before replacing any component input.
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
        // A new reading replaces only the fields it resolved. A measured
        // override stays above that reading until its study is disabled.
        for (name, value) in fields {
            if self.values.get(&name).is_some_and(|v| matches!(v.origin, Origin::Component)) {
                self.values.remove(&name);
            }
            self.component.insert(name, value);
        }
        Ok(())
    }

    /// The same with one supplied setting, for the common single-knob case.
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

/// The effective value and source of every declared input of one revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub revision: u64,
    pub analysis: Analysis,
    pub effective: BTreeMap<String, Supplied>,
    /// Every refused operation that left a usable fallback behind.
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

/// A refused operation with the precise reason it was refused. A refusal here
/// left the definition and the previous result usable; a hard failure is an
/// `Err` instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    /// The object refused: an input name, an element id or an analysis.
    pub object: String,
    pub reason: Error,
}

/// Where one occurrence of a definition sits in the solved graph. The caller
/// owns the numbering and keeps the ranges of two occurrences disjoint.
#[derive(Clone, Debug, PartialEq)]
pub struct OccurrenceKey {
    /// The occurrence identity from the sheet, such as `RV1`.
    pub occurrence: String,
    /// The external node of each declared port, in the declared order.
    pub ports: Vec<Node>,
    /// The first solver node reserved for this occurrence's private nodes.
    pub first_private_node: Node,
    /// The first solver element identifier reserved for this occurrence.
    pub first_element: ElementId,
}

/// The way back from one solver element to the model field that set it.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Provenance2 {
    pub occurrence: String,
    pub element_id: String,
    pub field: String,
}

/// One occurrence lowered to solver elements.
#[derive(Clone, Debug, PartialEq)]
pub struct Expansion {
    pub elements: Vec<Element>,
    /// The stored state of every element that has one.
    pub initial: BTreeMap<ElementId, Initial>,
    /// Every solver element, back to its occurrence and model field.
    pub back_map: BTreeMap<ElementId, Provenance2>,
    /// Every model node as `occurrence/name`, with the solver node it became.
    pub nodes: BTreeMap<String, Node>,
    /// The effective value and source of every input of this expansion.
    pub effective: BTreeMap<String, Supplied>,
    pub refusals: Vec<Refusal>,
    /// The definition's trigger, its drive lowered after the primitives, for a
    /// [`crate::trigger::Trigger`] to attach to once the group is solved.
    pub trigger: Option<crate::trigger::Bound>,
}

impl Definition {
    /// Resolve every declared input against one revision of the inputs: a
    /// component value, an occurrence override, a timed stimulus, a measured
    /// override or the declaration's own default, with the source kept.
    ///
    /// An override or a measured value is admitted only when the study enables
    /// overrides; otherwise it is refused, the declaration's default stands and
    /// the refusal is reported. A stale, unknown, mistyped, non-finite or
    /// out-of-range input refuses the whole resolution.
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

    /// The setting that survives the override policy, or the declared fallback.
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

    /// Lower one occurrence into solver elements.
    ///
    /// The private nodes and element identifiers are namespaced by the
    /// occurrence before any external wire is connected: the external ports take
    /// the caller's node numbers in the declared order, and each private node
    /// takes a fresh number from the occurrence's own range. Two occurrences of
    /// one definition therefore never share a node named `tap`.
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

    /// Evaluate every element of one revision of the inputs, so the caller can
    /// apply them as one atomic batch: a knob angle that changes two resistances
    /// produces both here, keyed by model element identifier.
    ///
    /// Nothing is published when any element fails: a stale input, an invalid
    /// value or a non-finite result refuses the whole evaluation, so no probe
    /// or rating check can observe half a potentiometer update.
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

    /// Check one element's fields against the registry without values, which is
    /// what validation needs: present, known, dimensionally right and typed.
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

    /// One numeric field: its value when the inputs are known, its dimension
    /// and its sign always. `None` is the equilibrium initialization marker.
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

    /// Build one solver model from resolved inputs, with its stored state.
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

    /// Every input name the elements read, for the missing-dependency report.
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

/// A required field of an element, by its registry name.
fn field_of<'a>(spec: &'a ElementSpec, name: &str, at: &str) -> Result<&'a Value, Error> {
    spec.fields
        .get(name)
        .ok_or_else(|| Error::Schema(format!("{at} is required by a {}", spec.kind)))
}

/// An effective value against its declared range, reporting the request itself
/// so an endpoint is visibly refused rather than silently clamped inwards.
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

/// What one connected group holds, for the aggregate budget.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Tally {
    nodes: usize,
    elements: usize,
    branches: usize,
}

/// Whether this model needs a branch-current unknown of its own, as the solver
/// counts them: a source and both storage elements do.
fn branch(model: &Model) -> bool {
    matches!(
        model,
        Model::Voltage { .. } | Model::Capacitor { .. } | Model::Inductor { .. }
    )
}

/// The aggregate budget of the expanded graph at the solver's native limits.
pub fn aggregate_check(
    elements: &[Element],
    extra_unknowns: usize,
    extra_elements: usize,
) -> Result<(), Error> {
    aggregate_check_with(elements, extra_unknowns, extra_elements, &Limits::default())
}

/// The same against injected limits.
///
/// Every electrically connected component is one solver group with one
/// reference, so its unknowns are its nodes less that reference plus one branch
/// current for each source, capacitor and inductor. `extra_unknowns` and
/// `extra_elements` are the instrument loads the caller is about to attach;
/// they are charged to the largest group, which is the conservative reading.
///
/// A graph that does not fit is refused here. A coupled circuit is never split
/// to fit the budget: connected electrical nodes stay in one group, and a part
/// too large for it needs a distinct reviewed capability or a validated reduced
/// model instead.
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
    // One reference per group, plus one unknown for each branch current.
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
