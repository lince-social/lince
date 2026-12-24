use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{ContentRef, pl_flags};
use crate::shell::view::Lod;
use crate::stage::Stage;
use lince_wire::{ItemId, UiEvent, hit_flags};

impl<H: Host> Stage<H> {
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
