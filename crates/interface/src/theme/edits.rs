use super::*;
use crate::canvas_host::inspector;
use engine::actions::Action;
use nucleus::canvas::{Mutation, Request, Response, declaration::token_changes};

#[derive(Default)]
pub(super) struct Queue {
    saved: BTreeMap<ItemId, TokenOverrides>,
    pending: BTreeMap<ItemId, TokenOverrides>,
    busy: bool,
}

impl Queue {
    pub(super) fn restore(&mut self, item: ItemId, own: TokenOverrides) -> TokenOverrides {
        self.saved.insert(item, own.clone());
        self.pending.get(&item).cloned().unwrap_or(own)
    }

    pub(super) fn forget(&mut self, items: &[ItemId]) {
        for item in items {
            self.pending.remove(item);
            self.saved.remove(item);
        }
    }

    pub(super) fn queue(&mut self, item: ItemId, own: TokenOverrides) {
        self.pending.insert(item, own);
    }
}

fn tokens(overrides: &TokenOverrides) -> Tokens {
    overrides
        .0
        .iter()
        .map(|(key, value)| (key.identifier().into(), value.display()))
        .collect()
}

fn restore(w: &mut World, k: &Kept, item: ItemId) {
    let themes = theme::themes(w);
    let mut style = themes.item(item);
    let edits = k.edits.borrow();
    style.own = edits
        .pending
        .get(&item)
        .or_else(|| edits.saved.get(&item))
        .cloned()
        .unwrap_or_default();
    drop(edits);
    themes.restore_item(w, item, style);
}

pub(super) fn send(w: &mut World, k: &Kept) {
    if k.edits.borrow().busy {
        return;
    }
    loop {
        let Some((item, own)) = k.edits.borrow_mut().pending.pop_first() else {
            return;
        };
        let Some(pid) = k.pids.borrow().get(&item).copied() else {
            continue;
        };
        let Some(workspace) = k
            .spaces
            .borrow()
            .get(&item)
            .copied()
            .and_then(|pid| crate::workspace::canvas_id(w, pid))
        else {
            restore(w, k, item);
            continue;
        };
        let Some(((runtime, engine), placement)) =
            inspector::backend(w).zip(inspector::placement(w, item, pid))
        else {
            restore(w, k, item);
            w.notices
                .push("Unlock the workspace to save its appearance.".into());
            continue;
        };
        let base = k
            .edits
            .borrow()
            .saved
            .get(&item)
            .cloned()
            .unwrap_or_default();
        if base == own {
            continue;
        }
        k.edits.borrow_mut().busy = true;
        let poster = w.poster();
        runtime.spawn(async move {
            let result = submit(&engine, workspace, placement, &tokens(&base), &tokens(&own)).await;
            poster.post(move |w: &mut World| {
                let Some(k) = w.ext::<Kept>() else { return };
                k.edits.borrow_mut().busy = false;
                if k.pids.borrow().get(&item) == Some(&pid) {
                    if let Err(error) = result {
                        k.edits.borrow_mut().pending.remove(&item);
                        restore(w, &k, item);
                        w.notices.push(error.into());
                    } else {
                        let mut edits = k.edits.borrow_mut();
                        if edits.saved.get(&item) == Some(&base) {
                            edits.saved.insert(item, own.clone());
                        }
                        drop(edits);
                        w.report_operation(
                            item,
                            if own.0.is_empty() {
                                "reset an appearance"
                            } else {
                                "set an appearance"
                            },
                        );
                    }
                }
                send(w, &k);
            });
        });
        return;
    }
}

async fn canvas(engine: &engine::Engine, request: Request) -> Result<Response, String> {
    let output = engine
        .act(
            Action::Canvas {
                canvas: None,
                request,
            },
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
    serde_json::from_value(output.data.ok_or("Missing appearance result.")?)
        .map_err(|e| e.to_string())
}

async fn submit(
    engine: &engine::Engine,
    workspace: u64,
    placement: String,
    base: &Tokens,
    next: &Tokens,
) -> Result<(), String> {
    let Response::Element { element } = canvas(
        engine,
        Request::InspectElement {
            placement: placement.clone(),
            offset: 0,
            limit: 1,
        },
    )
    .await?
    else {
        return Err("Missing component inspection.".into());
    };
    if element.placement.workspace != workspace || element.placement.id != placement {
        return Err("Select the component again after moving it.".into());
    }
    let mut mutations = Vec::new();
    token_changes(
        &mut mutations,
        workspace,
        Some(&placement),
        base,
        &element.placement.metadata.tokens,
        next,
    )?;
    if mutations.is_empty() {
        return Ok(());
    }
    let request = Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: element.revision,
        mutation: Mutation::Batch { mutations },
    };
    let Response::Receipt { .. } = canvas(engine, request).await? else {
        return Err("Missing appearance receipt.".into());
    };
    Ok(())
}
