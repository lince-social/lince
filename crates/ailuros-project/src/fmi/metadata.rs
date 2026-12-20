//! The bounded XML walk supplies inert data. Interpret only direct
//! children of the selected model sections, never vendor annotations.
use super::{
    Capabilities, Causality, Error, Feedthrough, Node, ReadLimits, Sign, Variability, Variable,
    non_empty,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn identity(node: &Node, key: &str, limit: usize) -> Result<String, Error> {
    let text = non_empty(node.attribute(key), key)?;
    if text.len() > limit
        || text.chars().any(char::is_control)
        || node.attributes.get(key) != Some(&text)
    {
        return Err(Error::Refused(format!("Invalid {key} on {}", node.name)));
    }
    Ok(text)
}

pub(super) fn identifier(interface: &Node) -> Result<String, Error> {
    let id = identity(interface, "modelIdentifier", 240)?;
    if id.as_bytes()[0].is_ascii_digit()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(Error::Refused(format!("Invalid modelIdentifier {id}")));
    }
    Ok(id)
}

pub(super) struct Sections {
    top: BTreeMap<String, usize>,
    children: Vec<Vec<usize>>,
}
impl Sections {
    fn members(&self, name: &str) -> &[usize] {
        self.top
            .get(name)
            .map_or(&[], |&i| self.children[i].as_slice())
    }
}
pub(super) fn sections(nodes: &[Node]) -> Result<Sections, Error> {
    let mut sections = Sections {
        top: BTreeMap::new(),
        children: vec![vec![]; nodes.len()],
    };
    for (index, n) in nodes.iter().enumerate().skip(1) {
        let parent = n
            .parent
            .ok_or_else(|| Error::Refused("Unexpected second root".into()))?;
        sections.children[parent].push(index);
        if parent == 0 {
            if !matches!(
                n.name.as_str(),
                "ModelExchange"
                    | "CoSimulation"
                    | "ScheduledExecution"
                    | "UnitDefinitions"
                    | "TypeDefinitions"
                    | "LogCategories"
                    | "ModelVariables"
                    | "ModelStructure"
                    | "DefaultExperiment"
                    | "Annotations"
            ) {
                return Err(Error::Refused(format!(
                    "Unrecognized model section {}",
                    n.name
                )));
            }
            if sections.top.insert(n.name.clone(), index).is_some() {
                return Err(Error::Refused(format!(
                    "Duplicate model section {}",
                    n.name
                )));
            }
        }
    }
    if sections.members("ModelVariables").is_empty() || !sections.top.contains_key("ModelStructure")
    {
        return Err(Error::Refused(
            "The model needs ModelVariables and ModelStructure".into(),
        ));
    }
    Ok(sections)
}

fn finite(node: &Node, key: &str) -> Result<Option<f64>, Error> {
    node.attribute(key)
        .map(|v| {
            v.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| Error::Refused(format!("Invalid {key}={v} on {}", node.name)))
        })
        .transpose()
}

pub(super) fn capabilities(n: &Node, unsupported: &mut Vec<String>) -> Result<Capabilities, Error> {
    let internal_step_ns = finite(n, "fixedInternalStepSize")?
        .map(|seconds| {
            let ns = seconds * 1e9;
            if !(1.0..u64::MAX as f64).contains(&ns) || (ns - ns.round()).abs() > 1e-6 {
                return Err(Error::Refused(
                    "fixedInternalStepSize needs a positive whole number of nanoseconds".into(),
                ));
            }
            Ok(ns.round() as u64)
        })
        .transpose()?;
    for key in [
        "providesAdjointDerivatives",
        "providesPerElementDependencies",
        "providesEvaluateDiscreteStates",
        "needsCompletedIntegratorStep",
    ] {
        n.flag(key)?;
    }
    if n.attribute("maxOutputDerivativeOrder")
        .is_some_and(|v| v.parse::<u32>().is_err())
        || n.attribute("recommendedIntermediateInputSmoothness")
            .is_some_and(|v| v.parse::<i32>().is_err())
    {
        return Err(Error::Refused(
            "Invalid output order or input smoothness".into(),
        ));
    }
    let flags = Capabilities {
        can_get_and_set_state: n.flag("canGetAndSetFMUState")?,
        can_serialize_state: n.flag("canSerializeFMUState")?,
        provides_directional_derivatives: n.flag("providesDirectionalDerivatives")?,
        can_handle_variable_step: n.flag("canHandleVariableCommunicationStepSize")?,
        event_mode: n.flag("hasEventMode")?,
        provides_intermediate_update: n.flag("providesIntermediateUpdate")?,
        can_return_early: n.flag("canReturnEarlyAfterIntermediateUpdate")?,
        might_return_early: n.flag("mightReturnEarlyFromDoStep")?,
        needs_execution_tool: n.flag("needsExecutionTool")?,
        single_instance: n.flag("canBeInstantiatedOnlyOncePerProcess")?,
        internal_step_ns,
    };
    if flags.can_serialize_state && !flags.can_get_and_set_state {
        return Err(Error::Refused(
            "canSerializeFMUState requires canGetAndSetFMUState".into(),
        ));
    }
    if flags.can_return_early && !flags.provides_intermediate_update {
        return Err(Error::Refused(
            "Early return after an intermediate update requires callback support".into(),
        ));
    }
    if flags.event_mode {
        unsupported.push("This adapter declines event mode".into());
    }
    if flags.needs_execution_tool {
        unsupported
            .push("This model needs another execution tool outside the confined worker".into());
    }
    // Optional intermediate updates are never requested. A model that
    // requires clocked variables or event mode is declined separately.
    Ok(flags)
}

#[derive(Default)]
struct UnitTable {
    names: BTreeSet<String>,
    types: BTreeMap<String, usize>,
}

impl UnitTable {
    fn read(nodes: &[Node], sections: &Sections) -> Result<Self, Error> {
        let mut table = Self::default();
        for &i in sections.members("UnitDefinitions") {
            let item = &nodes[i];
            let name = identity(item, "name", 256)?;
            if item.name != "Unit" || !table.names.insert(name.clone()) {
                return Err(Error::Refused(format!("Duplicate or invalid unit {name}")));
            }
            let mut bases = sections.children[i]
                .iter()
                .map(|&j| &nodes[j])
                .filter(|n| n.name == "BaseUnit");
            let base = bases.next();
            if bases.next().is_some() {
                return Err(Error::Refused(format!("Duplicate BaseUnit for {name}")));
            }
            let expected = match name.as_str() {
                "J/K" => Some((lince_kernel::Dim([2, 1, -2, 0, -1, 0, 0]), 1.)),
                _ => lince_kernel::units::unit(&name),
            };
            let Some(base) = base else {
                if expected.is_some() {
                    return Err(Error::Refused(format!("Missing BaseUnit for {name}")));
                }
                continue;
            };
            let mut powers = [0i8; 8];
            for (power, field) in powers
                .iter_mut()
                .zip(["m", "kg", "s", "A", "K", "mol", "cd", "rad"])
            {
                if let Some(value) = base.attribute(field) {
                    *power = value
                        .parse()
                        .map_err(|_| Error::Refused(format!("Invalid exponent in {name}")))?;
                }
            }
            let scale = finite(base, "factor")?.unwrap_or(1.);
            let offset = finite(base, "offset")?.unwrap_or(0.);
            if scale == 0.
                || expected.is_some_and(|(dimension, factor)| {
                    dimension.0 != powers[..7]
                        || powers[7] != (name == "rad") as i8
                        || scale != factor
                        || offset != 0.
                })
            {
                return Err(Error::Refused(format!(
                    "BaseUnit of {name} disagrees with its SI dimensions, factor or offset"
                )));
            }
        }
        for &i in sections.members("TypeDefinitions") {
            let ty = &nodes[i];
            let name = identity(ty, "name", 1024)?;
            if table.types.insert(name.clone(), i).is_some() {
                return Err(Error::Refused(format!("Duplicate type declaration {name}")));
            }
        }
        Ok(table)
    }

    fn properties(
        &self,
        nodes: &[Node],
        n: &Node,
        name: &str,
    ) -> Result<(String, Option<f64>, Option<f64>), Error> {
        let ty = n
            .attribute("declaredType")
            .map(|key| {
                self.types
                    .get(key)
                    .map(|&i| &nodes[i])
                    .filter(|t| t.name == "Float64Type")
                    .ok_or_else(|| {
                        Error::Refused(format!("{name} has unknown or incompatible type {key}"))
                    })
            })
            .transpose()?;
        let inherited = ty.and_then(|t| t.attribute("unit"));
        let direct = n.attribute("unit");
        if direct.is_some() && inherited.is_some() && direct != inherited {
            return Err(Error::Refused(format!(
                "{name} disagrees with the unit of its declared type"
            )));
        }
        let symbol = direct.or(inherited);
        if let Some(u) = symbol
            && !self.names.contains(u)
        {
            return Err(Error::Refused(format!(
                "{name} references undefined unit {u}"
            )));
        }
        let property = |key: &str| -> Result<Option<f64>, Error> {
            let default = ty.map(|t| finite(t, key)).transpose()?.flatten();
            Ok(finite(n, key)?.or(default))
        };
        let min = property("min")?;
        let max = property("max")?;
        if min.zip(max).is_some_and(|(a, b)| a > b) || property("nominal")?.is_some_and(|v| v <= 0.)
        {
            return Err(Error::Refused(format!(
                "Invalid bounds or nominal for {name}"
            )));
        }
        Ok((symbol.unwrap_or_default().to_owned(), min, max))
    }
}

type Ports = (Vec<Variable>, BTreeMap<String, Feedthrough>);

pub(super) fn variables(
    nodes: &[Node],
    sections: &Sections,
    limits: &ReadLimits,
    unsupported: &mut Vec<String>,
) -> Result<Ports, Error> {
    let declared = sections.members("ModelVariables");
    let limit = limits.max_variables.min(ReadLimits::DEFAULT.max_variables);
    if declared.len() > limit {
        return Err(Error::Refused(format!(
            "the model description declares {} variables and at most {limit} are admitted",
            declared.len()
        )));
    }
    let table = UnitTable::read(nodes, sections)?;
    let mut vars = vec![];
    let mut names = BTreeSet::new();
    let mut references = BTreeMap::new();
    let mut independent = 0;
    for &i in declared {
        let node = &nodes[i];
        let name = identity(node, "name", 1024)?;
        if !names.insert(name.clone()) {
            return Err(Error::Refused(format!(
                "the model description declares the variable {name} twice"
            )));
        }
        let value_reference = reference(node)?;
        let causality = match node.attribute("causality") {
            None => Causality::Local,
            Some(c) => Causality::from_id(c)
                .ok_or_else(|| Error::Refused(format!("Invalid causality {c} on {name}")))?,
        };
        if causality == Causality::Independent {
            independent += 1;
        }
        if let Some((other, _)) = references.insert(value_reference, (name.clone(), causality)) {
            return Err(Error::Refused(format!(
                "the variables {other} and {name} share value reference {value_reference}"
            )));
        }
        if node.name != "Float64" {
            unsupported.push(format!(
                "{name} is {} · choose scalar Float64 ports",
                node.name
            ));
            continue;
        }
        if sections.children[i]
            .iter()
            .any(|&j| nodes[j].name == "Dimension")
        {
            unsupported.push(format!("{name} is an array · choose scalar Float64 ports"));
            continue;
        }
        let variability = match node.attribute("variability") {
            None => Variability::Continuous,
            Some(s) => Variability::from_id(s)
                .ok_or_else(|| Error::Refused(format!("Invalid variability {s} on {name}")))?,
        };
        let valid = match causality {
            Causality::Input => {
                matches!(variability, Variability::Continuous | Variability::Discrete)
            }
            Causality::Output => matches!(
                variability,
                Variability::Constant | Variability::Continuous | Variability::Discrete
            ),
            Causality::Independent => variability == Variability::Continuous,
            Causality::Parameter | Causality::CalculatedParameter => {
                matches!(variability, Variability::Fixed | Variability::Tunable)
            }
            Causality::StructuralParameter => {
                unsupported.push(format!(
                    "Structural parameter {name} requires configuration mode"
                ));
                true
            }
            Causality::Local => true,
        };
        let start = finite(node, "start")?;
        let initial = node.attribute("initial");
        if !valid
            || initial.is_some_and(|s| !matches!(s, "exact" | "approx" | "calculated"))
            || matches!(causality, Causality::Independent | Causality::Input) && initial.is_some()
            || initial == Some("calculated") && start.is_some()
            || matches!(initial, Some("exact" | "approx")) && start.is_none()
            || (causality == Causality::Parameter || variability == Variability::Constant)
                && (start.is_none() || initial.is_some_and(|s| s != "exact"))
            || causality == Causality::CalculatedParameter && initial == Some("exact")
            || causality == Causality::Independent && start.is_some()
        {
            return Err(Error::Refused(format!(
                "Incompatible initialization or {causality} variability on {name}"
            )));
        }
        if node.attribute("clocks").is_some() || node.attribute("previous").is_some() {
            unsupported.push(format!("Clocked variable {name} requires partitions"));
        }
        if node.flag("intermediateUpdate")? {
            unsupported.push(format!("{name} requests intermediate updates"));
        }
        node.flag("canHandleMultipleSetPerTimeInstant")?;
        let (mut unit, min, max) = table.properties(nodes, node, &name)?;
        if causality == Causality::Independent {
            if unit.is_empty() {
                unit = "s".to_owned()
            }
            if unit != "s" {
                unsupported.push(format!("Independent variable {name} must be in seconds"));
            }
        }
        if matches!(causality, Causality::Input | Causality::Output)
            && !unit.is_empty()
            && !lince_kernel::units::unit(&unit).is_some_and(|(_, scale)| scale == 1.)
        {
            unsupported.push(format!(
                "Port {name} uses {unit} · select unscaled SI ports"
            ));
        }
        let sign = match causality {
            Causality::Output | Causality::CalculatedParameter | Causality::Local => {
                Sign::OutOfModel
            }
            _ => Sign::IntoModel,
        };
        let v = Variable {
            name,
            unit,
            causality,
            variability,
            start,
            min,
            max,
            value_reference,
            sign,
        };
        if start.is_some_and(|x| !v.admits(x)) {
            return Err(Error::Refused(format!(
                "Start outside the bounds of {}",
                v.name
            )));
        }
        vars.push(v);
    }
    if independent != 1 {
        return Err(Error::Refused(
            "The model must declare exactly one independent variable".into(),
        ));
    }
    let dependencies = structure(nodes, sections, &references, unsupported)?;
    Ok((vars, dependencies))
}

fn reference(n: &Node) -> Result<u32, Error> {
    n.attribute("valueReference")
        .and_then(|v| v.parse::<u32>().ok())
        .ok_or_else(|| Error::Refused(format!("Invalid valueReference on {}", n.name)))
}

fn structure(
    nodes: &[Node],
    sections: &Sections,
    variables: &BTreeMap<u32, (String, Causality)>,
    unsupported: &mut Vec<String>,
) -> Result<BTreeMap<String, Feedthrough>, Error> {
    let mut output = variables
        .values()
        .filter_map(|(name, c)| {
            (*c == Causality::Output).then(|| (name.clone(), Feedthrough::Unknown))
        })
        .collect::<BTreeMap<_, _>>();
    let mut seen = BTreeSet::new();
    // Reference lists can name the same long string thousands of times.
    // Bound the expanded port names as well as the original XML bytes.
    let mut room = 4 * 1024 * 1024usize;
    for &i in sections.members("ModelStructure") {
        let row = &nodes[i];
        match row.name.as_str() {
            "Annotations" => continue,
            "ClockedState" => unsupported.push("Clocked states need a scheduled interface".into()),
            "Output" | "ContinuousStateDerivative" | "InitialUnknown" | "EventIndicator" => {}
            other => {
                return Err(Error::Refused(format!(
                    "Unsupported ModelStructure element {other}"
                )));
            }
        }
        let target = reference(row)?;
        let (name, direction) = variables
            .get(&target)
            .ok_or_else(|| Error::Refused(format!("Unknown {} reference {target}", row.name)))?;
        let out = row.name == "Output";
        if !seen.insert((&row.name, target)) || (out && *direction != Causality::Output) {
            return Err(Error::Refused(format!(
                "Duplicate or misdirected {} for {name}",
                row.name
            )));
        }
        let kinds = row.attribute("dependenciesKind");
        let Some(list) = row.attribute("dependencies") else {
            if kinds.is_some() {
                return Err(Error::Refused(format!(
                    "dependenciesKind without dependencies for {name}"
                )));
            }
            continue;
        };
        if let Some(kinds) = kinds
            && (list.split_whitespace().count() != kinds.split_whitespace().count()
                || kinds.split_whitespace().any(|k| {
                    !matches!(k, "dependent" | "constant")
                        && (row.name == "InitialUnknown"
                            || !matches!(k, "fixed" | "tunable" | "discrete"))
                }))
        {
            return Err(Error::Refused(format!(
                "Invalid dependenciesKind for {name}"
            )));
        }
        let mut deps = vec![];
        let mut distinct = BTreeSet::new();
        let mut unknown = false;
        for token in list.split_whitespace() {
            let vr = token
                .parse::<u32>()
                .map_err(|_| Error::Refused(format!("Invalid dependency {token} for {name}")))?;
            let (source, kind) = variables
                .get(&vr)
                .filter(|_| distinct.insert(vr))
                .ok_or_else(|| {
                    Error::Refused(format!("Repeated or missing dependency {vr} for {name}"))
                })?;
            if out {
                // A local or calculated quantity can conceal an input path
                // the scalar adapter has no means to rule out.
                unknown |= !matches!(
                    kind,
                    Causality::Independent | Causality::Parameter | Causality::Input
                );
                room = room
                    .checked_sub(source.len() + size_of::<String>())
                    .ok_or_else(|| {
                        Error::Refused("Expanded FMI dependencies exceed 4 MiB".into())
                    })?;
                deps.push(source.clone());
            }
        }
        if out && !unknown {
            output.insert(name.clone(), Feedthrough::Declared(deps));
        }
    }
    Ok(output)
}
