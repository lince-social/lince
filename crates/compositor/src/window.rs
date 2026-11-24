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
        matches!(self.surfaces.get(&root).and_then(|r| r.role), Some(Role::Toplevel | Role::Layer | Role::Lock)).then_some(root)
    }

    /// Every visible surface of a window in paint order.
    pub(crate) fn window_tree(&self, root: SurfaceId) -> Vec<WindowSurface> {
        let mut out = Vec::new();
        self.push_subtree(root, [0, 0], &mut out);
        let mut popups: Vec<SurfaceId> = self
            .popups
            .iter()
            .filter(|(id, p)| p.announced && self.popup_root(**id) == root && self.surfaces.get(id).is_some_and(|r| r.mapped))
            .map(|(id, _)| *id)
            .collect();
        // Newer popups stack above older ones (xdg-shell); ids grow with creation.
        popups.sort();
        let wg = |id: SurfaceId| self.surfaces.get(&id).and_then(|r| r.window_geometry).map(|g| [g.x, g.y]).unwrap_or([0, 0]);
        let root_wg = wg(root);
        for p in popups {
            let off = self.window_offset_in_root(p);
            let own = wg(p);
            self.push_subtree(p, [root_wg[0] + off[0] - own[0], root_wg[1] + off[1] - own[1]], &mut out);
        }
        // X11 menus and tooltips, relative to the X11 window they belong to.
        let mut x11: Vec<(SurfaceId, SurfaceId, Rect)> = self
            .x11_popups
            .iter()
            .filter(|(id, _)| self.popup_root(**id) == root && self.surfaces.get(id).is_some_and(|r| r.mapped))
            .map(|(id, (parent, r))| (*id, *parent, *r))
            .collect();
        x11.sort_by_key(|(id, _, _)| *id);
        for (id, parent, r) in x11 {
            let base = out.iter().find(|e| e.surface == parent).map(|e| e.offset).unwrap_or([0, 0]);
            self.push_subtree(id, [base[0] + r.x, base[1] + r.y], &mut out);
        }
        out
    }

    fn push_subtree(&self, root: SurfaceId, origin: [i32; 2], out: &mut Vec<WindowSurface>) {
        let entries = match self.trees.get(&root) {
            Some(e) => e.clone(),
            None => vec![TreeEntry { surface: root, offset: [0, 0] }],
        };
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

    /// Reports the windows whose tree changed since they were last reported.
    pub(crate) fn refresh_windows(&mut self) {
        let dirty: Vec<SurfaceId> = self.dirty_windows.drain().collect();
        for root in dirty {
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
    }

    pub(crate) fn mark_window(&mut self, surface: SurfaceId) {
        if let Some(root) = self.window_root_of(surface) {
            self.dirty_windows.insert(root);
        }
    }

    /// Which surface of a window takes input at a point in the root's coordinates.
    pub(crate) fn surface_under(&self, root: SurfaceId, point: [f64; 2]) -> Option<(SurfaceId, [f64; 2])> {
        for e in self.window_tree(root).iter().rev() {
            let Some(rec) = self.surfaces.get(&e.surface) else { continue };
            let local = [point[0] - f64::from(e.offset[0]), point[1] - f64::from(e.offset[1])];
            let inside = Rect::new(0, 0, e.size[0], e.size[1]).contains(local[0], local[1]);
            if inside && rec.input.as_ref().is_none_or(|r| r.contains(local[0], local[1])) {
                return Some((e.surface, local));
            }
        }
        None
    }
}
