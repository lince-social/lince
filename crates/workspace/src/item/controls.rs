use super::{ItemControls, chooser, properties};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, Placed, Pose, ScreenPin, Visible, command, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::look::{self, ACCENT, BODY, DANGER, INK, MUTED, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const TITLE: &str = "Item controls";
pub const SIZE: [f32; 2] = [300.0, 100_000.0];
pub const INSET: f32 = 12.0;
pub const PIN: ScreenPin = ScreenPin {
    anchor: [1.0, 0.0],
    offset: [-INSET, INSET],
    scale: 1.0,
};
pub const MINIMIZE: &str = "Minimize item controls";
pub const RESTORE: &str = "Restore item controls";
pub const COMPACT: &str = "Compact group";
pub const SINGLE: &str = "Single item · compact grouping";
pub const COMPACT_NOTE: &str = "Compact controls become available for managed items in tiling.";
pub const CREATE_GROUP: &str = "Create a compact group";
pub const ADD_MEMBERS: &str = "Add compact members";
pub const SCRATCH: &str = "Scratch item";
pub const SCRATCH_MARK: &str = "Mark as scratch / Unmark and restore home";
pub const SCRATCH_SHOW: &str = "Show a scratch item here";
pub const SCRATCH_HIDE: &str = "Show or hide the scratch item parked longest";
pub const SCRATCH_MARKED: &str = "Scratch item · parked until it is called";
pub const SCRATCH_ORDINARY: &str = "Ordinary item · scratch is optional";

pub fn member_line(i: usize, n: usize) -> String {
    format!("Compact group · member {i} of {n}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Controls,
    Record,
    Behavior,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Controls, Page::Record, Page::Behavior];

    pub fn name(self) -> &'static str {
        match self {
            Page::Controls => "Controls",
            Page::Record => "Record properties",
            Page::Behavior => "Behavior",
        }
    }
}

pub struct ControlsState {
    pub item: Cell<Option<ItemId>>,
    workspace: Cell<u8>,
    shown: Cell<bool>,
    pub page: Signal<Page>,
    pub minimized: Signal<bool>,
    pub status: Signal<Arc<str>>,
    pub groups: Signal<u32>,
    pub scratch: RefCell<Vec<Placed>>,
    pub scratch_rev: Signal<u32>,
}

impl ControlsState {
    pub fn new(w: &mut World) -> ControlsState {
        ControlsState {
            item: Cell::new(None),
            workspace: Cell::new(0),
            shown: Cell::new(false),
            page: w.signal(Page::Controls),
            minimized: w.signal(false),
            status: w.signal(Arc::from("")),
            groups: w.signal(0),
            scratch: RefCell::new(Vec::new()),
            scratch_rev: w.signal(0),
        }
    }

    pub fn is_shown(&self) -> bool {
        self.shown.get()
    }
}

pub fn mark(w: &mut World, signal: Signal<u32>) {
    let n = w.peek(signal).unwrap_or(0).wrapping_add(1);
    w.set(signal, n);
}

pub fn show(w: &mut World, t: &Rc<ItemControls>, on: bool) {
    let st = &t.controls;
    if !on {
        if st.shown.replace(false)
            && let Some(item) = st.item.get()
        {
            w.set_visible(item, Visible::Shown(false));
        }
        return;
    }
    let workspace = t.model.notice_workspace(w);
    if let Some(item) = st.item.get()
        && st.workspace.get() != workspace
    {
        w.dismiss(item);
        w.remove_item(item);
        st.item.set(None);
        st.shown.set(false);
    }
    match st.item.get() {
        Some(item) => {
            if !st.shown.replace(true) {
                w.set_visible(item, Visible::Shown(true));
            }
        }
        None => {
            let item = w
                .alloc_item()
                .unwrap_or_else(lince_controls::screen::next_item);
            st.item.set(Some(item));
            st.workspace.set(workspace);
            st.shown.set(true);
            w.declare(
                item,
                TITLE,
                builder(t.clone()),
                DeclareAt {
                    workspace,
                    pose: Pose::flat(0.0, 0.0),
                    size: SIZE,
                    layer: layer::PANEL,
                },
            );
            w.pin(item, Some(PIN));
            w.set_visible(item, Visible::Shown(true));
        }
    }
}

pub fn open_page(w: &mut World, t: &Rc<ItemControls>, page: Page) {
    let st = &t.controls;
    w.set(st.page, page);
    w.set(st.minimized, false);
    show(w, t, t.subject(w).is_some());
}

pub fn open_behavior(w: &mut World) -> Result<(), &'static str> {
    let unavailable = "Choose an item or a program window in Edit mode.";
    let t = w.ext::<ItemControls>().ok_or(unavailable)?;
    if w.ext::<properties::Behaviors>().is_none() {
        return Err("The behavior editor is unavailable in this view.");
    }
    if !w.peek(t.model.edit).unwrap_or(false) || t.subject(w).is_none() {
        return Err(unavailable);
    }
    open_page(w, &t, Page::Behavior);
    Ok(())
}

fn command_button(w: &mut World, parent: NodeIdx, name: &str, cmd: u32) -> NodeIdx {
    look::button(w, parent, name, move |w| w.stage_command(cmd))
}

fn builder(t: Rc<ItemControls>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        let st = &t.controls;
        w.set_layout(
            root,
            LayoutStyle {
                padding: [0.0, INSET, 0.0, crate::edit::RESERVE],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
            },
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fit)
                .pad(8.0)
                .gap(4.0),
            look::floating_visual(),
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        look::block_input(w, card);
        let head = look::row(w, card, 8.0);
        let title = w.label(
            head,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            TITLE,
        );
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        look::tip(w, title, "Drag to move this panel on the screen", false);
        let minimized = st.minimized;
        let toggle = look::toggle(
            w,
            head,
            move |w| Arc::from(if w.get(minimized) { "+" } else { "−" }),
            move |w| {
                let on = w.peek(minimized).unwrap_or(false);
                w.set(minimized, !on);
            },
        );
        look::tip(w, toggle, MINIMIZE, false);
        w.effect(move |w| {
            let name: Arc<str> = Arc::from(if w.get(minimized) { RESTORE } else { MINIMIZE });
            w.rows.handlers.entry(toggle).or_default().tooltip = Some(name.clone());
            w.semantics(
                toggle,
                Semantics {
                    role: Role::Button,
                    name: Some(name),
                    ..Default::default()
                },
            );
        });
        let holder = w.node(
            card,
            NodeKind::Box,
            look::column_layout().h(Sizing::Fill(1.0)).gap(8.0),
            Visual::NONE,
        );
        let t = t.clone();
        w.effect(move |w| {
            let st = &t.controls;
            if w.get(st.minimized) {
                return;
            }
            let Some(target) = w.get(t.target) else {
                return;
            };
            let page = w.get(st.page);
            w.untrack(|w| body(w, holder, &t, target, page));
        });
    })
}

fn body(w: &mut World, holder: NodeIdx, t: &Rc<ItemControls>, target: Placed, page: Page) {
    if let Placed::Item(item) = target
        && t.model.control(w, item).is_some()
    {
        look::label(w, holder, BODY, INK, "Workspace controls");
        let size = look::wrap_row(w, holder);
        for (name, cmd) in [
            ("Narrower", command::ITEM_WIDTH_SHRINK),
            ("Wider", command::ITEM_WIDTH_GROW),
            ("Shorter", command::ITEM_HEIGHT_SHRINK),
            ("Taller", command::ITEM_HEIGHT_GROW),
        ] {
            command_button(w, size, name, cmd);
        }
        look::paragraph(
            w,
            holder,
            SMALL,
            MUTED,
            "Right-drag a control to move it. Drag its border to resize.",
        );
        return;
    }
    let st = &t.controls;
    let tabs = look::wrap_row(w, holder);
    w.semantics(
        tabs,
        Semantics {
            role: Role::TabList,
            name: Some("Item controls pages".into()),
            ..Default::default()
        },
    );
    for p in Page::ALL {
        if p == Page::Behavior && w.ext::<properties::Behaviors>().is_none() {
            continue;
        }
        let signal = st.page;
        let b = w.label(
            tabs,
            LayoutStyle::default().pad(4.0),
            look::text(BODY, if p == page { INK } else { ACCENT }),
            p.name(),
        );
        look::make_button(w, b, Some(p.name().into()), move |w| w.set(signal, p));
        w.semantics(
            b,
            Semantics {
                role: Role::Tab,
                name: Some(p.name().into()),
                selected: Some(p == page),
                ..Default::default()
            },
        );
    }
    let scroll = w.node(
        holder,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .scroll_y(),
        Visual::NONE,
    );
    let content = w.node(
        scroll,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .gap(8.0),
        Visual::NONE,
    );
    match page {
        Page::Controls => controls(w, content, t, target),
        Page::Record => properties::page(w, content, t, target),
        Page::Behavior => {
            if let Some(editor) = w.ext::<properties::Behaviors>() {
                let model = t.model.clone();
                look::value_label(
                    w, content, LayoutStyle::default().w(Sizing::Fill(1.0)),
                    BODY, INK, "Behavior subject", move |w| model.placed_name(w, target),
                );
                (editor.0)(w, content, target);
            }
        }
    }
}

fn controls(w: &mut World, page: NodeIdx, t: &Rc<ItemControls>, target: Placed) {
    let st = &t.controls;
    if let Placed::Item(item) = target {
        super::spatial::section(w, page, t, item);
    }
    let m = t.model.clone();
    look::value_label(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        BODY,
        INK,
        "Selected item",
        move |w| m.placed_name(w, target),
    );
    let m = t.model.clone();
    let refused = w.bound_label(
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(SMALL, DANGER),
        move |w| w.get(m.refused).unwrap_or_else(|| Arc::from("")),
    );
    w.semantics(
        refused,
        Semantics {
            role: Role::Label,
            name: Some("Refused command".into()),
            live: Some(Live::Assertive),
            ..Default::default()
        },
    );
    look::label(w, page, BODY, INK, "Placement");
    command_button(w, page, super::bar::PIN.1, command::PIN_TOGGLE);
    let order = look::row(w, page, 8.0);
    for (_, name, cmd) in super::bar::ORDER {
        command_button(w, order, name, cmd);
    }
    command_button(w, page, "Floating / tiled", command::TOGGLE_FLOATING);
    compact(w, page, t, target);
    scratch(w, page, t, target);
    let status = st.status;
    look::status(w, page, "Item controls status", move |w| w.get(status));
    if let Placed::Item(item) = target
        && let Some(sand) = w.ext::<lince_component_hosts::SandSettings>()
    {
        let section = look::column(w, page, 6.0);
        (sand.0)(w, section, item);
    }
}

fn membership(w: &mut World, t: &ItemControls, target: Placed) -> Option<(usize, usize)> {
    t.tabs.strips().into_iter().find_map(|(group, _, _)| {
        let s = t.tabs.state_of(group)?;
        w.with(s.members, |members| {
            members
                .iter()
                .position(|m| *m == target)
                .map(|i| (i, members.len()))
        })
    })
}

fn compact(w: &mut World, page: NodeIdx, t: &Rc<ItemControls>, target: Placed) {
    look::label(w, page, BODY, INK, COMPACT);
    let holder = look::column(w, page, 4.0);
    let t = t.clone();
    w.effect(move |w| {
        w.with(t.controls.groups, |_| ());
        let member = membership(w, &t, target);
        w.untrack(|w| match member {
            Some((i, n)) => {
                look::label(w, holder, SMALL, MUTED, &member_line(i + 1, n));
                let item_controls = t.clone();
                look::button(w, holder, ADD_MEMBERS, move |w| {
                    chooser::open_compact(w, &item_controls, target, false)
                });
                let step = look::row(w, holder, 8.0);
                command_button(w, step, "Select previous member", command::TAB_PREVIOUS);
                command_button(w, step, "Select next member", command::TAB_NEXT);
                let order = look::row(w, holder, 8.0);
                command_button(w, order, "Move member earlier", command::TAB_MOVE_EARLIER);
                command_button(w, order, "Move member later", command::TAB_MOVE_LATER);
                command_button(
                    w,
                    holder,
                    "Remove this item from group",
                    command::TAB_DETACH,
                );
                command_button(w, holder, "Ungroup all members", command::TAB_DISSOLVE);
            }
            None => {
                look::label(w, holder, SMALL, MUTED, SINGLE);
                let item_controls = t.clone();
                look::button(w, holder, CREATE_GROUP, move |w| {
                    chooser::open_compact(w, &item_controls, target, true)
                });
                look::paragraph(w, holder, SMALL, MUTED, COMPACT_NOTE);
            }
        });
    });
}

fn scratch(w: &mut World, page: NodeIdx, t: &Rc<ItemControls>, target: Placed) {
    look::label(w, page, BODY, INK, SCRATCH);
    let (marks, state) = (t.controls.scratch_rev, t.clone());
    look::value_label(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        MUTED,
        "Scratch state",
        move |w| {
            w.with(marks, |_| ());
            Arc::from(if state.controls.scratch.borrow().contains(&target) {
                SCRATCH_MARKED
            } else {
                SCRATCH_ORDINARY
            })
        },
    );
    look::button(w, page, SCRATCH_MARK, |w| {
        w.stage_command(command::TOGGLE_SCRATCH)
    });
    let item_controls = t.clone();
    look::button(w, page, SCRATCH_SHOW, move |w| {
        chooser::open_scratch(w, &item_controls)
    });
    command_button(w, page, SCRATCH_HIDE, command::SCRATCH_CALL);
}
