//! Tab between elements (design: `05d` §14, `02e` §10.2 "Focus", `05ac` §10: "focus order inside
//! an item is Content's; between items, the Stage's"; DECISIONS.md DS-58).
//!
//! Content moves the keyboard through an item's controls in tree order. When `Tab` passes the
//! item's last control (or `Shift+Tab` its first), Content reports it (`Txn::tab_out`) instead of
//! wrapping, and the Stage moves the keyboard to the next (previous) element in reading order:
//! the elements the output's views show — the canvas's rows and the screen layer's — that take
//! the keyboard (a `FOCUSABLE` region in their hit map) and are drawn Live, top to bottom, then
//! left to right on screen; while the tutorial's gate holds, only the elements it lists (DS-52).
//! The order wraps; an element alone takes the keyboard back at its other end, and so does a
//! modal element or one that takes every key (a dialog keeps `Tab` inside it). Content hears
//! the focus move (`UiEvent::Focus`, by keyboard) and where to land
//! (`UiEvent::FocusEnter { from_end }`: the last control for `Shift+Tab`).

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, pl_flags};
use crate::shell::view::Lod;
use crate::stage::Stage;
use lince_wire::{ItemId, UiEvent, hit_flags};

impl<H: Host> Stage<H> {
    /// `Txn::tab_out`: `Tab` (`Shift+Tab` with `back`) passed the last (first) control of `item`.
    /// Ignored when the keyboard is no longer on `item` (a click moved it meanwhile).
    pub(crate) fn tab_out(&mut self, item: ItemId, back: bool) {
        if self.seat.router.focus() != Target::Native(item) {
            self.counters.requests_ignored += 1;
            return;
        }
        if self.screen.modal == Some(item) || self.screen.capture == Some(item) {
            self.send_ui(UiEvent::FocusEnter {
                item,
                from_end: back,
            });
            return;
        }
        let Some(o) = self
            .item_row(item)
            .and_then(|r| self.output_of_workspace(self.shell.placements.workspace[r as usize]))
        else {
            return;
        };
        let order = self.tab_order(o);
        let next = match (order.iter().position(|&i| i == item), order.len()) {
            (_, 0) => item,
            (Some(k), n) => order[if back { (k + n - 1) % n } else { (k + 1) % n }],
            (None, _) => {
                if back {
                    order[order.len() - 1]
                } else {
                    order[0]
                }
            }
        };
        if next != item {
            self.set_focus(Target::Native(next), true);
        }
        self.send_ui(UiEvent::FocusEnter {
            item: next,
            from_end: back,
        });
    }

    /// The elements `Tab` visits on output `o`, in reading order (DS-58): every native element its
    /// views show at Live, not hidden or removed, whose hit map has a control that takes the
    /// keyboard, only those the tutorial's gate lists while it holds; by the top of their box on
    /// screen, then its left. O(visible rows · regions).
    pub(crate) fn tab_order(&self, o: usize) -> Vec<ItemId> {
        let Some(out) = self.outputs.get(o) else {
            return Vec::new();
        };
        let pl = &self.shell.placements;
        let mut found: Vec<(i32, i32, ItemId)> = Vec::new();
        for &v in &out.views {
            if self.is_strip(v) || self.shell.views[v as usize].preview {
                continue;
            }
            let view = &self.shell.views[v as usize];
            for vr in &view.visible {
                let i = vr.row as usize;
                if vr.lod != Lod::Live
                    || pl.flags[i] & (pl_flags::REMOVED | pl_flags::HIDDEN) != 0
                    || pl.workspace[i] != view.workspace
                {
                    continue;
                }
                let ContentRef::Native(item) = pl.content[i] else {
                    continue;
                };
                let takes_keys = self
                    .items
                    .get(item as usize)
                    .and_then(|it| it.hits.newest())
                    .is_some_and(|m| {
                        m.regions()
                            .iter()
                            .any(|r| r.flags & hit_flags::FOCUSABLE != 0)
                    });
                if !takes_keys
                    || self
                        .screen
                        .gate
                        .as_ref()
                        .is_some_and(|allow| !allow.iter().any(|(a, _)| *a == item))
                {
                    continue;
                }
                let b = view.device_rect(&pl.bounds(vr.row), 0);
                found.push((b.y0, b.x0, item));
            }
        }
        found.sort_unstable();
        let mut order: Vec<ItemId> = Vec::with_capacity(found.len());
        for (_, _, item) in found {
            if !order.contains(&item) {
                order.push(item);
            }
        }
        order
    }
}
