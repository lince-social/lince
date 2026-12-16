//! Project the specialized timber solver back into the ordinary project
//! editor. Retain individual tree masks, panel and member stock, step timing
//! and the original terrain evidence when promoting a branch.
use super::{
    Digest, Fidelity, Layer, Operation, Origin, Part, Request, StockRef, Terrain, Track, World,
    digest, identity,
};
use crate::geist::site::{self, Plan, Rejection, Study};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod surveyed;
mod installed;
pub use installed::{Installed,Timber};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptionSummary {
    pub choice: Digest,
    pub name: String,
    pub cost_minor: u64,
    pub cut_m3: f64,
    pub garden_hours: f64,
    pub duration_s: u64,
    pub haul_kg_m: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Construction {
    pub source: Digest,
    /// Local timber number → durable object in the surveyed camera layer.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_tracks: BTreeMap<u64, u64>,
    pub alternatives: Vec<OptionSummary>,
    pub frontier: Vec<usize>,
    pub rejected: Vec<Rejection>,
    pub unresolved: Vec<String>,
    pub selected: Option<Box<Plan>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<Revision>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Revision {
    pub prior: Digest,
    pub reuse: site::Reuse,
    pub changed_trees: Vec<u64>,
    pub changed_ground: bool,
    pub effects: Vec<Effect>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Effect {
    pub prior_choice: Digest,
    pub tree: u64,
    pub dependency: site::Impact,
}

impl Request {
    pub fn homestead(owner: impl Into<String>, study: Study) -> Result<Self, String> {
        let world = World::surveyed(owner, &study)?;
        Ok(Self::new(
            world,
            vec![Operation::Build {
                study: Box::new(study),
                select: None,
            }],
        ))
    }
}

impl World {
    pub fn surveyed(owner: impl Into<String>, study: &Study) -> Result<Self, String> {
        study.validate()?;
        let mut world = Self::empty(owner, study.registration.frame.clone(), study.grant);
        let index = |p: &[usize; 2]| p[0] + p[1] * study.size[0];
        world.terrain = Some(Terrain {
            size: study.size,
            origin_m: [0.; 2],
            cell_m: 1.,
            heights_m: study.elevations_m.clone(),
            protected: study.obstacles.iter().map(index).collect(),
            drainage: study.drainage.iter().map(index).collect(),
            max_extra_drain_cells: study.brief.max_extra_drain_cells,
            max_ponding_m: study.brief.max_ponding_m,
        });
        let mut layer = Layer {
            pin: study.capture.clone(),
            tracks: Default::default(),
            stems: None,
        };
        for t in study.trees.iter().filter(|t| t.present) {
            let height = t
                .length_mm
                .map(|l| l as f64 / 1000.)
                .or_else(|| t.profile_m.iter().map(|v| v[0]).reduce(f64::max))
                .unwrap_or(0.01)
                .max(0.01);
            let diameter = t
                .profile_m
                .iter()
                .map(|v| 2. * v[1])
                .reduce(f64::max)
                .unwrap_or(0.01);
            let mut at = t.base_m;
            at[2] += height * 0.5;
            layer.tracks.insert(
                t.id,
                Track {
                    at_m: at,
                    extent_m: [diameter, diameter, height],
                    sigma_m: t.sigma_m,
                    name: "tree".into(),
                    last_seen: study.capture.digest,
                    visible: !t.primitives.is_empty(),
                    promoted: false,
                    primitives: t.primitives.clone(),
                    fidelity: Fidelity::Inferred,
                },
            );
        }
        world
            .observations
            .insert(study.capture.camera.clone(), layer);
        world.validate()?;
        Ok(world)
    }

    pub(super) fn build(
        &mut self,
        prior: Option<&Study>,
        study: &Study,
        select: Option<Digest>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Construction, String> {
        let source_tracks = self.track_bindings(study)?;
        let mut planner = site::Planner::default();
        let mut revision = if let Some(old) = prior {
            if old.grant != study.grant || old.registration.frame != study.registration.frame
                || old.capture.camera != study.capture.camera
            {
                return Err("Compare revisions within one authorized survey frame".into());
            }
            let previous = planner.run(old, stop)?;
            let tree_index = |s: &Study| {
                s.trees.iter().map(|t| Ok((t.id, digest(t)?)))
                    .collect::<Result<std::collections::BTreeMap<_, _>, String>>()
            };
            let old_trees = tree_index(old)?;
            let trees = tree_index(study)?;
            let mut changed_trees = old_trees.keys().chain(trees.keys()).copied()
                .filter(|id| old_trees.get(id) != trees.get(id)).collect::<Vec<_>>();
            changed_trees.sort_unstable();
            changed_trees.dedup();
            let mut effects = vec![];
            for plan in &previous.alternatives {
                let choice = digest(&(previous.source, plan))?;
                for &tree in &changed_trees {
                    if let Some(dependency) = plan.revised_impact(tree, old, study) {
                        effects.push(Effect {
                            prior_choice: choice, tree, dependency,
                        });
                    }
                }
            }
            Some(Revision {
                prior: previous.source, reuse: Default::default(), changed_trees, effects,
                changed_ground: old.size != study.size || old.elevations_m != study.elevations_m
                    || old.drainage != study.drainage || old.obstacles != study.obstacles
                    || old.pile != study.pile || old.topsoil_mm != study.topsoil_mm
                    || digest(&(old.density, old.soil_errors))?
                        != digest(&(study.density, study.soil_errors))?,
            })
        } else { None };
        let r = planner.run(study, stop)?;
        if let Some(edit) = &mut revision {
            edit.reuse = planner.reuse();
        }
        let mut result = Construction {
            source: r.source,
            source_tracks,
            alternatives: Vec::new(),
            frontier: r.frontier,
            rejected: r.rejected,
            unresolved: r.unresolved,
            selected: None,
            revision,
        };
        for plan in r.alternatives {
            let choice = digest(&(r.source, &plan))?;
            result.alternatives.push(OptionSummary {
                choice,
                name: plan.name.clone(),
                cost_minor: plan.cost_minor,
                cut_m3: plan.cut_m3,
                garden_hours: plan.garden_hours,
                duration_s: plan.duration_s,
                haul_kg_m: plan.haul_kg_m,
            });
            if Some(choice) == select {
                result.selected = Some(Box::new(plan));
            }
        }
        if select.is_none() {
            return Ok(result);
        }
        let plan = result
            .selected
            .as_ref()
            .ok_or("stale construction choice")?;
        // A promoted standing proxy is consumed exactly once. Protect
        // edited or material-bearing proxies in track_bindings.
        let used: std::collections::BTreeSet<_> = plan.reservations.keys()
            .map(|tree| result.source_tracks.get(tree).copied().ok_or("Missing source tree"))
            .collect::<Result<_, _>>()?;
        let remove = self.parts.iter().filter_map(|(&id, part)| match &part.origin {
            Origin::Observation { camera, subject } if *camera == study.capture.camera
                && used.contains(subject) => Some((id, part.revision)),
            _ => None,
        }).collect::<BTreeMap<_, _>>();
        if !remove.is_empty() {
            self.edit(super::Geometry { remove, put: vec![] }, None)?;
        }
        let layer = self
            .observations
            .get_mut(&study.capture.camera)
            .ok_or("missing observation layer")?;
        for tree in used {
            layer
                .tracks
                .get_mut(&tree)
                .ok_or("missing tree mask")?
                .promoted = true;
        }
        self.terrain
            .as_mut()
            .ok_or("missing site grid")?
            .heights_m
            .clone_from(&plan.terrain_m);
        let mut install =
            |lot: u64, name: &str, at: [f64; 3], extent: [f64; 3]| -> Result<(), String> {
                let id = identity(&("installed", r.source, lot))?;
                let location = plan.ledger.lot(lot).ok_or("missing component ledger")?.at;
                let mut part = Part::proxy(id, name, at, extent);
                part.stock = Some(StockRef { lot, location });
                part.origin = Origin::Plan {
                    brief: r.source,
                    element: lot,
                };
                if self.parts.insert(id, part).is_some() {
                    return Err("part ID collision".into());
                }
                Ok(())
            };
        for m in &plan.members {
            let at = [0, 1, 2].map(|i| (m.start_m[i] + m.end_m[i]) * 0.5);
            let mut cross = m.section_mm.into_iter();
            let extent = [0, 1, 2].map(|i| {
                let length = (m.start_m[i] - m.end_m[i]).abs();
                if length < 1e-8 {
                    cross.next().unwrap_or(0) as f64 / 1000.
                } else {
                    length
                }
            });
            install(m.lot, &m.name, at, extent)?;
        }
        for p in &plan.panels {
            install(
                p.lot,
                &p.name,
                p.centre_m,
                p.dimensions_mm.map(|v| v as f64 / 1000.),
            )?;
        }
        self.ledger = Some(plan.ledger.clone());
        self.construction = Some(Box::new(Installed::from_plan(
            study, plan, result.source, &result.source_tracks, &self.parts,
        )?));
        self.validate()?;
        Ok(result)
    }
}

#[test]
fn moved_retained_tree_invalidates_access_but_not_the_timber_batch() {
    let prior = Study::default();
    let first = site::homestead(&prior).unwrap();
    let plan = &first.alternatives[0];
    let choice = digest(&(first.source, plan)).unwrap();
    let delivery = plan.steps.iter().find(|s| s.route.len() > 1).unwrap();
    let [x, y] = delivery.route[1];
    let mut revised = prior.clone();
    let retained = revised.trees.iter_mut().find(|t| t.id == 1).unwrap();
    assert!(retained.protected && !plan.reservations.contains_key(&retained.id));
    retained.base_m[0] = x as f64 + 0.5;
    retained.base_m[1] = y as f64 + 0.5;
    retained.revision += 1;
    let mut world = World::surveyed("plot", &revised).unwrap();
    let replanned = world.build(Some(&prior), &revised, None, &|| false).unwrap();
    let revision = replanned.revision.unwrap();
    assert_eq!(revision.changed_trees, [1]);
    let impact = &revision.effects.iter().find(|e| e.prior_choice == choice).unwrap().dependency;
    assert!(impact.invalid_steps.contains(&delivery.id));
    assert!(impact.invalid_steps.contains(&plan.steps.last().unwrap().id));
    assert!(impact.independent_steps.contains(&plan.steps[0].id));
    assert!(impact.derived_lots.is_empty());
    revised.topsoil_mm += 1;
    let mut world = World::surveyed("plot", &revised).unwrap();
    let replanned = world.build(Some(&prior), &revised, None, &|| false).unwrap();
    assert!(replanned.revision.unwrap().changed_ground);
}
