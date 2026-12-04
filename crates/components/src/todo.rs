//! The Todo (`05ah`), with the design's changes (`05u` #31, `05f` §8): one continuous list in
//! which only the rows in view exist, and edits shown at once (a completed task leaves the list
//! at once; a refusal brings it back with its reason). Its view state is kept apart from its rows,
//! per item ([`TodoStore`]): it survives the item being released and rebuilt, and it is what the
//! workspace saves (#34). Its query belongs to the item: paused while the item has no rows, ended
//! when the Todo is closed.

use crate::parts;
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId, Value};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{Action, Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The focus queue when no Protein is named (`05ah` #8).
pub const FOCUS_QUEUE: &str =
    "focus queue: plain Records with quantity below zero, prerequisites first, then by creation";
/// The operations the Todo reports, which the tutorial may ask for or forbid (`05ah` #35).
pub const OP_COMPLETE: &str = "complete a task";
pub const OP_UNDO: &str = "undo a task";
/// The longest Protein reference, in bytes (`05ah` #9).
pub const MAX_PROTEIN_BYTES: usize = 1024;
/// How much of a body a row shows, in characters (`05ah` #14).
pub const BODY_CHARS: usize = 1000;

/// Previous and Next move the selection this many tasks (the old page).
const PAGE: u32 = 40;
/// An entry's padding and estimated height (its buttons' line, a gap and its 12 px line, padded),
/// and the text of the list's message when it has no rows (16 px).
const ENTRY_PAD: f32 = 6.0;
const ENTRY_H: f32 = 2.0 * ENTRY_PAD + parts::BUTTON_MIN_H + parts::GAP + parts::STATUS * 1.2;
const EMPTY_TEXT: f32 = 16.0;
const CONNECTING: &str = "Connecting to the focus queue…";
const LOADING: &str = "Loading tasks…";
const LIVE: &str = "Live · j/k or arrows select; Enter or Space completes";

/// The Todo's settings, saved with the workspace (`05ah` #34).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TodoDef {
    pub sub: SubId,
    /// A saved Protein's name, slug or uid; empty: the focus queue.
    pub protein: Arc<str>,
    pub show_ids: bool,
    /// The unsent text of "New task".
    pub new_task: Arc<str>,
}

/// What a Todo keeps apart from its rows (`05ah` step 2).
struct Kept {
    sub: SubId,
    /// The Protein the query uses; empty: the focus queue.
    protein: Signal<Arc<str>>,
    show_ids: Signal<bool>,
    /// The selected position, and the Record there: the selection follows its task through new
    /// results, and keeps its position when the task is gone (#24).
    selected: Signal<u32>,
    selected_rec: Cell<Option<RecordId>>,
    /// A message for the status line; empty: the save state of the last change, or the query's.
    status: Signal<Arc<str>>,
    /// The last edit made here; its save state is the status while no message replaces it.
    last_change: Signal<Option<(RecordId, FieldId)>>,
    /// Remembered completions: (Record, quantity before), at most 100 (#30).
    completions: RefCell<Vec<(RecordId, Value)>>,
    /// The two fields' text while the item has no rows; the two fields while it has.
    protein_text: RefCell<Arc<str>>,
    new_task: RefCell<Arc<str>>,
    fields: Cell<Option<(NodeIdx, NodeIdx)>>,
}

/// The Todos' kept state, by item, outside every item's scope.
#[derive(Default)]
pub struct TodoStore {
    kept: PerItem<Kept>,
}

impl TodoStore {
    fn kept(&self, w: &mut World, item: ItemId, def: &TodoDef) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| Kept {
            sub: def.sub,
            protein: w.signal(def.protein.clone()),
            show_ids: w.signal(def.show_ids),
            selected: w.signal(0u32),
            selected_rec: Cell::new(None),
            status: w.signal(Arc::<str>::from(CONNECTING)),
            last_change: w.signal(None),
            completions: RefCell::new(Vec::new()),
            protein_text: RefCell::new(def.protein.clone()),
            new_task: RefCell::new(def.new_task.clone()),
            fields: Cell::new(None),
        })
    }

    /// The settings to save with the workspace (#34): the Protein name, the ids toggle and the
    /// unsent text of "New task" (from the fields while the item has rows).
    pub fn settings(&self, w: &World, item: ItemId) -> Option<TodoDef> {
        let k = self.kept.get(w, item)?;
        let live = k.fields.get();
        let text = |n: Option<NodeIdx>, kept: &RefCell<Arc<str>>| {
            n.and_then(|n| w.field_text(n))
                .map(Arc::from)
                .unwrap_or_else(|| kept.borrow().clone())
        };
        Some(TodoDef {
            sub: k.sub,
            protein: text(live.map(|f| f.0), &k.protein_text),
            show_ids: w.peek(k.show_ids).unwrap_or(false),
            new_task: text(live.map(|f| f.1), &k.new_task),
        })
    }

    /// The Todo was closed: its kept state goes with it.
    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

/// One build of a Todo: its kept state and what its rows derive from the query.
struct State {
    k: Rc<Kept>,
    item: ItemId,
    open: Memo<Vec<(RowKey, RecordId)>>,
}

fn query_of(protein: &str) -> Arc<str> {
    if protein.is_empty() {
        FOCUS_QUEUE.into()
    } else {
        protein.into()
    }
}

fn demand(w: &World) -> SubDemand {
    let fields: Vec<_> = ["head", "slug", "body", "quantity"]
        .iter()
        .filter_map(|f| w.schema.id(f))
        .collect();
    SubDemand {
        live: true,
        window: 0..u32::MAX,
        fields: fields.into(),
        keys_only: false,
    }
}

fn loaded(w: &World, sub: SubId) -> bool {
    w.store.subs.get(&sub).is_some_and(|s| s.rev > 0)
}

fn say(w: &mut World, k: &Kept, msg: &str) {
    w.set(k.status, Arc::from(msg));
}

fn title_of(w: &mut World, r: RecordId) -> Arc<str> {
    for f in ["head", "slug"] {
        if let Some(id) = w.schema.id(f) {
            let v = w.cell(r, id);
            if !matches!(v, Value::None) && !v.display().is_empty() {
                return v.display();
            }
        }
    }
    format!("#{r}").into()
}

/// The checks of #27, then quantity = 0, shown at once (#25, #26).
fn complete(w: &mut World, st: &State, rec: Option<RecordId>) {
    let k = &st.k;
    if !w.operation_allowed(OP_COMPLETE) {
        return say(w, k, "The tutorial does not allow completing a task now");
    }
    if !loaded(w, k.sub) {
        return say(w, k, "Wait for the task queue to load");
    }
    let Some(q) = w.schema.id("quantity") else {
        return say(
            w,
            k,
            "The selected Protein must include quantity to complete tasks",
        );
    };
    let Some(r) = rec else {
        return say(w, k, "Select a task first");
    };
    let open = w.untrack(|w| w.read(st.open));
    if !open.iter().any(|&(_, x)| x == r) {
        return say(w, k, "The task is no longer in this queue");
    }
    let before = w.store.peek(r, q);
    match before {
        Value::Int(0) => return say(w, k, "This task is already complete"),
        Value::Int(_) | Value::Float(_) => {}
        _ => return say(w, k, "Task quantity is invalid"),
    }
    w.mutate(r, q, Value::Int(0));
    {
        let mut c = k.completions.borrow_mut();
        c.push((r, before));
        if c.len() > 100 {
            c.remove(0);
        }
    }
    w.set(k.last_change, Some((r, q)));
    say(w, k, "");
    w.report_operation(st.item, OP_COMPLETE);
}

/// "Undo completion" (#30).
fn undo(w: &mut World, st: &State) {
    let k = &st.k;
    if !w.operation_allowed(OP_UNDO) {
        return say(w, k, "The tutorial does not allow undoing a completion now");
    }
    let last = k.completions.borrow_mut().pop();
    match (last, w.schema.id("quantity")) {
        (Some((r, before)), Some(q)) => {
            w.mutate(r, q, before);
            w.set(k.last_change, Some((r, q)));
            say(w, k, "");
            w.report_operation(st.item, OP_UNDO);
        }
        _ => say(w, k, "There is no completion to undo"),
    }
}

/// "Use Protein" and "Refresh" start the query again: "Loading tasks…", an empty list, the
/// selection back at the first row (#11).
fn restart(w: &mut World, st: &State) {
    let k = &st.k;
    say(w, k, LOADING);
    w.set(k.last_change, None);
    w.set(k.selected, 0);
    k.selected_rec.set(None);
    let protein = w.peek(k.protein).unwrap_or_default();
    let d = demand(w);
    w.subscribe(k.sub, query_of(&protein), d);
}

fn select(w: &mut World, st: &State, open: &[(RowKey, RecordId)], i: u32) {
    w.set(st.k.selected, i);
    st.k.selected_rec.set(open.get(i as usize).map(|x| x.1));
}

/// The builder of a Todo item, with its own kept state.
pub fn todo(def: TodoDef) -> Builder {
    todo_in(def, Rc::new(TodoStore::default()))
}

/// The builder of a Todo item whose kept state lives in `store` (the Program reads the settings
/// to save from it, [`TodoStore::settings`]).
pub fn todo_in(def: TodoDef, store: Rc<TodoStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let k = store.kept(w, item, &def);
        let sub = k.sub;
        let (q, head) = (w.schema.id("quantity"), w.schema.id("head"));
        let protein = w.peek(k.protein).unwrap_or_default();
        let d = demand(w);
        w.open_query(item, sub, query_of(&protein), d);
        let k1 = k.clone();
        let open = w.memo(move |w| {
            let keys = w.sub_keys(sub);
            let recs = w
                .store
                .subs
                .get(&sub)
                .map(|s| s.records.clone())
                .unwrap_or_default();
            let done: Vec<RecordId> = k1.completions.borrow().iter().map(|c| c.0).collect();
            keys.into_iter()
                .map(|key| (key, recs.get(&key).copied().unwrap_or(key)))
                .filter(|&(_, r)| {
                    let zero = q.is_some_and(|q| w.cell(r, q) == Value::Int(0));
                    !(zero && done.contains(&r))
                })
                .collect::<Vec<_>>()
        });
        let st = Rc::new(State {
            k: k.clone(),
            item,
            open,
        });
        let col = parts::frame(w, root, crate::look::tr(crate::look::Tr::TodoFocus));
        let pf = parts::field(
            w,
            col,
            crate::look::tr(crate::look::Tr::SavedProteinQuery),
            "Saved Protein name, slug or uid (blank uses the focus queue)",
        );
        let saved = k.protein_text.borrow().clone();
        w.set_field_text(pf, &saved);
        let prow = parts::row(w, col);
        for label in ["Use Protein", "Refresh"] {
            let s = st.clone();
            parts::named_button(
                w,
                prow,
                crate::look::tr_text(label),
                label,
                move |w: &mut World| {
                    if label == "Use Protein" {
                        let name = w
                            .field_text(pf)
                            .map(|t| t.trim().to_string())
                            .unwrap_or_default();
                        if name.len() > MAX_PROTEIN_BYTES {
                            return say(w, &s.k, "Protein reference is too long");
                        }
                        w.set(s.k.protein, Arc::from(name));
                    }
                    restart(w, &s);
                },
            );
        }
        let k3 = k.clone();
        let k4 = k.clone();
        parts::bound_button(
            w,
            prow,
            "Show ids",
            move |w| {
                if w.get(k3.show_ids) {
                    crate::look::tr(crate::look::Tr::ShowIdsOn).into()
                } else {
                    crate::look::tr(crate::look::Tr::ShowIdsOff).into()
                }
            },
            move |w| {
                let v = w.peek(k4.show_ids).unwrap_or(false);
                w.set(k4.show_ids, !v);
            },
        );
        let s5 = st.clone();
        parts::named_button(
            w,
            prow,
            crate::look::tr(crate::look::Tr::UndoCompletion),
            "Undo completion",
            move |w| undo(w, &s5),
        );
        let k6 = k.clone();
        let status = w.bound_label(
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            parts::text(parts::STATUS),
            move |w| {
                let _ = w.sub_keys(sub);
                let msg = w.get(k6.status);
                let (is_loaded, closed) = (
                    loaded(w, sub),
                    w.store.subs.get(&sub).and_then(|s| s.closed.clone()),
                );
                if let Some(reason) = closed {
                    return reason;
                }
                if !msg.is_empty() && !(is_loaded && (&*msg == CONNECTING || &*msg == LOADING)) {
                    return msg;
                }
                if let Some((r, f)) = w.get(k6.last_change) {
                    return w.save_status_tracked(r, f).label().into();
                }
                if is_loaded {
                    LIVE.into()
                } else if msg.is_empty() {
                    CONNECTING.into()
                } else {
                    msg
                }
            },
        );
        w.semantics(
            status,
            Semantics {
                role: Role::Label,
                name: Some("status".into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        let is_loaded = w.memo(move |w| {
            let _ = w.sub_keys(sub);
            loaded(w, sub)
        });
        let k7 = k.clone();
        w.effect(move |w| {
            if w.read(is_loaded) {
                w.untrack(|w| {
                    let msg = w.peek(k7.status).unwrap_or_default();
                    if &*msg != LOADING && &*msg != CONNECTING && !msg.is_empty() {
                        say(w, &k7, "");
                    }
                });
            }
        });
        let area = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let holder = w.node(
            area,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let empty = w.memo(move |w| {
            let _ = w.sub_keys(sub);
            match (loaded(w, sub), w.read(open).is_empty()) {
                (false, _) => "Waiting for tasks…",
                (true, true) => "Nothing needs doing.",
                _ => "",
            }
        });
        w.effect(move |w| {
            let msg = w.read(empty);
            if !msg.is_empty() {
                let l = w.label(holder, LayoutStyle::default(), parts::text(EMPTY_TEXT), msg);
                w.semantics(
                    l,
                    Semantics {
                        role: Role::Label,
                        ..Default::default()
                    },
                );
            }
        });
        let s7 = st.clone();
        let body_f = w.schema.id("body");
        let build: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let s = s7.clone();
            let rl = LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fit)
                .pad(ENTRY_PAD)
                .gap(parts::GAP);
            let row = w.owner_node(list, NodeKind::Box, rl, Visual::NONE);
            let line = parts::row(w, row);
            let s0 = s.clone();
            let rec = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(s0.open).get(i).map(|&(_, r)| r)
            });
            let shown: Rc<Cell<Option<RecordId>>> = Rc::default();
            let sh = shown.clone();
            w.effect(move |w| {
                let r = w.read(rec);
                if sh.replace(r).is_some() {
                    w.rebind(row);
                }
            });
            let k8 = s.k.clone();
            w.effect(move |w| {
                let sel = w.get(k8.selected) == w.get(index);
                w.set_visual(
                    row,
                    if sel {
                        Visual {
                            fill: crate::look::PANEL,
                            ..Visual::NONE
                        }
                    } else {
                        Visual::NONE
                    },
                );
            });
            let s9 = s.clone();
            let sh9 = shown.clone();
            parts::button(w, line, "Done", move |w| complete(w, &s9, sh9.get()));
            let s11 = s.clone();
            parts::bound_button(
                w,
                line,
                "",
                move |w| match w.read(rec) {
                    Some(r) => title_of(w, r),
                    None => "".into(),
                },
                move |w| {
                    let i = w.peek(index).unwrap_or(0);
                    let open = w.untrack(|w| w.read(s11.open));
                    select(w, &s11, &open, i);
                },
            );
            let body = w.memo(move |w| {
                let (r, f) = (w.read(rec)?, body_f?);
                let v = w.cell(r, f);
                let t = if matches!(v, Value::None) {
                    Arc::from("")
                } else {
                    v.display()
                };
                (!t.is_empty())
                    .then(|| Arc::<str>::from(t.chars().take(BODY_CHARS).collect::<String>()))
            });
            let has_body = w.memo(move |w| w.read(body).is_some());
            let lines = w.node(
                row,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).gap(parts::GAP),
                Visual::NONE,
            );
            let k12 = s.k.clone();
            w.effect(move |w| {
                if w.read(has_body) {
                    let l = w.bound_label(
                        lines,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        parts::text(parts::CAPTION),
                        move |w| w.read(body).unwrap_or_default(),
                    );
                    w.semantics(
                        l,
                        Semantics {
                            role: Role::Label,
                            ..Default::default()
                        },
                    );
                }
                let k12 = k12.clone();
                w.bound_label(
                    lines,
                    LayoutStyle::default(),
                    parts::text(parts::STATUS),
                    move |w| {
                        let Some(r) = w.read(rec) else {
                            return "".into();
                        };
                        if w.get(k12.show_ids) {
                            format!("#{r}").into()
                        } else {
                            format!(
                                "quantity {}",
                                q.map(|q| w.cell(r, q).display()).unwrap_or_default()
                            )
                            .into()
                        }
                    },
                );
            });
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    ..Default::default()
                },
            );
            row
        });
        let est = |_: u32| ENTRY_H;
        let list = w.list(
            area,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            Visual::NONE,
            ListDef {
                count: 0,
                row_h: ENTRY_H,
                estimate: Some(&est),
            },
            build,
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("tasks".into()),
                ..Default::default()
            },
        );
        let s13 = st.clone();
        w.effect(move |w| {
            let open = w.read(s13.open);
            let n = open.len() as u32;
            w.set_list_count(list, n);
            w.untrack(|w| {
                let sel = w.peek(s13.k.selected).unwrap_or(0);
                let pos = s13
                    .k
                    .selected_rec
                    .get()
                    .and_then(|r| open.iter().position(|&(_, x)| x == r))
                    .map_or(sel, |p| p as u32);
                let pos = if n == 0 { 0 } else { pos.min(n - 1) };
                if pos != sel {
                    w.set(s13.k.selected, pos);
                }
                s13.k.selected_rec.set(open.get(pos as usize).map(|x| x.1));
            });
        });
        let s14 = st.clone();
        let h = w.rows.handlers.entry(list).or_default();
        h.focusable = true;
        h.key = Some(Rc::new(move |w: &mut World, _n, ks, repeat| {
            let open = w.untrack(|w| w.read(s14.open));
            let n = open.len() as u32;
            let sel = w.peek(s14.k.selected).unwrap_or(0);
            match ks {
                0x6a | keysym::DOWN => select(w, &s14, &open, (sel + 1).min(n.saturating_sub(1))),
                0x6b | keysym::UP => select(w, &s14, &open, sel.saturating_sub(1)),
                keysym::SPACE | keysym::RETURN if !repeat => {
                    complete(w, &s14, open.get(sel as usize).map(|x| x.1))
                }
                keysym::SPACE | keysym::RETURN => {}
                _ => return false,
            }
            let s = w.peek(s14.k.selected).unwrap_or(0);
            w.list_scroll_to(list, s);
            true
        }));
        let nav = parts::row(w, col);
        for (name, token, up) in [
            ("Previous", crate::look::Tr::Previous, true),
            ("Next", crate::look::Tr::Next, false),
        ] {
            let s = st.clone();
            parts::named_button(w, nav, crate::look::tr(token), name, move |w| {
                let open = w.untrack(|w| w.read(s.open));
                let n = open.len() as u32;
                let sel = w.peek(s.k.selected).unwrap_or(0);
                let to = if up {
                    sel.saturating_sub(PAGE)
                } else {
                    (sel + PAGE).min(n.saturating_sub(1))
                };
                select(w, &s, &open, to);
                w.list_scroll_to(list, to);
            });
        }
        let nf = parts::field(
            w,
            col,
            crate::look::tr(crate::look::Tr::NewTask),
            "New task",
        );
        let draft = k.new_task.borrow().clone();
        w.set_field_text(nf, &draft);
        if let Some(fs) = w.fields.get_mut(&pf) {
            fs.field.max_chars = 4096;
        }
        k.fields.set(Some((pf, nf)));
        let k16 = k.clone();
        w.on_cleanup(move |w| {
            if let Some((pf, nf)) = k16.fields.take() {
                *k16.protein_text.borrow_mut() =
                    w.field_text(pf).map(Arc::from).unwrap_or_default();
                *k16.new_task.borrow_mut() = w.field_text(nf).map(Arc::from).unwrap_or_default();
            }
        });
        let k15 = k.clone();
        let add: lince_content::rows::ActionClosure = Rc::new(move |w: &mut World, _| {
            let sent: Arc<str> = w.field_text(nf).map(Arc::from).unwrap_or_default();
            let text = sent.trim();
            let n = text.chars().count();
            if n == 0 || n > 4096 {
                return say(w, &k15, "Enter a task of 1–4096 characters");
            }
            let mut values = Vec::new();
            if let Some(h) = head {
                values.push((h, Value::Text(text.into())));
            }
            if let Some(q) = q {
                values.push((q, Value::Int(-1)));
            }
            let id = w.create_record(values);
            say(w, &k15, "Saving task…");
            let k = k15.clone();
            w.on_receipt(id, move |w, result| match result {
                Ok(()) => {
                    match k.fields.get() {
                        Some((_, nf)) if w.field_text(nf) == Some(&*sent) => {
                            w.set_field_text(nf, "")
                        }
                        None if *k.new_task.borrow() == sent => {
                            *k.new_task.borrow_mut() = Arc::from("")
                        }
                        _ => {}
                    }
                    w.set(k.status, Arc::from("Saved"));
                }
                Err(reason) => w.set(k.status, reason),
            });
        });
        if let Some(fs) = w.fields.get_mut(&nf) {
            fs.on_submit = Some(Action::Fn(add.clone()));
        }
        let b = parts::named_button(
            w,
            col,
            crate::look::tr(crate::look::Tr::AddTask),
            "Add task",
            |_| {},
        );
        w.set_layout(b, parts::button_style().w(Sizing::Fill(1.0)));
        w.on_click(b, Action::Fn(add));
    })
}
