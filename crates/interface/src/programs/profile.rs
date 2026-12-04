//! A program window's saved profile (P-91; Park's `presentation/records.rs`): its saved
//! placement — the workspace, the place and the size its app's next window opens at, its flags
//! — made when a window is shown without one, and what Content hears of each window (its app
//! id, its saved placement) for the window's Record.
//!
//! - **A window shown without a saved placement gets one** (`Ext::dispatch`, in the turn it
//!   maps): a Program placement with its app id in the saved workspace it opened in. The Stage
//!   then saves the user's changes to it as to any saved placement (J-21). A dialog gets none,
//!   nor a window with no app id (nothing would find the placement again).
//! - **It is given back when the window goes away**, so the next window of that app in that
//!   workspace takes it in this run too: closing and reopening a program does not add a
//!   placement each time.
//! - **Content hears** each shown window's app id and saved placement ([`Profile`]) whenever a
//!   window maps: the window Record's header shows the app id, and the Record's identity comes
//!   from the placement, so it is one Record across runs.
//!
//! Not here: what the product's profile also kept that the interface has no place for yet — the
//! window's theme overrides (the theme's), its exclusion from capture (render's), and the
//! command that starts it again (`Content::Program::command` is saved empty: the glue is not
//! told what started a program).

use std::collections::HashMap;
use std::sync::Arc;

use lince_compositor::SurfaceId;
use lince_scene::{Pid, PlacementFlags};
use lince_stage::host::Host;
use lince_stage::stage::Stage;

use super::{Programs, Window};

/// The Stage workspace each window's saved placement was taken or made in.
#[derive(Debug, Default)]
pub(super) struct Homes {
    at: HashMap<SurfaceId, u8>,
}

/// A window shown without a saved placement, as the Program's extension saves it.
#[derive(Clone, Debug)]
pub struct Unsaved {
    pub surface: SurfaceId,
    pub window: u32,
    /// The Stage workspace it is in.
    pub workspace: u8,
    pub app_id: String,
    pub title: Arc<str>,
    pub centre: [f64; 2],
    pub size: [f32; 2],
}

/// What Content hears of a program window.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub window: u32,
    pub app_id: Option<Arc<str>>,
    /// Its saved placement, when it has one.
    pub pid: Option<Pid>,
}

impl Programs {
    /// The windows shown without a saved placement that get one: not a dialog, with an app id.
    /// The workspace of every shown window that has one is noted on the way, for its return.
    pub fn unsaved_windows<H: Host>(&mut self, stage: &Stage<H>) -> Vec<Unsaved> {
        let mut out = Vec::new();
        for (surface, w) in &self.windows {
            let Some(id) = w.stage else { continue };
            let Some(workspace) = stage.window_row(id).and_then(|row| {
                stage
                    .shell()
                    .placements
                    .workspace
                    .get(row as usize)
                    .copied()
            }) else {
                continue;
            };
            if w.pid.is_some() {
                self.profile.at.insert(*surface, workspace);
                continue;
            }
            let (None, Some(app_id), Some(centre)) = (
                w.parent,
                w.app_id.as_ref().filter(|a| !a.is_empty()),
                w.centre,
            ) else {
                continue;
            };
            let title = self
                .titles
                .get(surface)
                .cloned()
                .unwrap_or_else(|| Arc::from(app_id.as_str()));
            out.push(Unsaved {
                surface: *surface,
                window: id,
                workspace,
                app_id: app_id.clone(),
                title,
                centre,
                size: w.size,
            });
        }
        out
    }

    /// Window `surface` was given saved placement `pid` in Stage workspace `workspace`.
    pub fn window_saved(&mut self, surface: SurfaceId, workspace: u8, pid: Pid) {
        if let Some(w) = self.windows.get_mut(&surface) {
            w.pid = Some((pid, PlacementFlags::default()));
            self.profile.at.insert(surface, workspace);
        }
    }

    /// Window `w` of `surface` went away: its saved placement is there for the next window of
    /// its app in that workspace, at the place and size this one opened with (the saved scene has
    /// where the user left it; the next run reads that).
    pub(super) fn profile_release(&mut self, surface: SurfaceId, w: &Window) {
        let Some(workspace) = self.profile.at.remove(&surface) else {
            return;
        };
        if let (Some((pid, flags)), Some(app_id), Some(centre)) =
            (w.pid, w.app_id.clone(), w.centre)
        {
            self.places
                .give_back(workspace, (app_id, centre, w.size, pid, flags));
        }
    }

    /// Every shown window's app id and saved placement, by window id.
    pub fn profiles(&self) -> Vec<Profile> {
        let mut out: Vec<Profile> = self
            .windows
            .values()
            .filter_map(|w| {
                w.stage.map(|id| Profile {
                    window: id,
                    app_id: w.app_id.as_deref().map(Arc::from),
                    pid: w.pid.map(|(pid, _)| pid),
                })
            })
            .collect();
        out.sort_unstable_by_key(|p| p.window);
        out
    }
}
