use super::*;
use crate::adapter::areas;
use lince_scene::{Content, Placement};
use lince_stage::shell::{BoxEdit, Gesture, LayoutEdit};
use lince_wire::dynamics::CrossingReview;
use std::collections::BTreeMap;

pub(super) fn record_uid(scene: &Scene, pid: Pid) -> Option<&str> {
    if let Some(attached) = setting(scene, pid, crate::item_properties::KEY) {
        return Some(attached);
    }
    match &scene.placements.get(&pid)?.content {
        Content::Record { record, .. } | Content::Member { record, .. } => Some(record),
        Content::Native { .. } => setting(scene, pid, crate::records::UID),
        _ => None,
    }
}

struct Boundary<'a> {
    placement: &'a Placement,
    shape: lince_dynamics::areas::AreaRt,
    entry: bool,
    leaving: bool,
}

fn area_rotation(p: &Placement) -> lince_scene::Quat {
    p.orientation.unwrap_or(lince_wire::Pose::IDENTITY_ROT)
}

impl Boundary<'_> {
    fn contains(&self, card: &Placement) -> Result<bool, String> {
        let p = self.placement;
        if p.workspace != card.workspace {
            return Ok(false);
        }
        if area_rotation(p) != lince_wire::Pose::IDENTITY_ROT
            || p.room.is_some()
            || card.room.is_some()
            || p.pin.is_some()
            || card.pin.is_some()
        {
            return Err("Review this spatial or pinned crossing with its Area owner.".into());
        }
        Ok(self.shape.in_shape(card.pos.to_units(), false))
    }
}

fn boundaries<'a>(scene: &'a Scene, ids: &BTreeSet<Pid>) -> BTreeMap<Pid, Boundary<'a>> {
    scene
        .areas
        .iter()
        .filter_map(|(&pid, a)| {
            let p = scene.placements.get(&pid)?;
            if !ids.contains(&pid) {
                return None;
            }
            let settings = scene
                .settings_of(pid)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<Vec<_>>();
            let spec = crate::areas::from_saved(&p.summary.title, p.natural, Some(a), &settings);
            let active = a.enabled && spec.changes_on && !spec.changes.is_empty();
            let [x, y, z] = p.pos.to_units();
            let mut shape =
                lince_wire::AreaSpec::rect([x, y], p.natural.map(|v| f64::from(v) * 0.5));
            shape.plane = z;
            crate::areas::def(&spec, p.natural, None)
                .drawn?
                .apply(&mut shape, 1.0);
            shape.exclude_right_edge = a.right_edge_outside;
            Some((
                pid,
                Boundary {
                    placement: p,
                    shape: lince_dynamics::areas::AreaRt::new(0, shape),
                    entry: active && !spec.changes.enter.is_empty(),
                    leaving: active && !spec.changes.leave.is_empty(),
                },
            ))
        })
        .collect()
}

fn moved(p: &Placement, q: &Placement) -> bool {
    p.pos != q.pos || p.workspace != q.workspace || p.pin != q.pin || p.room != q.room
}

fn candidates(
    scene: &Scene,
    proposed: &Scene,
    held: &BTreeSet<Pid>,
    ops: &[SceneOp],
) -> Result<BTreeMap<Pid, Vec<Pid>>, String> {
    let mut result = BTreeMap::<Pid, Vec<Pid>>::new();
    if scene.areas.is_empty() && proposed.areas.is_empty() {
        return Ok(result);
    }
    let mut moved_cards = BTreeSet::new();
    let mut moved_areas = BTreeSet::new();
    let is_card = |pid| {
        held.contains(&pid)
            || record_uid(scene, pid).is_some()
            || record_uid(proposed, pid).is_some()
    };
    for op in ops {
        let pid = match op {
            SceneOp::SetPlacement { pid, .. } | SceneOp::Stack { pid, .. } => *pid,
            SceneOp::SetArea(area) => area.pid,
            SceneOp::AddPlacement(card) => card.placement.pid,
            _ => continue,
        };
        let (Some(a), Some(b)) = (scene.placements.get(&pid), proposed.placements.get(&pid)) else {
            continue;
        };
        if scene.areas.contains_key(&pid) || proposed.areas.contains_key(&pid) {
            if moved(a, b)
                || area_rotation(a) != area_rotation(b)
                || a.natural != b.natural
                || scene
                    .areas
                    .get(&pid)
                    .map(|v| (&v.shape, v.right_edge_outside))
                    != proposed
                        .areas
                        .get(&pid)
                        .map(|v| (&v.shape, v.right_edge_outside))
            {
                moved_areas.insert(pid);
            }
        } else if moved(a, b) && is_card(pid) {
            moved_cards.insert(pid);
        }
    }
    if moved_cards.is_empty() && moved_areas.is_empty() {
        return Ok(result);
    }
    let ids = [scene, proposed]
        .into_iter()
        .flat_map(|state| {
            state.areas.iter().filter_map(move |(&pid, area)| {
                (area.enabled
                    && [crate::areas::ENTER, crate::areas::LEAVE]
                        .into_iter()
                        .any(|key| state.settings.contains_key(&(pid, key.into()))))
                .then_some(pid)
            })
        })
        .collect::<BTreeSet<_>>();
    if ids.is_empty() {
        return Ok(result);
    }
    let old = boundaries(scene, &ids);
    let new = boundaries(proposed, &ids);
    let cards = if moved_areas.is_empty() {
        BTreeSet::new()
    } else {
        scene
            .placements
            .keys()
            .copied()
            .filter(|&id| is_card(id))
            .collect()
    };
    for area in ids {
        let (Some(from), Some(to)) = (old.get(&area), new.get(&area)) else {
            continue;
        };
        let entering = from.entry || to.entry;
        let leaving = from.leaving || to.leaving;
        if !entering && !leaving {
            continue;
        }
        let boundary_moved = moved_areas.contains(&area);
        for &pid in if boundary_moved { &cards } else { &moved_cards } {
            let (Some(card), Some(after)) =
                (scene.placements.get(&pid), proposed.placements.get(&pid))
            else {
                continue;
            };
            let before = from.contains(card)?;
            let now = to.contains(after)?;
            if before == now || (before && !leaving) || (now && !entering) {
                continue;
            }
            if boundary_moved || !held.contains(&pid) {
                return Err("Move the Record directly after reviewing its Area changes, or disable the changes first.".into());
            }
            result.entry(pid).or_default().push(area);
        }
    }
    Ok(result)
}

const TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct Preview {
    target: String,
    change: lince_wire::Change,
    deadline: std::time::Instant,
    reply: mpsc::Sender<Result<engine::area_transition::TransitionPreview, String>>,
}

impl Preview {
    async fn perform(
        &self,
        engine: &engine::Engine,
    ) -> Result<engine::area_transition::TransitionPreview, String> {
        let action = areas::review_action(self.target.clone(), &self.change)?;
        let outcome = tokio::time::timeout_at(self.deadline.into(), engine.act(action, None))
            .await
            .map_err(|_| "Area preview expired.")?
            .map_err(|e| e.to_string())?;
        serde_json::from_value(outcome.data.ok_or("Missing Area preview.")?)
            .map_err(|e| e.to_string())
    }
}

pub(super) async fn submit(
    engine: &engine::Engine,
    action: engine::actions::Action,
    previews: Option<tokio::sync::mpsc::Receiver<Preview>>,
) -> Result<engine::actions::ActionOutcome, engine::EngineError> {
    let Some(mut previews) = previews else {
        return engine.act(action, None).await;
    };
    engine
        .access_scope(true, async {
            let pending = engine.act(action, None);
            tokio::pin!(pending);
            loop {
                tokio::select! {
                    biased;
                    done = &mut pending => return done,
                    Some(preview) = previews.recv() => {
                        let outcome = preview.perform(engine).await;
                        let _ = preview.reply.send(outcome);
                    }
                }
            }
        })
        .await
}

fn await_review<T>(deadline: std::time::Instant, response: mpsc::Receiver<T>) -> Result<T, String> {
    let remaining = deadline
        .checked_duration_since(std::time::Instant::now())
        .ok_or("Area review expired.")?;
    response
        .recv_timeout(remaining)
        .map_err(|_| "Area review interrupted.".to_owned())
}

pub(super) fn check(
    host: &mut Host,
    scene: &Scene,
    proposed: &Scene,
    request: &api::Request,
    plan: Option<&native::Plan>,
    ops: &mut Vec<SceneOp>,
) -> Result<Vec<CrossingReview>, String> {
    let api::Request::Mutate {
        mutation,
        request_id,
        ..
    } = request
    else {
        return Ok(Vec::new());
    };
    if matches!(
        mutation,
        api::Mutation::Undo { .. } | api::Mutation::UndoChanges { .. }
    ) {
        return Ok(Vec::new());
    }
    let (serial, boxes) = match plan.and_then(native::Plan::gesture) {
        Some(Gesture {
            serial,
            edit: LayoutEdit::Boxes(items),
        }) => (*serial, items.as_slice()),
        _ => (0, &[][..]),
    };
    let held = boxes
        .iter()
        .filter(|b| b.record.is_some())
        .map(|b| b.pid)
        .collect();
    let mut possible = candidates(scene, proposed, &held, ops)?;
    let mut records = BTreeSet::new();
    let mut reviews = Vec::new();
    let deadline = std::time::Instant::now() + TIMEOUT;
    for edit in boxes {
        let Some(record) = edit.record else { continue };
        if !records.insert(record) {
            return Err("Move only one card for each Record at a time.".into());
        }
        let (review, answer) =
            CrossingReview::open(format!("area_{request_id}_{}_{record}", edit.row));
        let grabbed = host
            .adder
            .review_drop(serial, edit.clone(), review.clone())
            .ok_or("Canvas closed.")?;
        let (item, poster) =
            await_review(deadline, grabbed)?.ok_or("The held Record changed during the move.")?;
        let (world, change) = await_review(deadline, answer)??;
        let expected = possible.remove(&edit.pid).unwrap_or_default();
        if change.is_some() || !expected.is_empty() {
            let context = DropContext {
                edit: edit.clone(),
                world,
                item,
                expected,
                change: change.clone(),
                review: review.clone(),
                uid: record_uid(scene, edit.pid).map(str::to_string),
                persistent: !lince_journal::temporary::is(scene, edit.workspace),
            };
            let (reply, response) = mpsc::channel();
            let pending = review.clone();
            poster.post(move |w| {
                if std::time::Instant::now() >= deadline
                    || !pending.valid()
                    || reply.send(context.verify(w)).is_err()
                {
                    pending.revoke();
                }
            });
            let (target, observed) = await_review(deadline, response)?.ok_or(
                "The held Record or Area is unavailable. Check the filter and workspace permission."
            )?;
            if let Some(change) = change {
                if change.record != record
                    || !scene
                        .placements
                        .get(&edit.pid)
                        .zip(proposed.placements.get(&edit.pid))
                        .is_some_and(|(before, after)| {
                            before.workspace == edit.workspace
                                && after.workspace == before.workspace
                                && before.pos != after.pos
                        })
                {
                    return Err("The crossing requires a matching Record movement.".into());
                }
                let quantity = change.quantity.is_some();
                let (reply, response) = mpsc::channel();
                plan.and_then(|p| p.previews.as_ref())
                    .ok_or("Only a local gesture can review this Area.")?
                    .try_send(Preview {
                        target,
                        change,
                        deadline,
                        reply,
                    })
                    .map_err(|_| "The Area review is no longer available.")?;
                let preview = await_review(deadline, response)??;
                if quantity && !areas::quantity_matches(&observed, &preview) {
                    return Err("The Record quantity changed during the move.".into());
                }
                if !review.approve(areas::digest(&preview).map_err(|e| e.to_string())?) {
                    return Err("The Area crossing expired.".into());
                }
                if !lince_journal::temporary::is(scene, edit.workspace) {
                    ops.push(areas::pending_layout(
                        proposed, edit.pid, edit.row, record, &review,
                    )?);
                }
            }
        }
        reviews.push(review);
    }
    Ok(reviews)
}

struct DropContext {
    edit: BoxEdit,
    item: lince_wire::ItemId,
    world: lince_wire::dynamics::WorldId,
    change: Option<lince_wire::Change>,
    expected: Vec<Pid>,
    uid: Option<String>,
    review: CrossingReview,
    persistent: bool,
}

impl DropContext {
    fn verify(self, w: &mut lince_content::world::World) -> Option<(String, crate::bus::Value)> {
        let record = self.edit.record?;
        if w.gated()
            || crate::workspace::active(w) != Some(self.edit.workspace)
            || w.items
                .get(&self.item)?
                .record
                .map_or(self.uid.is_none(), |r| r != record)
            || w.cell_source(self.item).is_some()
        {
            return None;
        }
        let ids = w.ext::<balloon::LocalIds>()?;
        let uid = {
            let ids = ids.0.lock().ok()?;
            if ids.source(record).is_some() {
                return None;
            }
            ids.uid(record)?.to_string()
        };
        if !nucleus::valid_uid(&uid, "r") || self.uid.is_some_and(|expected| expected != uid) {
            return None;
        }
        for area in self.expected {
            let owner = w.ext::<crate::areas::Placed>()?.item_of(area)?;
            if !w.area_rules(owner, 0)?.enabled {
                return None;
            }
        }
        let observed = w.store.confirmed(record, crate::fields::QUANTITY);
        if let Some(change) = self.change
            && w.reserve_crossing(self.world, self.edit.row, change, self.review)?
                != self.persistent
        {
            return None;
        }
        Some((uid, observed))
    }
}

#[cfg(test)]
#[path = "crossings/tests.rs"]
mod tests;
