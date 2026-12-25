use std::collections::HashMap;

use lince_compositor as comp;
use lince_compositor::{OutputId, SurfaceId};
use lince_stage::host::Host;
use lince_stage::input::route::Target;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::Stage;

use super::{Programs, window_tree};

#[derive(Clone, Copy, Debug)]
struct Shown {
    output: OutputId,
    window: Option<(u32, u8)>,
}

#[derive(Debug, Default)]
pub(super) struct Lock {
    pending: bool,
    surfaces: HashMap<SurfaceId, Shown>,
    keyboard: Option<SurfaceId>,
}

impl Lock {
    pub(super) fn remove(&mut self, surface: SurfaceId) {
        self.surfaces.remove(&surface);
    }

    pub(super) fn is_surface(&self, surface: SurfaceId) -> bool {
        self.surfaces.contains_key(&surface)
    }
}

impl Programs {
    pub(super) fn lock_requested<H: Host>(&mut self, stage: &mut Stage<H>) {
        self.lock.pending = true;
        stage.set_session_locked(true);
    }

    pub(super) fn lock_surface(&mut self, surface: SurfaceId, output: OutputId) {
        self.comp.set_surface_outputs(surface, &[output]);
        self.lock.surfaces.insert(
            surface,
            Shown {
                output,
                window: None,
            },
        );
    }

    pub(super) fn lock_mapped<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        self.lock_show(stage, surface);
    }

    fn lock_workspace<H: Host>(&self, stage: &Stage<H>, output: OutputId) -> Option<u8> {
        self.outputs
            .iter()
            .position(|o| *o == output)
            .and_then(|o| stage.lock_workspace(o))
    }

    fn lock_show<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        let Some(shown) = self.lock.surfaces.get(&surface).copied() else {
            return;
        };
        if shown.window.is_some() {
            return;
        }
        let Some(ws) = self.lock_workspace(stage, shown.output) else {
            return;
        };
        let entries = self.comp.window_tree(surface);
        if entries.is_empty() {
            return;
        }
        let (size, tree) = window_tree(&entries, None);
        let centre = stage.workspace_camera(ws).map_or([0.0, 0.0], |(c, _)| c);
        let Some(id) = stage.map_window(ws, Pose::flat(centre[0], centre[1]), size, &tree) else {
            return;
        };
        if let Some(row) = stage.window_row(id) {
            stage.fill_row(row, Some(lince_wire::screen::CoverRect::Output));
        }
        if let Some(o) = self.outputs.iter().position(|o| *o == shown.output) {
            stage.set_lock_window(o, Some(id));
        }
        self.by_stage.insert(id, surface);
        if let Some(shown) = self.lock.surfaces.get_mut(&surface) {
            shown.window = Some((id, ws));
        }
        stage.set_focus(Target::Program(id), false);
    }

    pub(crate) fn lock_confirm<H: Host>(&mut self, stage: &Stage<H>) {
        if self.lock.pending && stage.lock_presented() {
            self.lock.pending = false;
            self.comp.confirm_lock();
            self.comp.flush();
        }
    }

    pub(super) fn lock_unmapped<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        if let Some(shown) = self.lock.surfaces.get_mut(&surface)
            && let Some((id, _)) = shown.window.take()
        {
            if let Some(o) = self.outputs.iter().position(|o| *o == shown.output) {
                stage.set_lock_window(o, None);
            }
            self.by_stage.remove(&id);
            stage.unmap_window(id);
        }
        if self.lock.keyboard == Some(surface) {
            self.lock.keyboard = None;
        }
    }

    pub(super) fn lock_ended<H: Host>(&mut self, stage: &mut Stage<H>) {
        stage.set_session_locked(false);
        self.lock.pending = false;
        self.lock.keyboard = None;
        for (_, shown) in self.lock.surfaces.drain() {
            if let Some((id, _)) = shown.window {
                self.by_stage.remove(&id);
                stage.unmap_window(id);
            }
        }
    }

    pub(super) fn lock_tree<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        root: SurfaceId,
        entries: &[comp::WindowSurface],
    ) -> bool {
        let Some(shown) = self.lock.surfaces.get(&root) else {
            return false;
        };
        if let Some((id, _)) = shown.window {
            let (size, tree) = window_tree(entries, None);
            stage.set_window_tree(id, size, &tree);
        }
        true
    }

    pub(super) fn lock_window(
        &self,
        surface: SurfaceId,
    ) -> Option<(SurfaceId, Option<comp::Rect>)> {
        self.lock
            .surfaces
            .get(&surface)
            .filter(|s| s.window.is_some())
            .map(|_| (surface, None))
    }

    pub(super) fn lock_follow<H: Host>(&mut self, stage: &mut Stage<H>) {
        if self.lock.surfaces.is_empty() {
            return;
        }
        let moved: Vec<SurfaceId> = self
            .lock
            .surfaces
            .iter()
            .filter(|(_, s)| {
                s.window.is_some_and(|(_, ws)| {
                    self.lock_workspace(stage, s.output)
                        .is_some_and(|now| now != ws)
                })
            })
            .map(|(surface, _)| *surface)
            .collect();
        for surface in moved {
            self.lock_unmapped(stage, surface);
            self.lock_show(stage, surface);
        }
    }

    pub(super) fn lock_focus(&mut self, root: SurfaceId, gained: bool) {
        if !self.lock.is_surface(root) {
            return;
        }
        if gained {
            self.lock.keyboard = Some(root);
        } else if self.lock.keyboard == Some(root) {
            self.lock.keyboard = None;
        }
    }

    pub(super) fn lock_keyboard<H: Host>(&mut self, stage: &mut Stage<H>) {
        if self.lock.surfaces.is_empty() || self.lock.keyboard.is_some() || !self.comp.is_locked() {
            return;
        }
        if let Some(id) = self
            .lock
            .surfaces
            .values()
            .filter_map(|s| s.window)
            .map(|(id, _)| id)
            .min()
        {
            stage.set_focus(Target::Program(id), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_is_a_lock_surface_once_the_locker_made_it() {
        let mut lock = Lock::default();
        assert!(!lock.is_surface(SurfaceId(7)));
        lock.surfaces.insert(
            SurfaceId(7),
            Shown {
                output: OutputId(0),
                window: None,
            },
        );
        assert!(lock.is_surface(SurfaceId(7)));
        assert!(!lock.pending);
    }
}
