//! The tools of the selected item (parity EM26–EM29, EM86–EM88, CG11–CG22; EL-59…EL-63): the
//! action bar beside the selection ([`bar`]), the Item controls panel ([`controls`]) with its
//! Record properties page ([`properties`]), and the choosers its compact-group and scratch
//! sections open ([`chooser`]).
//!
//! All of them act on one **subject**: in edit mode, the first selected element that is not one
//! of these tools' own elements, else the first selected program window ([`ItemTools::target`]).
//! While the selection holds only these tools' own elements (the panel pressed on its title to
//! be dragged), the subject stays what it was. The subject follows `Model::edit`,
//! `Model::selection` and `Model::selection_windows`, which the tools hear from the Stage; one
//! computation keeps it, and nothing runs while those stand still.
//!
//! Every element here is an ordinary element made on demand (`World::declare`): the user can
//! move, restyle or remove it like any other.

pub mod bar;
pub mod chooser;
pub mod controls;
pub mod properties;

use crate::edit::PanelState;
use crate::model::Model;
use crate::tabs::TabsState;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::vocab::{ItemId, Placed};
use lince_content::world::{ShellEvent, World};
use std::rc::Rc;

/// What the item tools keep apart from their rows (a World extension: `World::ext::<ItemTools>()`).
pub struct ItemTools {
    pub model: Rc<Model>,
    /// The edit panel's state: "Configure this area" shows its Areas tab.
    pub panel: Rc<PanelState>,
    /// The compact groups, as their tab strips know them.
    pub tabs: Rc<TabsState>,
    /// The subject: what the bar and the panel act on.
    pub target: Signal<Option<Placed>>,
    /// How many elements and windows are selected, these tools' own elements aside.
    pub count: Signal<usize>,
    pub bar: bar::BarState,
    pub controls: controls::ControlsState,
    pub chooser: chooser::ChooserState,
}

impl std::fmt::Debug for ItemTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemTools").finish_non_exhaustive()
    }
}

impl ItemTools {
    /// Whether `item` is one of these tools' own elements (never a subject).
    pub fn is_own(&self, item: ItemId) -> bool {
        self.bar.item.get() == Some(item) || self.controls.item.get() == Some(item) || self.chooser.item.get() == Some(item)
    }

    /// The subject now (untracked).
    pub fn subject(&self, w: &World) -> Option<Placed> {
        w.peek(self.target).flatten()
    }
}

/// Installs the item tools under `scope` (the workspace tools' own): their state as a World
/// extension, the computation that keeps the subject, and the listener that puts the bar back
/// after a press beside it.
pub fn install(w: &mut World, scope: ScopeId, model: &Rc<Model>, panel: &Rc<PanelState>, tabs: &Rc<TabsState>) -> Rc<ItemTools> {
    let tools = w.within(scope, |w| {
        Rc::new(ItemTools {
            model: model.clone(),
            panel: panel.clone(),
            tabs: tabs.clone(),
            target: w.signal(None),
            count: w.signal(0),
            bar: bar::BarState::new(),
            controls: controls::ControlsState::new(w),
            chooser: chooser::ChooserState::new(w),
        })
    });
    w.set_ext(tools.clone());
    let t = tools.clone();
    w.within(scope, |w| {
        w.effect(move |w| {
            // What the subject follows: the mode, the selection, and the workspace shown (the
            // panel is pinned to the screen of the workspace an output shows).
            let m = &t.model;
            w.with(m.edit, |_| ());
            w.with(m.selection, |_| ());
            w.with(m.selection_windows, |_| ());
            w.with(m.shown, |_| ());
            w.untrack(|w| sync(w, &t));
        });
        let t = tools.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
            match ev {
                ShellEvent::PopupDismissed { popup } => bar::dismissed(w, &t, *popup),
                // A compact group formed, changed or ended (the tab strips heard it first): the
                // panel's compact section follows.
                ShellEvent::TileGroup { .. } => controls::mark(w, t.controls.groups),
                // The Stage's scratch items, marked by any path (the panel, a key binding, an
                // undo, a load): the panel's line and the chooser's list follow.
                ShellEvent::Scratch { items } => {
                    *t.controls.scratch.borrow_mut() = items.clone();
                    controls::mark(w, t.controls.scratch_rev);
                }
                _ => {}
            }
        }));
    });
    tools
}

/// Brings the subject, the bar and the panel in line with the mode and the selection.
pub fn sync(w: &mut World, t: &Rc<ItemTools>) {
    let m = &t.model;
    let edit = w.peek(m.edit).unwrap_or(false);
    let items = w.peek(m.selection).unwrap_or_default();
    let windows = w.peek(m.selection_windows).unwrap_or_default();
    let before = t.subject(w);
    let next = if !edit {
        None
    } else if let Some(&item) = items.iter().find(|i| !t.is_own(**i)) {
        Some(Placed::Item(item))
    } else if let Some(&window) = windows.first() {
        Some(Placed::Window(window))
    } else if !items.is_empty() {
        // Only these tools' own elements are selected (the panel taken by its title): the
        // subject stays.
        before
    } else {
        None
    };
    let count = items.iter().filter(|i| !t.is_own(**i)).count() + windows.len();
    if before != next {
        w.set(t.target, next);
    }
    if w.peek(t.count) != Some(count) {
        w.set(t.count, count);
    }
    bar::place(w, t, next);
    controls::show(w, t, next.is_some());
    if next.is_none() {
        chooser::close(w, t);
    }
}
