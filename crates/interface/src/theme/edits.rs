use super::*;
use crate::canvas_host::inspector;
use engine::actions::Action;
use nucleus::canvas::{Mutation, Request, Response, declaration::token_changes};

#[derive(Default)]
pub(super) struct Queue {
    saved: BTreeMap<ItemId, TokenOverrides>,
    pending: BTreeMap<ItemId, TokenOverrides>,
    canvases: BTreeMap<Pid, Tokens>,
    pending_canvases: BTreeMap<Pid, CanvasColours>,
    busy: bool,
}

pub(super) fn colour_tokens(own: CanvasColours) -> Tokens {
    [
        (Token::CanvasBackground, own.background),
        (Token::CanvasGrid, own.grid),
    ]
    .into_iter()
    .filter_map(|(token, color)| {
        let [r, g, b] = color?;
        Some((
            token.identifier().to_owned(),
            TokenValue::Color([r, g, b, 255]).display(),
        ))
    })
    .collect()
}

impl Queue {
    pub(super) fn restored(&mut self, pid: Pid, tokens: &Tokens) {
        self.canvases.insert(
            pid,
            tokens
                .iter()
                .filter(|(key, _)| {
                    key.as_str() == Token::CanvasBackground.identifier()
                        || key.as_str() == Token::CanvasGrid.identifier()
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
    }

    pub(super) fn colours(&self, pid: Pid) -> CanvasColours {
        let color =
            |token: Token| match token.parse(self.canvases.get(&pid)?.get(token.identifier())?)? {
                TokenValue::Color([r, g, b, _]) => Some([r, g, b]),
                _ => None,
            };
        self.pending_canvases
            .get(&pid)
            .copied()
            .unwrap_or_else(|| CanvasColours {
                background: color(Token::CanvasBackground),
                grid: color(Token::CanvasGrid),
            })
    }

    pub(super) fn queue_canvas(&mut self, pid: Pid, colours: CanvasColours) {
        self.pending_canvases.insert(pid, colours);
    }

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

    pub(super) fn previous(&self, item: ItemId) -> TokenOverrides {
        self.pending
            .get(&item)
            .or_else(|| self.saved.get(&item))
            .cloned()
            .unwrap_or_default()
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
        let pending = k.edits.borrow_mut().pending.pop_first();
        let Some((item, own)) = pending else {
            return send_canvas(w, k);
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
    commit(engine, element.revision, mutations).await
}

fn send_canvas(w: &mut World, k: &Kept) {
    loop {
        let Some((pid, colours)) = k.edits.borrow_mut().pending_canvases.pop_first() else {
            return;
        };
        let base = k
            .edits
            .borrow()
            .canvases
            .get(&pid)
            .cloned()
            .unwrap_or_default();
        let next = colour_tokens(colours);
        if base == next {
            continue;
        }
        let Some(((runtime, engine), workspace)) =
            inspector::backend(w).zip(crate::workspace::canvas_id(w, pid))
        else {
            w.notices
                .push("Unlock the workspace to save its colors.".into());
            continue;
        };
        k.edits.borrow_mut().busy = true;
        let poster = w.poster();
        runtime.spawn(async move {
            let result = submit_canvas(&engine, workspace, &base, &next).await;
            poster.post(move |w: &mut World| {
                let Some(k) = w.ext::<Kept>() else { return };
                let mut edits = k.edits.borrow_mut();
                edits.busy = false;
                if let Err(error) = result {
                    edits.pending_canvases.remove(&pid);
                    w.notices.push(error.into());
                } else if edits.canvases.get(&pid).is_none_or(|t| t == &base) {
                    edits.canvases.insert(pid, next);
                }
                drop(edits);
                send(w, &k);
            });
        });
        return;
    }
}

async fn submit_canvas(
    engine: &engine::Engine,
    workspace: u64,
    base: &Tokens,
    next: &Tokens,
) -> Result<(), String> {
    let Response::Snapshot { snapshot } = canvas(
        engine,
        Request::Inspect {
            workspace: Some(workspace),
            selected_only: false,
            offset: 0,
            limit: 1,
        },
    )
    .await?
    else {
        return Err("Missing workspace inspection.".into());
    };
    let current = snapshot
        .workspaces
        .iter()
        .find(|w| w.id == workspace)
        .ok_or("This workspace is no longer available.")?;
    let mut mutations = Vec::new();
    token_changes(
        &mut mutations,
        workspace,
        None,
        base,
        &current.style.tokens,
        next,
    )?;
    commit(engine, snapshot.revision, mutations).await
}

async fn commit(
    engine: &engine::Engine,
    revision: u64,
    mutations: Vec<Mutation>,
) -> Result<(), String> {
    if mutations.is_empty() {
        return Ok(());
    }
    let request = Request::Mutate {
        request_id: nucleus::new_uid("request"),
        expected_revision: revision,
        mutation: Mutation::Batch { mutations },
    };
    let Response::Receipt { .. } = canvas(engine, request).await? else {
        return Err("Missing appearance receipt.".into());
    };
    Ok(())
}
