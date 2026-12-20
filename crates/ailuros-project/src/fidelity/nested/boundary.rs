//! Selection at an electrical boundary is exclusive. A terminal model
//! contributes its own branch to the common solve. A signal model can
//! withdraw a branch only with the agreement of the affected studies.
use super::{Branch, Consumer, Element, Error, Node, Policy, Resolved};
use lince_network_solver::Model;
use std::collections::{BTreeMap, BTreeSet};

/// A reduction is bound to one occurrence and to the complete set of
/// elements it replaces. IDs and nodes are local to the coupled group.
#[derive(Clone, Debug, PartialEq)]
pub struct Replacement {
    pub group: String,
    pub alternative: String,
    pub terminals: [Node; 2],
    pub original: Vec<Element>,
    pub implementation: Implementation,
    pub outputs: BTreeMap<String, Retained>,
}

/// A terminal law gives no information about a hidden element, charge
/// state or heat distribution. Its signal output is a separate channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retained {
    Signal,
    Voltage,
    Current,
    Power,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Implementation {
    /// One branch between the retained pins, in the original orientation.
    /// No second supply is added to a shared rail.
    Terminal(Element),
    /// The only remaining outputs are signals. The caller obtains these
    /// approvals from the studies bound to this revision at run preparation.
    Signals { released_by: BTreeSet<String> },
}

/// Check explicit study releases separately from resolving their outputs.
/// A release can never waive an output the study still requests.
pub fn releases(
    resolved: &Resolved,
    object: &str,
    studies: &BTreeSet<String>,
    released: &BTreeSet<String>,
) -> Result<(), Error> {
    let missing = resolved
        .consumers_of
        .iter()
        .filter(|((id, _), _)| id == object)
        .flat_map(|(_, askers)| askers)
        .filter(|who| studies.contains(*who) && !released.contains(*who))
        .cloned()
        .collect::<BTreeSet<_>>();
    if !missing.is_empty() {
        return Err(Error::Refused(format!(
            "Keep the terminals of {object} until {} agrees to run on signals alone",
            missing.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    Ok(())
}

pub(super) fn studies(consumers: &[(String, Consumer)]) -> BTreeSet<String> {
    consumers
        .iter()
        .filter_map(|(_, c)| match c {
            Consumer::Experiment { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn reads(model: Model) -> Option<lince_network_solver::ElementId> {
    match model {
        Model::Heat { source } | Model::Controlled { source, .. } => Some(source),
        Model::Regulator { input, .. } => Some(input),
        _ => None,
    }
}

impl Replacement {
    pub(super) fn validate(
        &self,
        branch: &Branch,
        chosen: &Policy,
        others: &[Branch],
    ) -> Result<(), Error> {
        let id = branch.path.join("/");
        let [a, b] = self.terminals;
        let mut elements = BTreeSet::new();
        let nodes = self
            .original
            .iter()
            .flat_map(|e| [e.a, e.b])
            .collect::<BTreeSet<_>>();
        if self.group != branch.group
            || self.alternative != chosen.alternative
            || chosen.alternative == branch.circuit.alternative
            || self.original != branch.elements
            || a == b
            || !nodes.contains(&a)
            || !nodes.contains(&b)
            || self
                .original
                .iter()
                .any(|e| e.a == e.b || !elements.insert(e.id))
        {
            return Err(Error::Refused(format!(
                "Changed circuit or invalid terminal contract for {id}"
            )));
        }
        let mut neighbours = BTreeMap::<Node, Vec<Node>>::new();
        for element in &self.original {
            if reads(element.model).is_some_and(|source| !elements.contains(&source)) {
                return Err(Error::Refused(format!(
                    "{id} depends on an external element outside its declared terminal pair"
                )));
            }
            neighbours.entry(element.a).or_default().push(element.b);
            neighbours.entry(element.b).or_default().push(element.a);
        }
        let mut reached = BTreeSet::new();
        let mut pending = vec![a];
        while let Some(node) = pending.pop() {
            if reached.insert(node) {
                pending.extend(&neighbours[&node]);
            }
        }
        if reached != nodes {
            return Err(Error::Refused(format!(
                "The terminal pair does not cover all of {id}"
            )));
        }
        if !chosen.outputs.keys().eq(self.outputs.keys())
            || self.outputs.values().any(|kind| {
                *kind != Retained::Signal
                    && matches!(&self.implementation, Implementation::Signals { .. })
            })
        {
            return Err(Error::Refused(format!(
                "The requested model cannot deliver the declared boundary outputs of {id}"
            )));
        }
        if let Some(channel) =
            self.outputs
                .iter()
                .find_map(|(key, kind)| match (key.as_str(), kind) {
                    ("current" | "supply current", Retained::Current)
                    | ("power", Retained::Power)
                    | ("voltage", Retained::Voltage) => None,
                    (
                        "internal current" | "terminal load" | "current" | "supply current"
                        | "power" | "heat" | "loss" | "voltage",
                        _,
                    ) => Some(key),
                    _ => None,
                })
        {
            return Err(Error::Refused(format!(
                "An electrical model capable of {channel} is required for {id}"
            )));
        }
        let private = |n| n != a && n != b && nodes.contains(&n);
        // The cut must include every internal connection. A surviving
        // controller or thermal ladder is a dependency just like a wire.
        for peer in others
            .iter()
            .filter(|p| p.group == self.group && p.path != branch.path)
        {
            for e in &peer.elements {
                if elements.contains(&e.id)
                    || private(e.a)
                    || private(e.b)
                    || reads(e.model).is_some_and(|source| elements.contains(&source))
                {
                    return Err(Error::Refused(format!(
                        "{} still touches the interior of {id}",
                        peer.path.join("/")
                    )));
                }
            }
        }
        if let Implementation::Terminal(e) = &self.implementation {
            let valid = match e.model {
                Model::Current { amps } => amps.is_finite(),
                Model::Resistor { ohms } => ohms.is_finite() && ohms > 0.,
                _ => false,
            };
            if [e.a, e.b] != self.terminals
                || !valid
                || others
                    .iter()
                    .filter(|b| b.group == self.group)
                    .any(|b| b.elements.iter().any(|old| old.id == e.id))
            {
                return Err(Error::Refused(format!(
                    "Choose one new current or resistance branch at the declared terminals of {id}"
                )));
            }
        }
        Ok(())
    }
}

/// Actual measured quantities come from the solved group only. Emitted
/// signals stay separately addressable even if two views subscribe.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Reading {
    pub current_a: f64,
    pub potential_v: f64,
    pub power_w: f64,
}

pub(super) fn readings(
    active: &BTreeMap<String, (String, Element)>,
    solved: &BTreeMap<String, lince_network_solver::Group>,
) -> Result<BTreeMap<String, Reading>, Error> {
    active
        .iter()
        .map(|(id, (name, branch))| {
            let group = solved
                .get(name)
                .ok_or_else(|| Error::Refused(format!("No group for {id}")))?;
            let error = |e| Error::Refused(format!("{id} · {e:?}"));
            let current_a = group.amps(branch.id).map_err(error)?;
            let potential_v =
                group.volts(branch.a).map_err(error)? - group.volts(branch.b).map_err(error)?;
            let power_w = group.watts(branch.id).map_err(error)?;
            if ![current_a, potential_v, power_w]
                .into_iter()
                .all(f64::is_finite)
            {
                return Err(Error::Refused(format!("Missing terminal result for {id}")));
            }
            Ok((
                id.clone(),
                Reading {
                    current_a,
                    potential_v,
                    power_w,
                },
            ))
        })
        .collect()
}
