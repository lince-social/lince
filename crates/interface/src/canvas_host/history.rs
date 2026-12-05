//! What the scene keeps of the canvas API's history (stage 005d): a canvas edit by a Fiote is
//! recorded as operations with their inverses, not as whole canvas states.
//!
//! The edit itself is the scene ops it plans, committed as one undoable group of the journal,
//! which keeps their guarded inverses with the native edits' (so native undo and the canvas API
//! share one undo order). Beside them the scene keeps one small setting of the scene itself per
//! retained receipt, keyed by its request: the request's digest, its receipt and the history's
//! head after it (revision and next workspace identity), in a few dozen bytes ([`encode`]),
//! written once when the receipt is new and cleared when it is no longer retained. Until stage
//! 005d the whole history, with a canvas state before and after each of its sixteen receipts, was
//! written again as one setting on every edit; that setting is read once for recovery and then
//! cleared.
//!
//! After a restart the history comes back from these settings: the newest receipt's head is the
//! history's, a retry of a recorded request returns its receipt, and an edit captured before the
//! restart inspects again. The canvas states a receipt undoes are kept in memory only, as the
//! journal's inverses are.

use super::*;

/// The prefix of a retained receipt's key; its request id follows.
pub(super) const RECEIPT: &str = "canvas.receipt.";
/// The layout of a receipt's setting.
const LAYOUT: u8 = 1;

fn receipt_key(request: &str) -> String {
    format!("{RECEIPT}{request}")
}

/// A receipt's setting: layout, digest, revision, next workspace identity, workspace, affected
/// count and the affected placements' ids. The request id is the key's; a recorded receipt is
/// read back as saved.
fn encode(kept: &api::KeptReceipt, next_workspace_id: u64) -> Vec<u8> {
    let r = &kept.receipt;
    let mut out = Vec::with_capacity(64);
    out.push(LAYOUT);
    out.extend_from_slice(&kept.hash);
    out.extend_from_slice(&r.revision.to_le_bytes());
    out.extend_from_slice(&next_workspace_id.to_le_bytes());
    match r.workspace {
        Some(ws) => {
            out.push(1);
            out.extend_from_slice(&ws.to_le_bytes());
        }
        None => out.push(0),
    }
    out.extend_from_slice(&(r.affected_count as u64).to_le_bytes());
    let ids: Vec<&String> = r
        .affected_placements
        .iter()
        .filter(|id| id.len() <= usize::from(u16::MAX))
        .take(at, usize::from(u16::MAX))
        .collect();
    out.extend_from_slice(&(ids.len() as u16).to_le_bytes());
    for id in ids {
        out.extend_from_slice(&(id.len() as u16).to_le_bytes());
        out.extend_from_slice(id.as_bytes());
    }
    out
}

/// The next `n` bytes of `at`, which moves past them.
fn take<'a>(at: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let slice: &'a [u8] = *at;
    if slice.len() < n {
        return None;
    }
    let (head, rest) = slice.split_at(n);
    *at = rest;
    Some(head)
}

fn u64_of(b: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(b.try_into().ok()?))
}

/// Reads what [`encode`] wrote for the request `request`: the receipt and the next workspace
/// identity after it.
fn decode(request: &str, bytes: &[u8]) -> Option<(api::KeptReceipt, u64)> {
    let mut rest = bytes;
    let at = &mut rest;
    if take(at, 1)? != [LAYOUT] {
        return None;
    }
    let hash: [u8; 32] = take(at, 32)?.try_into().ok()?;
    let revision = u64_of(take(at, 8)?)?;
    let next_workspace_id = u64_of(take(at, 8)?)?;
    let workspace = match take(at, 1)? {
        [0] => None,
        [1] => Some(u64_of(take(at, 8)?)?),
        _ => return None,
    };
    let affected_count = usize::try_from(u64_of(take(at, 8)?)?).ok()?;
    let n = u16::from_le_bytes(take(at, 2)?.try_into().ok()?);
    let mut affected_placements = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let len = u16::from_le_bytes(take(at, 2)?.try_into().ok()?);
        affected_placements.push(String::from_utf8(take(at, usize::from(len))?.to_vec()).ok()?);
    }
    if !at.is_empty() {
        return None;
    }
    Some((
        api::KeptReceipt {
            hash,
            receipt: api::Receipt {
                request_id: request.to_owned(),
                revision,
                persistence: api::Persistence::Saved,
                affected_placements,
                affected_count,
                workspace,
            },
        },
        next_workspace_id,
    ))
}

/// The history the scene records, over the canvas as it is now (`current`): from the receipts
/// of stage 005d, else from the whole-state setting written before it, else a new one.
pub(super) fn recover(
    scene: &Scene,
    current: api::Snapshot,
    registry: Arc<Vec<api::Descriptor>>,
) -> Result<api::State, String> {
    let mut kept: Vec<(api::KeptReceipt, u64)> = scene
        .settings_of(Pid::NIL)
        .filter_map(|(key, value)| {
            let request = key.strip_prefix(RECEIPT)?;
            match value {
                Value::Bytes(bytes) => decode(request, bytes),
                _ => None,
            }
        })
        .collect();
    if !kept.is_empty() {
        kept.sort_by_key(|(k, _)| k.receipt.revision);
        let head = api::Head {
            revision: kept
                .iter()
                .map(|(k, _)| k.receipt.revision)
                .max()
                .unwrap_or(0),
            next_workspace_id: kept.iter().map(|(_, n)| *n).max().unwrap_or(0),
        };
        let kept = kept.into_iter().map(|(k, _)| k).collect();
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
/// (`scene`): each receipt not recorded yet, with the head after it; the removal of each one no
/// longer retained; and the removal of the whole-state setting of before stage 005d.
pub(super) fn record(scene: &Scene, next: &api::State) -> Vec<SceneOp> {
    let mut ops = Vec::new();
    let kept = next.kept_receipts();
    let next_workspace_id = next.head().next_workspace_id;
    let retained: BTreeSet<String> = kept
        .iter()
        .map(|k| receipt_key(&k.receipt.request_id))
        .collect();
    for k in &kept {
        let key = receipt_key(&k.receipt.request_id);
        if scene
            .settings
            .contains_key(&(Pid::NIL, Text::from(key.as_str())))
        {
            continue;
        }
        ops.push(SceneOp::Setting {
            pid: Pid::NIL,
            key: key.into(),
            value: Some(Value::Bytes(encode(k, next_workspace_id).into())),
        });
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
