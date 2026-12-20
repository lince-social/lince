//! `ailuros.fidelity/1`: which model runs where, and on whose authority.
//!
//! A [`Policy`] records one choice: the scope it applies to, the domain it is about, whether that
//! choice is pinned, automatic or inherited, the alternative it names, whether that alternative
//! is *assumed* or *validated*, the study behind it, the outputs the run requires, the input and
//! output bindings, the alternative's settings and the state map in each direction.
//!
//! **Resolution.** Defaults sit on the scene. They are inherited through nested assemblies, and
//! each occurrence may make a local choice per domain. **The most specific explicit setting wins
//! within the authorized scope**, and [`Effective::source`] says which scope supplied it, so
//! every displayed setting can be traced to where it was set. [`Selection::Inherit`] removes an
//! override rather than asserting a new one. Conflicts between a requested choice, a pinned study
//! and that study's required outputs are reported by [`resolve`] **before** anything changes.
//!
//! **Five independent controls, never one number.** [`Controls`] keeps appearance, loaded
//! structure, behavior by domain, numerical settings and the active scope and budget as five
//! separate types. A single global quality number is **deliberately absent** from this module:
//! drawing a glowing sphere while probing a full circuit, or releasing a PCB mesh while keeping
//! its editable source, are independent decisions and collapsing them into one dial would make
//! them impossible to state.
//!
//! **Demand comes from every consumer.** [`demand`] unions the required outputs of every active
//! consumer — another device, an offscreen sensor, a meter, an assertion, a saved experiment.
//! [`replaceable`] admits a substitute only when it supplies everything crossing the boundary
//! that the run requires. A missing output is **unavailable**, never zero.
//!
//! **Every switch is recorded.** [`Switch`] holds the interval, the two alternatives, the source
//! hashes, the reason, what was mapped, estimated, reinitialized and lost, the error and the
//! measured cost. The approved policy is saved separately from this effective history: the policy
//! is a `source`, the history a `derived` record of one machine's run.
//!
//! **Unfamiliar entries survive.** Reading keeps every member this version does not know
//! ([`Unfamiliar`]) and writes them back unchanged, with an explanation of why a choice they name
//! is unavailable. Nothing is silently dropped and nothing is silently converted.
//!
//! **Bounded by the codec.** At most [`MAX_SELECTIONS`] selections live on one placement, the
//! bound `lince_scene::doc::behavior::MAX_SELECTIONS` already imposes. The 65th is refused by
//! name, with every existing choice preserved.

use std::collections::{BTreeMap, BTreeSet};

use lince_network_solver::domains::Domain;
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::RevisionId;

pub mod nested;

/// The schema every version 1 fidelity policy carries.
pub const SCHEMA: &str = "ailuros.fidelity/1";

/// The most fidelity selections one placement holds, mirroring
/// `lince_scene::doc::behavior::MAX_SELECTIONS`. Raising it is a codec change.
pub const MAX_SELECTIONS: usize = 64;

/// How a choice is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Selection {
    /// Held by the builder. Automatic selection may not lower it.
    Pin,
    /// Chosen from the admitted alternatives under the active budget.
    Automatic,
    /// No override here: take the enclosing scope's choice.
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

/// What the choice rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Basis {
    /// Taken as given for a scenario. Labelled assumed even when it looks perfect.
    Assumed,
    /// Backed by a comparison with a tolerance, a range and a source revision.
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

/// What a loss of power does to a timed alternative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PowerLoss {
    /// Cancel the next edge, turn the output off and start a new interval on re-enabling. An
    /// explicit assumption about the virtual device; it says nothing about residual charge after
    /// a real disconnection.
    OffAndReset,
}

impl PowerLoss {
    fn name(self) -> &'static str {
        match self {
            PowerLoss::OffAndReset => "off-and-reset",
        }
    }
}

/// A timed alternative's settings: integer nanoseconds, as every time on disk is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub on_ns: u64,
    pub off_ns: u64,
    pub starts_on: bool,
    pub power_loss: PowerLoss,
}

/// One recorded choice of what runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Always [`SCHEMA`].
    pub schema: String,
    /// The stable placement path this applies to, outermost first.
    pub scope: Vec<String>,
    /// The domain the choice is about.
    #[serde(with = "domain_text")]
    pub domain: Domain,
    pub selection: Selection,
    /// The alternative's local identifier, independent of its displayed name.
    pub alternative: String,
    pub basis: Basis,
    /// The study the alternative was compared against.
    pub source_study: String,
    /// What the run requires to cross this boundary.
    pub required_outputs: Vec<String>,
    /// Input name to the object or port it reads.
    pub inputs: BTreeMap<String, String>,
    /// Output name to the object or port it writes.
    pub outputs: BTreeMap<String, String>,
    pub settings: Settings,
    /// The state map used in each direction, when one exists.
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

/// How a domain is spelled on disk.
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

/// The domain a spelling names.
pub fn domain_of(text: &str) -> Option<Domain> {
    Domain::ALL.into_iter().find(|d| domain_name(*d) == text)
}

/// A member this version does not know, or a choice it cannot serve, kept with its explanation.
///
/// Reopening preserves the bytes exactly and says why: an unfamiliar entry is never dropped and
/// never rewritten, and an unavailable choice is explained rather than silently replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfamiliar {
    /// The member's own bytes, `"name": value`, as they were read.
    pub bytes: Vec<u8>,
    pub reason: String,
}

impl Policy {
    /// Refuse a policy that does not hold together.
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

    /// Read the policy, keeping every unfamiliar top-level member with an explanation.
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

    /// The canonical UTF-8 JSON of this policy: the declared field order, two-space indent,
    /// short arrays and maps on one line, `settings` as a nested block, and a trailing newline.
    /// Preserved unfamiliar members are written back after `state_map`, unchanged.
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

    /// Why a choice this policy names cannot be served here, given the alternatives this
    /// installation admits. An unavailable alternative is explained, never replaced.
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

/// A requested choice set against a pinned study and the outputs that study needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The scope the pinned study sits on.
    pub at: Vec<String>,
    /// The alternative the resolution would use.
    pub requested: String,
    /// The alternative the pin holds.
    pub pinned: String,
    /// The study the pin points at.
    pub source_study: String,
    /// The outputs the pinned study requires and the requested choice does not supply.
    pub required_outputs: Vec<String>,
    pub reason: String,
}

/// The setting in force at one place, and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effective {
    pub policy: Policy,
    /// The scope that supplied the setting; empty means the scene default.
    pub source: Vec<String>,
    /// Whether the setting came from an enclosing scope rather than this occurrence.
    pub inherited: bool,
    /// What must be shown before anything changes.
    pub conflicts: Vec<Conflict>,
}

/// Resolve the setting in force at `at` for `domain`.
///
/// `chain` is every explicit choice in the project, each with the scope it was set on; order does
/// not matter. A choice applies when its scope is a prefix of `at` and its domain matches. The
/// **most specific** applicable choice wins; [`Selection::Inherit`] entries remove an override
/// and are never winners. With no applicable choice the scene default stands, inherited.
///
/// Conflicts are collected, not resolved: a pinned choice in the authorized scope whose required
/// outputs the winner does not supply, and two equally specific choices naming different
/// alternatives, are both reported before anything is changed.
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

/// Something that needs an output while the run is live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consumer {
    /// Another device reading across the boundary.
    Device { id: String, outputs: Vec<String> },
    /// A sensor, on screen or not. Being offscreen does not make it inactive.
    Sensor {
        id: String,
        offscreen: bool,
        outputs: Vec<String>,
    },
    /// An attached meter. Closing its display removes its subscription; its electrical load is a
    /// separate question ([`crate::bench::Instrument::retained_when_closed`]).
    Meter {
        id: String,
        closed: bool,
        outputs: Vec<String>,
    },
    /// A hidden assertion. It keeps its requested output.
    Assertion { id: String, outputs: Vec<String> },
    /// A saved experiment still bound to this object.
    Experiment { id: String, outputs: Vec<String> },
}

impl Consumer {
    /// Its stable identifier.
    pub fn id(&self) -> &str {
        match self {
            Consumer::Device { id, .. }
            | Consumer::Sensor { id, .. }
            | Consumer::Meter { id, .. }
            | Consumer::Assertion { id, .. }
            | Consumer::Experiment { id, .. } => id,
        }
    }

    /// Whether it still requests its outputs.
    pub fn active(&self) -> bool {
        match self {
            Consumer::Meter { closed, .. } => !closed,
            _ => true,
        }
    }

    /// The outputs it requests.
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

/// The outputs every active consumer requires, together.
pub fn demand(consumers: &[Consumer]) -> BTreeSet<String> {
    consumers
        .iter()
        .filter(|c| c.active())
        .flat_map(Consumer::outputs)
        .cloned()
        .collect()
}

/// One output of one object: `(object, output)`.
pub type Need = (String, String);

/// What the run's objects depend on, for [`resolve_demand`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dependencies {
    /// To produce an output an object reads these outputs of others (or of itself).
    pub reads: BTreeMap<Need, Vec<Need>>,
    /// Coupled terminal groups: every object of one group resolves as one unit, so an output
    /// required of one member is required of the group.
    pub groups: Vec<BTreeSet<String>>,
    /// Who claims to own each object's domain for this run: `(object, domain)` to owners.
    pub owners: BTreeMap<(String, String), BTreeSet<String>>,
}

/// What [`resolve_demand`] settled.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    /// Every object's required outputs, after following dependencies to a fixed point.
    pub required: BTreeMap<String, BTreeSet<String>>,
    /// The reverse index: each required output to the consumers that need it, directly or
    /// through what reads it.
    pub consumers_of: BTreeMap<Need, BTreeSet<String>>,
    /// Rounds the traversal took to become stable.
    pub rounds: usize,
}

/// Resolves required inputs and outputs (Fidelity, "Resolve required inputs and outputs when a
/// connection, observer, study, policy or validity condition changes"): each active consumer's
/// requests on `object`, then what producing each requires of others, traversed until nothing
/// new is required; a coupled group required as one unit. Conflicting owners are refused before
/// anything is dispatched, naming each. Call it again on every such change: it keeps nothing.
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
    // Overlapping groups form a single coupled component. Retain the
    // reverse index even when the consumer starts at the far end.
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
    // The work list: (object, output, who needs it).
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

/// Whether a substitute may replace a subtree: it must supply everything crossing the boundary
/// that the run requires. The error names the missing outputs, which are **unavailable**, not
/// zero: a room may need only light, while a connected battery study also needs a load.
pub fn replaceable(substitute: &Policy, demand: &BTreeSet<String>) -> Result<(), Vec<String>> {
    // A required output is a demand, never evidence of a producer.
    let missing: Vec<String> = demand.iter().chain(&substitute.required_outputs)
        .filter(|name| substitute.outputs.get(*name).is_none_or(|port| port.trim().is_empty()))
        .cloned().collect::<BTreeSet<_>>().into_iter().collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

/// Shape, shading, labels and camera detail. Appearance only: a camera distance cannot alter an
/// experiment, and a visitor simplifying their own display changes no shared run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub shape: String,
    pub shading: String,
    pub labels: bool,
    /// 0 is the simplest draw this object admits.
    pub camera_detail: u8,
}

/// Which source, geometry and inspection data are in memory. Releasing a mesh leaves the
/// editable source in the project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub sources: BTreeSet<String>,
    pub geometry: bool,
    pub inspection: bool,
}

/// Method, tolerances, step limits and sampling of an active solver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numerical {
    pub method: &'static str,
    pub relative_tolerance: f64,
    pub absolute_tolerance: f64,
    pub max_step_ns: u64,
    pub sample_ns: u64,
}

/// Which objects must keep responding, and the work, memory and transition peak allowed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub responsive: BTreeSet<String>,
    pub work_budget_ns: u64,
    pub memory_bytes: u64,
    pub transition_peak_bytes: u64,
}

/// The five independent controls. Five types, never one quality number: see this module's
/// header for why that number is deliberately absent.
#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    pub appearance: Appearance,
    pub loaded: Loaded,
    /// The active alternative per domain.
    pub behavior: BTreeMap<Domain, String>,
    pub numerical: Numerical,
    pub budget: Scope,
}

/// The measured work a model actually did, separate from rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub solver_steps: u64,
    pub events: u64,
    pub cpu_ns: u64,
    pub memory_bytes: u64,
    pub transition_peak_bytes: u64,
}

/// One quantity crossing an alternative's boundary, typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    /// Its unit, `1` for a dimensionless ratio or a logic level.
    pub unit: String,
    /// Its sign convention: which direction counts as positive.
    pub sign: String,
    /// The node it is measured against, for an electrical quantity.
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

/// The typed interface of one alternative (Fidelity, "Keep a typed interface for each
/// alternative"): what it reads and promises, in which units, signs and references, how it
/// advances, where it holds, how far its outputs may be off, where it came from, how state crosses
/// into and out of it, and what it was measured to cost. An object can offer several; nothing
/// here reduces them to one quality number.
#[derive(Clone, Debug, PartialEq)]
pub struct Interface {
    /// The alternative's local identifier.
    pub alternative: String,
    pub inputs: Vec<Port>,
    /// The outputs it promises. Anything else asked of it is unavailable, never zero.
    pub outputs: Vec<Port>,
    /// How it advances: continuous integration, events, a sample rate, with its resolution.
    pub timing: String,
    /// The conditions it holds under.
    pub allowed: Vec<String>,
    /// Each promised output's error limit, by output name.
    pub error_limits: BTreeMap<String, String>,
    /// Where it came from: its revision and what verified it.
    pub provenance: String,
    /// How state enters it from the other alternative, and leaves it back.
    pub state_in: String,
    pub state_out: String,
    /// What it was measured to cost here; `None` until measured, never an assumed zero.
    pub cost: Option<Cost>,
}

impl Interface {
    /// Every port typed, every promised output with an error limit, both state maps stated.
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

    /// Whether it promises `output`.
    pub fn answers(&self, output: &str) -> bool {
        self.outputs.iter().any(|p| p.name == output)
    }

    /// The interface as a reader reads it.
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

/// One recorded change of the model that owns an object.
#[derive(Clone, Debug, PartialEq)]
pub struct Switch {
    /// The simulated interval, integer nanoseconds, the switch covers.
    pub interval: (u64, u64),
    pub from: String,
    pub to: String,
    /// Digests of the sources both alternatives were built from.
    pub source_hashes: Vec<String>,
    pub reason: String,
    /// State carried across unchanged.
    pub mapped: Vec<String>,
    /// State reconstructed from what the boundary promised.
    pub estimated: Vec<String>,
    /// State started again from the alternative's initial condition.
    pub reinitialized: Vec<String>,
    /// Observations the new model cannot answer at all.
    pub lost: Vec<String>,
    /// The boundary error measured against the same outputs and tolerances.
    pub error: Option<f64>,
    pub cost: Option<Cost>,
}

/// What a builder may do when a comparison expires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnExpiry {
    /// Keep using the old revision's comparison, which still covers its own inputs.
    KeepOld,
    /// Repeat the comparison against the changed source.
    Repeat,
    /// Continue with the substitute as a visible assumption. Offered only where the study
    /// permits it.
    AssumeVisibly,
}

/// One approved comparison: what it covers and whether it still does.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    /// The study this comparison belongs to.
    pub study: String,
    /// The inputs it covers: path to digest.
    pub inputs: BTreeMap<String, String>,
    /// The tolerance it established.
    pub tolerance: f64,
    /// The operating range it covers.
    pub range: String,
    /// The revision it was taken at. An expired comparison keeps it.
    pub revision: RevisionId,
    /// Why it expired, when it has.
    pub expired: Option<String>,
    /// Whether the study permits continuing with a visible assumption.
    pub permits_assumption: bool,
}

/// How an output was arrived at over one interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// A model solved for it.
    Computed,
    /// A substitute supplied it as an explicit assumption.
    Assumed,
    /// Nothing could supply it. **Not zero**: a speed animation cannot supply current, heat or
    /// stopping evidence, and recording `Unavailable` is how that stays visible.
    Unavailable,
}

/// Which model answered one output over one interval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    pub output: String,
    /// The simulated interval, integer nanoseconds.
    pub interval: (u64, u64),
    /// The alternative that answered, or that was asked and could not.
    pub alternative: String,
    pub kind: Answer,
}

/// The effective history of one machine's run: the switches it made, the comparisons behind them
/// and which model answered each output over each interval. Saved separately from the approved
/// policies, which are the project's `source`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub switches: Vec<Switch>,
    pub comparisons: Vec<Comparison>,
    /// The per-output answer log, queryable by output name ([`History::answered`]).
    pub answers: Vec<Answered>,
}

impl History {
    /// Record which model answered `output` over an interval.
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

    /// Every interval of `output`, in the order they were recorded. Queried by output name, so a
    /// view can ask "what answered the current trace?" without scanning the switch log.
    pub fn answered(&self, output: &str) -> Vec<&Answered> {
        self.answers.iter().filter(|a| a.output == output).collect()
    }

    /// The intervals of `output` nothing could supply. An empty answer here is the absence of a
    /// model, never a reading of zero.
    pub fn unavailable(&self, output: &str) -> Vec<(u64, u64)> {
        self.answers
            .iter()
            .filter(|a| a.output == output && a.kind == Answer::Unavailable)
            .map(|a| a.interval)
            .collect()
    }

    /// Expire every comparison that covers `changed_input`, answering the studies affected.
    ///
    /// The comparison keeps its own revision and stays readable: it still covers the inputs it
    /// was taken on. What it no longer covers is the changed source, so the dependent choice is
    /// marked stale before the changed design can reuse it.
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

    /// What a builder may do about an expired comparison of `study`. An expired comparison always
    /// offers keeping the old revision and repeating itself; a visible assumption is offered only
    /// where the study permits one.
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

/// The fidelity selections of one placement, keyed by occurrence and domain.
///
/// Bounded at [`MAX_SELECTIONS`] by the scene codec. A refusal names that bound and leaves every
/// existing choice exactly as it was: nothing is evicted to make room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    /// The stable placement path.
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

    /// The selections held, in (occurrence, domain) order.
    pub fn selections(&self) -> &BTreeMap<(String, Domain), Policy> {
        &self.selections
    }

    pub fn len(&self) -> usize {
        self.selections.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selections.is_empty()
    }

    /// The choice held for one occurrence and domain.
    pub fn get(&self, occurrence: &str, domain: Domain) -> Option<&Policy> {
        self.selections.get(&(occurrence.to_string(), domain))
    }

    /// Record a local choice. Replacing an existing choice for the same occurrence and domain is
    /// allowed and does not grow the set; adding a new one past [`MAX_SELECTIONS`] is refused
    /// with the bound named, and every existing choice is preserved.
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

    /// **Inherit** removes an override, answering the choice that was there.
    pub fn clear(&mut self, occurrence: &str, domain: Domain) -> Option<Policy> {
        self.selections.remove(&(occurrence.to_string(), domain))
    }

    /// The explicit choices as a resolution chain, for [`resolve`].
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
