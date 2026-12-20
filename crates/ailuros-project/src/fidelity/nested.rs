//! Resolve a boundary for each occurrence, then materialize only the
//! selected branches. An inherited policy configures a child. It never
//! adds a second producer or a second instance of that child's load.
mod boundary;
use super::{
    Consumer, Dependencies, Domain, Error, Need, Policy, Resolved, Selection, resolve,
    resolve_demand,
};
pub use boundary::{Implementation, Reading, Replacement, Retained, releases};
use lince_network_solver::{Element, ElementId, Group, Node, groups};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct Branch {
    pub path: Vec<String>,
    pub circuit: Policy,
    /// Common identity for branches whose terminals must be solved together.
    pub group: String,
    /// The elements of this occurrence in its group's node and element space.
    pub elements: Vec<Element>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub scope: Vec<String>,
    pub alternative: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dispatch {
    pub demand: Resolved,
    /// Open ancestors for navigation, without making them output producers.
    pub opened: BTreeSet<Vec<String>>,
    pub providers: BTreeMap<Need, Owner>,
    pub loads: BTreeMap<String, BTreeMap<ElementId, (String, Element)>>,
    terminals: BTreeMap<String, (String, Element)>,
}
impl Dispatch {
    /// Collect the substituted loads once each. Never issue a second solve
    /// just to inspect the current or supply power.
    pub fn terminal_readings(
        &self,
        solved: &BTreeMap<String, Group>,
    ) -> Result<BTreeMap<String, Reading>, Error> {
        if !self.loads.keys().eq(solved.keys()) {
            return Err(Error::Refused(
                "Inspect the same coupled groups that were dispatched".into(),
            ));
        }
        for (name, expected) in &self.loads {
            let actual = solved[name].elements();
            if !actual
                .iter()
                .eq(expected.values().map(|(_, element)| element))
            {
                return Err(Error::Refused(format!(
                    "The active circuit of {name} changed after dispatch"
                )));
            }
        }
        for (owner, (name, branch)) in &self.terminals {
            if self
                .loads
                .get(name)
                .and_then(|loads| loads.get(&branch.id))
                .is_none_or(|(id, e)| id != owner || e != branch)
            {
                return Err(Error::Refused(format!(
                    "The active load of {owner} changed"
                )));
            }
        }
        boundary::readings(&self.terminals, solved)
    }
    /// Exactly one solve for every requested coupled group. A disconnected
    /// network is a mapping error, not an invitation to drop some islands.
    pub fn solve(
        &self,
        authority: u64,
        revision: u64,
        references: &BTreeMap<String, Node>,
    ) -> Result<BTreeMap<String, Group>, Error> {
        let mut out = BTreeMap::new();
        for (name, elements) in &self.loads {
            let reference = references
                .get(name)
                .ok_or_else(|| Error::Refused(format!("Missing reference for {name}")))?;
            let elements: Vec<_> = elements.values().map(|(_, e)| *e).collect();
            let mut found = groups(authority, revision, &elements, &[*reference])
                .map_err(|e| Error::Refused(format!("{name} · {e:?}")))?;
            if found.len() != 1 {
                return Err(Error::Refused(format!(
                    "Expected one coupled group for {name}"
                )));
            }
            out.insert(name.clone(), found.remove(0));
        }
        Ok(out)
    }
}

pub fn dispatch(
    default: &Policy,
    choices: &[(Vec<String>, Policy)],
    branches: &[Branch],
    consumers: &[(String, Consumer)],
    deps: &Dependencies,
) -> Result<Dispatch, Error> {
    dispatch_with(
        default,
        choices,
        branches,
        consumers,
        deps,
        &BTreeMap::new(),
    )
}

/// Bind the approved reductions as part of preparation. No part of a new
/// group is published until every dependency and terminal has been checked.
pub fn dispatch_with(
    default: &Policy,
    choices: &[(Vec<String>, Policy)],
    branches: &[Branch],
    consumers: &[(String, Consumer)],
    deps: &Dependencies,
    replacements: &BTreeMap<String, Replacement>,
) -> Result<Dispatch, Error> {
    let studies = boundary::studies(consumers);
    let mut result = Dispatch {
        demand: resolve_demand(consumers, deps)?,
        ..Dispatch::default()
    };
    let mut selected = BTreeMap::new();
    let mut detailed = BTreeSet::new();
    for b in branches {
        let id = b.path.join("/");
        if b.path.is_empty()
            || b.path
                .iter()
                .any(|s| s.trim().is_empty() || s.contains('/'))
            || b.group.trim().is_empty()
            || b.circuit.scope != b.path
            || b.circuit.domain != Domain::Electrical
            || selected.contains_key(&id)
        {
            return Err(Error::Refused(format!(
                "Ambiguous or missing circuit boundary at {id}"
            )));
        }
        b.circuit.validate()?;
        let current = resolve(default, choices, &b.path, Domain::Electrical);
        current.policy.validate()?;
        if current.policy.domain != Domain::Electrical {
            return Err(Error::Refused(format!(
                "Choose an electrical model for {id}"
            )));
        }
        if let Some(conflict) = current.conflicts.first() {
            return Err(Error::Refused(conflict.reason.clone()));
        }
        let mut required = result.demand.required.get(&id).cloned().unwrap_or_default();
        required.extend(current.policy.required_outputs.iter().cloned());
        let missing = super::replaceable(&current.policy, &required).is_err();
        if let Some(r) = replacements.get(&id) {
            r.validate(b, &current.policy, branches)?;
            if missing {
                return Err(Error::Refused(format!(
                    "{} does not meet the active demand for {id}",
                    r.alternative
                )));
            }
            if let Implementation::Signals { released_by } = &r.implementation {
                releases(&result.demand, &id, &studies, released_by)?;
                if let Some(needed) = consumers.iter().find_map(|(owner, c)| match c {
                    Consumer::Experiment { id: study, .. }
                        if owner == &id && !released_by.contains(study) =>
                    {
                        Some(study)
                    }
                    _ => None,
                }) {
                    return Err(Error::Refused(format!(
                        "{needed} has not released the terminals of {id}"
                    )));
                }
            } else {
                // Retain the supply and every other selected terminal peer.
                detailed.insert(b.group.as_str());
            }
        } else if current.policy.alternative == b.circuit.alternative
            || missing
            || releases(&result.demand, &id, &studies, &BTreeSet::new()).is_err()
            || consumers.iter().any(|(owner,c)|owner==&id && matches!(c,Consumer::Experiment{..}))
            // Only the built-in light signal is implicit. An authored
            // boundary has to declare the source of every retained value.
            || current.policy.outputs.keys().any(|key|key!="light")
        {
            detailed.insert(b.group.as_str());
        }
        selected.insert(id, (current, required, b));
    }
    if let Some(missing) = replacements.keys().find(|id| !selected.contains_key(*id)) {
        return Err(Error::Refused(format!(
            "Missing occurrence for replacement {missing}"
        )));
    }
    for (id, (current, required, b)) in selected {
        let replacement = replacements.get(&id);
        let expand = detailed.contains(b.group.as_str()) && replacement.is_none();
        let (scope, provider) = if expand {
            if current.policy.selection == Selection::Pin
                && current.policy.alternative != b.circuit.alternative
            {
                return Err(Error::Refused(format!(
                    "{id} is pinned to {}. Review the temporary override.",
                    current.policy.alternative
                )));
            }
            if b.elements.is_empty() {
                return Err(Error::Refused(format!("No circuit for {id}")));
            }
            // The enclosing configuration stays where it was saved.
            for depth in current.source.len().max(1)..b.path.len() {
                result.opened.insert(b.path[..depth].to_vec());
            }
            let group = result.loads.entry(b.group.clone()).or_default();
            for &element in &b.elements {
                if let Some((first, _)) = group.insert(element.id, (id.clone(), element)) {
                    return Err(Error::Refused(format!(
                        "Duplicate load {} in {} · {first} and {id}",
                        element.id, b.group
                    )));
                }
            }
            (&b.path, &b.circuit)
        } else {
            if let Some(Replacement {
                implementation: Implementation::Terminal(e),
                ..
            }) = replacement
            {
                let group = result.loads.entry(b.group.clone()).or_default();
                if group.insert(e.id, (id.clone(), *e)).is_some() {
                    return Err(Error::Refused(format!(
                        "Duplicate load {} in {}",
                        e.id, b.group
                    )));
                }
                result.terminals.insert(id.clone(), (b.group.clone(), *e));
            }
            (&current.source, &current.policy)
        };
        for output in &required {
            if provider
                .outputs
                .get(output)
                .is_none_or(|binding| binding.trim().is_empty())
            {
                return Err(Error::Refused(format!(
                    "{id} · {} cannot supply {output}",
                    provider.alternative
                )));
            }
        }
        for output in provider.outputs.keys() {
            let owner = Owner {
                scope: scope.clone(),
                alternative: provider.alternative.clone(),
            };
            result.providers.insert((id.clone(), output.clone()), owner);
        }
    }
    Ok(result)
}
