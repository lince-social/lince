use super::ItemControls;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual, rgba};
use lince_content::text::keys::keysym;
use lince_content::vocab::{CoverRect, ItemId, Placed, Pose, Visible, layer};
use lince_content::world::{Builder, DeclareAt, World};
use lince_controls::look::{self, BODY, INK, MUTED};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const WIDTH: f32 = 560.0;
pub const LIST_MAX: f32 = 360.0;
pub const DIM: u32 = rgba(0, 0, 0, 128);
pub const NATURAL: [f32; 2] = [640.0, 480.0];

pub const CREATE: &str = "Create compact group";
pub const ADD: &str = "Add compact members";
pub const COMPACT_EXPLAIN: &str = "Select existing items to share one tiled slot. Nothing changes until you confirm. Cancel keeps the current arrangement.";
pub const CREATE_CONFIRM: &str = "Create selected group";
pub const ADD_CONFIRM: &str = "Add selected items";
pub const COMPACT_CANCEL: &str = "Cancel compact changes";
pub const NONE_CHOSEN: &str = "Select at least one other item.";
pub const NO_OTHERS: &str = "There are no other eligible items in this workspace.";
pub const CHANGED: &str = "A selected item changed. Review or cancel this choice.";
pub const SCRATCH: &str = "Show a scratch item here";
pub const SCRATCH_EXPLAIN: &str = "Choose an existing item. Show moves that same item to this workspace as a floating item. Cancel keeps every item where it is.";
pub const SCRATCH_CONFIRM: &str = "Show selected item here";
pub const SCRATCH_CANCEL: &str = "Cancel scratch selection";
pub const NO_SCRATCH: &str = "No existing items have been marked as scratch. Mark an item first; this command never launches a program.";
pub const NO_SCRATCH_CHOSEN: &str = "Choose a scratch item first.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Compact { into: Placed, create: bool },
    Scratch,
}

impl Ask {
    pub fn heading(self) -> &'static str {
        match self {
            Ask::Compact { create: true, .. } => CREATE,
            Ask::Compact { create: false, .. } => ADD,
            Ask::Scratch => SCRATCH,
        }
    }

    fn explain(self) -> &'static str {
        if self == Ask::Scratch {
            SCRATCH_EXPLAIN
        } else {
            COMPACT_EXPLAIN
        }
    }

    fn confirm(self) -> &'static str {
        match self {
            Ask::Compact { create: true, .. } => CREATE_CONFIRM,
            Ask::Compact { create: false, .. } => ADD_CONFIRM,
            Ask::Scratch => SCRATCH_CONFIRM,
        }
    }

    fn cancel(self) -> &'static str {
        if self == Ask::Scratch {
            SCRATCH_CANCEL
        } else {
            COMPACT_CANCEL
        }
    }
}

pub type Candidates = Vec<(Placed, Arc<str>)>;

pub struct ChooserState {
    pub item: Cell<Option<ItemId>>,
    workspace: Cell<u8>,
    free: Cell<Option<(ItemId, u64, u8)>>,
    asked: RefCell<Option<(Ask, Candidates)>>,
    pub chosen: Signal<Vec<Placed>>,
    pub status: Signal<Arc<str>>,
}

impl ChooserState {
    pub fn new(w: &mut World) -> ChooserState {
        ChooserState {
            item: Cell::new(None),
            workspace: Cell::new(0),
            free: Cell::new(None),
            asked: RefCell::new(None),
            chosen: w.signal(Vec::new()),
            status: w.signal(Arc::from("")),
        }
    }

    pub fn asked(&self) -> Option<Ask> {
        self.asked.borrow().as_ref().map(|a| a.0)
    }
}

fn grouped(w: &World, t: &ItemControls) -> Vec<Placed> {
    t.tabs
        .strips()
        .into_iter()
        .filter_map(|(group, _, _)| t.tabs.state_of(group))
        .flat_map(|s| w.peek(s.members).unwrap_or_default())
        .collect()
}

pub fn eligible(w: &mut World, t: &ItemControls, into: Placed) -> Candidates {
    let grouped = grouped(w, t);
    let free = |p: Placed| p != into && !grouped.contains(&p);
    let mut out: Candidates = Vec::new();
    let workspace = t.model.selected_workspace(w);
    for p in t.model.placed_in(w, workspace) {
        if !t.is_own(p.item) && free(Placed::Item(p.item)) {
            out.push((Placed::Item(p.item), p.name.clone()));
        }
    }
    for (window, title) in w.peek(t.model.windows).unwrap_or_default() {
        if free(Placed::Window(window))
            && w.mounted_windows.get(&window).is_none_or(|&ws| ws == workspace)
        {
            out.push((Placed::Window(window), title));
        }
    }
    out
}

pub fn open_compact(w: &mut World, t: &Rc<ItemControls>, into: Placed, create: bool) {
    let candidates = eligible(w, t, into);
    if candidates.is_empty() {
        w.set(t.controls.status, Arc::from(NO_OTHERS));
        return;
    }
    open(w, t, Ask::Compact { into, create }, candidates);
}

pub fn open_scratch(w: &mut World, t: &Rc<ItemControls>) {
    let marked: Vec<Placed> = t.controls.scratch.borrow().clone();
    let m = t.model.clone();
    let mut candidates: Candidates = Vec::new();
    for p in marked {
        if still_there(w, t, p) {
            let name = w.untrack(|w| m.placed_name(w, p));
            candidates.push((p, name));
        }
    }
    if candidates.is_empty() {
        w.set(t.controls.status, Arc::from(NO_SCRATCH));
        return;
    }
    open(w, t, Ask::Scratch, candidates);
}

fn still_there(w: &World, t: &ItemControls, target: Placed) -> bool {
    match target {
        Placed::Item(item) => w.items.contains_key(&item),
        Placed::Window(window) => w
            .peek(t.model.windows)
            .is_some_and(|ws| ws.iter().any(|(id, _)| *id == window)),
    }
}

fn open(w: &mut World, t: &Rc<ItemControls>, ask: Ask, candidates: Candidates) {
    close(w, t);
    let st = &t.chooser;
    let (now, workspace) = (w.now_ns, t.model.selected_workspace(w));
    let item = match st.free.get() {
        Some((id, at, ws)) if at != now && ws == workspace => {
            st.free.set(None);
            id
        }
        _ => w
            .alloc_item()
            .unwrap_or_else(lince_controls::screen::next_item),
    };
    st.item.set(Some(item));
    st.workspace.set(workspace);
    *st.asked.borrow_mut() = Some((ask, candidates));
    w.set(st.chosen, Vec::new());
    w.set(st.status, Arc::from(""));
    w.set(t.controls.status, Arc::from(""));
    w.declare(
        item,
        ask.heading(),
        dialog(t.clone()),
        DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size: NATURAL,
            layer: layer::TUTORIAL,
        },
    );
    w.fill(item, Some(CoverRect::Output));
    w.set_visible(item, Visible::Shown(true));
    w.modal(item, true);
    w.build_item(item);
}

pub fn close(w: &mut World, t: &ItemControls) {
    let st = &t.chooser;
    let Some(item) = st.item.take() else { return };
    *st.asked.borrow_mut() = None;
    w.modal(item, false);
    w.dismiss(item);
    w.remove_item(item);
    st.free.set(Some((item, w.now_ns, st.workspace.get())));
}

fn confirm(w: &mut World, t: &Rc<ItemControls>) {
    let st = &t.chooser;
    let Some((ask, candidates)) = st.asked.borrow().clone() else {
        return;
    };
    let chosen = w.peek(st.chosen).unwrap_or_default();
    if chosen.is_empty() {
        w.set(
            st.status,
            Arc::from(if ask == Ask::Scratch {
                NO_SCRATCH_CHOSEN
            } else {
                NONE_CHOSEN
            }),
        );
        return;
    }
    match ask {
        Ask::Compact { into, .. } => {
            let grouped = grouped(w, t);
            let members: Vec<Placed> = candidates
                .iter()
                .map(|c| c.0)
                .filter(|p| chosen.contains(p))
                .collect();
            if !still_there(w, t, into)
                || members
                    .iter()
                    .any(|p| !still_there(w, t, *p) || grouped.contains(p))
            {
                w.set(st.status, Arc::from(CHANGED));
                return;
            }
            w.join_tile(members, into);
            w.activate(into);
        }
        Ask::Scratch => {
            let target = chosen[0];
            if !still_there(w, t, target) {
                w.set(st.status, Arc::from(CHANGED));
                return;
            }
            w.activate(target);
        }
    }
    close(w, t);
}

fn dialog(t: Rc<ItemControls>) -> Builder {
    Rc::new(move |w: &mut World, _item: ItemId, root: NodeIdx| {
        let st = &t.chooser;
        let Some((ask, candidates)) = st.asked.borrow().clone() else {
            return;
        };
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(Align::Centre, Align::Centre),
        );
        w.set_visual(
            root,
            Visual {
                fill: DIM,
                ..Visual::NONE
            },
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                max: [WIDTH, f32::INFINITY],
                padding: [12.0; 4],
                ..LayoutStyle::column().w(Sizing::Fill(0.96)).gap(8.0)
            },
            Visual {
                fill: look::SURFACE,
                radius: 8.0,
                ..Visual::NONE
            },
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Dialog,
                name: Some(ask.heading().into()),
                modal: true,
                ..Default::default()
            },
        );
        look::block_input(w, card);
        w.label(
            card,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(22.0, INK),
            ask.heading(),
        );
        look::paragraph(w, card, BODY, MUTED, ask.explain());
        let mut sl = LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .scroll_y();
        sl.max[1] = LIST_MAX;
        let scroll = w.node(card, NodeKind::Scroll, sl, Visual::NONE);
        let list = w.node(
            scroll,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fit)
                .gap(6.0),
            Visual::NONE,
        );
        w.semantics(
            list,
            Semantics {
                role: Role::List,
                name: Some("Existing items".into()),
                ..Default::default()
            },
        );
        let chosen: Signal<Vec<Placed>> = st.chosen;
        let single = ask == Ask::Scratch;
        let mut controls: Vec<NodeIdx> = Vec::new();
        for (k, (target, name)) in candidates.into_iter().enumerate() {
            let row = w.node(
                list,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)).pad(4.0),
                look::control_visual(),
            );
            let shown = name.clone();
            look::make_button(w, row, Some(name), move |w| {
                let mut c = w.peek(chosen).unwrap_or_default();
                match c.iter().position(|p| *p == target) {
                    Some(i) => {
                        c.remove(i);
                    }
                    None if single => c = vec![target],
                    None => c.push(target),
                }
                w.set(chosen, c);
            });
            w.bound_label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(BODY, INK),
                move |w| {
                    let on = w.with(chosen, |c| c.contains(&target));
                    w.semantics(
                        row,
                        Semantics {
                            role: Role::CheckBox,
                            name: Some(shown.clone()),
                            checked: Some(on),
                            ..Default::default()
                        },
                    );
                    format!("{} {} · {}", if on { "✓" } else { "□" }, k + 1, shown).into()
                },
            );
            controls.push(row);
        }
        let status = st.status;
        let line = w.bound_label(
            card,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, MUTED),
            move |w| w.get(status),
        );
        w.semantics(
            line,
            Semantics {
                role: Role::Label,
                name: Some("Chooser status".into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        let button = |w: &mut World, s: &str, f: Box<dyn Fn(&mut World)>| {
            look::boxed_button(
                w,
                card,
                LayoutStyle {
                    min: [0.0, 40.0],
                    ..LayoutStyle::row().w(Sizing::Fill(1.0))
                },
                s,
                f,
            )
        };
        let item_controls = t.clone();
        let confirm_button = button(
            w,
            ask.confirm(),
            Box::new(move |w| confirm(w, &item_controls)),
        );
        let item_controls = t.clone();
        let cancel = button(w, ask.cancel(), Box::new(move |w| close(w, &item_controls)));
        controls.extend([confirm_button, cancel]);
        for b in controls {
            let item_controls = t.clone();
            look::on_key(w, b, move |w, _n, ks, _repeat| {
                if ks == keysym::ESCAPE {
                    close(w, &item_controls);
                    return true;
                }
                false
            });
        }
        w.set_focus(Some(cancel));
    })
}
