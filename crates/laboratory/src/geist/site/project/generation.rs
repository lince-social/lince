//! Placement proposals work on a private site, including a site with no
//! document or generator. Only a guarded recipe can change that projection.
use super::{Digest, Geometry, Origin, Part, World, digest, label};
use lince_journal::model::{delegation::{Room, room::MAX_ASSETS}, generation as recipe};
use lince_scene::{ids::{RevisionId, SlotId}, model::Text, pid::Pid};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Generation {
    pub prompt: String,
    pub seed: u64,
    /// Local east, north, elevation. The lower elevation is the intended floor.
    pub bounds_m: [[f64; 3]; 2],
    pub assets: BTreeSet<String>,
    /// Supply the original text to recover the pre-edit geometry by key.
    pub previous_recipe: Option<String>,
    /// Omit both fields to obtain a fresh offer without running a generator.
    pub recipe: Option<String>,
    pub guard: Option<Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationPreview {
    pub guard: Digest,
    pub frame: String,
    pub seed: u64,
    /// Southwest floor corner in the site frame, retained for reopening.
    pub lower_m: [f64; 3],
    /// Recipe coordinates use east, up, north. Only region-local aliases and
    /// footprints are needed to suggest relations to existing objects.
    pub size_m: [f64; 3],
    pub landmarks_m: BTreeMap<String, [[f64; 3]; 2]>,
    /// An occluded subject's last recorded footprint remains unavailable.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub occluded: BTreeSet<String>,
    pub recipe: Option<Digest>,
    pub handles: BTreeMap<String, u64>,
    pub preserved: BTreeSet<u64>,
}

impl World {
    pub(super) fn generate(
        &mut self, input: Generation, stop: &dyn Fn() -> bool,
    ) -> Result<GenerationPreview, String> {
        let [lo, hi] = input.bounds_m;
        let mut names = BTreeSet::new();
        if input.prompt.trim().is_empty() || input.prompt.len() > recipe::MAX_PROMPT
            || input.prompt.contains(char::is_control)
            || !(1..=MAX_ASSETS).contains(&input.assets.len())
            || input.assets.iter().any(|name| !label(name)
                || name.contains(char::is_whitespace) || !names.insert(name.to_ascii_lowercase()))
            || (0..3).any(|i| !(-1e9..=1e9).contains(&lo[i])
                || !(-1e9..=1e9).contains(&hi[i]) || !(0.001..=1e7).contains(&(hi[i]-lo[i])))
            || input.previous_recipe.iter().chain(&input.recipe)
                .any(|s| s.is_empty() || s.len() > recipe::MAX_RECIPE)
        {
            return Err("invalid placement prompt, assets, region or recipe size".into());
        }
        let scope = digest(&("site-placement/1", &self.owner, &self.frame, input.bounds_m,
            input.seed, &input.prompt, &input.assets))?;
        let revision = |text: &str| digest(&("site-recipe/1", scope, text));
        let previous = input.previous_recipe.as_deref().map(revision).transpose()?;
        let guard = digest(&("site-placement-offer/1", scope, previous, &*self))?;
        if input.guard != input.recipe.as_ref().map(|_| guard) {
            return Err("missing or stale placement offer, selection or grant".into());
        }
        let old: BTreeSet<_> = self.parts.values().filter_map(|p| {
            matches!(&p.origin, Origin::Generated { recipe, .. } if Some(*recipe) == previous)
                .then_some(p.id)
        }).collect();
        if previous.is_some() && old.is_empty() {
            return Err("previous placement recipe no longer identifies this selection".into());
        }
        // Journal places "against north" at the maximum recipe z coordinate.
        let size_m = [0, 2, 1].map(|i| hi[i] - lo[i]);
        let mut landmarks = Vec::new();
        let mut landmarks_m = BTreeMap::new();
        let mut occluded = BTreeSet::new();
        let mut retained = Vec::new();
        let placed = self.contacts(input.bounds_m).filter(|p| !old.contains(&p.id))
            .map(|p| (p.bounds(), 0., false));
        // A promoted or removed track follows its editable replacement.
        // Other observations still occupy space even before promotion.
        let observed = self.observations.values().flat_map(|layer| layer.tracks.values())
            .filter(|t| !t.promoted)
            .map(|t| {
                let bounds = [-0.5, 0.5].map(|sign| {
                    [0, 1, 2].map(|i| t.at_m[i] + sign * t.extent_m[i])
                });
                (bounds, 3. * t.sigma_m, !t.visible)
            });
        for (bounds, uncertainty, hidden) in placed.chain(observed) {
            if !(0..3).all(|i| bounds[0][i] < hi[i] && bounds[1][i] > lo[i]) {
                continue;
            }
            if landmarks.len() == recipe::MAX_LANDMARKS {
                return Err("narrow the placement region to at most eight landmarks".into());
            }
            // Clip before projection. Nothing outside the box is sent in an offer.
            let min = [0, 1, 2].map(|i| (bounds[0][i] - uncertainty).max(lo[i]));
            let max = [0, 1, 2].map(|i| (bounds[1][i] + uncertainty).min(hi[i]));
            let centre = [0, 2, 1].map(|i| (min[i] + max[i]) * 0.5 - lo[i]);
            let size = [0, 2, 1].map(|i| max[i] - min[i]);
            let name = format!("landmark-{}", landmarks.len() + 1);
            if hidden {
                occluded.insert(name.clone());
            }
            retained.push([min, max]);
            landmarks.push((Text::from(name.as_str()), centre, size));
            landmarks_m.insert(name, [centre, size]);
        }
        let mut preview = GenerationPreview {
            guard, frame: self.frame.clone(), seed: input.seed, lower_m: lo, size_m, landmarks_m,
            occluded, recipe: None, handles: BTreeMap::new(), preserved: BTreeSet::new(),
        };
        let Some(text) = input.recipe.as_deref() else { return Ok(preview) };
        // These local identifiers only address the supplied asset permit.
        // No generated part can acquire a document definition or stock.
        let assets: Vec<_> = input.assets.iter().enumerate().map(|(i, name)| {
            (RevisionId(Pid(i as u128 + 1)), Text::from(name.as_str()))
        }).collect();
        let room = Room {
            frame: SlotId::NIL, min: [0.; 3], max: size_m,
            assets: assets.iter().map(|(id, _)| *id).collect(),
        };
        let layout = |text: &str| {
            if stop() {
                return Err("placement cancelled".to_owned());
            }
            let objects = recipe::layout_recipe(text, &room, &assets, &landmarks)
                .map_err(|errors| errors.iter().take(8).map(ToString::to_string)
                    .collect::<Vec<_>>().join(", "))?;
            if objects.iter().any(|o| preview.landmarks_m.contains_key(&o.key.to_string())) {
                return Err("a placement key would hide a landmark".to_owned());
            }
            let edit = Geometry::generated_parts(&objects, scope, revision(text)?,
                |[east, up, north]| [lo[0] + east, lo[1] + north, lo[2] + up])?;
            let keys = objects.iter().zip(&edit.put)
                .map(|(o, part)| (o.key.to_string(), part.id)).collect();
            Ok((edit, keys))
        };
        let (mut edit, handles) = layout(text)?;
        if let Some(prior) = input.previous_recipe.as_deref() {
            let (original, _) = layout(prior)?;
            if original.put.iter().map(|p| p.id).collect::<BTreeSet<_>>() != old {
                return Err("previous placement handles have changed".into());
            }
            for base in original.put {
                let next = edit.put.iter_mut().find(|p| p.id == base.id)
                    .ok_or("refinement would discard a placement handle")?;
                let current = &self.parts[&base.id];
                if current.stock.is_some() || current.parent != base.parent {
                    return Err("review installed stock or a changed support before refinement".into());
                }
                next.revision = current.revision.checked_add(1).ok_or("placement revision overflow")?;
                edit.remove.insert(base.id, current.revision);
                if preserve_edits(&base, current, next) {
                    preview.preserved.insert(base.id);
                }
            }
        }
        check_placement(&edit.put, input.bounds_m, &retained)?;
        if stop() {
            return Err("placement cancelled".into());
        }
        self.edit(edit, None)?;
        preview.recipe = Some(revision(text)?);
        preview.handles = handles;
        Ok(preview)
    }
}

fn preserve_edits(base: &Part, current: &Part, next: &mut Part) -> bool {
    next.behavior = current.behavior;
    next.hypotheses = current.hypotheses.clone();
    let mut changed = current.behavior.is_some() || !current.hypotheses.is_empty();
    if base.name != current.name {
        next.name = current.name.clone();
        changed = true;
    }
    let mut floor = next.bounds()[0][2];
    if (current.bounds()[0][2] - base.bounds()[0][2]).abs() > 1e-8 {
        floor = current.bounds()[0][2];
        changed = true;
    }
    for i in 0..3 {
        if i < 2 && current.centre_m[i] != base.centre_m[i] {
            next.centre_m[i] = current.centre_m[i];
            changed = true;
        }
        if current.extent_m[i] != base.extent_m[i] {
            next.extent_m[i] = current.extent_m[i];
            changed = true;
        }
    }
    next.centre_m[2] = floor + next.extent_m[2] * 0.5;
    changed
}

/// Journal settles in local coordinates. Check again after conversion,
/// preserving manual work and any revision-specific stock constraints.
fn check_placement(
    parts: &[Part], [lo, hi]: [[f64; 3]; 2], retained: &[[[f64; 3]; 2]],
) -> Result<(), String> {
    const EPS: f64 = 1e-6;
    for p in parts {
        let [min, max] = p.bounds();
        if (0..3).any(|i| min[i] < lo[i] - EPS || max[i] > hi[i] + EPS) {
            return Err("refinement leaves the offered placement region".into());
        }
        let floor = if let Some(support) = p.parent {
            let base = parts.iter().find(|q| q.id == support)
                .ok_or("missing generated support")?.bounds();
            if (0..2).any(|i| min[i] < base[0][i] - EPS || max[i] > base[1][i] + EPS) {
                return Err("refinement overhangs its support".into());
            }
            base[1][2]
        } else {
            lo[2]
        };
        if (min[2] - floor).abs() > EPS {
            return Err("refinement would float or sink".into());
        }
        let overlaps = |other: &[[f64; 3]; 2]| {
            (0..3).all(|i| other[0][i] < max[i] - EPS && other[1][i] > min[i] + EPS)
        };
        if parts.iter().any(|q| p.id != q.id && overlaps(&q.bounds()))
            || retained.iter().any(overlaps)
        {
            return Err("refinement collides with existing geometry".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Operation, Outcome, Reply, Request, execute};

    fn orchard() -> (World, Generation) {
        let mut world = World::empty("orchard", "terrace", 2);
        world.parts.insert(12, Part::proxy(12, "Tree", [41., 6., 13.], [1., 1., 4.]));
        world.parts.insert(13, Part::proxy(13, "Out of scope", [70., 8., 11.5], [1.; 3]));
        let offer = Generation {
            prompt: "Give the gardener a work surface".into(),
            seed: 29,
            bounds_m: [[40., 4., 11.], [50., 12., 15.]],
            assets: BTreeSet::from(["desk".into(), "tray".into()]),
            recipe: None,
            guard: None,
            previous_recipe: None,
        };
        (world, offer)
    }

    fn submit(world: &World, g: &Generation) -> Result<Reply, String> {
        let op = Operation::Generate { request: Box::new(g.clone()) };
        execute(Request::new(world.clone(), vec![op]), || false)
    }

    fn read(reply: &Reply) -> &GenerationPreview {
        let Outcome::Generated(result) = &reply.receipts[0].outcome else { panic!() };
        result
    }

    #[test]
    fn offer_needs_no_generator_and_pins_landmarks_seed_grant_frame_and_base() {
        let (world, mut input) = orchard();
        let reply = submit(&world, &input).unwrap();
        let offered = read(&reply);
        assert_eq!(digest(&world), digest(&reply.world));
        assert!(offered.recipe.is_none() && offered.handles.is_empty());
        assert_eq!(offered.landmarks_m.len(), 1);
        assert_eq!(offered.landmarks_m["landmark-1"], [[1., 2., 2.], [1., 4., 1.]]);
        input.recipe = Some("place desk as desk size 2 1 1 against north".into());
        assert!(submit(&world, &input).is_err());
        input.guard = Some(offered.guard);
        let valid = submit(&world, &input).unwrap();
        assert_eq!(digest(&valid), digest(&submit(&world, &input).unwrap()));
        let desk = &valid.world.parts[&read(&valid).handles["desk"]];
        assert_eq!(desk.centre_m, [45., 11.5, 11.5]);
        assert_eq!(desk.stock, None);
        assert!(matches!(desk.origin, Origin::Generated { .. }));
        let mut stale = world.clone();
        stale.parts.get_mut(&12).unwrap().centre_m[0] += 1.;
        assert!(submit(&stale, &input).unwrap_err().contains("stale"));
        let mut stale = world.clone();
        stale.grant_epoch += 1;
        assert!(submit(&stale, &input).unwrap_err().contains("stale"));
        let mut stale = world.clone();
        stale.frame = "neighbor".into();
        assert!(submit(&stale, &input).unwrap_err().contains("stale"));
        let mut stale = world.clone();
        stale.revision += 1;
        assert!(submit(&stale, &input).unwrap_err().contains("stale"));
        input.seed += 1;
        assert!(submit(&world, &input).unwrap_err().contains("stale"));
    }

    #[test]
    fn refine_keeps_placement_and_manual_edits_or_fails_as_one_change() {
        let (world, mut g) = orchard();
        g.guard = Some(read(&submit(&world, &g).unwrap()).guard);
        g.recipe = Some("place desk as surface size 2 1 1 at 4 3".into());
        let first = submit(&world, &g).unwrap();
        let id = read(&first).handles["surface"];
        let edit = Geometry::revise(&first.world.parts[&id], |part| {
            part.name = "Potting table".into();
            part.centre_m[0] += 1.;
            part.behavior = Some([11; 32]);
        }).unwrap();
        let authored = execute(first.next(vec![Operation::Edit(edit)]), || false).unwrap();
        let world = authored.world;
        g.previous_recipe = g.recipe.take();
        g.guard = None;
        g.guard = Some(read(&submit(&world, &g).unwrap()).guard);
        g.recipe = Some("place desk as surface size 3 0.8 1 at 4 3".into());
        let refined = submit(&world, &g).unwrap();
        assert_eq!(read(&refined).handles["surface"], id);
        assert!(read(&refined).preserved.contains(&id));
        let next = &refined.world.parts[&id];
        assert_eq!(next.name, "Potting table");
        assert_eq!(next.centre_m, [45., 7., 11.4]);
        assert_eq!(next.extent_m, [3., 1., 0.8]);
        assert_eq!(next.behavior, Some([11; 32]));
        assert_eq!(next.revision, 3);
        for (text, expected) in [
            ("place truck as surface size 2 1 1 at 4 3", "permitted asset"),
            ("place desk as table size 2 1 1 at 4 3", "discard"),
            ("place tray as landmark-1 size 1 1 1 at 4 3", "hide a landmark"),
            ("place desk as surface size 2 1 1 at 4 3\nplace tray as box size 1 1 1 at 6 3",
                "collides"),
        ] {
            g.recipe = Some(text.into());
            assert!(submit(&world, &g).unwrap_err().contains(expected), "{text}");
        }
        assert_eq!(world.parts[&id].revision, 2);
        assert_eq!(world.parts[&id].extent_m, [2., 1., 1.]);
    }
}
