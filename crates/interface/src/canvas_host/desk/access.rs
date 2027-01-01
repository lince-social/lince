use super::*;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
pub(super) struct Candidate {
    pub pid: Pid,
    pub pairing: bool,
    pub title: String,
    pub editable: bool,
    pub relation: bool,
    pub parts: Option<parts::Scope>,
    pub existing: Option<Arc<Pieces>>,
}

pub(super) struct Prompt {
    pub reuse: bool,
    pub work: Work,
    pub choices: Vec<Candidate>,
    pub workspace_name: String,
    pub send: tokio::sync::mpsc::Sender<Work>,
}

struct Banner {
    who: String,
    order: u64,
    pending: Option<Prompt>,
    text: String,
    sketch: Vec<Pid>,
    grant: Grant,
}

#[derive(Clone)]
pub(super) struct TurnContext {
    pub ws: Pid,
    pub selected: BTreeSet<Pid>,
    pub conversation: Option<Pid>,
}

struct Access {
    subjects: RefCell<BTreeMap<String, TurnContext>>,
    rows: RefCell<BTreeMap<Key, Banner>>,
    changed: Signal<u64>,
}
fn state(w: &mut World) -> Rc<Access> {
    if let Some(s) = w.ext::<Access>() {
        return s;
    }
    let changed = w.within(w.rt.root(), |w| w.signal(0));
    let s = Rc::new(Access {
        subjects: RefCell::default(),
        rows: RefCell::default(),
        changed,
    });
    w.set_ext(s.clone());
    s
}
fn bump(w: &mut World, s: &Access) {
    let n = w.peek(s.changed).unwrap_or(0);
    w.set(s.changed, n.wrapping_add(1));
}

pub(crate) fn stop(w: &mut World, target: Option<(&str, &str)>) {
    if let Some((record, thread)) = target {
        turn(w, (record.to_owned(), thread.to_owned()), true, None);
    } else if let Some(s) = w.ext::<Access>() {
        s.subjects.borrow_mut().clear();
        for (_, b) in std::mem::take(&mut *s.rows.borrow_mut()) {
            b.grant.revoke();
            if let Some(p) = b.pending {
                p.work.fail(WorkspaceCall::STOPPED);
            }
        }
        bump(w, &s);
    }
}

pub(crate) fn turn(w: &mut World, key: Key, stop: bool, source: Option<ItemId>) {
    let s = state(w);
    if stop {
        if s.rows
            .borrow()
            .get(&key)
            .is_some_and(|b| b.pending.is_some())
        {
            decline(w, &key, WorkspaceCall::STOPPED);
        } else if let Some(b) = s.rows.borrow_mut().get_mut(&key) {
            b.grant.interrupt();
            b.text = "Stopped · completed edits kept".into();
            bump(w, &s);
        }
        return;
    }
    if let Some(b) = s.rows.borrow().get(&key) {
        b.grant.interrupt();
    }
    s.subjects.borrow_mut().remove(&key.1);
    if let Some(ws) = crate::workspace::active(w) {
        let selected = w
            .ext::<lince_components::castles::Castles>()
            .and_then(|c| w.peek(c.selection))
            .unwrap_or_default();
        let map = w.ext::<crate::areas::Placed>();
        let conversation = source.and_then(|id| map.as_ref()?.pid_of(id));
        let selected = selected
            .into_iter()
            .filter_map(|id| map.as_ref()?.pid_of(id))
            .collect();
        s.subjects.borrow_mut().insert(
            key.1,
            TurnContext {
                ws,
                selected,
                conversation,
            },
        );
    }
}

pub(crate) fn switched(w: &mut World) {
    let Some(s) = w.ext::<Access>() else { return };
    let current = crate::workspace::active(w);
    s.rows.borrow_mut().retain(|_, b| {
        if Some(b.grant.ws) != current {
            b.grant.interrupt();
            b.grant.images.store(false, Ordering::Release);
            if let Some(p) = b.pending.take() {
                b.grant.revoke();
                p.work
                    .fail("Workspace changed while waiting for permission");
                return false;
            }
            b.text = "Paused · workspace changed".into();
        }
        true
    });
    bump(w, &s);
}

pub(super) fn subject(w: &mut World, key: &Key) -> Option<TurnContext> {
    state(w).subjects.borrow().get(&key.1).cloned()
}

pub(super) fn offer_placement(
    w: &mut World,
    mut work: Work,
    entry: crate::store::Entry,
    send: tokio::sync::mpsc::Sender<Work>,
) {
    let access = state(w);
    let anchor = match access.subjects.borrow().get(&work.call.thread) {
        Some(turn) if turn.ws != work.grant.ws => {
            return work.fail("The conversation moved. Inspect the workspace again.");
        }
        Some(turn) => turn.conversation,
        None => None,
    };
    let workspace_name = work.grant.label.clone();
    work.placement = Some((anchor, entry));
    offer(
        w,
        Prompt {
            reuse: true,
            work,
            choices: Vec::new(),
            workspace_name,
            send,
        },
    );
}

pub(super) fn offer(w: &mut World, p: Prompt) {
    let s = state(w);
    let key = p.work.key();
    if !p.work.live() || w.gated() || crate::workspace::active(w) != Some(p.work.grant.ws) {
        p.work
            .fail("The workspace changed or locked. Inspect again.");
        return;
    }
    let mut rows = s.rows.borrow_mut();
    if rows
        .get(&key)
        .is_some_and(|b| b.pending.as_ref().is_some_and(|p| p.work.live()))
    {
        p.work.fail("A decision is already pending in this thread");
        return;
    }
    let grant = p.work.grant.clone();
    let who = if p.work.call.who.trim().is_empty() {
        key.0.clone()
    } else {
        p.work.call.who.clone()
    };
    let order = w.peek(s.changed).unwrap_or(0);
    let waiting = key.clone();
    w.after(WorkspaceCall::TIMEOUT.as_nanos() as u64, move |w| {
        let s = state(w);
        let expired = s
            .rows
            .borrow()
            .get(&waiting)
            .is_some_and(|b| b.order == order && b.pending.is_some());
        if expired {
            decline(w, &waiting, "Workspace request expired");
        }
    });
    if p.reuse {
        let Some(current) = rows
            .get_mut(&key)
            .filter(|b| Arc::ptr_eq(&b.grant.live, &grant.live))
        else {
            return p.work.fail("Workspace access expired. Inspect again.");
        };
        current.order = order;
        current.pending = Some(p);
    } else if let Some(old) = rows.insert(
        key,
        Banner {
            who,
            order,
            pending: Some(p),
            grant,
            text: String::new(),
            sketch: Vec::new(),
        },
    ) {
        old.grant.revoke();
    }
    drop(rows);
    bump(w, &s);
}

pub(super) fn status(w: &mut World, key: Key, grant: &Grant, text: String, sketch: Vec<Pid>) {
    let s = state(w);
    if let Some(b) = s.rows.borrow_mut().get_mut(&key)
        && Arc::ptr_eq(&b.grant.live, &grant.live)
    {
        b.text = text;
        b.sketch = sketch;
    }
    bump(w, &s);
}

fn decline(w: &mut World, key: &Key, reason: &str) {
    let s = state(w);
    let mut rows = s.rows.borrow_mut();
    if let Some(b) = rows.get_mut(key)
        && b.pending.as_ref().is_some_and(|p| p.reuse)
        && let Some(prompt) = b.pending.take()
    {
        if reason == WorkspaceCall::STOPPED {
            b.grant.interrupt();
        }
        b.text = if prompt.work.placement.is_some() {
            "Store placement cancelled"
        } else {
            "Layout request cancelled"
        }
        .into();
        prompt.work.fail(reason);
        drop(rows);
        bump(w, &s);
        return;
    }
    drop(rows);
    remove(w, key, reason);
}

pub(super) fn remove(w: &mut World, key: &Key, reason: &str) {
    let s = state(w);
    if let Some(b) = s.rows.borrow_mut().remove(key) {
        b.grant.revoke();
        if let Some(p) = b.pending {
            p.work.fail(reason);
        }
    }
    bump(w, &s);
}
fn allow(w: &mut World, key: &Key, order: u64, choice: Option<&Candidate>) {
    let s = state(w);
    if w.gated() {
        return;
    }
    let mut rows = s.rows.borrow_mut();
    let Some(b) = rows.get_mut(key).filter(|b| b.order == order) else {
        return;
    };
    let Some(mut p) = b.pending.take() else {
        return;
    };
    if !p.work.live() || crate::workspace::active(w) != Some(b.grant.ws) {
        p.work.fail("Request expired or workspace changed");
        drop(rows);
        remove(w, key, "Request expired or workspace changed");
        return;
    }
    if p.work.call.request["op"] == "nearby" {
        if !p.reuse {
            rows.remove(key);
        }
        drop(rows);
        if let Err(e) = p.send.try_send(p.work) {
            e.into_inner().fail("Workspace unavailable");
        }
        bump(w, &s);
        return;
    }
    if let Some((anchor, _)) = p.work.placement {
        let subjects = s.subjects.borrow();
        let turn = subjects.get(&key.1);
        if turn.is_some_and(|t| t.ws != b.grant.ws) || turn.and_then(|t| t.conversation) != anchor {
            p.work
                .fail("The conversation moved. Ask again from the intended Fiote.");
            drop(rows);
            bump(w, &s);
            return;
        }
    } else {
        b.grant.pairing = choice.filter(|c| c.pairing).map(|c| c.pid);
        b.grant.subject = choice
            .filter(|c| !c.pairing && c.existing.is_none())
            .map(|c| c.pid);
        b.grant.existing = choice.and_then(|c| c.existing.clone()).unwrap_or_default();
        b.grant.editable = choice.is_some_and(|c| c.editable);
        b.grant.relation = choice.is_some_and(|c| c.relation);
        b.grant.parts = choice.and_then(|c| c.parts.clone());
        b.grant.label = choice.map_or_else(|| p.workspace_name.clone(), |c| c.title.clone());
        p.work.grant = b.grant.clone();
    }
    b.text = if p.work.placement.is_some() {
        "Placing item…"
    } else {
        "Inspecting…"
    }
    .into();
    if let Err(e) = p.send.try_send(p.work) {
        b.grant.revoke();
        b.text = "Desktop unavailable".to_owned();
        e.into_inner().fail("Workspace unavailable");
    }
    drop(rows);
    bump(w, &s);
}

pub(crate) fn pending(w: &mut World, item: lince_content::vocab::ItemId) -> Vec<(String, String)> {
    if w.cell_source(item).is_some() {
        return Vec::new();
    }
    let s = state(w);
    w.get(s.changed);
    let rows = s.rows.borrow();
    let mut waiting: Vec<_> = rows
        .iter()
        .filter(|(_, b)| b.pending.as_ref().is_some_and(|p| p.work.live()))
        .collect();
    waiting.sort_by_key(|(_, b)| b.order);
    waiting
        .into_iter()
        .map(|((record, thread), _)| (thread.clone(), record.clone()))
        .collect()
}

pub(crate) fn grants(
    w: &mut World,
    item: lince_content::vocab::ItemId,
) -> Vec<lince_component_hosts::FioteGrant> {
    let s = state(w);
    w.get(s.changed);
    if w.cell_source(item).is_some() {
        return Vec::new();
    }
    let rows = s.rows.borrow();
    rows.iter()
        .filter(|(_, b)| b.pending.is_none() && b.grant.live.load(Ordering::Acquire))
        .map(|((record, thread), b)| lince_component_hosts::FioteGrant {
            key: format!("{record}\u{1f}{thread}"),
            who: b.who.clone(),
            thread: thread.clone(),
            target: b.grant.label.clone(),
            relation_only: b.grant.relation,
            has_sketch: !b.grant.relation && !b.sketch.is_empty(),
            shares_view: b.grant.images.load(Ordering::Acquire),
        })
        .collect()
}

pub(crate) fn show_sketch(w: &mut World, near: ItemId, key: &str) {
    if let Some((record, thread)) = key.split_once('\u{1f}') {
        reveal(w, near, &(record.to_owned(), thread.to_owned()));
    }
}

pub(crate) fn show_copy(w: &mut World, ws: Pid, original: Pid, items: &[crate::adding::NewItem]) {
    if w.gated()
        || crate::workspace::active(w) != Some(ws)
        || !items.iter().all(|item| {
            item.placement.pin.is_none()
                && matches!(
                    kind(&item.placement),
                    Some(sands::EDITABLE | sands::TEXT | sands::SQUARE)
                )
        })
    {
        return;
    }
    if let Some(near) = w
        .ext::<crate::areas::Placed>()
        .and_then(|p| p.item_of(original))
        && let Some(placing) = w.ext::<crate::store::Placing>()
        && let Some(adder) = &placing.adder
    {
        adder.show_sketch(
            ws,
            near,
            items.iter().map(|item| item.placement.pid).collect(),
        );
    }
}

fn reveal(w: &mut World, near: ItemId, key: &Key) -> bool {
    if w.gated() || w.cell_source(near).is_some() {
        return false;
    }
    let s = state(w);
    let rows = s.rows.borrow();
    let Some(b) = rows.get(key) else { return false };
    b.pending.is_none()
        && b.grant.live.load(Ordering::Acquire)
        && !b.sketch.is_empty()
        && crate::workspace::active(w) == Some(b.grant.ws)
        && w.ext::<crate::store::Placing>()
            .and_then(|placing| placing.adder.clone())
            .is_some_and(|adder| adder.show_sketch(b.grant.ws, near, b.sketch.clone()))
}

pub(crate) fn revoke(w: &mut World, key: &str) {
    if let Some((record, thread)) = key.split_once('\u{1f}') {
        remove(
            w,
            &(record.to_owned(), thread.to_owned()),
            "The operator revoked workspace access",
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Controls {
    Requests,
    Held(ItemId),
    All,
}

pub(crate) fn controls(w: &mut World, parent: NodeIdx, thread: String, show: Controls) {
    let s = state(w);
    w.effect(move |w| {
        w.get(s.changed);
        let rows = s.rows.borrow();
        let mut waiting = rows
            .iter()
            .filter(|((_, t), b)| {
                (*t == thread || nucleus::valid_uid(t, "mcp"))
                    && b.pending.as_ref().is_some_and(|p| p.work.live())
            })
            .collect::<Vec<_>>();
        waiting.sort_by_key(|(_, b)| b.order);
        let count = waiting.len();
        let held = rows.iter().filter(|((_, t), b)| {
            (*t == thread || nucleus::valid_uid(t, "mcp"))
                && b.pending.is_none()
                && b.grant.live.load(Ordering::Acquire)
        });
        let locate = match show {
            Controls::Held(near) if held.clone().nth(1).is_some() => Some(near),
            _ => None,
        };
        for (key, b) in waiting.into_iter().take(1).chain(held) {
            if (show == Controls::Requests && b.pending.is_none())
                || (matches!(show, Controls::Held(_)) && b.pending.is_some())
            {
                continue;
            }
            w.untrack(|w| banner(w, parent, &s, key, b, count, locate));
        }
    });
}

fn banner(
    w: &mut World,
    parent: NodeIdx,
    s: &Rc<Access>,
    key: &Key,
    b: &Banner,
    count: usize,
    locate: Option<ItemId>,
) {
    let order = b.order;
    let card = look::column(w, parent, 4.);
    w.part_key(card, "geist-authority");
    let row = look::wrap_row(w, card);
    if let Some(p) = &b.pending {
        let editable = p.choices.iter().any(|c| c.editable);
        let scope = if p.choices.iter().any(|c| c.existing.is_some()) {
            "Read and edit selected group"
        } else if p.choices.iter().any(|c| c.parts.is_some()) {
            "Share part positions and colors · allow moves, grouping and color edits"
        } else if editable {
            "Read and edit chosen Sand"
        } else if p.choices.is_empty() {
            "Start here"
        } else {
            "Inspect and visit tabs"
        };
        let layout = p.work.call.request["op"] == "nearby";
        let label = match p.work.placement {
            None if layout => format!(
                "{} asks for nearby item types, IDs, sizes and positions once. No contents or images will be shared.",
                b.who
            ),
            None if p.choices.iter().any(|c| c.pairing) => format!(
                "{} asks to inspect the pairing controls and local contact name, visit Organ tabs and create sketches in {}. The pairing code stays private.",
                b.who, p.workspace_name
            ),
            None if p.choices.iter().any(|c| c.relation) => format!(
                "{} asks for access in {}. Choosing a Relation graph allows only changing its saved Protein and undoing that change.",
                b.who, p.workspace_name
            ),
            Some((anchor, entry)) => {
                let request = &p.work.call.request;
                let location = edits::placement_description(request, anchor);
                let protein = request["protein"]
                    .as_str()
                    .map_or_else(String::new, |name| format!(" using Protein {name}"));
                format!(
                    "{} asks to place {}{protein} {location}.",
                    b.who, entry.name
                )
            }
            None => format!(
                "{} asks to create, edit and save sketches · {} · {scope}",
                b.who, p.workspace_name
            ),
        };
        let name = look::label(w, row, look::BODY, look::INK, &label);
        w.semantics(
            name,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Label,
                name: Some(label.into()),
                live: Some(lince_content::rows::Live::Polite),
                ..Default::default()
            },
        );
        if count > 1 {
            look::label(w, row, look::SMALL, look::MUTED, &format!("1 of {count}"));
        }
        let many = p.choices.len() > 1;
        let choices: Vec<_> = if p.choices.is_empty() {
            vec![None]
        } else {
            p.choices.iter().cloned().map(Some).collect()
        };
        for choice in choices {
            let pid = choice
                .as_ref()
                .map(|c| c.pid)
                .or_else(|| p.work.placement.and_then(|(anchor, _)| anchor));
            let label = choice.as_ref().map_or_else(
                || {
                    if layout {
                        return "Share nearby layout once".into();
                    }
                    p.work.placement.map_or_else(
                        || "Allow here".to_string(),
                        |(_, e)| format!("Place {}", e.name),
                    )
                },
                |c| {
                    if c.relation {
                        format!("Allow Protein changes · {}", c.title)
                    } else if c.parts.is_some() {
                        format!("Allow part edits · {}", c.title)
                    } else {
                        format!("Allow here · {}", c.title)
                    }
                },
            );
            let k = key.clone();
            let n = look::button(w, row, &label, move |w| {
                allow(w, &k, order, choice.as_ref())
            });
            if let Some(h) = w.rows.handlers.get_mut(&n) {
                h.keep_selection = true;
            }
            if let Some(pid) = pid {
                w.on_hover(n, move |w, _, over| {
                    let target = w
                        .ext::<crate::areas::Placed>()
                        .and_then(|map| map.item_of(pid))
                        .and_then(|id| {
                            let [x, y] = w.items.get(&id)?.size;
                            Some((id, 0, [0., 0., x, y]))
                        });
                    w.highlight(if over { target } else { None });
                });
            }
        }
        if many {
            look::label(w, row, look::SMALL, look::MUTED, "Hover to locate");
        }
    } else {
        look::label(
            w,
            row,
            look::BODY,
            look::INK,
            &format!("{} · {} · {}", b.who, b.grant.label, b.text),
        );
        if let Some(near) = locate
            && !b.sketch.is_empty()
        {
            let popup = w.rows.item[parent as usize];
            let key = key.clone();
            let n = look::button(w, row, "Show on canvas", move |w| {
                if reveal(w, near, &key) {
                    lince_controls::popup::close(w, popup);
                }
            });
            look::tip(
                w,
                n,
                "Bring the sketch and this conversation into view.",
                false,
            );
            if let Some(h) = w.rows.handlers.get_mut(&n) {
                h.keep_selection = true;
            }
        }
    }
    if b.pending.is_none() && !b.grant.relation {
        let on = b.grant.images.load(Ordering::Acquire);
        let g = b.grant.clone();
        let st = s.clone();
        let n = look::button(
            w,
            row,
            if on {
                "Stop sharing view"
            } else {
                "Share sketch view"
            },
            move |w| {
                g.images.store(!on, Ordering::Release);
                bump(w, &st);
            },
        );
        look::tip(
            w,
            n,
            "Share sketch pieces, the capture-enabled subject and their open popups with this conversation on request.",
            false,
        );
        if let Some(h) = w.rows.handlers.get_mut(&n) {
            h.keep_selection = true;
        }
    }
    let k = key.clone();
    let n = look::button(
        w,
        row,
        if b.pending.is_some() {
            "Decline"
        } else {
            "Revoke access"
        },
        move |w| {
            if state(w)
                .rows
                .borrow()
                .get(&k)
                .is_some_and(|b| b.order == order)
            {
                decline(w, &k, WorkspaceCall::DECLINED)
            }
        },
    );
    if let Some(h) = w.rows.handlers.get_mut(&n) {
        h.keep_selection = true;
    }
    w.on_cleanup(|w| w.highlight(None));
}
