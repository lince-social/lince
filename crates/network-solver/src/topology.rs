//! Topology edits at a group's current time (stage 117, DEB.4). An instrument's declared loading
//! enters the circuit as an ordinary element through [`Group::insert`] and leaves it through
//! [`Group::remove`]. Both are explicit accepted operations behind the revision fence, like
//! [`Group::edit`]: time, capacitor voltages and inductor currents carry over, the algebraic
//! state is solved again, and a failed edit leaves the old revision intact.
//! [`Group::from_state`] builds a group again from a checkpoint of any topology.

use crate::{Element, ElementId, Error, Group, Model, Node, State, step};

impl State {
    /// The checkpoint's elements (ids, terminals and current models), in id order.
    pub fn elements(&self) -> Vec<Element> {
        let node = |i: Option<usize>| i.map_or(self.reference, |i| self.nodes[i]);
        self.ports
            .iter()
            .zip(&self.models)
            .map(|(p, &model)| Element {
                id: p.id,
                a: node(p.a),
                b: node(p.b),
                model,
            })
            .collect()
    }
}

impl Group {
    /// The group's elements as they stand, in id order.
    pub fn elements(&self) -> Vec<Element> {
        self.state.elements()
    }
    /// The node every voltage of the group is measured against.
    pub fn reference(&self) -> Node {
        self.state.reference
    }
    /// Whether `node` is a net of this group (its reference included).
    pub fn has_node(&self, node: Node) -> bool {
        self.state.node(node).is_ok()
    }
    /// Adds `element` between two nets of this group at the current time. It never joins two
    /// groups: both terminals must already be nets here.
    pub fn insert(&mut self, revision: u64, element: Element) -> Result<(), Error> {
        if revision != self.state.revision {
            return Err(Error::Stale);
        }
        if !element.model.valid() {
            return Err(Error::InvalidModel);
        }
        let mut parts = self.elements();
        if parts.iter().any(|e| e.id == element.id) {
            return Err(Error::DuplicateId);
        }
        for node in [element.a, element.b] {
            self.state.node(node)?;
        }
        parts.push(element);
        self.rebuild(parts)
    }
    /// Takes the element `id` out of the circuit at the current time.
    pub fn remove(&mut self, revision: u64, id: ElementId) -> Result<(), Error> {
        if revision != self.state.revision {
            return Err(Error::Stale);
        }
        let mut parts = self.elements();
        let i = parts
            .iter()
            .position(|e| e.id == id)
            .ok_or(Error::UnknownPort)?;
        parts.remove(i);
        if parts.is_empty() {
            return Err(Error::MissingReference(self.state.reference));
        }
        self.rebuild(parts)
    }
    /// The group of a checkpoint, whatever topology it has.
    pub fn from_state(snapshot: &State) -> Result<Group, Error> {
        let parts = snapshot.elements();
        let mut group = Group::new(
            snapshot.authority,
            snapshot.revision,
            snapshot.reference,
            &parts,
        )?;
        group.set_state(snapshot)?;
        Ok(group)
    }
    /// Replace the element list at the current time: the revision advances once, capacitor
    /// voltages and inductor currents carry over by id, and a refused rebuild leaves the group
    /// as it was.
    pub(crate) fn rebuild(&mut self, mut parts: Vec<Element>) -> Result<(), Error> {
        let s = &self.state;
        let revision = s.revision.checked_add(1).ok_or(Error::ResourceLimit)?;
        let stored: Vec<(ElementId, f64)> =
            s.ports.iter().map(|p| p.id).zip(s.storage(&s.x)).collect();
        parts.sort_by_key(|e| e.id);
        let mut group = Group::new(s.authority, revision, s.reference, &parts)?;
        let storage: Vec<f64> = parts
            .iter()
            .map(|e| {
                let kept = stored.iter().find(|(id, _)| *id == e.id).map(|&(_, v)| v);
                kept.unwrap_or(match e.model {
                    Model::Capacitor { initial_volts, .. } => initial_volts,
                    Model::Inductor { initial_amps, .. } => initial_amps,
                    _ => 0.,
                })
            })
            .collect();
        if !s.couplings.is_empty() && group.unknowns() > 64 {
            return Err(Error::ResourceLimit);
        }
        for &link in &s.couplings {
            link.validate(&group.state)?;
        }
        group.state.couplings = s.couplings.clone();
        group.state.time = s.time;
        step::initialize(&group.plan, &mut group.state, &storage)?;
        *self = group;
        Ok(())
    }
}
