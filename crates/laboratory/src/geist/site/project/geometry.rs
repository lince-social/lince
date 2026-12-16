use super::{Change, Digest, MAX_PARTS, World, digest, label};
use crate::geist::site::{
    context::SceneCapture,
    survey::{Override, Scenario, to_site},
};
use lince_journal::{
    Storage,
    model::{Chunks, ModelStore, generation::{Candidate, Generated}, query::Server},
};
use lince_scene::doc::Occurrence;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn identity(source: &impl Serialize) -> Result<u64, String> {
    let h = digest(source)?;
    Ok(u64::from_le_bytes(h[..8].try_into().map_err(|_| "incomplete digest")?).max(1))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Origin {
    Authored,
    Generated {
        recipe: Digest,
        step: usize,
    },
    Document {
        revision: Digest,
        occurrence: Digest,
    },
    Observation {
        camera: String,
        subject: u64,
    },
    Plan {
        brief: Digest,
        element: u64,
    },
}

/// Hypotheses can be compared or overridden without becoming measurements.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hypothesis {
    pub label: String,
    pub model: Digest,
    pub distinguishing_measurement: String,
    /// Reference to evidence. An untrusted scenario cannot verify itself
    /// by supplying a digest. Its owner resolves the referenced receipt.
    pub verified_by: Option<Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceEvidence {
    pub camera: String,
    pub subject: u64,
    pub capture: Digest,
    pub last_seen: Digest,
    pub calibration: u64,
    pub fidelity: super::Fidelity,
    pub visible: bool,
    pub masked: bool,
    /// A moved proxy does not reveal what was behind the original shell.
    pub background_unknown: bool,
}

/// Only the observed shell and counted mass are available to the worker.
/// Possible mechanisms stay separate from those measurements.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inspection {
    pub part: u64,
    pub revision: u64,
    pub source: Option<SourceEvidence>,
    /// Use the same lot identity with InspectLot for both source and
    /// destination history, including when the original shell is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<StockRef>,
    pub inertia_kg_m2: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_g: Option<u64>,
    /// Proxy weight at standard gravity, independent of a scene's chosen field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard_weight_n: Option<f64>,
    pub hypotheses: Vec<Hypothesis>,
    pub questions: Vec<String>,
}

impl Inspection {
    /// A caller with access to independent measurements can resolve a
    /// unique mechanism for the selected revision. A label is never proof.
    pub fn verified_model(
        &self,
        verify: impl Fn(&Self, Digest, Digest) -> bool,
    ) -> Result<Option<Digest>, String> {
        let mut accepted = None;
        for h in &self.hypotheses {
            if h.verified_by
                .is_some_and(|proof| verify(self, h.model, proof))
            {
                if accepted.is_some_and(|model| model != h.model) {
                    return Err("conflicting interior evidence".into());
                }
                accepted = Some(h.model);
            }
        }
        Ok(accepted)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StockRef {
    pub lot: u64,
    pub location: u64,
}

/// Centers and extents are in the world frame (east, north, elevation).
/// The hierarchy is compositional. Reparenting does not move a child.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: u64,
    pub revision: u64,
    pub name: String,
    pub centre_m: [f64; 3],
    pub extent_m: [f64; 3],
    pub parent: Option<u64>,
    pub origin: Origin,
    pub stock: Option<StockRef>,
    pub behavior: Option<Digest>,
    pub hypotheses: Vec<Hypothesis>,
}

impl Part {
    pub fn proxy(id: u64, name: impl Into<String>, centre_m: [f64; 3], extent_m: [f64; 3]) -> Self {
        Self {
            id,
            revision: 1,
            name: name.into(),
            centre_m,
            extent_m,
            parent: None,
            origin: Origin::Authored,
            stock: None,
            behavior: None,
            hypotheses: Vec::new(),
        }
    }

    pub fn bounds(&self) -> [[f64; 3]; 2] {
        [-0.5, 0.5]
            .map(|sign| [0, 1, 2].map(|axis| self.centre_m[axis] + sign * self.extent_m[axis]))
    }

    pub fn intersects(&self, bounds: [[f64; 3]; 2]) -> bool {
        let own = self.bounds();
        (0..3).all(|i| own[0][i] < bounds[1][i] && own[1][i] > bounds[0][i])
    }

    /// Principal moments of the axis-aligned box proxy, in kg m².
    /// A shape or a hypothesis alone cannot supply measured mass.
    pub fn inertia(&self, world: &World) -> Result<Option<[f64; 3]>, String> {
        let Some(reference) = self.stock else {
            return Ok(None);
        };
        let lot = world
            .ledger
            .as_ref()
            .and_then(|l| l.lot(reference.lot))
            .filter(|l| l.at == reference.location)
            .ok_or("missing source lot")?;
        let k = lot.mass()? as f64 / 12_000.;
        let [x, y, z] = self.extent_m.map(|n| n * n);
        Ok(Some([k * (y + z), k * (x + z), k * (x + y)]))
    }
}

/// One guarded replacement handles add, move, split, merge, deletion and
/// manual repair. Existing parts to replace must occur in the read set.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Geometry {
    pub remove: BTreeMap<u64, u64>,
    pub put: Vec<Part>,
}

impl Geometry {
    pub fn place(part: Part) -> Self {
        Self {
            remove: BTreeMap::new(),
            put: vec![part],
        }
    }

    pub fn revise(part: &Part, update: impl FnOnce(&mut Part)) -> Result<Self, String> {
        let mut next = part.clone();
        update(&mut next);
        if next.id != part.id {
            return Err("cannot rename a part identity".into());
        }
        next.revision = part
            .revision
            .checked_add(1)
            .ok_or("part revision overflow")?;
        Ok(Self {
            remove: BTreeMap::from([(part.id, part.revision)]),
            put: vec![next],
        })
    }

    /// Import the native scene generator's validated recipe without
    /// promoting its guessed dimensions into measured inventory.
    pub fn generated(candidate: &Candidate, origin_m: [f64; 3]) -> Result<Self, String> {
        let recipe = candidate.recipe_revision.0;
        Self::generated_parts(&candidate.objects, recipe, recipe, |at| to_site(at, origin_m))
    }

    /// A project may keep the same placement keys across recipe revisions.
    pub(super) fn generated_parts(
        objects: &[Generated],
        scope: Digest,
        recipe: Digest,
        coordinates: impl Fn([f64; 3]) -> [f64; 3],
    ) -> Result<Self, String> {
        let mut keys = BTreeMap::new();
        let mut edit = Self::default();
        for object in objects {
            let key = object.key.to_string();
            let id = identity(&("generated", scope, &key))?;
            if keys.insert(key, id).is_some() {
                return Err("duplicate generated key".into());
            }
            let mut at = coordinates(object.at.map(|c| c.metres));
            let [x, y, z] = object.size;
            at[2] += y * 0.5;
            let mut part = Part::proxy(id, object.name.to_string(), at, [x, z, y]);
            part.origin = Origin::Generated {
                recipe,
                step: object.provenance.step,
            };
            if let Some(parent) = &object.on {
                part.parent = Some(
                    *keys
                        .get(&parent.to_string())
                        .ok_or("missing generated support")?,
                );
            }
            edit.put.push(part);
        }
        Ok(edit)
    }
}

/// Kept beside the projection at the owner. Never send occurrence identities
/// or unauthorized neighbors to a provider to recover a pose.
pub struct Selection {
    pub world: World,
    pub(super) occurrences: BTreeMap<u64, Occurrence>,
    pub(super) seen: u64,
}

impl Selection {
    pub fn occurrence(&self, part: u64) -> Option<&Occurrence> {
        self.occurrences.get(&part)
    }
}

impl SceneCapture {
    /// A host can refine estimated extents before invoking the same project
    /// as it would for manually authored parts. The captured read, grant and
    /// document revision must still match at publication.
    pub fn project<S: Storage, C: Chunks>(
        &self,
        store: &ModelStore<S, C>,
        server: &Server,
        principal: &str,
        task: Digest,
        extent: impl Fn(&Occurrence) -> Option<[f64; 3]>,
    ) -> Result<Selection, String> {
        let centres = self.centres(store, server, principal, task)?;
        if centres.len() > MAX_PARTS {
            return Err("narrow the selection or page by region".into());
        }
        let mut world = World::empty(
            format!("selection/{}", blake3::Hash::from_bytes(task)),
            "east north up metres",
            self.read.epoch,
        );
        let mut occurrences = BTreeMap::new();
        for (key, at) in centres {
            let slot = key.placement.pid().0.to_le_bytes();
            let path: Vec<_> = key.path.iter().map(|s| s.pid().0.to_le_bytes()).collect();
            let occurrence = digest(&(slot, path))?;
            let id = identity(&("occurrence", occurrence))?;
            let mut part = Part::proxy(
                id,
                format!("Selection {id}"),
                to_site(at, [0.; 3]),
                extent(&key).ok_or("supply an explicit footprint or proxy size")?,
            );
            part.origin = Origin::Document {
                revision: store.revision().0,
                occurrence,
            };
            if world.parts.insert(id, part).is_some() {
                return Err("occurrence identity collision".into());
            }
            occurrences.insert(id, key);
        }
        world.validate()?;
        Ok(Selection {
            world,
            occurrences,
            seen: store.seen(),
        })
    }
}

impl World {
    pub fn inspect_part(&self, id: u64) -> Result<Inspection, String> {
        let part = self.parts.get(&id).ok_or("missing selected part")?;
        let source = if let Origin::Observation { camera, subject } = &part.origin {
            let layer = self.observations.get(camera).ok_or("missing observation")?;
            let track = layer.tracks.get(subject).ok_or("missing subject")?;
            Some(SourceEvidence {
                camera: camera.clone(),
                subject: *subject,
                capture: layer.pin.digest,
                last_seen: track.last_seen,
                calibration: layer.pin.calibration,
                fidelity: track.fidelity,
                visible: track.visible,
                masked: track.visible && track.promoted,
                background_unknown: !track.visible
                    || part.centre_m != track.at_m
                    || part.extent_m != track.extent_m,
            })
        } else {
            None
        };
        let questions = part
            .hypotheses
            .iter()
            .map(|h| h.distinguishing_measurement.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mass_g = part.stock.and_then(|s| self.ledger.as_ref()?.lot(s.lot))
            .map(|lot| lot.mass()).transpose()?;
        Ok(Inspection {
            part: id,
            revision: part.revision,
            source,
            stock: part.stock,
            inertia_kg_m2: part.inertia(self)?,
            mass_g,
            standard_weight_n: mass_g.map(|g| g as f64 * 0.00980665),
            hypotheses: part.hypotheses.clone(),
            questions,
        })
    }

    pub(super) fn validate_parts(&self) -> Result<(), String> {
        let mut installed = BTreeSet::new();
        let mut observed = BTreeSet::new();
        for (&id, part) in &self.parts {
            if !label(&part.name)
                || part.id != id
                || id == 0
                || self.retired.contains(&id)
                || part.revision == 0
                || part.behavior == Some([0; 32])
                || !part.centre_m.iter().all(|v| (-1e9..=1e9).contains(v))
                || !part.extent_m.iter().all(|v| (1e-9..=1e7).contains(v))
                || part.hypotheses.len() > 32
                || part.hypotheses.iter().any(|h| {
                    !label(&h.label)
                        || !label(&h.distinguishing_measurement)
                        || h.model == [0; 32]
                        || h.verified_by == Some([0; 32])
                })
            {
                return Err("invalid part, dimensions, binding or evidence".into());
            }
            let mut at = part.parent;
            for _ in 0..64 {
                let Some(key) = at else { break };
                at = self.parts.get(&key).ok_or("missing parent")?.parent;
            }
            if at.is_some() {
                return Err("cyclic or excessively deep assembly".into());
            }
            if let Some(reference) = part.stock {
                if !installed.insert(reference.lot) {
                    return Err("installed stock cannot be counted twice".into());
                }
                let lot = self
                    .ledger
                    .as_ref()
                    .and_then(|l| l.lot(reference.lot))
                    .filter(|l| l.at == reference.location)
                    .ok_or("missing installed stock")?;
                self.measured_volume(lot, part.extent_m.iter().product())?;
            }
            if let Origin::Observation { camera, subject } = &part.origin
                && (!observed.insert((camera, subject))
                    || self
                        .observations
                        .get(camera)
                        .and_then(|l| l.tracks.get(subject))
                        .is_none_or(|t| !t.promoted))
            {
                return Err("part refers to a duplicate or unavailable source".into());
            }
        }
        Ok(())
    }

    pub(super) fn edit(
        &mut self,
        edit: Geometry,
        change: Option<&Change>,
    ) -> Result<Vec<u64>, String> {
        if edit.remove.len() > MAX_PARTS
            || edit.put.len() > MAX_PARTS
            || (change.is_none() && edit.remove.is_empty() && edit.put.is_empty())
        {
            return Err("invalid geometry change size".into());
        }
        let mut touched = BTreeSet::new();
        let mut previous = BTreeMap::new();
        self.release_affected(|p| edit.remove.contains_key(&p.id))?;
        for (&id, &revision) in &edit.remove {
            let part = self
                .parts
                .remove(&id)
                .filter(|p| p.revision == revision)
                .ok_or("stale part")?;
            previous.insert(id, part);
            touched.insert(id);
        }
        for part in edit.put {
            let key = part.id;
            let old = previous.get(&key);
            let expected = old.map_or(1, |p| p.revision.saturating_add(1));
            if part.revision != expected
                || old.is_some_and(|p| p.revision == u64::MAX)
                || self.parts.contains_key(&key)
                || self.retired.contains(&key)
            {
                return Err("invalid or stale part replacement".into());
            }
            // Only promotion can claim a source membership. A geometry
            // edit cannot recreate a harvested tree under a fresh part ID.
            if old.is_none_or(|p| p.origin != part.origin)
                && (matches!(&part.origin, Origin::Observation { .. })
                    || old.is_some_and(|p| matches!(&p.origin, Origin::Observation { .. })))
            {
                return Err("Promote the current observation before editing it".into());
            }
            if let Some(reference) = part.stock
                && old.and_then(|p| p.stock) != Some(reference)
                && change.is_none_or(|c| !c.outputs.iter().any(|p| p.lot.id == reference.lot))
            {
                return Err("installation requires a reserved stock posting".into());
            }
            if let Some(p) = old
                && p.stock.is_some()
                && p.extent_m != part.extent_m
                && change.is_none_or(|c| {
                    !c.inputs
                        .iter()
                        .any(|input| Some(input.lot) == p.stock.map(|r| r.lot))
                })
            {
                return Err("resizing installed stock requires a material posting".into());
            }
            touched.insert(key);
            self.parts.insert(key, part);
        }
        for (id, old) in previous {
            let next = self.parts.get(&id);
            if next.is_none() {
                self.retired.insert(id);
            }
            if let Some(reference) = old.stock
                && next.and_then(|p| p.stock) != Some(reference)
                && change.is_none_or(|c| !c.inputs.iter().any(|v| v.lot == reference.lot))
            {
                return Err("salvage requires an inventory destination".into());
            }
        }
        if self.parts.len() > MAX_PARTS || self.retired.len() > MAX_PARTS * 4 {
            return Err("project part limit".into());
        }
        self.validate_parts()?;
        Ok(touched.into_iter().collect())
    }

    /// Picking, collision and visibility all use the same branch and part set.
    pub fn contacts(&self, bounds: [[f64; 3]; 2]) -> impl Iterator<Item = &Part> {
        self.parts.values().filter(move |p| p.intersects(bounds))
    }

    /// Rebuild per-stream draw masks from the reconciled source memberships.
    /// Hidden tracks remain hidden when a scenario consumes their material.
    pub fn mask(&self, camera: &str) -> Result<Scenario, String> {
        let layer = self.observations.get(camera).ok_or("camera unavailable")?;
        let mut masks = Scenario::new(&layer.pin);
        for (&id, t) in &layer.tracks {
            if !t.promoted || !t.visible {
                continue;
            }
            masks.replace(
                &layer.pin,
                Override {
                    occurrence: id,
                    at_m: t.at_m,
                    extent_m: t.extent_m,
                    suppressed: t.primitives.clone(),
                    removed: true,
                },
            )?;
        }
        Ok(masks)
    }
}
