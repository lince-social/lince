use super::EvidenceRow as Row;
use super::super::World;
use std::collections::BTreeSet;

type Visitor<'a> = dyn FnMut(Row) -> Result<(),String> + 'a;

pub(super) fn nearby(
    world:&World, point:[f64;3], radius:f64, nearest:usize, visit:&mut Visitor<'_>,
) -> Result<usize,String> {
    if !(1..=256).contains(&nearest) || !(0.0..=1e9).contains(&radius)
        || point.iter().any(|v| !(-1e9..=1e9).contains(v))
    {
        return Err("Select a point, radius in metres and 1 to 256 nearby parts".into());
    }
    let mut matches = vec![];
    for part in world.parts.values() {
        let [lo,hi] = part.bounds();
        let closest = [0,1,2].map(|i|point[i].clamp(lo[i],hi[i]));
        let distance = (0..3).map(|i|(closest[i]-point[i]).powi(2)).sum::<f64>().sqrt();
        if distance <= radius { matches.push((distance,part,closest)); }
    }
    matches.sort_unstable_by(|(a,p,_),(b,q,_)|a.total_cmp(b).then(p.id.cmp(&q.id)));
    for (distance_m,p,nearest_m) in matches.into_iter().take(nearest) {
        visit(Row::Near {id:p.id,revision:p.revision,name:p.name.clone(),distance_m,nearest_m})?;
    }
    Ok(world.parts.len())
}

pub(super) fn watershed(
    world:&World, outlet:usize, visit:&mut Visitor<'_>, stop:&dyn Fn()->bool,
) -> Result<usize,String> {
    let t=world.terrain.as_ref().ok_or("Register terrain first")?;
    if t.heights_m.len() > 131072 {
        return Err("Select a coarser surveyed grid for the interactive drainage index".into());
    }
    let capture = world.contributors(outlet,256,stop)?;
    visit(Row::Watershed {
        outlet,terrain:capture.terrain,assumptions:capture.assumptions,
        area_m2:capture.area_m2.ok_or("Upstream work limit reached. Area remains unknown")?,
    })?;
    for link in capture.contributors {
        visit(Row::Receiver{cell:link.cell,drains_to:link.drains_to})?;
    }
    Ok(t.heights_m.len()+capture.inspected_edges)
}

pub(super) fn family(
    world:&World, lot:u64, visit:&mut Visitor<'_>, stop:&dyn Fn()->bool,
) -> Result<usize,String> {
    let family = world.inspect_lot(lot,stop)?;
    let roots = family.origins.into_iter().collect::<BTreeSet<_>>();
    let leaves = family.destinations.into_iter().collect::<BTreeSet<_>>();
    for (&key,record) in &family.records {
        visit(Row::FamilyLot {
            lot:key,name:record.issued.name.clone(),opening:record.issued.at,
            current:record.current.as_ref().map(|v|v.at),part:record.installed,
            timber_subject:record.timber.as_ref().map(|v|v.subject),
            captured:record.timber.as_ref().map(|v|v.capture),
            protected:record.timber.as_ref().is_some_and(|v|v.tree.protected),
            selected:key==lot,origin:roots.contains(&key),destination:leaves.contains(&key),
        })?;
    }
    let mut examined = family.records.len();
    for event in family.events {
        examined+=1;
        let mut edge = |source,destination,component,grams| {
            examined+=1;
            visit(Row::Flow {
                transaction:event.transaction,posted_s:event.posted_s,receipt:event.receipt,
                source,destination,component,grams,
            })
        };
        if event.products.is_empty() {
            for input in event.inputs {
                edge(Some(input.lot),None,input.component,input.grams)?;
            }
        }
        for (product,inputs) in event.products {
            if inputs.is_empty() {
                let Some(record)=family.records.get(&product) else { continue };
                for (&component,&grams) in &record.issued.grams {
                    edge(None,Some(product),component,grams)?;
                }
            }
            for input in inputs {
                edge(Some(input.lot),Some(product),input.component,input.grams)?;
            }
        }
    }
    Ok(examined)
}

pub(super) fn installation(world:&World,visit:&mut Visitor<'_>) -> Result<usize,String> {
    let build = world.construction.as_deref().ok_or("Select an adopted structure")?;
    let changed = build.changed_members(world)?;
    let terrain_changed = build.terrain_changed(world)?;
    let capture_changed = world.observations.get(&build.camera.camera)
        .is_none_or(|layer|layer.pin != build.camera);
    let added = world.parts.keys().filter(|id| !build.members.contains_key(*id)).count();
    let current = !terrain_changed && !capture_changed && changed.is_empty() && added==0;
    visit(Row::Assessment {
        name:build.name.clone(),survey:build.survey,terrain_changed,capture_changed,
        changed_members:changed.len(),added_parts:added,
        support:current.then(||build.support.clone()),
    })?;
    for note in &build.assumptions { visit(Row::Assumption{note:note.clone()})?; }
    for id in changed {
        visit(Row::Changed{part:id,revision:world.parts.get(&id).map(|p|p.revision)})?;
    }
    Ok(build.members.len()+world.parts.len())
}
