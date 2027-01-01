pub mod bar;
pub mod chooser;
pub mod controls;
pub mod properties;
pub mod spatial;

use crate::edit::PanelState;
use crate::model::Model;
use crate::tabs::TabsState;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::vocab::{ItemId, Placed};
use lince_content::world::{ShellEvent, World};
use std::rc::Rc;

pub struct ItemControls {
    pub model: Rc<Model>,
    pub tabs: Rc<TabsState>,
    pub target: Signal<Option<Placed>>,
    pub count: Signal<usize>,
    pub placement: Signal<Option<Subject>>,
    pub bar: bar::BarState,
    pub controls: controls::ControlsState,
    pub chooser: chooser::ChooserState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subject {
    pub item: ItemId,
    pub flags: u32,
    pub grouped: bool,
    pub one_group: bool,
}

impl Subject {
    pub const WORLD_PINNED: u32 = 1 << 7;
    pub const EVENT_BOUNDARY: u32 = 1 << 10;
    pub const FOLLOW_SLOPE: u32 = 1 << 11;

    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }
}

impl std::fmt::Debug for ItemControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemControls").finish_non_exhaustive()
    }
}

impl ItemControls {
    fn panel(&self, w: &mut World) -> Rc<PanelState> {
        self.model.panel(w, self.model.selected_workspace(w))
    }

    pub fn is_own(&self, item: ItemId) -> bool {
        self.bar.item.get() == Some(item)
            || self.controls.item.get() == Some(item)
            || self.chooser.item.get() == Some(item)
    }

    pub fn subject(&self, w: &World) -> Option<Placed> {
        w.peek(self.target).flatten()
    }
}

pub fn install(
    w: &mut World,
    scope: ScopeId,
    model: &Rc<Model>,
    tabs: &Rc<TabsState>,
) -> Rc<ItemControls> {
    let item_controls = w.within(scope, |w| {
        Rc::new(ItemControls {
            model: model.clone(),
            tabs: tabs.clone(),
            target: w.signal(None),
            count: w.signal(0),
            placement: w.signal(None),
            bar: bar::BarState::new(),
            controls: controls::ControlsState::new(w),
            chooser: chooser::ChooserState::new(w),
        })
    });
    w.set_ext(item_controls.clone());
    let t = item_controls.clone();
    w.within(scope, |w| {
        w.effect(move |w| {
            let m = &t.model;
            let edit = w.edit_signal(m.selected_workspace(w));
            w.with(edit, |_| ());
            w.with(m.selection, |_| ());
            w.with(m.selection_windows, |_| ());
            w.with(m.selection_workspace, |_| ());
            w.with(m.shown, |_| ());
            w.untrack(|w| sync(w, &t));
        });
        let t = item_controls.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::PopupDismissed { popup } => bar::dismissed(w, &t, *popup),
            ShellEvent::TileGroup { .. } => controls::mark(w, t.controls.groups),
            ShellEvent::Scratch { items } => {
                *t.controls.scratch.borrow_mut() = items.clone();
                controls::mark(w, t.controls.scratch_rev);
            }
            &ShellEvent::Subject {
                item,
                flags,
                grouped,
                one_group,
            } => {
                let s = Some(Subject {
                    item,
                    flags,
                    grouped,
                    one_group,
                });
                if t.subject(w) == Some(Placed::Item(item)) && w.peek(t.placement) != Some(s) {
                    w.set(t.placement, s);
                }
            }
            _ => {}
        }));
    });
    item_controls
}

pub fn sync(w: &mut World, t: &Rc<ItemControls>) {
    let m = &t.model;
    let edit = w.is_editing(m.selected_workspace(w));
    let items = w.peek(m.selection).unwrap_or_default();
    let windows = w.peek(m.selection_windows).unwrap_or_default();
    let before = t.subject(w);
    let next = if !edit || items.iter().any(|&item| m.control(w, item).is_some()) {
        None
    } else if let Some(&item) = items.iter().find(|i| !t.is_own(**i)) {
        Some(Placed::Item(item))
    } else if let Some(&window) = windows.first() {
        Some(Placed::Window(window))
    } else if !items.is_empty() {
        before
    } else {
        None
    };
    let count = items.iter().filter(|i| !t.is_own(**i)).count() + windows.len();
    if before != next {
        w.set(t.target, next);
        w.set(t.placement, None);
        w.follow_subject(match next {
            Some(Placed::Item(item)) => Some(item),
            _ => None,
        });
    }
    if w.peek(t.count) != Some(count) {
        w.set(t.count, count);
    }
    bar::place(w, t, next);
    controls::show(w, t, next.is_some());
    if next.is_none() || before != next {
        chooser::close(w, t);
    }
}
