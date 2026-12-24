use std::collections::HashMap;
use std::sync::Arc;

use lince_compositor::SurfaceId;
use lince_scene::{Pid, PlacementFlags};
use lince_stage::host::Host;
use lince_stage::stage::Stage;

use super::{Programs, Window};

#[derive(Debug, Default)]
pub(super) struct Homes {
    at: HashMap<SurfaceId, u8>,
}

#[derive(Clone, Debug)]
pub struct Unsaved {
    pub surface: SurfaceId,
    pub window: u32,
    pub workspace: u8,
    pub app_id: String,
    pub title: Arc<str>,
    pub centre: [f64; 2],
    pub size: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub window: u32,
    pub app_id: Option<Arc<str>>,
    pub pid: Option<Pid>,
}

impl Programs {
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

    pub fn window_saved(&mut self, surface: SurfaceId, workspace: u8, pid: Pid) {
        if let Some(w) = self.windows.get_mut(&surface) {
            w.pid = Some((pid, PlacementFlags::default()));
            self.profile.at.insert(surface, workspace);
        }
    }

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
