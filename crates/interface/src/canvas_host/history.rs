//! What the scene keeps of the canvas API's history (stage 005d): a canvas edit by a Fiote is
//! recorded as operations with their inverses, not as whole canvas states.
//!
//! The edit itself is the scene ops it plans, committed as one undoable group of the journal,
//! which keeps their guarded inverses with the native edits' (so native undo and the canvas API
//! share one undo order). Beside them the scene keeps, as settings of the scene itself, the
//! history's head (its revision and next workspace identity) and one small setting per retained
//! receipt (its request, digest and receipt), written once when the receipt is new and cleared
//! when it is no longer retained: an edit adds a few hundred bytes to the journal. Until stage
//! 005d the whole history, with a canvas state before and after each of its sixteen receipts, was
//! written again as one setting on every edit; that setting is read once for recovery and then
//! cleared.
//!
//! After a restart the history comes back from these settings: a retry of a recorded request
//! returns its receipt, and an edit captured before the restart inspects again. The canvas states
//! a receipt undoes are kept in memory only, as the journal's inverses are.

use super::*;

/// The key of the history's head, a setting of the scene itself.
pub(super) const HEAD: &str = "canvas.action-head";
/// The prefix of a retained receipt's key; its request id follows.
pub(super) const RECEIPT: &str = "canvas.action-receipt.";

fn receipt_key(request: &str) -> String {
    format!("{RECEIPT}{request}")
}

/// The history the scene records, over the canvas as it is now (`current`): from the head and
/// the receipts of stage 005d, else from the whole-state setting written before it, else a new
/// one.
pub(super) fn recover(
    scene: &Scene,
    current: api::Snapshot,
    registry: Arc<Vec<api::Descriptor>>,
) -> Result<api::State, String> {
    let head =
        setting(scene, Pid::NIL, HEAD).and_then(|t| serde_json::from_str::<api::Head>(t).ok());
    if let Some(head) = head {
        let mut kept: Vec<api::KeptReceipt> = scene
            .settings_of(Pid::NIL)
            .filter(|(key, _)| key.starts_with(RECEIPT))
            .filter_map(|(_, value)| match value {
                Value::Text(text) => serde_json::from_str(text).ok(),
                _ => None,
            })
            .collect();
        kept.sort_by_key(|k| k.receipt.revision);
        let mut state = api::State::restore(current, registry, head, kept)?;
        state.mark_saved_through(state.snapshot.revision);
        return Ok(state);
    }
    if let Some(mut legacy) =
        setting(scene, Pid::NIL, STATE).and_then(|t| serde_json::from_str::<api::State>(t).ok())
    {
        legacy.mark_saved_through(legacy.snapshot.revision);
        legacy.refresh_registry(registry)?;
        legacy.synchronize(current)?;
        return Ok(legacy);
    }
    api::State::new(current, registry)
}

/// The settings that record `next`'s history in a scene that recorded the history before it
/// (`scene`): each receipt not recorded yet, the removal of each one no longer retained, the
/// removal of the whole-state setting of before stage 005d, and the head.
pub(super) fn record(scene: &Scene, next: &api::State) -> Vec<SceneOp> {
    let mut ops = Vec::new();
    let kept = next.kept_receipts();
    let retained: BTreeSet<String> = kept
        .iter()
        .map(|k| receipt_key(&k.receipt.request_id))
        .collect();
    for k in &kept {
        let key = receipt_key(&k.receipt.request_id);
        if setting(scene, Pid::NIL, &key).is_some() {
            continue;
        }
        if let Ok(body) = serde_json::to_string(k) {
            ops.push(SceneOp::Setting {
                pid: Pid::NIL,
                key: key.into(),
                value: Some(Value::Text(body.into())),
            });
        }
    }
    for (key, _) in scene.settings_of(Pid::NIL) {
        if key.starts_with(RECEIPT) && !retained.contains(&**key) {
            ops.push(SceneOp::Setting {
                pid: Pid::NIL,
                key: key.clone(),
                value: None,
            });
        }
    }
    if scene.settings.contains_key(&(Pid::NIL, Text::from(STATE))) {
        ops.push(SceneOp::Setting {
            pid: Pid::NIL,
            key: STATE.into(),
            value: None,
        });
    }
    if let Ok(head) = serde_json::to_string(&next.head()) {
        ops.push(SceneOp::Setting {
            pid: Pid::NIL,
            key: HEAD.into(),
            value: Some(Value::Text(head.into())),
        });
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::{Content, NewPlacement, NewWorkspace, Placement, Workspace, WorldPos, ZAt};

    /// What the journal adds to an entry around its op, at most: the frame's header, the
    /// entry's position, time and group, and its end flag.
    const ENTRY: usize = 40;

    fn desk(items: usize) -> (Scene, Pid) {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Desk", 0),
            settings: Vec::new(),
        })))
        .expect("a workspace");
        for i in 0..items {
            let p = Placement::new(
                Pid::generate(),
                ws,
                Content::Native {
                    kind: crate::sands::SQUARE.into(),
                },
                WorldPos::from_units([100. * i as f64, 50., 0.]),
                [248., 184.],
            );
            s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                placement: p,
                area: None,
                settings: Vec::new(),
                at: ZAt::Top,
            })))
            .expect("a placement");
        }
        (s, ws)
    }

    /// Completion check 3 of stage 005d, the canvas's part: ten canvas edits by a local Fiote,
    /// planned and recorded as the canvas host does, add under 10 KiB to the journal; after a
    /// restart the history recovers from the scene and a retry finds its receipt.
    #[test]
    fn ten_fiote_canvas_edits_add_under_ten_kib_to_the_journal() {
        let (mut scene, ws) = desk(12);
        let view = View {
            active: Some(ws),
            selected: BTreeSet::new(),
            locked: false,
        };
        let registry = Arc::new(factories::registry());
        let mut state: Option<api::State> = None;
        let mut bytes = 0usize;
        let mut last = None;
        for i in 0..10 {
            let index = snapshot::Index::new(&scene).expect("an index");
            let current = snapshot::capture(&scene, &index, &view).expect("a snapshot");
            let mut next = match state.take() {
                Some(mut s) => {
                    s.synchronize(current).expect("synchronized");
                    s
                }
                None => recover(&scene, current, registry.clone()).expect("a history"),
            };
            let before = next.snapshot.clone();
            let request = api::Request::Mutate {
                request_id: nucleus::new_uid("request"),
                expected_revision: before.revision,
                mutation: api::Mutation::Move {
                    placement: before.placements[i].id.clone(),
                    workspace: before.active_workspace,
                    position: [400.0 + 10.0 * i as f64, 300.0],
                },
            };
            let response = next.handle(&request).expect("accepted");
            let mut index = snapshot::Index::new(&scene).expect("an index");
            let mut changes =
                apply::plan(&scene, &mut index, &before, &next.snapshot).expect("planned");
            changes.ops.extend(record(&scene, &next));
            for op in &changes.ops {
                bytes += lince_journal::codec::encoded_len(op) + ENTRY;
                scene.apply(op).expect("applies");
            }
            last = Some((request, response));
            state = Some(next);
        }
        assert!(bytes < 10 * 1024, "ten canvas edits wrote {bytes} bytes");

        // A restart: the history comes back from the scene alone.
        let index = snapshot::Index::new(&scene).expect("an index");
        let current = snapshot::capture(&scene, &index, &view).expect("a snapshot");
        let mut recovered = recover(&scene, current, registry).expect("recovered");
        let (request, response) = last.expect("an edit");
        let api::Response::Receipt { receipt } = response else {
            panic!("a receipt");
        };
        let retried = recovered.handle(&request).expect("a retry");
        let api::Response::Receipt { receipt: again } = retried else {
            panic!("a receipt");
        };
        assert_eq!(again.request_id, receipt.request_id);
        assert_eq!(again.revision, receipt.revision);
        assert_eq!(again.persistence, api::Persistence::Saved);
    }
}
