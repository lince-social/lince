//! Join camera associations to the study's local, user-visible timber IDs.
//! The two identity spaces must not be merged by coordinate or display name.
use super::*;
use crate::geist::site::project::Review;
use std::collections::BTreeSet;

impl World {
    /// Reopen a registered capture after reviewing correspondence. A person
    /// may add grade/defects and protection. Only a matching observation can
    /// supply the actual length, position, profile and source membership.
    pub fn reviewed_study(&self, review: &Review, proposed: &Study) -> Result<Study, String> {
        let layer = self.observations.get(&proposed.capture.camera).ok_or("Missing survey camera")?;
        let registered = layer.stems.as_ref().ok_or("Select a calibrated tree survey")?;
        let ids = review.subjects.iter().copied().collect::<BTreeSet<_>>();
        let visible = layer.tracks.iter().filter_map(|(&id,t)| t.visible.then_some(id))
            .collect::<BTreeSet<_>>();
        if !review.accepted || !review.questions.is_empty()
            || review.registered != Some(digest(&(&layer.pin,registered))?)
            || ids != visible || ids.len() != review.subjects.len()
        {
            return Err("The registered subjects changed after review".into());
        }
        self.study_from_capture(proposed)
    }

    /// Combine an existing brief with the current observation. The source
    /// can advance, but the clock, calibration, grant and frame stay pinned.
    pub(in crate::geist::site::project) fn study_from_capture(&self, proposed: &Study) -> Result<Study, String> {
        self.validate()?;
        let layer = self.observations.get(&proposed.capture.camera).ok_or("Missing survey camera")?;
        let registered = layer.stems.as_ref().ok_or("Select a calibrated tree survey")?;
        let terrain = self.terrain.as_ref().ok_or("Register the site terrain first")?;
        if self.frame != proposed.registration.frame
            || proposed.grant != self.grant_epoch
            || proposed.capture.domain != layer.pin.domain
            || registered.registration != digest(&proposed.registration)?
            || !layer.pin.current(proposed.calibration,proposed.grant,proposed.now_ns,proposed.max_age_ns)
            || registered.subjects.is_empty()
            || registered.subjects.len() > 256
            || proposed.trees.len() > 256
            || terrain.origin_m != [0.;2] || terrain.cell_m != 1.
        {
            return Err("Choose a current registered survey in the local one-metre site grid".into());
        }
        let mut updated = proposed.clone();
        updated.capture = layer.pin.clone();
        updated.size = terrain.size;
        updated.elevations_m.clone_from(&terrain.heights_m);
        let xy = |id: &usize| [id % terrain.size[0], id / terrain.size[0]];
        updated.obstacles = terrain.protected.iter().map(xy).collect();
        updated.drainage = terrain.drainage.iter().map(xy).collect();
        updated.brief.max_extra_drain_cells = terrain.max_extra_drain_cells;
        updated.brief.max_ponding_m = terrain.max_ponding_m;
        let protected = updated.trees.iter().filter(|t| t.protected).map(|t| t.id).collect();
        updated.observe_registered(registered.subjects.clone(), &protected)?;
        updated.validate()?;
        Ok(updated)
    }

    pub(super) fn track_bindings(&self, study: &Study) -> Result<BTreeMap<u64,u64>,String> {
        let expected = World::surveyed(&self.owner,study)?;
        let observed = self.observations.get(&study.capture.camera).ok_or("Missing surveyed tree layer")?;
        if self.frame != expected.frame || self.grant_epoch != study.grant
            || digest(&self.terrain)? != digest(&expected.terrain)?
            || observed.pin != study.capture || self.observations.len() != 1
            || self.ledger.is_some() || !self.reservations.is_empty() || !self.materials.is_empty()
            || !self.measured.is_empty() || !self.weighed_models.is_empty() || !self.corrections.is_empty()
        {
            return Err("Survey, site protections or opening balances changed. Plan existing stock separately".into());
        }
        let calibrated = observed.stems.is_some();
        if calibrated && digest(&self.study_from_capture(study)?)? != digest(study)? {
            return Err("Refresh the reviewed profile, terrain and correspondence before planning".into());
        }
        let mut by_mask = BTreeMap::new();
        for (&id, t) in &observed.tracks {
            if let Some(first) = t.primitives.first() {
                by_mask.insert(*first,id);
            }
        }
        let mut assignments = BTreeMap::new();
        let mut claimed = BTreeSet::new();
        for (&tree, wanted) in &expected.observations[&study.capture.camera].tracks {
            if calibrated && !wanted.visible {
                // No membership, no measured timber. An unseen stem cannot
                // be assigned a grade or used as stock.
                if study.trees.iter().any(|t| t.id == tree && (t.grade != 0 || t.length_mm.is_some())) {
                    return Err("Measure the hidden tree before assigning timber".into());
                }
                continue;
            }
            let id = if calibrated {
                *wanted.primitives.first().and_then(|k| by_mask.get(k)).ok_or("Missing tree mask")?
            } else { tree };
            let t = observed.tracks.get(&id).ok_or("Missing tree observation")?;
            let tolerance = if calibrated { 0.000_501 } else { 0. };
            if !claimed.insert(id) || t.name != wanted.name || t.fidelity != wanted.fidelity
                || t.visible != wanted.visible || t.sigma_m != wanted.sigma_m
                || t.last_seen != wanted.last_seen || t.primitives != wanted.primitives
                || (0..3).any(|i| (t.at_m[i]-wanted.at_m[i]).abs() > tolerance
                    || (t.extent_m[i]-wanted.extent_m[i]).abs() > tolerance)
            {
                return Err("Standing tree geometry or visible membership changed".into());
            }
            assignments.insert(tree,id);
        }
        if observed.tracks.iter().any(|(id,t)| (t.visible || !calibrated) && !claimed.contains(id)) {
            return Err("Account for every visible obstacle before planning".into());
        }
        let mut promoted = BTreeSet::new();
        for p in self.parts.values() {
            let Origin::Observation { camera, subject } = &p.origin else {
                return Err("Select a surveyed grove before adding other buildings".into());
            };
            let t = observed.tracks.get(subject).ok_or("Missing promoted tree")?;
            if *camera != study.capture.camera || !claimed.contains(subject) || !promoted.insert(*subject)
                || p.centre_m != t.at_m || p.extent_m != t.extent_m || p.revision != 1
                || p.name != t.name || !t.promoted || p.stock.is_some() || p.behavior.is_some()
                || p.parent.is_some() || !p.hypotheses.is_empty()
            {
                return Err("Review the edited tree before removing its proxy".into());
            }
        }
        if observed.tracks.iter().any(|(id,t)| t.promoted && !promoted.contains(id)) {
            return Err("A previously consumed tree cannot be counted again".into());
        }
        Ok(assignments)
    }
}
