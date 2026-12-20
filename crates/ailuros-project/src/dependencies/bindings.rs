//! Link the inventory to the actual source and derivative closure of each output.
//! An owner sticks to a payload when it moves, and to its path when the bytes change.
use super::{Review, discovery::Catalog};
use crate::session::Session;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Bindings {
    members: BTreeMap<String, BTreeSet<String>>,
    upstream: BTreeMap<String, BTreeSet<String>>,
}

impl Review {
    pub fn bindings(&self, session: &Session) -> Bindings {
        let mut map = Bindings::default();
        let mut owners = BTreeMap::<&str, Vec<&str>>::new();
        for (id, pin) in &self.at {
            owners.entry(pin).or_default().push(id);
        }
        for (id, paths) in &self.payloads {
            for path in paths {
                map.members
                    .entry(path.clone())
                    .or_default()
                    .insert(id.clone());
            }
        }
        for (path, member) in session.sources() {
            if let Some(ids) = owners.get(member.digest.as_str()) {
                map.members
                    .entry(path.clone())
                    .or_default()
                    .extend(ids.iter().map(|s| s.to_string()));
            }
            if !member.inputs.is_empty() {
                map.upstream
                    .entry(path.clone())
                    .or_default()
                    .extend(member.inputs.iter().cloned());
            }
        }
        if self.entries.values().any(|entry| entry.discovered) {
            for (id, c) in Catalog::scan(session).candidates {
                if self.at.contains_key(&id) {
                    for path in c.paths {
                        let deps = map.members.entry(path).or_default();
                        deps.insert(id.clone());
                        deps.extend(c.requires.iter().cloned());
                    }
                }
            }
        }
        map
    }
}
impl Bindings {
    pub fn direct(&self, path: &str) -> impl Iterator<Item = &str> {
        self.members
            .get(path)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// Generated outputs can themselves be the inputs of a second drawing or job.
    pub fn output(
        &mut self,
        name: &str,
        inputs: impl IntoIterator<Item = String>,
        declared: &[String],
    ) {
        self.upstream
            .entry(name.to_owned())
            .or_default()
            .extend(inputs);
        self.members
            .entry(name.to_owned())
            .or_default()
            .extend(declared.iter().cloned());
    }

    pub fn inputs_for(&self, path: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut pending = vec![path];
        let mut result = BTreeSet::new();
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            result.extend(self.direct(next).map(str::to_owned));
            if let Some(inputs) = self.upstream.get(next) {
                pending.extend(inputs.iter().map(String::as_str));
            }
        }
        result
    }
}
