use std::sync::Arc;

pub type FileGrantsSlot = Arc<std::sync::OnceLock<engine::file_grants::FileGrants>>;

#[derive(Clone, Default)]
pub struct WindowList(Arc<std::sync::Mutex<WindowListInner>>);

pub type WindowListener = Box<dyn Fn(Vec<(lince_wire::WindowId, Arc<str>)>) + Send>;

pub type NotRespondingListener = Box<dyn Fn(Vec<lince_wire::WindowId>) + Send>;

pub type SharedListener = Box<dyn Fn(Vec<(lince_wire::WindowId, u8)>) + Send>;

#[derive(Default)]
struct WindowListInner {
    list: Vec<(lince_wire::WindowId, Arc<str>)>,
    to: Option<WindowListener>,
    not_responding: Vec<lince_wire::WindowId>,
    to_not_responding: Option<NotRespondingListener>,
    shared: Vec<(lince_wire::WindowId, u8)>,
    to_shared: Option<SharedListener>,
}

impl std::fmt::Debug for WindowList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowList").finish_non_exhaustive()
    }
}

impl WindowList {
    #[cfg(target_os = "linux")]
    pub fn set(&self, list: Vec<(lince_wire::WindowId, Arc<str>)>) {
        let Ok(mut g) = self.0.lock() else { return };
        if g.list == list {
            return;
        }
        g.list = list;
        if let Some(to) = &g.to {
            to(g.list.clone());
        }
    }

    pub fn connect(&self, to: WindowListener) {
        let Ok(mut g) = self.0.lock() else { return };
        to(g.list.clone());
        g.to = Some(to);
    }

    #[cfg(target_os = "linux")]
    pub(super) fn set_not_responding(&self, list: Vec<lince_wire::WindowId>) {
        let Ok(mut g) = self.0.lock() else { return };
        if g.not_responding == list {
            return;
        }
        g.not_responding = list;
        if let Some(to) = &g.to_not_responding {
            to(g.not_responding.clone());
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn set_shared(&self, list: Vec<(lince_wire::WindowId, u8)>) {
        let Ok(mut g) = self.0.lock() else { return };
        if g.shared == list {
            return;
        }
        g.shared = list;
        if let Some(to) = &g.to_shared {
            to(g.shared.clone());
        }
    }

    pub fn connect_shared(&self, to: SharedListener) {
        let Ok(mut g) = self.0.lock() else { return };
        to(g.shared.clone());
        g.to_shared = Some(to);
    }

    pub fn connect_not_responding(&self, to: NotRespondingListener) {
        let Ok(mut g) = self.0.lock() else { return };
        to(g.not_responding.clone());
        g.to_not_responding = Some(to);
    }
}

pub type SavedPlace = (
    String,
    [f64; 2],
    [f32; 2],
    lince_scene::Pid,
    lince_scene::PlacementFlags,
);

pub fn saved_places(scene: &lince_scene::Scene, ws: lince_scene::Pid) -> Vec<SavedPlace> {
    scene
        .placements
        .values()
        .filter(|p| p.workspace == ws)
        .filter_map(|p| match &p.content {
            lince_scene::Content::Program { app_id, .. } => {
                let c = p.pos.to_units();
                Some((app_id.to_string(), [c[0], c[1]], p.natural, p.pid, p.flags))
            }
            _ => None,
        })
        .collect()
}
