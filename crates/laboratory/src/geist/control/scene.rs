//! Authorized scene controls for the existing document editor. The host supplies
//! exact occurrence identities and read/write scope. The learner only sees that
//! selection's numeric projections. A tick changes a private document. Keeping
//! it is a separate, guarded request at the design owner's current revision.
mod edit;
mod fields;
pub mod motion;
mod mount;
mod publication;
#[cfg(test)]
mod tests;
pub mod verify;

use super::{Channel, Command, Feature, Schema};
use fields::Property;
use lince_journal::model::{ModelStore, Revision};
use lince_scene::doc::{self, Document, Occurrence};
use std::collections::BTreeSet;

pub use publication::undo;

/// Limit work at each owner boundary. A larger scene can still be targeted by
/// selecting just the desired occurrences. Stable ids never cross into a model.
pub const MAX_TARGETS: usize = 128;
const MAX_CHANNELS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub occurrence: Occurrence,
    pub writable: bool,
}

impl Selection {
    pub fn control(occurrence: Occurrence) -> Self {
        Self {
            occurrence,
            writable: true,
        }
    }

    pub fn observe(occurrence: Occurrence) -> Self {
        Self {
            occurrence,
            writable: false,
        }
    }
}

#[derive(Clone)]
struct Target {
    selection: Selection,
    /// Columns refer to this immutable schema only. Outputs have the same
    /// index in the observation vector as their current commanded quantity.
    ports: Vec<(usize, Property)>,
    unit: f64,
}

/// A private projection of a host-owned document. The retained store version
/// invalidates previews even if undo has returned to an identical root hash.
/// Channel revisions describe structure so a deployment survives ordinary
/// coordinate changes on the same placements.
#[derive(Clone)]
pub struct Scene {
    base: Revision,
    seen: u64,
    edits: u64,
    document: Document,
    targets: Vec<Target>,
    schema: Schema,
    values: Vec<f64>,
    scratch: Vec<f64>,
    constraint: fn(&Document) -> Result<(), String>,
}

fn label(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_control() || ch == '.' {
                '_'
            } else {
                ch
            }
        })
        .take(24)
        .collect()
}

fn identify(
    doc: &Document,
    selection: &Selection,
    identity: &mut blake3::Hasher,
    structure: &mut blake3::Hasher,
) -> Result<String, String> {
    let occurrence = &selection.occurrence;
    let resolved = doc.resolve(occurrence).map_err(|e| e.to_string())?;
    let slot = occurrence.placement;
    let top = &doc.placements[&slot];
    identity.update(&slot.pid().0.to_le_bytes());
    identity.update(&[selection.writable as u8, occurrence.path.len() as u8]);
    for part in &occurrence.path {
        identity.update(&part.pid().0.to_le_bytes());
    }
    // Changing a parent, frame unit, definition, parameter schema, joint
    // connection or anchor requires a fresh binding. Mutable values do not.
    let mut parent = Some(slot);
    for _ in 0..=doc::MAX_DEPTH {
        let Some(id) = parent else { break };
        let placed = doc.placements.get(&id).ok_or("Missing frame parent")?;
        structure.update(&id.pid().0.to_le_bytes());
        structure.update(&placed.definition.pid().0.to_le_bytes());
        structure.update(&placed.frame_unit().to_metres().to_le_bytes());
        parent = placed
            .mount
            .as_ref()
            .map_or(placed.parent, |m| m.attached.then_some(m.support));
    }
    let mut held = top.definition;
    for child in &occurrence.path {
        held = doc.definitions[&held].slots[child].definition;
        structure.update(&held.pid().0.to_le_bytes());
    }
    if let Some(behavior) = doc.behavior(occurrence) {
        structure.update(&behavior.revision.pid().0.to_le_bytes());
    }
    if occurrence.path.is_empty() {
        if let Some(m) = top.mount {
            structure.update(&m.support.pid().0.to_le_bytes());
            structure.update(&m.face.0.to_le_bytes());
            structure.update(&m.revision.to_le_bytes());
            structure.update(&[u8::from(m.attached)]);
            for x in m.chart.origin.into_iter().chain(m.chart.u).chain(m.chart.v) {
                structure.update(&x.to_le_bytes());
            }
        }
        for relation in &top.relations {
            structure.update(&relation.with.pid().0.to_le_bytes());
            structure.update(relation.name.as_bytes());
            structure.update(&[relation.motion as u8]);
            structure.update(&lince_journal::codec::encode(&relation.base));
            let mut port = relation.port;
            if top
                .shape
                .as_ref()
                .is_some_and(|s| s.anchors.iter().any(|a| a.relation == relation.name))
            {
                // The selected face is the semantic anchor. Its solved
                // position follows ordinary dimensional changes.
                port.at = doc::Pose::IDENTITY.at;
                port.typed = [None; 3];
            }
            structure.update(&lince_journal::codec::encode(&port));
        }
        if let Some(shape) = &top.shape {
            for anchor in &shape.anchors {
                structure.update(anchor.relation.as_bytes());
                structure.update(&anchor.face.to_le_bytes());
            }
        }
    }
    let name = &doc
        .definitions
        .get(&resolved.definition)
        .ok_or("Missing selected definition")?
        .name;
    Ok(label(name))
}

impl Scene {
    /// Resolve selections in the order the host offered them. Every writable
    /// column doubles as a reading so demonstrations can be captured directly.
    pub fn new(store: &ModelStore, selections: &[Selection]) -> Result<Self, String> {
        let doc = store.document();
        if selections.is_empty() || selections.len() > MAX_TARGETS {
            return Err(format!("Choose 1 to {MAX_TARGETS} occurrences"));
        }
        let mut seen = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut targets = Vec::with_capacity(selections.len());
        let mut writable = Vec::new();
        let mut readings = Vec::new();
        let mut identity = blake3::Hasher::new();
        identity.update(&doc.id.pid().0.to_le_bytes());
        let mut structure = blake3::Hasher::new();
        structure.update(b"lince-scene-controls/1");
        for (index, selection) in selections.iter().enumerate() {
            let at = &selection.occurrence;
            if !seen.insert(at) {
                return Err("Choose each occurrence only once".into());
            }
            let name = identify(doc, selection, &mut identity, &mut structure)?;
            let mut prefix = name.clone();
            while !names.insert(prefix.clone()) {
                prefix = format!("{prefix}.{}", index + 1);
            }
            let mut target = Target {
                selection: selection.clone(),
                ports: Vec::new(),
                unit: if at.path.is_empty() {
                    doc.pose_unit(at.placement).to_metres()
                } else {
                    1.0
                },
            };
            fields::describe(doc, &target, &prefix, |property, channel, write| {
                if write && selection.writable {
                    writable.push((index, property, channel));
                } else {
                    readings.push((index, property, channel));
                }
            })?;
            if writable.len() + readings.len() > MAX_CHANNELS {
                return Err(
                    "This selection exceeds 4096 readings. Select fewer occurrences.".into(),
                );
            }
            target.ports.reserve(writable.len().min(16) + 10);
            targets.push(target);
        }
        let outputs = writable
            .iter()
            .map(|(_, _, channel)| channel.clone())
            .collect::<Vec<_>>();
        let mut inputs = Vec::with_capacity(writable.len() + readings.len());
        for (target, property, channel) in writable.into_iter().chain(readings) {
            targets[target].ports.push((inputs.len(), property));
            inputs.push(channel);
        }
        structure.update(identity.finalize().as_bytes());
        structure.update(&serde_json::to_vec(&inputs).map_err(|e| e.to_string())?);
        structure.update(&(outputs.len() as u64).to_le_bytes());
        let schema = Schema {
            identity: format!("lince.scene.{}", identity.finalize().to_hex()),
            revision: u64::from_le_bytes(structure.finalize().as_bytes()[..8].try_into().unwrap())
                .max(1),
            inputs,
            outputs,
        };
        schema.validate()?;
        let mut values = vec![0.; schema.inputs.len()];
        fields::sense(doc, &targets, &schema.inputs, &mut values)?;
        Ok(Self {
            base: store.revision(),
            seen: store.seen(),
            edits: 0,
            document: doc.clone(),
            targets,
            schema,
            scratch: vec![0.; values.len()],
            constraint: |_| Ok(()),
            values,
        })
    }

    /// Additional native constraints are checked against the final joint
    /// command, before the private state can become a training observation.
    pub fn constrained(mut self, validate: fn(&Document) -> Result<(), String>) -> Self {
        self.constraint = validate;
        self
    }

    pub fn current(&self, store: &ModelStore) -> bool {
        self.base == store.revision()
            && self.seen == store.seen()
            && self.document.id == store.document().id
    }

    pub fn matches(&self, selections: &[Selection]) -> bool {
        self.targets.len() == selections.len()
            && self
                .targets
                .iter()
                .zip(selections)
                .all(|(t, s)| &t.selection == s)
    }

    /// This is the private candidate. It cannot be edited through the view.
    pub fn preview(&self) -> &Document {
        &self.document
    }

    pub fn channels(&self) -> &Schema {
        &self.schema
    }
    pub fn observations(&self) -> &[f64] {
        &self.values
    }
    pub fn targets(&self) -> &[f64] {
        &self.values[..self.schema.outputs.len()]
    }
}

impl Feature for Scene {
    fn schema(&self) -> Result<Schema, String> {
        Ok(self.schema.clone())
    }

    fn identity(&self) -> Option<&str> {
        Some(&self.schema.identity)
    }

    fn stamp(&self) -> Option<u64> {
        Some(self.schema.revision)
    }

    fn read(&self, index: usize) -> Option<f64> {
        self.values.get(index).copied()
    }

    fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
        self.stage(commands)
    }

    fn release(&mut self) -> Result<(), String> {
        // A design edit has no ongoing drive to withdraw. The private result
        // stays reviewable after expiry, and ordinary writes remain possible.
        Ok(())
    }
}
