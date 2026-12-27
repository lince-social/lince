use super::{ItemControls, Subject, controls};
use crate::areas::Areas;
use crate::edit::Tab;
use lince_content::reactive::RtExt;
use lince_content::rows::{NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, Placed, PopupSide, Pose, Visible, command, layer};
use lince_content::world::{BodyHit, Builder, DeclareAt, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, ACCENT};
use std::cell::Cell;
use std::rc::Rc;

pub const TITLE: &str = "Item actions";
pub const SIZE: [f32; 2] = [800.0, 44.0];
pub const GAP: f32 = 8.0;
const SPACING: f32 = 4.0;
const CONTROL_SIZE: [f32; 2] = [3.0 * (GLYPH + 2.0 * GLYPH_PAD + SPACING) + SPACING, SIZE[1]];

pub const PIN: (&str, &str, u32) = (
    "Pin",
    "Pin to screen / Unpin from screen",
    command::PIN_TOGGLE,
);
pub const ORDER: [(&str, &str, u32); 4] = [
    ("Front", "Bring to front", command::BRING_TO_FRONT),
    ("Forward", "Bring forward", command::BRING_FORWARD),
    ("Backward", "Send backward", command::SEND_BACKWARD),
    ("Back", "Send to back", command::SEND_TO_BACK),
];
pub const DELETE: (&str, &str, u32) = ("Delete", "Delete", command::DELETE_SELECTION);
pub const GROUP: (&str, &str, u32) = ("Group", "Group selected Sands", command::GROUP);
pub const UNGROUP: (&str, &str, u32) = ("Ungroup", "Ungroup Sands", command::UNGROUP);
pub const DETACH: (&str, &str, u32) = ("Detach", "Ungroup this component", command::DETACH);
pub const LAYOUT: (&str, &str) = ("Layout", "Layout: size, growth, scrolling and parent");
pub const AREA: (&str, &str) = ("Area", "Configure this area and its behaviors");
pub const RECORD: (&str, &str) = ("Record", "Record properties");
pub const CUSTOMIZE: &str = "Customize this Sand";

pub struct BarState {
    pub item: Cell<Option<ItemId>>,
    anchored: Cell<Option<Placed>>,
    shown: Cell<bool>,
    workspace: Cell<u8>,
    free: Cell<Option<(ItemId, u64, u8)>>,
}

impl BarState {
    pub fn new() -> BarState {
        BarState {
            item: Cell::new(None),
            anchored: Cell::new(None),
            shown: Cell::new(false),
            workspace: Cell::new(0),
            free: Cell::new(None),
        }
    }

    pub fn anchored(&self) -> Option<Placed> {
        self.anchored.get().filter(|_| self.shown.get())
    }
}

impl Default for BarState {
    fn default() -> Self {
        BarState::new()
    }
}

pub fn place(w: &mut World, t: &Rc<ItemControls>, target: Option<Placed>) {
    let st = &t.bar;
    let Some(target) = target else {
        close(w, st);
        return;
    };
    let workspace = t.model.notice_workspace(w);
    if st.workspace.get() != workspace
        || matches!(
            (st.anchored.get(), target),
            (Some(Placed::Item(_)), Placed::Window(_))
        )
    {
        close(w, st);
    }
    if st.item.get().is_some() && st.anchored.get() == Some(target) {
        return;
    }
    let size = action_size(w, t, target);
    let item = match st.item.get() {
        Some(item) => item,
        None => open(w, t, workspace, size),
    };
    st.anchored.set(Some(target));
    st.shown.set(anchor(w, item, target, size));
}

fn action_size(w: &mut World, t: &ItemControls, target: Placed) -> [f32; 2] {
    if let Placed::Item(subject) = target
        && t.model.control(w, subject).is_some()
    {
        return CONTROL_SIZE;
    }
    SIZE
}

fn anchor(w: &mut World, item: ItemId, target: Placed, size: [f32; 2]) -> bool {
    match target {
        Placed::Item(subject) => {
            let root = w.items.get(&subject).map_or(NIL, |it| it.root);
            if root != NIL
                && w.rows.is_live(root)
                && w.popup(item, root, size, PopupSide::ItemActions, layer::MENU)
            {
                return true;
            }
            w.close_popup(item);
            false
        }
        Placed::Window(window) => {
            w.set_visible(item, Visible::Shown(true));
            w.pin_to_window(item, window, [0.5, 0.0], [0.0, -(size[1] + GAP)]);
            true
        }
    }
}

fn open(w: &mut World, t: &Rc<ItemControls>, workspace: u8, size: [f32; 2]) -> ItemId {
    let st = &t.bar;
    let now = w.now_ns;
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
    w.declare(
        item,
        TITLE,
        builder(t.clone()),
        DeclareAt {
            workspace,
            pose: Pose::flat(0.0, 0.0),
            size,
            layer: layer::PANEL,
        },
    );
    w.build_item(item);
    item
}

pub fn close(w: &mut World, st: &BarState) {
    st.anchored.set(None);
    st.shown.set(false);
    let Some(item) = st.item.take() else { return };
    w.dismiss(item);
    w.remove_item(item);
    st.free.set(Some((item, w.now_ns, st.workspace.get())));
}

pub fn dismissed(w: &mut World, t: &Rc<ItemControls>, popup: ItemId) {
    let st = &t.bar;
    if st.item.get() != Some(popup) {
        return;
    }
    st.shown.set(false);
    if let Some(target @ Placed::Item(_)) = st.anchored.get()
        && t.subject(w) == Some(target)
    {
        let size = action_size(w, t, target);
        st.shown.set(anchor(w, popup, target, size));
    }
}

fn button(
    w: &mut World,
    parent: NodeIdx,
    glyph: Icon,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    icon::icon_button_sized(w, parent, glyph, name, GLYPH, GLYPH_PAD, f)
}

pub const GLYPH: f32 = 20.0;
pub const GLYPH_PAD: f32 = 6.0;

fn command_icon(cmd: u32) -> Icon {
    match cmd {
        command::PIN_TOGGLE => Icon::Pin,
        command::BRING_TO_FRONT => Icon::BringHere,
        command::BRING_FORWARD => Icon::Forward,
        command::SEND_BACKWARD => Icon::Backward,
        command::SEND_TO_BACK => Icon::Back,
        command::GROUP => Icon::Group,
        command::UNGROUP => Icon::Ungroup,
        command::DETACH => Icon::Detach,
        _ => Icon::Delete,
    }
}

fn command_button(
    w: &mut World,
    parent: NodeIdx,
    (_caption, name, cmd): (&str, &str, u32),
) -> NodeIdx {
    button(w, parent, command_icon(cmd), name, move |w| {
        w.stage_command(cmd);
        match cmd {
            command::GROUP => w.report_operation(0, "compose a Castle"),
            command::UNGROUP => w.report_operation(0, "ungroup a Castle"),
            _ => {}
        }
    })
}

fn builder(t: Rc<ItemControls>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(
            root,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(Align::Centre, Align::Centre),
        );
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle {
                padding: [SPACING; 4],
                ..LayoutStyle::row()
                    .gap(SPACING)
                    .align(Align::Start, Align::Centre)
            },
            Visual {
                fill: look::PANEL,
                border: 1.0,
                border_colour: ACCENT,
                radius: 0.0,
                shadow: None,
            },
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        let t = t.clone();
        let (target, count, placement) = (t.target, t.count, t.placement);
        let model = t.model.clone();
        let shape = w.memo(move |w| {
            let target = w.get(target);
            let control = match target {
                Some(Placed::Item(item)) => model
                    .control(w, item)
                    .map(|(kind, ws)| (kind, model.toolbar_split(w, ws))),
                _ => None,
            };
            let several = w.with(count, |c| *c > 1);
            let s = w
                .get(placement)
                .filter(|s| Some(Placed::Item(s.item)) == target);
            (
                target,
                several,
                control,
                s.map(|s| (s.grouped, s.one_group, s.has(Subject::EVENT_BOUNDARY))),
            )
        });
        w.effect(move |w| {
            let (target, several, control, s) = w.read(shape);
            let Some(target) = target else { return };
            w.untrack(|w| buttons(w, card, &t, target, several, s, control));
        });
    })
}

fn buttons(
    w: &mut World,
    card: NodeIdx,
    t: &Rc<ItemControls>,
    target: Placed,
    several: bool,
    placement: Option<(bool, bool, bool)>,
    control: Option<(crate::Kind, bool)>,
) {
    let item_controls = t.clone();
    button(w, card, Icon::Grow, LAYOUT.1, move |w| {
        controls::open_page(w, &item_controls, controls::Page::Controls)
    });
    if let Placed::Item(item) = target {
        let panel = t.panel.clone();
        button(w, card, Icon::Palette, CUSTOMIZE, move |w| {
            panel.customize_sand(w, item)
        });
    }
    if let Some((kind, split)) = control {
        if !several && matches!(kind, crate::Kind::Toolbar | crate::Kind::ToolbarButton(_)) {
            let (label, cmd) = crate::edit::toolbar_group_action(split);
            button(w, card, command_icon(cmd), label, move |w| {
                w.stage_command(cmd)
            });
        }
        return;
    }
    let area = match target {
        Placed::Item(i) => w.ext::<Areas>().is_some_and(|a| a.entry(i).is_some()),
        Placed::Window(_) => false,
    };
    if area {
        let tab = t.panel.tab;
        button(w, card, Icon::General, AREA.1, move |w| {
            w.set(tab, Tab::Areas)
        });
    }
    let item_controls = t.clone();
    button(w, card, Icon::Info, RECORD.1, move |w| {
        controls::open_page(w, &item_controls, controls::Page::Record)
    });
    if let Placed::Item(_) = target
        && let Some(save) = w.ext::<lince_component_hosts::SaveCastle>()
    {
        let anchor = Rc::new(Cell::new(NIL));
        let control = anchor.clone();
        let node = button(w, card, Icon::Save, "Save as Custom Castle", move |w| {
            (save.0)(w, control.get());
        });
        anchor.set(node);
    }
    if !area {
        command_button(w, card, PIN);
        for b in ORDER {
            command_button(w, card, b);
        }
    }
    command_button(
        w,
        card,
        (
            look::tr(look::Tr::Delete),
            look::tr(look::Tr::Delete),
            DELETE.2,
        ),
    );
    if let Placed::Item(_) = target {
        let grouped = placement.is_some_and(|s| s.0);
        if grouped {
            command_button(w, card, DETACH);
        }
        if several && !placement.is_some_and(|s| s.1) {
            command_button(w, card, GROUP);
        }
        if grouped {
            command_button(w, card, UNGROUP);
        }
        if !area {
            let kept = placement.is_some_and(|s| s.2);
            let (glyph, name) = if kept {
                (Icon::EventsLocal, EVENTS_KEPT)
            } else {
                (Icon::EventsShared, EVENTS_FREE)
            };
            button(w, card, glyph, name, |w| {
                w.stage_command(command::EVENT_BOUNDARY_TOGGLE)
            });
        }
    }
}

pub const EVENTS_KEPT: &str = "Date events stay in this group. Click to let them leave.";
pub const EVENTS_FREE: &str = "Date events can leave this group. Click to keep them inside.";
