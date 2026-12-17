//! The item action bar (parity EM26–EM29; EL-59): in edit mode, a row of buttons beside the
//! subject — above it, or below when there is no room (the Stage's popup placement, which keeps
//! it against the element while the element moves) — or on the top edge of a selected program
//! window (`World::pin_to_window`).
//!
//! The Stage closes every popup at a press outside them and their controls: the bar is put back
//! in the same turn while its subject stands (`dismissed`), so a press on the edit panel does
//! not lose it. A subject whose rows are not built (too small on the screen to be Live) has no
//! box to stand against, and the bar waits for the next change of the selection.
//!
//! Each icon button has an accessible name and tooltip. Buttons open a page for the subject
//! or run a Stage command on the selection (`World::stage_command`). Group command refusals
//! appear on the General page and in Item controls, and other refusals appear in the notice.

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

/// The element's stored title and the bar's accessible name.
pub const TITLE: &str = "Item actions";
/// The bar's box: wide enough for every button; only its card draws and takes presses.
pub const SIZE: [f32; 2] = [800.0, 44.0];
/// Between a program window's top edge and the bar.
pub const GAP: f32 = 8.0;

/// A button of the bar: its caption, its full name, and the Stage command it runs.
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
/// The buttons that open Item controls and the edit panel's pages.
pub const LAYOUT: (&str, &str) = ("Layout", "Layout: size, growth, scrolling and parent");
pub const AREA: (&str, &str) = ("Area", "Configure this area and its behaviors");
pub const RECORD: (&str, &str) = ("Record", "Record properties");
pub const CUSTOMIZE: &str = "Customize this Sand";

/// What the bar keeps apart from its rows.
pub struct BarState {
    /// The bar while it is there.
    pub item: Cell<Option<ItemId>>,
    /// What it stands against, and whether the Stage shows it there.
    anchored: Cell<Option<Placed>>,
    shown: Cell<bool>,
    workspace: Cell<u8>,
    /// A closed bar's id, the turn it closed in and its workspace: the next bar in the same
    /// workspace takes it (the Stage never recycles a placement's row).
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

    /// What the bar stands against while the Stage shows it (tests).
    pub fn anchored(&self) -> Option<Placed> {
        self.anchored.get().filter(|_| self.shown.get())
    }
}

impl Default for BarState {
    fn default() -> Self {
        BarState::new()
    }
}

/// Puts the bar against `target` (made if it is not there), or closes it for none.
pub fn place(w: &mut World, t: &Rc<ItemControls>, target: Option<Placed>) {
    let st = &t.bar;
    let Some(target) = target else {
        close(w, st);
        return;
    };
    let workspace = t.model.notice_workspace(w);
    if st.item.get().is_some() && st.workspace.get() != workspace {
        close(w, st);
    }
    if st.item.get().is_some() && st.anchored.get() == Some(target) {
        return;
    }
    let item = match st.item.get() {
        Some(item) => item,
        None => open(w, t, workspace),
    };
    st.anchored.set(Some(target));
    st.shown.set(anchor(w, item, target));
}

/// Asks the Stage to place the bar against `target`. False when an element has no rows to stand
/// against: the bar hides.
fn anchor(w: &mut World, item: ItemId, target: Placed) -> bool {
    match target {
        Placed::Item(subject) => {
            let root = w.items.get(&subject).map_or(NIL, |it| it.root);
            if root != NIL
                && w.rows.is_live(root)
                && w.popup(item, root, SIZE, PopupSide::AboveCentred, layer::PANEL)
            {
                return true;
            }
            w.close_popup(item);
            false
        }
        Placed::Window(window) => {
            w.set_visible(item, Visible::Shown(true));
            w.pin_to_window(item, window, [0.5, 0.0], [0.0, -(SIZE[1] + GAP)]);
            true
        }
    }
}

fn open(w: &mut World, t: &Rc<ItemControls>, workspace: u8) -> ItemId {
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
            size: SIZE,
            layer: layer::PANEL,
        },
    );
    w.build_item(item);
    item
}

/// Closes the bar: its rows go, its id serves the next one.
pub fn close(w: &mut World, st: &BarState) {
    st.anchored.set(None);
    st.shown.set(false);
    let Some(item) = st.item.take() else { return };
    w.dismiss(item);
    w.remove_item(item);
    st.free.set(Some((item, w.now_ns, st.workspace.get())));
}

/// The Stage hid element `popup` (`ShellEvent::PopupDismissed`): the bar hidden by a press
/// beside it goes back against its element; one whose window unmapped stays hidden.
pub fn dismissed(w: &mut World, t: &Rc<ItemControls>, popup: ItemId) {
    let st = &t.bar;
    if st.item.get() != Some(popup) {
        return;
    }
    st.shown.set(false);
    if let Some(target @ Placed::Item(_)) = st.anchored.get()
        && t.subject(w) == Some(target)
    {
        st.shown.set(anchor(w, popup, target));
    }
}

/// A button of the bar: the old selection toolbar's icon button (a 20 px glyph, 6 px of padding),
/// its full name as accessible name and tooltip.
fn button(
    w: &mut World,
    parent: NodeIdx,
    glyph: Icon,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    icon::icon_button_sized(w, parent, glyph, name, GLYPH, GLYPH_PAD, f)
}

/// The glyph's side and padding of the bar's icon buttons (the old `IconStyle { size: 20.0,
/// padding: 6.0 }`).
pub const GLYPH: f32 = 20.0;
pub const GLYPH_PAD: f32 = 6.0;

/// The icon of a command button (the old selection toolbar's).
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

/// The bar's builder: its card, and the buttons that apply to the subject, built again when the
/// subject or the number selected changes.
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
                padding: [4.0; 4],
                ..LayoutStyle::row()
                    .gap(4.0)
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
        let shape = w.memo(move |w| {
            let target = w.get(target);
            let several = w.with(count, |c| *c > 1);
            let s = w
                .get(placement)
                .filter(|s| Some(Placed::Item(s.item)) == target);
            (
                target,
                several,
                s.map(|s| (s.grouped, s.one_group, s.has(Subject::EVENT_BOUNDARY))),
            )
        });
        w.effect(move |w| {
            let (target, several, s) = w.read(shape);
            let Some(target) = target else { return };
            w.untrack(|w| buttons(w, card, &t, target, several, s));
        });
    })
}

/// `placement`: what the Stage holds of the subject — grouped, all in one group, date events kept
/// inside.
fn buttons(
    w: &mut World,
    card: NodeIdx,
    t: &Rc<ItemControls>,
    target: Placed,
    several: bool,
    placement: Option<(bool, bool, bool)>,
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

/// The events-boundary button's names while date events stay inside the group, and while they
/// can leave it (the old item bar's).
pub const EVENTS_KEPT: &str = "Date events stay in this group. Click to let them leave.";
pub const EVENTS_FREE: &str = "Date events can leave this group. Click to keep them inside.";
