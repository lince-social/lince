//! Preserve source identity across later edits and branch forks. A planner's
//! support and drainage estimates apply only to the geometry it evaluated.
//! Changing a display name does not invalidate a material calculation.
use super::*;
use crate::geist::site::survey::Capture;
use std::collections::BTreeSet;

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timber {
    pub subject: u64,
    pub camera: String,
    pub capture: Digest,
    pub tree: site::Tree,
    pub harvested: bool,
    pub opening_lot: Digest,
}

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installed {
    pub survey: Digest,
    pub camera: Capture,
    pub name: String,
    pub schedule: Vec<site::Step>,
    pub assumptions: Vec<String>,
    pub timber: BTreeMap<u64,Timber>,
    pub duration_s: u64,
    pub terrain: Digest,
    pub support: site::Support,
    pub members: BTreeMap<u64,Digest>,
}

fn geometry(part: &Part) -> Result<Digest,String> {
    digest(&(part.id,part.centre_m,part.extent_m,part.parent,part.stock,&part.origin))
}

impl Installed {
    pub(super) fn from_plan(
        study:&Study, plan:&Plan, survey:Digest, tracks:&BTreeMap<u64,u64>,
        parts:&BTreeMap<u64, Part>,
    ) -> Result<Self,String> {
        let mut timber = BTreeMap::new();
        let opening = plan.ledger.opening().iter().map(|l|(l.id,l)).collect::<BTreeMap<_,_>>();
        for tree in &study.trees {
            if let Some(lot) = opening.get(&tree.id) {
                timber.insert(tree.id,Timber {
                    subject: *tracks.get(&tree.id).ok_or("Missing standing tree observation")?,
                    camera: study.capture.camera.clone(), capture: study.capture.digest,
                    tree: tree.clone(), harvested: plan.reservations.contains_key(&tree.id),
                    opening_lot: digest(lot)?,
                });
            }
        }
        let mut members = BTreeMap::new();
        for p in parts.values() {
            if matches!(p.origin, Origin::Plan { brief, .. } if brief == survey) {
                members.insert(p.id,geometry(p)?);
            }
        }
        Ok(Self {
            survey, camera:study.capture.clone(), name:plan.name.clone(),
            schedule:plan.steps.clone(), assumptions:plan.assumptions.clone(),timber,
            duration_s:plan.duration_s, terrain:digest(&plan.terrain_m)?,
            support:plan.support.clone(), members,
        })
    }

    pub fn changed_members(&self,world:&World) -> Result<Vec<u64>,String> {
        let mut changed = vec![];
        for (&id, original) in &self.members {
            if world.parts.get(&id).map(geometry).transpose()?.as_ref() != Some(original) {
                changed.push(id);
            }
        }
        Ok(changed)
    }

    pub fn terrain_changed(&self, world:&World) -> Result<bool,String> {
        Ok(match &world.terrain {
            Some(t) => self.terrain != digest(&t.heights_m)?,
            None => true,
        })
    }
}

impl World {
    pub(in crate::geist::site::project) fn standing(&self,lot:u64) -> bool {
        self.construction.as_ref().and_then(|c|c.timber.get(&lot)).is_some_and(|e|!e.harvested)
    }

    pub(in crate::geist::site::project) fn validate_installation(&self) -> Result<(),String> {
        let Some(c) = &self.construction else {return Ok(())};
        let ledger = self.ledger.as_ref().ok_or("Missing construction ledger")?;
        let camera = self.observations.get(&c.camera.camera).ok_or("Missing construction camera")?;
        let opening = ledger.opening().iter().map(|l|(l.id,l)).collect::<BTreeMap<_,_>>();
        if c.survey == [0;32] || c.terrain == [0;32] || c.members.is_empty()
            || c.schedule.is_empty() || c.schedule.len()>65536 || c.timber.len()>256
            || c.camera.grant != self.grant_epoch
        {
            return Err("Incomplete construction evidence".into());
        }
        let mut subjects = BTreeSet::new();
        for (&id,e) in &c.timber {
            let lot = opening.get(&id).ok_or("Missing standing stock origin")?;
            if !subjects.insert(e.subject) || e.tree.id != id || !e.tree.present
                || e.camera != c.camera.camera || e.capture != c.camera.digest
                || digest(lot)? != e.opening_lot
                || camera.tracks.get(&e.subject).is_none_or(|t|e.harvested && !t.promoted)
                || (e.harvested && (e.tree.protected || ledger.lot(id).is_some()))
                || (!e.harvested && ledger.lot(id) != Some(*lot))
            {
                return Err("A tree was duplicated, lost or consumed outside its approved plan".into());
            }
        }
        if ledger.pending().flat_map(|c|&c.inputs).any(|v|self.standing(v.lot)) {
            return Err("A retained tree cannot be reserved as loose stock".into());
        }
        let receipts = ledger.postings().iter().map(|r| (r.change.transaction,r.at_s))
            .collect::<BTreeMap<_,_>>();
        let mut finished = BTreeMap::<u64,u64>::new();
        let mut end = 0u64;
        for step in &c.schedule {
            if step.id == 0 || step.from_s > step.until_s
                || step.after.iter().any(|id|finished.get(id).is_none_or(|at|*at>step.from_s))
                || step.transaction.is_some_and(|tx|receipts.get(&tx) != Some(&step.until_s))
                || finished.insert(step.id,step.until_s).is_some()
            {
                return Err("Invalid construction prerequisites or material receipt".into());
            }
            end = end.max(step.until_s);
        }
        if end != c.duration_s {return Err("Construction duration differs from its schedule".into());}
        Ok(())
    }
}
