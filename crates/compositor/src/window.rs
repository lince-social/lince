//! Whole windows for the Stage: every surface of a toplevel or bar — its subsurface tree, then
//! its popups with theirs — in paint order, with offsets from the root surface's origin and
//! sizes. Reported as `Event::WindowTreeChanged` whenever any of it changes, so the Stage's
//! window tree (`02d` §9.1, `WindowContent.surfaces`) is one call away.

use crate::event::{Event, TreeEntry, WindowSurface};
use crate::state::State;
use crate::types::*;

impl State {
    /// The toplevel, bar or lock surface a surface belongs to (through subsurfaces and popups).
    pub(crate) fn window_root_of(&self, surface: SurfaceId) -> Option<SurfaceId> {
        let wl = self.wl(surface)?;
        let sub_root = State::id_of(&State::subsurface_root(&wl))?;
        let root = self.popup_root(sub_root);
        matches!(
            self.surfaces.get(&root).and_then(|r| r.role),
            Some(Role::Toplevel | Role::Layer | Role::Lock)
        )
        .then_some(root)
    }

    /// Every visible surface of a window in paint order. Looks only at this window's own
    /// surfaces and popups (`window_popups`), never at other windows'.
    pub(crate) fn window_tree(&self, root: SurfaceId) -> Vec<WindowSurface> {
        let mut out = Vec::new();
        self.push_subtree(root, [0, 0], &mut out);
        let Some(popups) = self.window_popups.get(&root) else {
            return out;
        };
        let wg = |id: SurfaceId| {
            self.surfaces
                .get(&id)
                .and_then(|r| r.window_geometry)
                .map(|g| [g.x, g.y])
                .unwrap_or([0, 0])
        };
        let root_wg = wg(root);
        for &p in popups {
            if !self.surfaces.get(&p).is_some_and(|r| r.mapped) {
                continue;
            }
            if let Some(rec) = self.popups.get(&p) {
                if !rec.announced {
                    continue;
                }
                let off = self.window_offset_in_root(p);
                let own = wg(p);
                self.push_subtree(
                    p,
                    [root_wg[0] + off[0] - own[0], root_wg[1] + off[1] - own[1]],
                    &mut out,
                );
            } else if let Some((parent, r)) = self.x11_popups.get(&p) {
                let base = out
                    .iter()
                    .find(|e| e.surface == *parent)
                    .map(|e| e.offset)
                    .unwrap_or([0, 0]);
                self.push_subtree(p, [base[0] + r.x, base[1] + r.y], &mut out);
            }
        }
        out
    }

    fn push_subtree(&self, root: SurfaceId, origin: [i32; 2], out: &mut Vec<WindowSurface>) {
        let single = [TreeEntry {
            surface: root,
            offset: [0, 0],
        }];
        let entries = self.trees.get(&root).map_or(&single[..], Vec::as_slice);
        for e in entries {
            if let Some(rec) = self.surfaces.get(&e.surface)
                && rec.buffer.is_some()
            {
                out.push(WindowSurface {
                    surface: e.surface,
                    offset: [origin[0] + e.offset[0], origin[1] + e.offset[1]],
                    size: rec.size,
                });
            }
        }
    }

    /// The window's surfaces as last reported, without recomputing them; recomputed only when
    /// the window changed since the last dispatch (calls between dispatches can change it).
    pub(crate) fn window_entries(&self, root: SurfaceId) -> std::borrow::Cow<'_, [WindowSurface]> {
        match self.window_trees.get(&root) {
            Some(t) if !self.dirty_windows.contains(&root) => {
                std::borrow::Cow::Borrowed(t.as_slice())
            }
            _ => std::borrow::Cow::Owned(self.window_tree(root)),
        }
    }

    /// Files a popup under its window root, once its parent is known.
    pub(crate) fn index_popup(&mut self, popup: SurfaceId) {
        let root = self.popup_root(popup);
        if root == popup || self.popup_roots.get(&popup) == Some(&root) {
            return;
        }
        self.unindex_popup(popup);
        let list = self.window_popups.entry(root).or_default();
        if let Err(i) = list.binary_search(&popup) {
            list.insert(i, popup);
        }
        self.popup_roots.insert(popup, root);
        self.dirty_windows.insert(root);
    }

    /// Removes a popup from its window root's list.
    pub(crate) fn unindex_popup(&mut self, popup: SurfaceId) {
        let Some(root) = self.popup_roots.remove(&popup) else {
            return;
        };
        if let Some(list) = self.window_popups.get_mut(&root) {
            list.retain(|p| *p != popup);
            if list.is_empty() {
                self.window_popups.remove(&root);
            }
        }
        self.dirty_windows.insert(root);
    }

    /// Reports the windows whose tree changed since they were last reported.
    pub(crate) fn refresh_windows(&mut self) {
        if self.dirty_windows.is_empty() {
            return;
        }
        let mut dirty = std::mem::take(&mut self.dirty_windows);
        for root in dirty.drain() {
            if !self.surfaces.contains_key(&root) {
                self.window_trees.remove(&root);
                continue;
            }
            let entries = self.window_tree(root);
            if self.window_trees.get(&root) != Some(&entries) {
                self.window_trees.insert(root, entries.clone());
                self.emit(Event::WindowTreeChanged { root, entries });
            }
        }
        dirty.extend(self.dirty_windows.drain());
        self.dirty_windows = dirty;
    }

    pub(crate) fn mark_window(&mut self, surface: SurfaceId) {
        if let Some(root) = self.window_root_of(surface) {
            self.dirty_windows.insert(root);
        }
    }

    /// Which surface of a window takes input at a point in the root's coordinates.
    pub(crate) fn surface_under(
        &self,
        root: SurfaceId,
        point: [f64; 2],
    ) -> Option<(SurfaceId, [f64; 2])> {
        for e in self.window_entries(root).iter().rev() {
            let Some(rec) = self.surfaces.get(&e.surface) else {
                continue;
            };
            let local = [
                point[0] - f64::from(e.offset[0]),
                point[1] - f64::from(e.offset[1]),
            ];
            let inside = Rect::new(0, 0, e.size[0], e.size[1]).contains(local[0], local[1]);
            if inside
                && rec
                    .input
                    .as_ref()
                    .is_none_or(|r| r.contains(local[0], local[1]))
            {
                return Some((e.surface, local));
            }
        }
        None
    }
}
