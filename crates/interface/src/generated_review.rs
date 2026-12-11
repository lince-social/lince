use crate::{
    offline_package::OneStore,
    place_form::Form,
    place_package_io::{catalogue, write_new},
};
use lince_scene::doc::Document;
use lince_world::package::{
    Blobs, digest,
    export::{SourcePayload, export, reachable},
    hex,
    manifest::{Format, Purpose},
    pack::Pack,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
const FORM: Form = Form {
    fields: &[
        ("Previous generator workspace package", ""),
        ("Regenerated workspace package", ""),
        ("Current edited workspace package", ""),
        ("New accepted workspace package", ""),
        ("Conflict choices (field key to local or generated)", "{}"),
        ("Compared input roots", ""),
        ("Undo head", ""),
    ],
    actions: &[
        "Compare regeneration",
        "Adopt reviewed changes",
        "Undo adoption",
        "Open accepted offline",
    ],
    apply,
};
#[derive(Default)]
pub(crate) struct Review {
    pub(crate) choices: BTreeMap<String, String>,
    pub(crate) conflicts: Vec<String>,
    pub(crate) lineage: BTreeMap<String, String>,
}
impl Review {
    fn take<T: PartialEq + Clone>(&mut self, key: String, base: &T, new: &T, local: &T) -> T {
        let winner = if local == new {
            if local == base { "prior" } else { "converged" }
        } else if new == base {
            "local"
        } else if local == base {
            "generated"
        } else {
            match self.choices.get(&key).map(String::as_str) {
                Some("local") => "local",
                Some("generated") => "generated",
                _ => {
                    self.conflicts.push(key.clone());
                    "unresolved"
                }
            }
        };
        self.lineage.insert(key, winner.into());
        if winner == "generated" {
            new.clone()
        } else {
            local.clone()
        }
    }
}
pub(crate) fn merge(
    base: &Document,
    generated: &Document,
    local: &Document,
    r: &mut Review,
) -> Result<Document, String> {
    if base.id != generated.id
        || base.id != local.id
        || base.root != generated.root
        || base.root != local.root
    {
        return Err("Inputs must describe the same authored root and stable slots".into());
    }
    let mut out = local.clone();
    for (&id, d) in &generated.definitions {
        if local.definitions.get(&id).is_some_and(|local| local != d) {
            return Err(format!(
                "Definition revision {id} was mutated; regenerate with immutable revision IDs"
            ));
        }
        out.definitions.insert(id, d.clone());
    }
    let ids: BTreeSet<_> = base
        .placements
        .keys()
        .chain(local.placements.keys())
        .chain(generated.placements.keys())
        .copied()
        .collect();
    for s in ids {
        let b = base.placements.get(&s);
        let g = generated.placements.get(&s);
        let l = local.placements.get(&s);
        let p = match (b, g, l) {
            (Some(b), Some(g), Some(l)) => {
                let mut x = l.clone();
                macro_rules! field {
                    ($k:ident) => {
                        x.$k = r.take(format!("{}.{}", s, stringify!($k)), &b.$k, &g.$k, &l.$k)
                    };
                }
                field!(pose);
                field!(parent);
                field!(definition);
                field!(record);
                field!(overrides);
                Some(x)
            }
            _ => r.take(format!("{s}.slot"), &b, &g, &l).cloned(),
        };
        if let Some(p) = p {
            out.placements.insert(s, p);
        } else {
            out.placements.remove(&s);
        }
    }
    let used = reachable(&out, out.placements.values().map(|p| p.definition));
    out.definitions
        .retain(|id, _| used.contains(id) || local.definitions.contains_key(id));
    if r.conflicts.is_empty() {
        out.validate()
            .map_err(|e| format!("Accepted slots need repair: {e:?}"))?;
    }
    Ok(out)
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    let mut next = v.to_vec();
    if action == "Open accepted offline" {
        let (c, p) = catalogue(Path::new(&v[2]))?;
        return Ok((
            next,
            format!(
                "Offline accepted scene: {} placements, {} payloads.",
                c.documents[&p.scene].document.placements.len(),
                c.payloads.len()
            ),
        ));
    }
    if action == "Undo adoption" {
        if v[6].is_empty() {
            return Err("No previous accepted head".into());
        }
        catalogue(Path::new(&v[6]))?;
        next[2] = v[6].clone();
        next[6].clear();
        next[5].clear();
        return Ok((next, "Restored the previous accepted package.".into()));
    }
    let ids = v[..3]
        .iter()
        .map(|p| {
            Pack::open(Path::new(p))
                .map(|b| hex(&b.root()))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?
        .join(",");
    if action == "Adopt reviewed changes" && v[5] != ids {
        return Err("Compare the current input revisions before adoption".into());
    }
    let (old, b) = catalogue(Path::new(&v[0]))?;
    let (generated, g) = catalogue(Path::new(&v[1]))?;
    let (mut current, p) = catalogue(Path::new(&v[2]))?;
    if g.grant > p.grant || b.grant > p.grant {
        return Err("Candidate exceeds the destination grant".into());
    }
    let mut review = Review {
        choices: serde_json::from_str(&v[4]).map_err(|e| e.to_string())?,
        ..Review::default()
    };
    let doc = merge(
        &old.documents[&b.scene].document,
        &generated.documents[&g.scene].document,
        &current.documents[&p.scene].document,
        &mut review,
    )?;
    // Freeze actual input roots again after decoding; refuse a head changed during review.
    let after = v[..3]
        .iter()
        .map(|p| {
            Pack::open(Path::new(p))
                .map(|b| hex(&b.root()))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?
        .join(",");
    if after != ids {
        return Err("Inputs changed while loading".into());
    }
    next[5] = ids.clone();
    let report = format!(
        "{} slots. Conflicts: {:?}. Inferred and authored field lineage: {:?}",
        doc.placements.len(),
        review.conflicts,
        review.lineage
    );
    if action == "Compare regeneration" {
        return Ok((next, report));
    }
    if !review.conflicts.is_empty() {
        return Err(report);
    }
    current
        .documents
        .get_mut(&p.scene)
        .ok_or("Missing local scene")?
        .document = doc;
    for (id, source) in generated.documents {
        if id == p.scene {
            continue;
        }
        if let Some(prior) = current.documents.get(&id) {
            if prior.document != source.document || prior.rights != source.rights {
                return Err(
                    "Conflicting external source document; repin it before adoption".into(),
                );
            }
        } else {
            current.documents.insert(id, source);
        }
    }
    fn key(p: &SourcePayload) -> (lince_scene::Pid, String, String, u8) {
        (p.owner, p.name.clone(), p.purpose.word().into(), p.level)
    }
    let old_assets: BTreeMap<_, _> = old.payloads.iter().map(|a| (key(a), a)).collect();
    let mut local_assets: BTreeMap<_, _> =
        current.payloads.into_iter().map(|a| (key(&a), a)).collect();
    for asset in generated.payloads {
        let k = key(&asset);
        if let Some(local) = local_assets.get(&k) {
            if local.bytes == asset.bytes {
                continue;
            }
            if let Some(b) = old_assets.get(&k) {
                if b.bytes == asset.bytes {
                    continue;
                }
                if b.bytes != local.bytes {
                    return Err(format!(
                        "Concurrent content change for {}; repin its revision before adoption",
                        asset.name
                    ));
                }
            } else {
                return Err(format!("Conflicting asset {}", asset.name));
            }
        }
        local_assets.insert(k, asset);
    }
    current.payloads = local_assets.into_values().collect();
    if !p.purposes.contains(&Purpose::Draw) {
        return Err("Output profile must include the provenance payload".into());
    }
    let evidence =
        json!({"input_roots":ids,"generated_content":"inferred","fields":review.lineage})
            .to_string()
            .into_bytes();
    let label = format!("Regeneration lineage {}", hex(&digest(&evidence)));
    current.payloads.push(SourcePayload {
        owner: p.scene.pid(),
        name: label,
        purpose: Purpose::Draw,
        format: Format::Raw,
        level: 0,
        rights: current.documents[&p.scene].rights,
        required: true,
        bytes: evidence,
        credit: None,
    });
    let out = export(&current, &p, &OneStore).map_err(|e| e.to_string())?;
    write_new(Path::new(&v[3]), &out)?;
    next[6] = v[2].clone();
    next[2] = v[3].clone();
    next[5].clear();
    Ok((next, report))
}
#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::doc::{Coordinate, Pose, bracket_assembly};
    #[test]
    fn edits_conflict_on_the_same_pose_only() {
        let (b, ids) = bracket_assembly();
        let mut l = b.clone();
        let mut g = b.clone();
        let pose = |x: f64| Pose::at([x, 0., 0.].map(Coordinate::binary));
        l.placements.get_mut(&ids.first).unwrap().pose = pose(7.);
        g.placements.get_mut(&ids.first).unwrap().pose = pose(9.);
        g.placements.get_mut(&ids.second).unwrap().pose = pose(5.);
        let mut r = Review::default();
        merge(&b, &g, &l, &mut r).unwrap();
        assert_eq!(r.conflicts, vec![format!("{}.pose", ids.first)]);
        r.choices.insert(r.conflicts.pop().unwrap(), "local".into());
        let out = merge(&b, &g, &l, &mut r).unwrap();
        assert_eq!(out.placements[&ids.first].pose, pose(7.));
        assert_eq!(out.placements[&ids.second].pose, pose(5.));
    }
}

crate::place_form::declare_form!(
    "generated_review",
    "Review a regenerated scene",
    "Merge inferred slot changes with authored placements and publish the reviewed editable package."
);
