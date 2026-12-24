use std::collections::{BTreeMap, BTreeSet};

use lince_network_solver::domains::Domain;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::RevisionId;

pub mod nested;

pub const SCHEMA: &str = "ailuros.fidelity/1";

pub const MAX_SELECTIONS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Selection {
    Pin,
    Automatic,
    Inherit,
}

impl Selection {
    fn name(self) -> &'static str {
        match self {
            Selection::Pin => "pin",
            Selection::Automatic => "automatic",
            Selection::Inherit => "inherit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Basis {
    Assumed,
    Validated,
}

impl Basis {
    fn name(self) -> &'static str {
        match self {
            Basis::Assumed => "assumed",
            Basis::Validated => "validated",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerLoss {
    OffAndReset,
}

impl PowerLoss {
    fn name(self) -> &'static str {
        match self {
            PowerLoss::OffAndReset => "off-and-reset",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub on_ns: u64,
    pub off_ns: u64,
    pub starts_on: bool,
    pub power_loss: PowerLoss,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub schema: String,
    pub scope: Vec<String>,
    #[serde(with = "domain_text")]
    pub domain: Domain,
    pub selection: Selection,
    pub alternative: String,
    pub basis: Basis,
    pub source_study: String,
    pub required_outputs: Vec<String>,
    pub inputs: BTreeMap<String, String>,
    pub outputs: BTreeMap<String, String>,
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_map: Option<String>,
}

mod domain_text {
    use super::Domain;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(domain: &Domain, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(super::domain_name(*domain))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Domain, D::Error> {
        let text = String::deserialize(d)?;
        super::domain_of(&text).ok_or_else(|| serde::de::Error::custom(format!("unknown domain {text}")))
    }
}

pub fn domain_name(domain: Domain) -> &'static str {
    match domain {
        Domain::Electrical => "electrical",
        Domain::Thermal => "thermal",
        Domain::Rotation => "rotation",
        Domain::Translation => "translation",
        Domain::Hydraulic => "hydraulic",
        Domain::Stock => "stock",
        Domain::Signal => "signal",
    }
}

pub fn domain_of(text: &str) -> Option<Domain> {
    Domain::ALL.into_iter().find(|d| domain_name(*d) == text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfamiliar {
    pub bytes: Vec<u8>,
    pub reason: String,
}

impl Policy {
    pub fn validate(&self) -> Result<(), Error> {
        if self.schema != SCHEMA {
            return Err(Error::Unsupported {
                what: self.schema.clone(),
                reason: format!("expected {SCHEMA}"),
            });
        }
        if self.scope.iter().any(|s| s.trim().is_empty()) {
            return Err(Error::Refused(
                "a scope path has no empty component".to_string(),
            ));
        }
        if self.alternative.trim().is_empty() {
            return Err(Error::Refused(
                "a policy names the alternative it selects".to_string(),
            ));
        }
        if self.settings.on_ns == 0 && self.settings.off_ns == 0 {
            return Err(Error::Refused(format!(
                "{}: a timed alternative needs a non-zero interval",
                self.alternative
            )));
        }
        Ok(())
    }

    pub fn read(bytes: &[u8]) -> Result<(Policy, Vec<Unfamiliar>), Error> {
        let value: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|e| Error::Package(format!("fidelity policy: {e}")))?;
        let object = value
            .as_object()
            .ok_or_else(|| Error::Package("fidelity policy: expected an object".to_string()))?;
        const KNOWN: [&str; 12] = [
            "schema",
            "scope",
            "domain",
            "selection",
            "alternative",
            "basis",
            "source_study",
            "required_outputs",
            "inputs",
            "outputs",
            "settings",
            "state_map",
        ];
        let mut known = serde_json::Map::new();
        let mut unfamiliar = Vec::new();
        for (name, member) in object {
            if KNOWN.contains(&name.as_str()) {
                known.insert(name.clone(), member.clone());
            } else {
                unfamiliar.push(Unfamiliar {
                    bytes: format!(
                        "{}: {}",
                        serde_json::Value::String(name.clone()),
                        serde_json::to_string(member).unwrap_or_else(|_| "null".to_string())
                    )
                    .into_bytes(),
                    reason: format!(
                        "{name} is not a member of {SCHEMA}; it is preserved unchanged and this \
                         version acts on none of it"
                    ),
                });
            }
        }
        let policy: Policy = serde_json::from_value(serde_json::Value::Object(known))
            .map_err(|e| Error::Package(format!("fidelity policy: {e}")))?;
        policy.validate()?;
        Ok((policy, unfamiliar))
    }

    pub fn write(&self, unfamiliar: &[Unfamiliar]) -> Vec<u8> {
        let mut members: Vec<String> = vec![
            format!("  \"schema\": {}", json_text(&self.schema)),
            format!("  \"scope\": {}", json_list(&self.scope)),
            format!("  \"domain\": {}", json_text(domain_name(self.domain))),
            format!("  \"selection\": {}", json_text(self.selection.name())),
            format!("  \"alternative\": {}", json_text(&self.alternative)),
            format!("  \"basis\": {}", json_text(self.basis.name())),
            format!("  \"source_study\": {}", json_text(&self.source_study)),
            format!(
                "  \"required_outputs\": {}",
                json_list(&self.required_outputs)
            ),
            format!("  \"inputs\": {}", json_map(&self.inputs)),
            format!("  \"outputs\": {}", json_map(&self.outputs)),
            format!(
                "  \"settings\": {{\n    \"on_ns\": {},\n    \"off_ns\": {},\n    \"starts_on\": \
                 {},\n    \"power_loss\": {}\n  }}",
                self.settings.on_ns,
                self.settings.off_ns,
                self.settings.starts_on,
                json_text(self.settings.power_loss.name())
            ),
        ];
        if let Some(state_map) = &self.state_map {
            members.push(format!("  \"state_map\": {}", json_text(state_map)));
        }
        for entry in unfamiliar {
            members.push(format!(
                "  {}",
                String::from_utf8_lossy(&entry.bytes).trim_end()
            ));
        }
        format!("{{\n{}\n}}\n", members.join(",\n")).into_bytes()
    }

    pub fn unavailable(&self, admitted: &BTreeSet<String>) -> Vec<Unfamiliar> {
        if admitted.contains(&self.alternative) {
            return Vec::new();
        }
        vec![Unfamiliar {
            bytes: json_text(&self.alternative).into_bytes(),
            reason: format!(
                "the alternative {} is not admitted on this installation; the choice is kept and \
                 the {} domain of {} runs nothing until it is",
                self.alternative,
                domain_name(self.domain),
                self.scope.join("/")
            ),
        }]
    }
}

fn json_text(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

fn json_list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|i| json_text(i)).collect();
    format!("[{}]", quoted.join(", "))
}

fn json_map(items: &BTreeMap<String, String>) -> String {
    let pairs: Vec<String> = items
        .iter()
        .map(|(k, v)| format!("{}: {}", json_text(k), json_text(v)))
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub at: Vec<String>,
    pub requested: String,
    pub pinned: String,
    pub source_study: String,
    pub required_outputs: Vec<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    pub policy: Policy,
    pub source: Vec<String>,
    pub inherited: bool,
    pub conflicts: Vec<Conflict>,
}

pub fn resolve(
    scene_default: &Policy,
    chain: &[(Vec<String>, Policy)],
    at: &[String],
    domain: Domain,
) -> Effective {
    let applicable: Vec<(&Vec<String>, &Policy)> = chain
        .iter()
        .filter(|(scope, policy)| policy.domain == domain && is_prefix(scope, at))
        .map(|(scope, policy)| (scope, policy))
        .collect();
    let explicit: Vec<(&Vec<String>, &Policy)> = applicable
        .iter()
        .copied()
        .filter(|(_, policy)| policy.selection != Selection::Inherit)
        .collect();
    let deepest = explicit.iter().map(|(scope, _)| scope.len()).max();
    let winners: Vec<(&Vec<String>, &Policy)> = explicit
        .iter()
        .copied()
        .filter(|(scope, _)| Some(scope.len()) == deepest)
        .collect();
    let mut conflicts = Vec::new();
    let (source, policy) = match winners.first() {
        Some((scope, policy)) => ((*scope).clone(), (*policy).clone()),
        None => (Vec::new(), scene_default.clone()),
    };
    for (scope, other) in winners.iter().skip(1) {
        if other.alternative != policy.alternative {
            conflicts.push(Conflict {
                at: (*scope).clone(),
                requested: policy.alternative.clone(),
                pinned: other.alternative.clone(),
                source_study: other.source_study.clone(),
                required_outputs: other.required_outputs.clone(),
                reason: format!(
                    "two choices of equal specificity at {} name different alternatives; pick one \
                     before the run",
                    scope.join("/")
                ),
            });
        }
    }
    let supplied:BTreeSet<&String>=policy.outputs.iter().filter_map(|(k,v)|(!v.trim().is_empty()).then_some(k)).collect();
    for (scope, pinned) in &applicable {
        if pinned.selection != Selection::Pin || **scope == source {
            continue;
        }
        let missing: Vec<String> = pinned
            .required_outputs
            .iter()
            .filter(|o| !supplied.contains(o))
            .cloned()
            .collect();
        if !missing.is_empty() {
            conflicts.push(Conflict {
                at: (*scope).clone(),
                requested: policy.alternative.clone(),
                pinned: pinned.alternative.clone(),
                source_study: pinned.source_study.clone(),
                reason: format!(
                    "{} is pinned to {} for study {} and needs {}, which {} does not supply",
                    scope.join("/"),
                    pinned.alternative,
                    pinned.source_study,
                    missing.join(", "),
                    policy.alternative
                ),
                required_outputs: missing,
            });
        }
    }
    let inherited = source != at;
    Effective {
        policy,
        source,
        inherited,
        conflicts,
    }
}

fn is_prefix(scope: &[String], at: &[String]) -> bool {
    scope.len() <= at.len() && scope.iter().zip(at).all(|(a, b)| a == b)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consumer {
    Device { id: String, outputs: Vec<String> },
    Sensor {
        id: String,
        offscreen: bool,
        outputs: Vec<String>,
    },
    Meter {
        id: String,
        closed: bool,
        outputs: Vec<String>,
    },
    Assertion { id: String, outputs: Vec<String> },
    Experiment { id: String, outputs: Vec<String> },
}

impl Consumer {
    pub fn id(&self) -> &str {
        match self {
            Consumer::Device { id, .. }
            | Consumer::Sensor { id, .. }
            | Consumer::Meter { id, .. }
            | Consumer::Assertion { id, .. }
            | Consumer::Experiment { id, .. } => id,
        }
    }

    pub fn active(&self) -> bool {
        match self {
            Consumer::Meter { closed, .. } => !closed,
            _ => true,
        }
    }

    pub fn outputs(&self) -> &[String] {
        match self {
            Consumer::Device { outputs, .. }
            | Consumer::Sensor { outputs, .. }
            | Consumer::Meter { outputs, .. }
            | Consumer::Assertion { outputs, .. }
            | Consumer::Experiment { outputs, .. } => outputs,
        }
    }
}

pub fn demand(consumers: &[Consumer]) -> BTreeSet<String> {
    consumers
        .iter()
        .filter(|c| c.active())
        .flat_map(Consumer::outputs)
        .cloned()
        .collect()
}

pub type Need = (String, String);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dependencies {
    pub reads: BTreeMap<Need, Vec<Need>>,
    pub groups: Vec<BTreeSet<String>>,
    pub owners: BTreeMap<(String, String), BTreeSet<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    pub required: BTreeMap<String, BTreeSet<String>>,
    pub consumers_of: BTreeMap<Need, BTreeSet<String>>,
    pub rounds: usize,
}

pub fn resolve_demand(
    consumers: &[(String, Consumer)],
    deps: &Dependencies,
) -> Result<Resolved, Error> {
    let conflicts: Vec<String> = deps
        .owners
        .iter()
        .filter(|(_, owners)| owners.len() > 1)
        .map(|((object, domain), owners)| {
            format!(
                "{object} {domain}: {}",
                owners.iter().cloned().collect::<Vec<_>>().join(" and ")
            )
        })
        .collect();
    if !conflicts.is_empty() {
        return Err(Error::Refused(format!(
            "conflicting owners, refused before dispatch: {}",
            conflicts.join("; ")
        )));
    }
    let mut adjacent: BTreeMap<&str,Vec<&str>> = BTreeMap::new();
    for group in &deps.groups {
        if let Some(first) = group.first() {
            for member in group.iter().skip(1) {
                adjacent.entry(first).or_default().push(member);
                adjacent.entry(member).or_default().push(first);
            }
        }
    }
    let mut out = Resolved::default();
    let mut pending: Vec<(String, String, String)> = consumers
        .iter()
        .filter(|(_, c)| c.active())
        .flat_map(|(object, c)| {
            c.outputs()
                .iter()
                .map(|o| (object.clone(), o.clone(), c.id().to_owned()))
                .collect::<Vec<_>>()
        })
        .collect();
    while !pending.is_empty() {
        out.rounds += 1;
        let mut next = Vec::new();
        for (member, output, asker) in pending {
            let fresh = out
                .required
                .entry(member.clone())
                .or_default()
                .insert(output.clone());
            let askers = out
                .consumers_of
                .entry((member.clone(), output.clone()))
                .or_default();
            let new_asker = askers.insert(asker.clone());
            if fresh || new_asker {
                for other in adjacent.get(member.as_str()).into_iter().flatten() {
                    next.push(((*other).to_owned(),output.clone(),asker.clone()));
                }
                for (o, x) in deps
                    .reads
                    .get(&(member.clone(), output.clone()))
                    .into_iter()
                    .flatten()
                {
                    next.push((o.clone(), x.clone(), asker.clone()));
                }
            }
        }
        pending = next;
    }
    Ok(out)
}

pub fn replaceable(substitute: &Policy, demand: &BTreeSet<String>) -> Result<(), Vec<String>> {
    let missing: Vec<String> = demand.iter().chain(&substitute.required_outputs)
        .filter(|name| substitute.outputs.get(*name).is_none_or(|port| port.trim().is_empty()))
        .cloned().collect::<BTreeSet<_>>().into_iter().collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub shape: String,
    pub shading: String,
    pub labels: bool,
    pub camera_detail: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub sources: BTreeSet<String>,
    pub geometry: bool,
    pub inspection: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numerical {
    pub method: &'static str,
    pub relative_tolerance: f64,
    pub absolute_tolerance: f64,
    pub max_step_ns: u64,
    pub sample_ns: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub responsive: BTreeSet<String>,
    pub work_budget_ns: u64,
    pub memory_bytes: u64,
    pub transition_peak_bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    pub appearance: Appearance,
    pub loaded: Loaded,
    pub behavior: BTreeMap<Domain, String>,
    pub numerical: Numerical,
    pub budget: Scope,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub solver_steps: u64,
    pub events: u64,
    pub cpu_ns: u64,
    pub memory_bytes: u64,
    pub transition_peak_bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    pub unit: String,
    pub sign: String,
    pub reference: Option<String>,
}

impl Port {
    pub fn new(name: &str, unit: &str, sign: &str, reference: Option<&str>) -> Port {
        Port {
            name: name.to_owned(),
            unit: unit.to_owned(),
            sign: sign.to_owned(),
            reference: reference.map(str::to_owned),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interface {
    pub alternative: String,
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub timing: String,
    pub allowed: Vec<String>,
    pub error_limits: BTreeMap<String, String>,
    pub provenance: String,
    pub state_in: String,
    pub state_out: String,
    pub cost: Option<Cost>,
}

impl Interface {
    pub fn check(&self) -> Result<(), Error> {
        let what = &self.alternative;
        for port in self.inputs.iter().chain(&self.outputs) {
            if port.name.trim().is_empty() || port.unit.trim().is_empty() || port.sign.trim().is_empty() {
                return Err(Error::Refused(format!(
                    "{what}: port {:?} needs a name, a unit and a sign convention",
                    port.name
                )));
            }
        }
        if let Some(port) = self
            .outputs
            .iter()
            .find(|p| !self.error_limits.contains_key(&p.name))
        {
            return Err(Error::Refused(format!(
                "{what}: output {} promises no error limit",
                port.name
            )));
        }
        if self.state_in.trim().is_empty() || self.state_out.trim().is_empty() {
            return Err(Error::Refused(format!(
                "{what}: a state map is needed in each direction"
            )));
        }
        if self.timing.trim().is_empty() || self.provenance.trim().is_empty() {
            return Err(Error::Refused(format!(
                "{what}: its timing and provenance must be stated"
            )));
        }
        Ok(())
    }

    pub fn answers(&self, output: &str) -> bool {
        self.outputs.iter().any(|p| p.name == output)
    }

    pub fn text(&self) -> String {
        let ports = |ports: &[Port]| {
            ports
                .iter()
                .map(|p| {
                    let reference = p
                        .reference
                        .as_ref()
                        .map(|r| format!(" against {r}"))
                        .unwrap_or_default();
                    let limit = self
                        .error_limits
                        .get(&p.name)
                        .map(|l| format!(" ±{l}"))
                        .unwrap_or_default();
                    format!("{} [{}, {}{reference}]{limit}", p.name, p.unit, p.sign)
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let cost = match &self.cost {
            None => "cost not measured".to_owned(),
            Some(c) => format!(
                "measured {} solver step(s), {} event(s), {:.3} ms CPU",
                c.solver_steps,
                c.events,
                c.cpu_ns as f64 / 1e6
            ),
        };
        format!(
            "{} · in: {} · out: {} · {} · holds for {} · {} · state in: {} · state out: {} · {cost}",
            self.alternative,
            ports(&self.inputs),
            ports(&self.outputs),
            self.timing,
            self.allowed.join("; "),
            self.provenance,
            self.state_in,
            self.state_out
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Switch {
    pub interval: (u64, u64),
    pub from: String,
    pub to: String,
    pub source_hashes: Vec<String>,
    pub reason: String,
    pub mapped: Vec<String>,
    pub estimated: Vec<String>,
    pub reinitialized: Vec<String>,
    pub lost: Vec<String>,
    pub error: Option<f64>,
    pub cost: Option<Cost>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnExpiry {
    KeepOld,
    Repeat,
    AssumeVisibly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub study: String,
    pub inputs: BTreeMap<String, String>,
    pub tolerance: f64,
    pub range: String,
    pub revision: RevisionId,
    pub expired: Option<String>,
    pub permits_assumption: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Computed,
    Assumed,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    pub output: String,
    pub interval: (u64, u64),
    pub alternative: String,
    pub kind: Answer,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub switches: Vec<Switch>,
    pub comparisons: Vec<Comparison>,
    pub answers: Vec<Answered>,
}

impl History {
    pub fn answer(
        &mut self,
        output: &str,
        interval: (u64, u64),
        alternative: &str,
        kind: Answer,
    ) -> Result<(), Error> {
        if interval.1 < interval.0 {
            return Err(Error::Refused(format!(
                "{output}: an interval ends at or after it starts"
            )));
        }
        self.answers.push(Answered {
            output: output.to_string(),
            interval,
            alternative: alternative.to_string(),
            kind,
        });
        Ok(())
    }

    pub fn answered(&self, output: &str) -> Vec<&Answered> {
        self.answers.iter().filter(|a| a.output == output).collect()
    }

    pub fn unavailable(&self, output: &str) -> Vec<(u64, u64)> {
        self.answers
            .iter()
            .filter(|a| a.output == output && a.kind == Answer::Unavailable)
            .map(|a| a.interval)
            .collect()
    }

    pub fn expire(&mut self, changed_input: &str) -> Vec<String> {
        let mut affected = Vec::new();
        for comparison in &mut self.comparisons {
            if comparison.inputs.contains_key(changed_input) && comparison.expired.is_none() {
                comparison.expired = Some(format!(
                    "{changed_input} changed since this comparison was taken at revision {}",
                    comparison.revision.0
                ));
                affected.push(comparison.study.clone());
            }
        }
        affected
    }

    pub fn offers(&self, study: &str) -> Vec<OnExpiry> {
        let mut out = Vec::new();
        for comparison in self
            .comparisons
            .iter()
            .filter(|c| c.study == study && c.expired.is_some())
        {
            out.push(OnExpiry::KeepOld);
            out.push(OnExpiry::Repeat);
            if comparison.permits_assumption {
                out.push(OnExpiry::AssumeVisibly);
            }
        }
        out.dedup();
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub path: Vec<String>,
    selections: BTreeMap<(String, Domain), Policy>,
}

impl Placement {
    pub fn new(path: Vec<String>) -> Placement {
        Placement {
            path,
            selections: BTreeMap::new(),
        }
    }

    pub fn selections(&self) -> &BTreeMap<(String, Domain), Policy> {
        &self.selections
    }

    pub fn len(&self) -> usize {
        self.selections.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selections.is_empty()
    }

    pub fn get(&self, occurrence: &str, domain: Domain) -> Option<&Policy> {
        self.selections.get(&(occurrence.to_string(), domain))
    }

    pub fn select(&mut self, occurrence: &str, policy: Policy) -> Result<(), Error> {
        policy.validate()?;
        let key = (occurrence.to_string(), policy.domain);
        if !self.selections.contains_key(&key) && self.selections.len() >= MAX_SELECTIONS {
            return Err(Error::Refused(format!(
                "one placement holds at most {MAX_SELECTIONS} model selections under the present \
                 scene codec; {} are held and every one of them is preserved",
                self.selections.len()
            )));
        }
        self.selections.insert(key, policy);
        Ok(())
    }

    pub fn clear(&mut self, occurrence: &str, domain: Domain) -> Option<Policy> {
        self.selections.remove(&(occurrence.to_string(), domain))
    }

    pub fn chain(&self) -> Vec<(Vec<String>, Policy)> {
        self.selections
            .iter()
            .map(|((occurrence, _), policy)| {
                let mut scope = self.path.clone();
                scope.push(occurrence.clone());
                (scope, policy.clone())
            })
            .collect()
    }
}
