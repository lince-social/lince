//! The Item controls panel (parity EM86–EM88, CG19–CG22; EL-60): in edit mode, with something
//! selected, a panel pinned at the right of the usable rectangle, 12 px in. It is an ordinary
//! element: its card is its body, so in edit mode a press on its title (or anywhere between
//! its controls) moves it, and the Stage keeps where the user put it while the panel lasts. It
//! is hidden, not removed, when nothing is selected, so its place, its page and whether it is
//! minimised stay until Lince closes (EM86).
//!
//! Two pages: **Controls** — the subject's name and size, the size steps, pinning and stacking,
//! the compact group, scratch items, and a Sand's own settings when the Program installed them
//! (`lince_tool_hosts::SandSettings`) — and **Record properties** ([`super::properties`]). What
//! a button asks is a Stage command on the selection; the Stage answers a refusal with its
//! reason, which the panel shows for the group commands and the notice for the others.

use super::{chooser, properties, ItemTools};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{command, layer, ItemId, Placed, Pose, ScreenPin, Visible};
use lince_content::world::{Builder, DeclareAt, World};
use lince_controls::look::{self, ACCENT, BODY, DANGER, INK, MUTED, SMALL};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The element's stored title and the panel's heading.
pub const TITLE: &str = "Item controls";
/// The panel's width (EM86) and the height it is declared with; its height then follows its
/// content (the root fits its card), up to [`MAX_BODY`] of scrolling content.
pub const SIZE: [f32; 2] = [300.0, 420.0];
pub const MAX_BODY: f32 = 560.0;
/// Its inset from the right and the top of the usable rectangle (EM86).
pub const INSET: f32 = 12.0;
/// Where it is pinned.
pub const PIN: ScreenPin = ScreenPin { anchor: [1.0, 0.0], offset: [-INSET, INSET], scale: 1.0 };
/// The minimise button's names (EM86).
pub const MINIMIZE: &str = "Minimize item controls";
pub const RESTORE: &str = "Restore item controls";
/// The compact-group section (CG19–CG22).
pub const COMPACT: &str = "Compact group";
pub const SINGLE: &str = "Single item · compact grouping";
pub const COMPACT_NOTE: &str = "Compact controls become available for managed items in tiling.";
pub const CREATE_GROUP: &str = "Create a compact group";
pub const ADD_MEMBERS: &str = "Add compact members";
/// The scratch section.
pub const SCRATCH: &str = "Scratch item";
pub const SCRATCH_MARK: &str = "Mark as scratch / Unmark and restore home";
pub const SCRATCH_SHOW: &str = "Show a scratch item here";
pub const SCRATCH_HIDE: &str = "Show or hide the scratch item parked longest";
/// Whether the subject is a scratch item, as far as this panel marked it.
pub const SCRATCH_MARKED: &str = "Scratch item · marked from this panel";
pub const SCRATCH_ORDINARY: &str = "Ordinary item · scratch is optional";

/// "Compact group · member {i} of {n}" (CG19), `i` counted from 1.
pub fn member_line(i: usize, n: usize) -> String {
    format!("Compact group · member {i} of {n}")
}

/// The panel's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Controls,
    Record,
}

impl Page {
    pub const ALL: [Page; 2] = [Page::Controls, Page::Record];

    pub fn name(self) -> &'static str {
        match self {
            Page::Controls => "Controls",
            Page::Record => "Record properties",
        }
    }
}

/// What the panel keeps apart from its rows.
pub struct ControlsState {
    /// The panel while it exists (hidden while nothing is selected).
    pub item: Cell<Option<ItemId>>,
    workspace: Cell<u8>,
    shown: Cell<bool>,
    pub page: Signal<Page>,
    pub minimized: Signal<bool>,
    /// What the newest action of the panel said (a chooser that could not open).
    pub status: Signal<Arc<str>>,
    /// Marked at every change of a compact group (`ShellEvent::TileGroup`).
    pub groups: Signal<u32>,
    /// The elements and windows marked as scratch through this panel, and the signal marked
    /// when that list changes.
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

    /// Whether the panel is shown (tests).
    pub fn is_shown(&self) -> bool {
        self.shown.get()
    }
}

/// Marks `signal` (a counter read by the rows that follow it).
pub fn mark(w: &mut World, signal: Signal<u32>) {
    let n = w.peek(signal).unwrap_or(0).wrapping_add(1);
    w.set(signal, n);
}

/// Shows the panel (made if it is not there, in the workspace the first output shows) or hides
/// it.
pub fn show(w: &mut World, t: &Rc<ItemTools>, on: bool) {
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
    // An element pinned to the screen shows where its workspace is shown: another workspace
    // shown now gets a panel of its own, at the default place.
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
            let item = w.alloc_item().unwrap_or_else(lince_controls::screen::next_item);
            st.item.set(Some(item));
            st.workspace.set(workspace);
            st.shown.set(true);
            w.declare(item, TITLE, builder(t.clone()), DeclareAt { workspace, pose: Pose::flat(0.0, 0.0), size: SIZE, layer: layer::PANEL });
            w.pin(item, Some(PIN));
            w.set_visible(item, Visible::Shown(true));
        }
    }
}

/// Shows `page`, restoring a minimised panel (the bar's "Layout" and "Record properties").
pub fn open_page(w: &mut World, t: &Rc<ItemTools>, page: Page) {
    let st = &t.controls;
    w.set(st.page, page);
    w.set(st.minimized, false);
    show(w, t, t.subject(w).is_some());
}

/// A text button of the panel that runs a Stage command on the selection.
fn command_button(w: &mut World, parent: NodeIdx, name: &str, cmd: u32) -> NodeIdx {
    look::button(w, parent, name, move |w| w.stage_command(cmd))
}

/// The panel's builder: the title with the minimise button, the page buttons, and the page,
/// built again when the subject, the page or the minimised state changes (EM88).
fn builder(t: Rc<ItemTools>) -> Builder {
    Rc::new(move |w: &mut World, _item: ItemId, root: NodeIdx| {
        let st = &t.controls;
        w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit));
        let card = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).pad(12.0).gap(8.0), look::floating_visual());
        w.semantics(card, Semantics { role: Role::Group, name: Some(TITLE.into()), ..Default::default() });
        // The card is the element's body: in edit mode a press on the title moves the panel.
        look::block_input(w, card);
        let head = look::row(w, card, 8.0);
        let title = w.label(head, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(BODY, INK), TITLE);
        w.semantics(title, Semantics { role: Role::Label, name: Some(TITLE.into()), ..Default::default() });
        look::tip(w, title, "Drag to move this panel on the screen", false);
        let minimized = st.minimized;
        let toggle = look::toggle(w, head, move |w| Arc::from(if w.get(minimized) { "+" } else { "−" }), move |w| {
            let on = w.peek(minimized).unwrap_or(false);
            w.set(minimized, !on);
        });
        // Its name and tooltip say what a press does.
        look::tip(w, toggle, MINIMIZE, false);
        w.effect(move |w| {
            let name: Arc<str> = Arc::from(if w.get(minimized) { RESTORE } else { MINIMIZE });
            w.rows.handlers.entry(toggle).or_default().tooltip = Some(name.clone());
            w.semantics(toggle, Semantics { role: Role::Button, name: Some(name), ..Default::default() });
        });
        let holder = look::column(w, card, 8.0);
        let t = t.clone();
        w.effect(move |w| {
            let st = &t.controls;
            if w.get(st.minimized) {
                return;
            }
            let Some(target) = w.get(t.target) else { return };
            let page = w.get(st.page);
            w.untrack(|w| body(w, holder, &t, target, page));
        });
    })
}

fn body(w: &mut World, holder: NodeIdx, t: &Rc<ItemTools>, target: Placed, page: Page) {
    let st = &t.controls;
    // The pages.
    let tabs = look::row(w, holder, 8.0);
    w.semantics(tabs, Semantics { role: Role::TabList, name: Some("Item controls pages".into()), ..Default::default() });
    for p in Page::ALL {
        let signal = st.page;
        let b = w.label(tabs, LayoutStyle::default().pad(4.0), look::text(BODY, if p == page { INK } else { ACCENT }), p.name());
        look::make_button(w, b, Some(p.name().into()), move |w| w.set(signal, p));
        w.semantics(b, Semantics { role: Role::Tab, name: Some(p.name().into()), selected: Some(p == page), ..Default::default() });
    }
    // The page scrolls inside the panel when it is taller than the panel may be.
    let mut sl = LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit).scroll_y();
    sl.max[1] = MAX_BODY;
    let scroll = w.node(holder, NodeKind::Scroll, sl, Visual::NONE);
    let content = w.node(scroll, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit).gap(8.0), Visual::NONE);
    match page {
        Page::Controls => controls(w, content, t, target),
        Page::Record => properties::page(w, content, t, target),
    }
}

fn controls(w: &mut World, page: NodeIdx, t: &Rc<ItemTools>, target: Placed) {
    let st = &t.controls;
    // What is selected, and an element's size as the Stage holds it.
    let m = t.model.clone();
    look::value_label(w, page, LayoutStyle::default().w(Sizing::Fill(1.0)), BODY, INK, "Selected item", move |w| m.placed_name(w, target));
    if let Placed::Item(item) = target {
        look::value_label(w, page, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, MUTED, "Item size", move |w| {
            let [width, height] = w.item_size(item);
            format!("{} × {}", width.round(), height.round()).into()
        });
    }
    // Why the Stage refused the newest group command, until the selection changes.
    let m = t.model.clone();
    let refused = w.bound_label(page, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(SMALL, DANGER), move |w| w.get(m.refused).unwrap_or_else(|| Arc::from("")));
    w.semantics(refused, Semantics { role: Role::Label, name: Some("Refused command".into()), live: Some(Live::Assertive), ..Default::default() });
    // Size steps (the Stage's resize step), the element's top-left corner staying put.
    look::label(w, page, BODY, INK, "Size");
    let size = look::row(w, page, 8.0);
    command_button(w, size, "Width −", command::ITEM_WIDTH_SHRINK);
    command_button(w, size, "Width +", command::ITEM_WIDTH_GROW);
    command_button(w, size, "Height −", command::ITEM_HEIGHT_SHRINK);
    command_button(w, size, "Height +", command::ITEM_HEIGHT_GROW);
    // Pinning and stacking.
    look::label(w, page, BODY, INK, "Placement");
    command_button(w, page, super::bar::PIN.1, command::PIN_TOGGLE);
    let order = look::row(w, page, 8.0);
    for (_, name, cmd) in super::bar::ORDER {
        command_button(w, order, name, cmd);
    }
    command_button(w, page, "Floating / tiled", command::TOGGLE_FLOATING);
    compact(w, page, t, target);
    scratch(w, page, t, target);
    // What the newest chooser said when it could not open.
    let status = st.status;
    look::status(w, page, "Item controls status", move |w| w.get(status));
    // A Sand's own settings, when the Program installed them.
    if let Placed::Item(item) = target
        && let Some(sand) = w.ext::<lince_tool_hosts::SandSettings>()
    {
        let section = look::column(w, page, 6.0);
        (sand.0)(w, section, item);
    }
}

/// The group `target` is a member of, as the tab strips know it (tracked through the group's
/// members): its place counted from 0 and the number of members.
fn membership(w: &mut World, t: &ItemTools, target: Placed) -> Option<(usize, usize)> {
    t.tabs.strips().into_iter().find_map(|(group, _, _)| {
        let s = t.tabs.state_of(group)?;
        w.with(s.members, |members| members.iter().position(|m| *m == target).map(|i| (i, members.len())))
    })
}

/// The compact-group section (CG19–CG22): the subject's membership and what can be done with
/// it. The Stage checks each command and says why it refuses (the notice shows it).
fn compact(w: &mut World, page: NodeIdx, t: &Rc<ItemTools>, target: Placed) {
    look::label(w, page, BODY, INK, COMPACT);
    let holder = look::column(w, page, 4.0);
    let t = t.clone();
    w.effect(move |w| {
        w.with(t.controls.groups, |_| ());
        let member = membership(w, &t, target);
        w.untrack(|w| match member {
            Some((i, n)) => {
                look::label(w, holder, SMALL, MUTED, &member_line(i + 1, n));
                let tools = t.clone();
                look::button(w, holder, ADD_MEMBERS, move |w| chooser::open_compact(w, &tools, target, false));
                let step = look::row(w, holder, 8.0);
                command_button(w, step, "Select previous member", command::TAB_PREVIOUS);
                command_button(w, step, "Select next member", command::TAB_NEXT);
                let order = look::row(w, holder, 8.0);
                command_button(w, order, "Move member earlier", command::TAB_MOVE_EARLIER);
                command_button(w, order, "Move member later", command::TAB_MOVE_LATER);
                command_button(w, holder, "Remove this item from group", command::TAB_DETACH);
                command_button(w, holder, "Ungroup all members", command::TAB_DISSOLVE);
            }
            None => {
                look::label(w, holder, SMALL, MUTED, SINGLE);
                let tools = t.clone();
                look::button(w, holder, CREATE_GROUP, move |w| chooser::open_compact(w, &tools, target, true));
                look::paragraph(w, holder, SMALL, MUTED, COMPACT_NOTE);
            }
        });
    });
}

/// The scratch section: marking the subject, and calling a marked item here.
fn scratch(w: &mut World, page: NodeIdx, t: &Rc<ItemTools>, target: Placed) {
    look::label(w, page, BODY, INK, SCRATCH);
    // What the subject is now: the panel knows the marks made through it (the Stage's command
    // answers nothing), so the line follows the same list the chooser reads.
    let (marks, state) = (t.controls.scratch_rev, t.clone());
    look::value_label(w, page, LayoutStyle::default().w(Sizing::Fill(1.0)), SMALL, MUTED, "Scratch state", move |w| {
        w.with(marks, |_| ());
        Arc::from(if state.controls.scratch.borrow().contains(&target) { SCRATCH_MARKED } else { SCRATCH_ORDINARY })
    });
    let tools = t.clone();
    look::button(w, page, SCRATCH_MARK, move |w| {
        // The Stage's one command marks an item or, when it is marked, unmarks it: the panel
        // keeps the same list for its chooser.
        w.stage_command(command::TOGGLE_SCRATCH);
        let st = &tools.controls;
        {
            let mut marked = st.scratch.borrow_mut();
            match marked.iter().position(|m| *m == target) {
                Some(k) => {
                    marked.remove(k);
                }
                None => marked.push(target),
            }
        }
        mark(w, st.scratch_rev);
    });
    let tools = t.clone();
    look::button(w, page, SCRATCH_SHOW, move |w| chooser::open_scratch(w, &tools));
    command_button(w, page, SCRATCH_HIDE, command::SCRATCH_CALL);
}
