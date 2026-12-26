#[cfg(target_os = "linux")]
mod host;
#[cfg(not(target_os = "linux"))]
mod host {
    #[derive(Clone, Debug)]
    pub(crate) enum Display {
        Nested,
        Direct(String),
    }

    pub(crate) enum Window {}
    impl Window {
        pub(crate) fn open(display: &Display, _: &str, _: [u32; 2]) -> Result<Self, String> {
            if let Display::Direct(socket) = display {
                return Err(format!(
                    "Direct projection on {socket} requires Park on Linux"
                ));
            }
            Err("Projection windows require a Wayland desktop".into())
        }
        pub(crate) fn present(&self, _: std::sync::Arc<[u8]>) -> Result<(), String> {
            match *self {}
        }
        pub(crate) fn blank(&self) -> Result<(), String> {
            match *self {}
        }
        pub(crate) fn status(&self) -> Result<(), String> {
            match *self {}
        }
    }
}
mod raster;
use super::*;
pub(crate) use host::Display;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Clone, PartialEq)]
enum Picture {
    Pattern,
    Content(projection::Surface),
}

struct Job {
    picture: Arc<Picture>,
    result: Receiver<Result<Arc<[u8]>, String>>,
    canceled: Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.canceled
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

pub(super) struct Output {
    window: host::Window,
    session: String,
    calibration: u64,
    size: [u32; 2],
    pub(super) pattern: bool,
    previous: Option<Arc<Picture>>,
    job: Option<Job>,
}

pub(super) fn open(host: &Host, s: &mut Session, id: &str, pattern: bool) -> Result<(), String> {
    if !s.registration.as_ref().is_some_and(|r| r.allows(s,id)) {
        return Err("Confirm a stationary Ailuros assembly and check this surface before opening the projector.".into());
    }
    if s.watch.is_none() || s.released() {
        return Err("Open the installation controls first.".into());
    }
    let surface = s.model.surface(id, s.ws)?;
    let session = &s
        .model
        .connections
        .get(&surface.projector)
        .ok_or("Connect the projector first.")?
        .session;
    if let Some(output) = s.outputs.get_mut(id) {
        if output.calibration == surface.calibration_revision
            && &output.session == session
            && output.window.status().is_ok()
        {
            if output.pattern != pattern {
                output.blank()?;
            }
            output.pattern = pattern;
            return Ok(());
        }
        s.outputs.remove(id);
    }
    let size = s
        .model
        .configuration
        .devices
        .iter()
        .find(|d| d.id == surface.projector)
        .ok_or("The projector is no longer registered.")?
        .resolution;
    let active = host
        .physical
        .values()
        .flat_map(|s| s.outputs.values())
        .chain(s.outputs.values());
    let (count, pixels) = active.fold((0, 0u64), |(n, p), o| {
        (n + 1, p + u64::from(o.size[0]) * u64::from(o.size[1]))
    });
    if count >= 4 || pixels + u64::from(size[0]) * u64::from(size[1]) > 16_777_216 {
        return Err(
            "Projector outputs share a limit of four windows and sixteen megapixels.".into(),
        );
    }
    let display = host
        .output_display
        .as_ref()
        .ok_or("Projector output needs an interactive display session.")?;
    let window = host::Window::open(display, &format!("Lince surface — {}", surface.name), size)?;
    s.outputs.insert(
        id.to_owned(),
        Output {
            window,
            session: session.clone(),
            calibration: surface.calibration_revision,
            size,
            pattern,
            previous: None,
            job: None,
        },
    );
    Ok(())
}

impl Output {
    pub(super) fn blank(&mut self) -> Result<(), String> {
        self.previous = None;
        self.job = None;
        self.window.blank()
    }

    fn update(
        &mut self,
        surface: &model::Surface,
        content: Option<&projection::Surface>,
    ) -> Result<(), String> {
        self.window.status()?;
        let Some(content) = content else {
            if self.previous.is_some() || self.job.is_some() {
                self.blank()?;
            }
            return Ok(());
        };
        if let Some(Picture::Content(old)) = self.previous.as_deref()
            && (old.labels != content.labels || !old.same_pictures(content))
        {
            self.blank()?;
        }
        let matches = |picture: &Picture| match picture {
            Picture::Pattern => self.pattern,
            Picture::Content(last) => !self.pattern && last == content,
        };
        if let Some(job) = &self.job {
            match job.result.try_recv() {
                Ok(result) => {
                    let pointer_update = matches!(&*job.picture,Picture::Content(old) if !self.pattern &&
                        old.quad==content.quad && old.bounds==content.bounds && old.labels==content.labels &&
                        old.images==content.images && old.parts==content.parts &&
                        old.pointers.len()==content.pointers.len());
                    let live_update = matches!(&*job.picture,Picture::Content(old) if !self.pattern && old.same_but_live(content));
                    if matches(&job.picture) || pointer_update || live_update {
                        self.window.present(result?)?;
                        self.previous = Some(job.picture.clone());
                    }
                }
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => {
                    return Err("The projector frame worker stopped.".into());
                }
            }
            self.job = None;
        }
        if self.previous.as_deref().is_some_and(matches) {
            return Ok(());
        }
        let picture = Arc::new(if self.pattern {
            Picture::Pattern
        } else {
            Picture::Content(content.clone())
        });
        let scene = picture.clone();
        let size = self.size;
        let quad = surface.projector_quad;
        let meters = surface.size_meters;
        let (tx, rx) = mpsc::channel();
        let canceled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = canceled.clone();
        Handle::current().spawn_blocking(move || {
            let frame = raster::render(&scene, size, meters, quad, &stop);
            let _ = tx.send(frame);
        });
        self.job = Some(Job {
            picture,
            result: rx,
            canceled,
        });
        Ok(())
    }
}

pub(super) fn update(s: &mut Session, surfaces: &BTreeMap<String, projection::Surface>) {
    super::stationary::reconcile(s);
    let had_output = !s.outputs.is_empty();
    s.outputs.retain(|id, output| {
        let Ok(surface) = s.model.surface(id, s.ws) else {
            return false;
        };
        if surface.calibration_revision != output.calibration
            || s.model
                .connections
                .get(&surface.projector)
                .is_none_or(|c| c.session != output.session)
        {
            return false;
        }
        match output.update(surface, surfaces.get(id)) {
            Ok(()) => true,
            Err(reason) => {
                s.output_error = Some(format!("{}: {reason}", surface.name));
                false
            }
        }
    });
    if had_output && s.outputs.is_empty() { super::stationary::close(s); }
}

pub(super) fn caption(
    cell: &cell::CellRuntime,
    scene: &Scene,
    s: &Session,
    surface: &model::Surface,
    p: &api::Placement,
) -> String {
    let placement = scene
        .placements
        .values()
        .find(|v| v.workspace == s.workspace && placement_id(scene, v.pid) == p.id);
    let Some(placement) = placement else {
        return p.id.clone();
    };
    if let Some(uid) = inference::record(scene, placement) {
        let request = s
            .model
            .requests
            .values()
            .filter(|r| {
                r.surface == surface.id
                    && r.user == "local-ui"
                    && r.target.organ == "local"
                    && r.target.record == uid
                    && r.calibration_revision == surface.calibration_revision
            })
            .max_by_key(|r| r.updated_ms);
        return Handle::current()
            .block_on(async {
                use store::records::{RecordSelection, read};
                let row = read::<Option<String>>(
                    &cell.store.pool,
                    RecordSelection::Uid(uid),
                    request.is_some(),
                )
                .await
                .ok()?
                .pop()?;
                if let Some(owner) = &row.organ_uid {
                    let local = store::organs::local(&cell.store.pool).await.ok()??;
                    if owner != &local.uid {
                        return None;
                    }
                }
                let mut label = format!(
                    "{}\nQuantity: {}",
                    row.head.chars().take(256).collect::<String>(),
                    row.quantity
                );
                if let Some(request) = request
                    && let Ok(revision) = inference::record_revision(cell, &row).await
                    && revision == request.target.revision
                {
                    let state = match request.status {
                        model::Status::Completed => request.result.as_deref().unwrap_or(""),
                        model::Status::Queued => "Request queued",
                        model::Status::Running => "Fiote is working",
                        model::Status::Waiting => "Waiting for input in Lince",
                        model::Status::Canceled => "Request canceled",
                        model::Status::Failed => "Request needs attention in Lince",
                    };
                    label.push('\n');
                    label.extend(state.chars().take(2048));
                }
                Some(label)
            })
            .unwrap_or_else(|| "Record".to_string());
    }
    if let lince_scene::Content::Native { kind } = &placement.content
        && matches!(
            &**kind,
            crate::sands::SQUARE | crate::sands::TEXT | crate::sands::EDITABLE
        )
    {
        let settings = scene
            .settings
            .get(&(placement.pid, crate::sands::key::AREAS.into()))
            .map(|v| (crate::sands::key::AREAS.into(), v.clone()))
            .into_iter()
            .collect::<Vec<_>>();
        let sand = crate::sands::sand_def(kind, &settings);
        if !sand.areas.is_empty() {
            return sand
                .areas
                .iter()
                .take(3)
                .map(|a| a.text.chars().take(1024).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
        }
    }
    let mut component = &p.component;
    while let api::Component::Authored { base, .. } = component {
        component = base;
    }
    let text = match component {
        api::Component::Builtin {
            state: nucleus::component::ComponentState::Text { text },
        } => text.as_str(),
        api::Component::Builtin {
            state: nucleus::component::ComponentState::Button { label, .. },
        } => label.as_str(),
        _ => placement.summary.title.as_ref(),
    };
    if text.is_empty() {
        p.id.clone()
    } else {
        text.chars().take(1024).collect()
    }
}
