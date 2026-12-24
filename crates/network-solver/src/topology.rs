use crate::{Element, ElementId, Error, Group, Model, Node, State, step};

impl State {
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
    pub fn elements(&self) -> Vec<Element> {
        self.state.elements()
    }
    pub fn reference(&self) -> Node {
        self.state.reference
    }
    pub fn has_node(&self, node: Node) -> bool {
        self.state.node(node).is_ok()
    }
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
    pub fn from_state(snapshot: &State) -> Result<Group, Error> {
        let parts = snapshot.elements();
        let mut group = Group::new(
            snapshot.authority,
            snapshot.revision,
            snapshot.reference,
            &parts,
            &snapshot.couplings,
        )?;
        group.set_state(snapshot)?;
        Ok(group)
    }
    pub(crate) fn rebuild(&mut self, mut parts: Vec<Element>) -> Result<(), Error> {
        let s = &self.state;
        let revision = s.revision.checked_add(1).ok_or(Error::ResourceLimit)?;
        let stored: Vec<(ElementId, f64)> =
            s.ports.iter().map(|p| p.id).zip(s.storage(&s.x)).collect();
        parts.sort_by_key(|e| e.id);
        let mut group = Group::new(s.authority, revision, s.reference, &parts, &s.couplings)?;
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
        group.state.time = s.time;
        step::initialize(&group.plan, &mut group.state, &storage)?;
        *self = group;
        Ok(())
    }
}
