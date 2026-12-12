//! Authored changes for a selected document. The local owner supplies the
//! document and slots. Requests use only portable, selection-scoped IDs.
use super::*;
use crate::geist::site::{
    project::{Geometry, Operation},
    survey::to_site,
};
use lince_scene::doc::{Writer, relation};
use lince_world::exact_finish;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Finish {
    Block {
        size: [f64; 3],
    },
    Sweep {
        length: f64,
    },
    Fillet {
        radius: f64,
    },
    Chamfer {
        distance: f64,
    },
    Shell {
        thickness: f64,
    },
    Pattern {
        count: u32,
        pitch: f64,
        diameter: f64,
    },
}

impl From<Finish> for Feature {
    fn from(value: Finish) -> Self {
        match value {
            Finish::Block { size } => Self::Block { size },
            Finish::Sweep { length } => Self::Sweep { length },
            Finish::Fillet { radius } => Self::Fillet { radius },
            Finish::Chamfer { distance } => Self::Chamfer { distance },
            Finish::Shell { thickness } => Self::Shell { thickness },
            Finish::Pattern {
                count,
                pitch,
                diameter,
            } => Self::Pattern {
                count,
                pitch,
                diameter,
            },
        }
    }
}
impl From<Feature> for Finish {
    fn from(value: Feature) -> Self {
        match value {
            Feature::Block { size } => Self::Block { size },
            Feature::Sweep { length } => Self::Sweep { length },
            Feature::Fillet { radius } => Self::Fillet { radius },
            Feature::Chamfer { distance } => Self::Chamfer { distance },
            Feature::Shell { thickness } => Self::Shell { thickness },
            Feature::Pattern {
                count,
                pitch,
                diameter,
            } => Self::Pattern {
                count,
                pitch,
                diameter,
            },
        }
    }
}

/// Values use the native frame's units, angles in radians, except explicitly
/// labelled degrees. Shape anchors and joint writers belong to the document.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DesignCommand {
    Constrain {
        part: u64,
        parent: u64,
        name: String,
        motion: String,
        port: [f64; 3],
        base: [f64; 3],
        port_degrees: Option<[f64; 3]>,
        base_degrees: Option<[f64; 3]>,
        limits: Option<[f64; 2]>,
        value: f64,
    },
    Unconstrain {
        part: u64,
        name: String,
    },
    Pose {
        part: u64,
        local: [f64; 3],
        rotation_xyzw: [f64; 4],
    },
    Joint {
        part: u64,
        name: String,
        value: f64,
    },
    Mount {
        part: u64,
        offset_m: f64,
        turn_degrees: f64,
    },
    Shape {
        part: u64,
        features: Vec<Finish>,
    },
}

fn content(placement: &Placement, frame: Pose) -> Result<Option<[[f64; 3]; 2]>, String> {
    let Some(shape) = &placement.shape else {
        return Ok(None);
    };
    let solid = exact_finish::evaluate(&shape.features).map_err(|e| e.to_string())?;
    let [x, y, h] = solid.size;
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for mask in 0..8 {
        let v = [
            if mask & 1 == 0 {
                (solid.swept - x) * 0.5
            } else {
                (solid.swept + x) * 0.5
            },
            if mask & 2 == 0 { -y * 0.5 } else { y * 0.5 },
            if mask & 4 == 0 { 0. } else { h },
        ];
        let point = to_site(frame.apply(v), [0.; 3]);
        for i in 0..3 {
            low[i] = low[i].min(point[i]);
            high[i] = high[i].max(point[i]);
        }
    }
    Ok(Some([
        [0, 1, 2].map(|i| (low[i] + high[i]) * 0.5),
        [0, 1, 2].map(|i| high[i] - low[i]),
    ]))
}

fn update(part: &mut Part, doc: &Document, key: &Occurrence) -> Result<Pose, String> {
    let frame = doc.resolve(key).map_err(|e| e.to_string())?.pose;
    part.centre_m = to_site(frame.metres(), [0.; 3]);
    if key.path.is_empty()
        && let Some([at, size]) = content(&doc.placements[&key.placement], frame)?
    {
        part.centre_m = at;
        part.extent_m = size;
    }
    Ok(frame)
}

fn command(
    doc: &Document,
    key: &Occurrence,
    action: &DesignCommand,
    selection: &Selection,
) -> Result<Vec<DocOp>, String> {
    let slot = key.placement;
    let placement = doc.placements.get(&slot).ok_or("No such placement")?;
    if !key.path.is_empty() && !matches!(action, DesignCommand::Pose { .. }) {
        return Err("Edit the assembly placement to change its own native features".into());
    }
    if key.path.is_empty()
        && placement
            .relations
            .iter()
            .any(|r| r.writer != Writer::Author)
    {
        return Err("Release the active rig or dynamics writer first".into());
    }
    match action {
        DesignCommand::Constrain {
            parent,
            name,
            motion,
            port,
            base,
            port_degrees,
            base_degrees,
            limits,
            value,
            ..
        } => {
            if placement.mount.is_some() || !super::super::label(name) {
                return Err("Select an unmounted part and a valid relation name".into());
            }
            let support = selection
                .occurrence(*parent)
                .filter(|k| k.path.is_empty())
                .ok_or("Choose a captured support")?
                .placement;
            let kind = doc::Motion::ALL
                .into_iter()
                .find(|m| m.name() == motion.as_str())
                .ok_or("Unknown native motion")?;
            let make = |v: [f64; 3], turn: Option<[f64; 3]>| {
                Pose::at(v.map(Coordinate::binary))
                    .turned_to(doc::from_degrees(turn.unwrap_or([0.; 3])))
            };
            let mut joint = relation::relation(
                name,
                support,
                kind,
                make(*port, *port_degrees),
                make(*base, *base_degrees),
            );
            joint.limits = limits.map(|[lower, upper]| doc::Limits { lower, upper });
            joint.value = *value;
            let mut staged = doc.clone();
            let mut ops = Vec::new();
            if placement.parent != Some(support) {
                if !placement.relations.is_empty() {
                    return Err("Release existing relations before changing the support".into());
                }
                let parent = DocOp::Reparent {
                    slot,
                    from: placement.parent,
                    to: Some(support),
                };
                parent.apply(&mut staged).map_err(|e| e.to_string())?;
                ops.push(parent);
            }
            ops.extend(relation::add(&staged, slot, joint).map_err(|d| d.describe(&staged))?);
            Ok(ops)
        }
        DesignCommand::Unconstrain { name, .. } => {
            if placement
                .shape
                .as_ref()
                .is_some_and(|s| s.anchors.iter().any(|a| &*a.relation == name.as_str()))
            {
                return Err("Repair the dependent face anchor before removing its relation".into());
            }
            let mut to = placement.relations.clone();
            let i = to
                .iter()
                .position(|r| &*r.name == name.as_str())
                .ok_or("Unknown relation")?;
            to.remove(i);
            if to.is_empty() {
                Ok(vec![DocOp::Relate {
                    slot,
                    from: placement.relations.clone(),
                    to,
                }])
            } else {
                relation::edit(doc, slot, to, None).map_err(|d| d.describe(doc))
            }
        }
        DesignCommand::Pose {
            local,
            rotation_xyzw,
            ..
        } => {
            if key.path.is_empty() && (placement.mount.is_some() || !placement.relations.is_empty())
            {
                return Err("Drive this placement with its mount or relation".into());
            }
            let length = rotation_xyzw.iter().map(|v| v * v).sum::<f64>();
            if !(0.999_999..=1.000_001).contains(&length) || local.iter().any(|a| !a.is_finite()) {
                return Err("Local pose needs a unit quaternion and finite translation".into());
            }
            let from = doc.resolve(key).map_err(|e| e.to_string())?.own;
            let to = from
                .moved_to(local.map(Coordinate::binary))
                .turned_to(*rotation_xyzw);
            Ok(vec![if key.path.is_empty() {
                DocOp::Move { slot, from, to }
            } else {
                DocOp::Override {
                    slot,
                    path: key.path.clone(),
                    from: placement.override_of(&key.path).copied(),
                    to: Some(to),
                }
            }])
        }
        DesignCommand::Joint { name, value, .. } => {
            if !value.is_finite() || name.len() > 256 {
                return Err("Invalid relation input".into());
            }
            relation::pose(doc, slot, name, *value, Writer::Author).map_err(|d| d.describe(doc))
        }
        DesignCommand::Mount {
            offset_m,
            turn_degrees,
            ..
        } => {
            let mut m = placement
                .mount
                .filter(|m| m.attached)
                .ok_or("Choose a resolved mount")?;
            m.offset = *offset_m;
            m.turn = *turn_degrees;
            if !m.valid() {
                return Err("Invalid mount offset or angle".into());
            }
            m.last = doc.mounted_pose(&m).map_err(|e| e.to_string())?;
            Ok(vec![DocOp::Mount {
                slot,
                from: placement.mount,
                to: Some(m),
            }])
        }
        DesignCommand::Shape { features, .. } => {
            if features.len() > doc::finish::MAX_FEATURES
                || placement.wall.is_some()
                || placement.support.is_some()
                || !doc.mounted_on(slot).is_empty()
            {
                return Err(
                    "Resolve support and wall dependencies before replacing this shape".into(),
                );
            }
            let next = Shape {
                features: features.iter().cloned().map(Feature::from).collect(),
                anchors: placement
                    .shape
                    .as_ref()
                    .map(|s| s.anchors.clone())
                    .unwrap_or_default(),
            };
            if !next.valid() {
                return Err("Invalid native shape history".into());
            }
            exact_finish::reshape(doc, slot, next)
                .map(|r| r.ops)
                .map_err(|e| e.to_string())
        }
    }
}

impl Selection {
    /// For an operator already authorized to read the underlying design
    /// history. Never infer geometry from a pose-only remote projection.
    pub fn measure(&mut self, doc: &Document) -> Result<(), String> {
        for (&id, key) in &self.occurrences {
            update(
                self.world
                    .parts
                    .get_mut(&id)
                    .ok_or("Missing selected proxy")?,
                doc,
                key,
            )?;
        }
        self.world.validate()
    }

    fn author(
        &self,
        doc: &Document,
        world: &World,
        actions: &[DesignCommand],
    ) -> Result<(Request, Vec<DocOp>), String> {
        if !(1..=64).contains(&actions.len()) {
            return Err("Choose one to 64 native changes".into());
        }
        let mut next = doc.clone();
        let mut ops = Vec::new();
        let mut touched = BTreeSet::new();
        for action in actions {
            let id = match action {
                DesignCommand::Pose { part, .. }
                | DesignCommand::Constrain { part, .. }
                | DesignCommand::Unconstrain { part, .. }
                | DesignCommand::Shape { part, .. }
                | DesignCommand::Joint { part, .. }
                | DesignCommand::Mount { part, .. } => *part,
            };
            let key = self
                .occurrence(id)
                .ok_or("Select the affected part first")?;
            let p = world
                .parts
                .get(&id)
                .ok_or("Part outside the captured design")?;
            if !matches!(p.origin, Origin::Document { .. }) || p.stock.is_some() {
                return Err("Installed stock or private geometry requires a project edit".into());
            }
            if let DesignCommand::Constrain { parent, .. } = action
                && world
                    .parts
                    .get(parent)
                    .is_none_or(|p| !matches!(p.origin, Origin::Document { .. }))
            {
                return Err("The support must be in the authorized project selection".into());
            }
            let batch = command(&next, key, action, self)?;
            doc::apply_all(&mut next, &batch).map_err(|(_, e)| e.to_string())?;
            touched.insert(id);
            ops.extend(batch);
        }
        next.validate().map_err(|e| e.to_string())?;
        let mut edit = Geometry::default();
        let mut permitted = BTreeSet::new();
        for (&id, p) in &world.parts {
            if !matches!(p.origin, Origin::Document { .. }) {
                continue;
            }
            let key = self
                .occurrence(id)
                .ok_or("Include the whole active design selection")?;
            if key.path.is_empty() {
                permitted.insert(key.placement);
            }
            let mut replacement = p.clone();
            let before = doc.resolve(key).map_err(|e| e.to_string())?.pose;
            let after = update(&mut replacement, &next, key)?;
            if before == after && !touched.contains(&id) {
                continue;
            }
            if p.stock.is_some() {
                return Err("Replan the affected installed stock".into());
            }
            replacement.revision = p.revision.checked_add(1).ok_or("Revision overflow")?;
            edit.remove.insert(id, p.revision);
            edit.put.push(replacement);
        }
        // A joint can carry placements outside the edited slot. Do not
        // silently move an unselected child outside this review.
        for &slot in doc.placements.keys() {
            if !permitted.contains(&slot)
                && doc.frame(slot).map_err(|e| e.to_string())?
                    != next.frame(slot).map_err(|e| e.to_string())?
            {
                return Err("Include the dependent placements in the selected bounds".into());
            }
        }
        Ok((
            Request::new(world.clone(), vec![Operation::Edit(edit)]),
            ops,
        ))
    }

    /// Derive the private projections from the actual solver result, then
    /// return a sealed preview and its exact single journal transaction.
    pub fn revise<S: Storage, C: Chunks>(
        &self,
        launcher: &Launcher,
        cancel: &Cancel,
        store: &ModelStore<S, C>,
        branch: &Branch<'_>,
        name: String,
        parent: Option<Digest>,
        actor: Digest,
        transaction: Digest,
        world: &World,
        actions: &[DesignCommand],
    ) -> Result<(Verified, NativeReview), String> {
        self.moves(store, world, world)?;
        let joined = parent
            .map(|id| branch.manifest(id))
            .transpose()?
            .is_some_and(|m| m.products.contains_key(&Product::Native));
        if let Some(id) = parent
            && joined
            && branch.product(id, Product::Native)? != store.document().id.pid().0.to_le_bytes()
        {
            return Err("Select the original design journal".into());
        }
        if !joined && world.parts.values().any(|p|!matches!(&p.origin,Origin::Document{revision,..}if *revision==store.revision().0)){
            return Err("Start from the current captured document".into());
        }
        let (input, ops) = self.author(store.document(), world, actions)?;
        let result = Verified::preview(launcher, cancel, name, parent, input)?;
        let mut proposal = result.proposal(branch, actor, transaction)?;
        proposal.products.insert(
            Product::Native,
            store.document().id.pid().0.to_le_bytes().to_vec(),
        );
        let review = NativeReview::create(proposal, store, ops)?;
        Ok((result, review))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_constraints_and_shape_history_use_their_own_solvers() {
        let (doc, ids) = exact_finish::finished_mechanism();
        let mut selected = Selection {
            world: World::empty("arm", "m", 1),
            occurrences: BTreeMap::new(),
            seen: 0,
        };
        for (id, slot) in [(1, ids.base), (2, ids.arm), (3, ids.carriage)] {
            selected.occurrences.insert(id, Occurrence::top(slot));
            let mut p = Part::proxy(id, "part", [0.; 3], [0.05; 3]);
            p.origin = Origin::Document {
                revision: [1; 32],
                occurrence: [id as u8; 32],
            };
            selected.world.parts.insert(id, p);
        }
        selected.measure(&doc).unwrap();
        let joint = |value| DesignCommand::Joint {
            part: 2,
            name: "Shoulder".into(),
            value,
        };
        assert!(
            selected
                .author(&doc, &selected.world, &[joint(4.)])
                .is_err()
        );
        let shape = DesignCommand::Shape {
            part: 2,
            features: vec![
                Finish::Block {
                    size: [0.4, 0.05, 0.03],
                },
                Finish::Fillet { radius: 0.003 },
            ],
        };
        let (plan, ops) = selected
            .author(&doc, &selected.world, &[shape, joint(0.5)])
            .unwrap();
        let projected = execute(plan, || false).unwrap();
        assert_eq!(projected.world.parts[&2].revision, 2);
        let mut next = doc.clone();
        doc::apply_all(&mut next, &ops).unwrap();
        assert_eq!(next.placements[&ids.arm].relations[0].value, 0.5);
        doc::apply_all(&mut next, &doc::inverses(&ops)).unwrap();
        assert_eq!(next, doc);
    }
}
