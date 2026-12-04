//! The session lock in the glue (`ext_session_lock_v1`; the Compositor's X-03, `01b` R2): a
//! locker asks to lock, its lock surfaces are shown over everything on their outputs, and only
//! then is it told the session is locked. Before this the request was never answered: programs
//! lost their input at once and the locker, never shown, waited for ever.
//!
//! - **A lock surface is a Stage window of its own kind**: it fills its output (pinned to the
//!   screen, as a fullscreen window is) in the highest layer the Stage gives a window, in the
//!   workspace that output shows, and takes the keyboard. It is no program window of the user's:
//!   it is not in `windows`, so it has no saved placement, no title in the window list, no
//!   opening rule. Input the Stage routes to it reaches the locker through the same path as any
//!   window's (`by_stage`); the Compositor gives a locked session's input to lock surfaces only.
//! - **"Locked" is said once every output shows a lock surface** (`Compositor::confirm_lock`).
//!   An output the locker made no surface for is not blanked — nothing here can draw black — so
//!   the request waits for it.
//! - **While locked** each lock surface is kept in the workspace its output shows (a key that
//!   switches workspace would otherwise show an unlocked one for good), and after each turn's
//!   input the keyboard is given back to the locker when none of its windows has it.
//! - **Unlocked** (or the surfaces gone): the windows are unmapped; the Stage gives the keyboard
//!   to what follows, as after any window.
//!
//! **Not closed here, the Stage's to close** (HANDOFF of `lince-desktop-settings`, "The session lock"):
//! the Stage's own key bindings still run while locked (the workspace shown may flash for a turn
//! before the lock surface follows it), the file picker and the call UI lie in layers above any
//! window, and an output with no lock surface shows its canvas. A locked mode of the Stage — no
//! bindings, no canvas input, black where no lock surface is — is what makes the lock whole.

use std::collections::HashMap;

use lince_compositor as comp;
use lince_compositor::{OutputId, SurfaceId};
use lince_stage::host::Host;
use lince_stage::input::route::Target;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::Stage;

use super::{Programs, window_tree};

/// The layer asked for a lock surface: the Stage gives a window at most the tutorial's.
const LOCK_LAYER: u8 = u8::MAX;

/// One lock surface.
#[derive(Clone, Copy, Debug)]
struct Shown {
    /// The output it covers (the Compositor's id).
    output: OutputId,
    /// Its Stage window and the Stage workspace it is in, while mapped.
    window: Option<(u32, u8)>,
}

/// What the glue keeps of the session lock.
#[derive(Debug, Default)]
pub(super) struct Lock {
    /// A locker asked and has not been told the session is locked.
    pending: bool,
    /// The locker's surfaces.
    surfaces: HashMap<SurfaceId, Shown>,
    /// The lock surface whose window has the keyboard, as the Stage last said.
    keyboard: Option<SurfaceId>,
}

impl Lock {
    /// Whether `surface` is a lock surface.
    pub(super) fn is_surface(&self, surface: SurfaceId) -> bool {
        self.surfaces.contains_key(&surface)
    }
}

impl Programs {
    /// A locker asks to lock: it is told "locked" when every output shows one of its surfaces.
    pub(super) fn lock_requested(&mut self) {
        self.lock.pending = true;
        self.lock_confirm();
    }

    /// The locker made a surface for `output`.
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

    /// A lock surface has its first picture: it is shown over its output.
    pub(super) fn lock_mapped<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        self.lock_show(stage, surface);
        self.lock_confirm();
    }

    /// The Stage workspace the output of a lock surface shows now.
    fn lock_workspace<H: Host>(&self, stage: &Stage<H>, output: OutputId) -> Option<u8> {
        self.outputs
            .iter()
            .position(|o| *o == output)
            .and_then(|o| stage.shown_workspace(o))
    }

    /// Maps a lock surface as a window that fills its output, above the rest, with the keyboard.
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
        stage.set_window_layer(id, LOCK_LAYER);
        self.by_stage.insert(id, surface);
        if let Some(shown) = self.lock.surfaces.get_mut(&surface) {
            shown.window = Some((id, ws));
        }
        stage.set_focus(Target::Program(id), false);
    }

    /// Tells the locker the session is locked, once every output shows one of its surfaces.
    fn lock_confirm(&mut self) {
        if !self.lock.pending {
            return;
        }
        let covered = !self.outputs.is_empty()
            && self.outputs.iter().all(|o| {
                self.lock
                    .surfaces
                    .values()
                    .any(|s| s.output == *o && s.window.is_some())
            });
        if covered {
            self.lock.pending = false;
            self.comp.confirm_lock();
        }
    }

    /// A lock surface lost its picture: its window goes.
    pub(super) fn lock_unmapped<H: Host>(&mut self, stage: &mut Stage<H>, surface: SurfaceId) {
        if let Some(shown) = self.lock.surfaces.get_mut(&surface)
            && let Some((id, _)) = shown.window.take()
        {
            self.by_stage.remove(&id);
            stage.unmap_window(id);
        }
        if self.lock.keyboard == Some(surface) {
            self.lock.keyboard = None;
        }
    }

    /// The locker unlocked: its windows go.
    pub(super) fn lock_ended<H: Host>(&mut self, stage: &mut Stage<H>) {
        self.lock.pending = false;
        self.lock.keyboard = None;
        for (_, shown) in self.lock.surfaces.drain() {
            if let Some((id, _)) = shown.window {
                self.by_stage.remove(&id);
                stage.unmap_window(id);
            }
        }
    }

    /// A lock surface's tree changed (a subsurface, a new size); false when `root` is no lock
    /// surface.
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

    /// The root and the frame of a shown lock surface, for input the Stage routes to its window
    /// (a lock surface has no frame of its own: the whole surface).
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

    /// While a lock shows, each turn: a lock surface whose output shows another workspace now is
    /// shown there. One map lookup a turn while nothing is locked.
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

    /// The Stage gave the keyboard to the window of `root`, or took it away: remembered when
    /// `root` is a lock surface.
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

    /// After a turn's input, while the session is locked: when none of the locker's windows has
    /// the keyboard (a binding or a pinned control took it), the first of them takes it back —
    /// nothing else may be typed into. Moving between the locker's own windows is left alone.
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
