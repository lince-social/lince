//! The archive remains inert during inspection. An FMU's declared
//! license and the operator's approved use are shown separately.
use super::*;
use lince_ailuros_project::fmi::{self, Feedthrough, Fmu, ReadLimits};
use std::fmt::Write;

const MAX_ARCHIVE: u64 = fmi::MAX_ARCHIVE_BYTES as u64;

pub(in crate::driver::ailuros_project) struct State {
    pub(super) model: RefCell<Option<Rc<Candidate>>>,
    pub(super) native: RefCell<Option<(Trace, app::studies::Inputs)>>,
    pub(super) cancel: RefCell<Option<Arc<Cancel>>>,
    pub(super) version: Signal<u64>,
    request: Cell<u64>,
}
impl State {
    pub(in crate::driver::ailuros_project) fn new(w: &mut World) -> Self {
        Self {
            model: RefCell::default(),
            native: RefCell::default(),
            cancel: RefCell::default(),
            version: w.signal(0),
            request: Cell::new(0),
        }
    }
    pub(super) fn changed(&self, w: &mut World) {
        let n = w.peek(self.version).unwrap_or(0);
        w.set(self.version, n.wrapping_add(1));
    }
    pub(super) fn candidate(&self) -> Result<Rc<Candidate>, String> {
        self.model
            .borrow()
            .clone()
            .ok_or_else(|| "Use Add external model to inspect an FMU first".to_string())
    }
    pub(super) fn stop(&self) {
        if let Some(active) = self.cancel.take() {
            active.cancel()
        }
    }
    pub(super) fn disconnect(&self) {
        self.stop();
        self.model.take();
        self.request.set(self.request.get().wrapping_add(1));
    }
    pub(in crate::driver::ailuros_project) fn reset(&self) {
        self.disconnect();
        self.native.take();
    }
}

pub(super) struct Candidate {
    pub archive: Arc<[u8]>,
    pub model: Fmu,
    pub digest: String,
}

impl Candidate {
    pub(super) fn read(archive: Arc<[u8]>) -> Result<Self, String> {
        if archive.len() as u64 > MAX_ARCHIVE {
            return Err("Choose an FMU up to 64 MiB".into());
        }
        let model = fmi::read_fmu(&archive, ReadLimits::DEFAULT).map_err(|e| e.to_string())?;
        let digest = model
            .provenance
            .sha256
            .clone()
            .ok_or("Missing archive digest")?;
        Ok(Self {
            archive,
            model,
            digest,
        })
    }
    pub(super) fn available(&self) -> Result<&'static str, String> {
        let f = &self.model;
        if !f.runnable() || f.kind != fmi::FmuKind::CoSimulation {
            return Err(format!(
                "Unsupported {} · {}",
                f.kind,
                f.unsupported.join(" · ")
            ));
        }
        if f.capabilities.might_return_early {
            return Err("Early completion requires a checked live schedule. Choose another model for this comparison".into());
        }
        let platform = lince_worker::fmi::platform().ok_or("No confined worker platform")?;
        if !f.provenance.platforms.iter().any(|p| p == platform) {
            return Err(format!(
                "Missing binary for {platform}. Native runs remain available"
            ));
        }
        Ok(platform)
    }
    pub(super) fn header(&self) -> String {
        let f = &self.model;
        let p = &f.provenance;
        let c = f.capabilities;
        let why = self
            .available()
            .map(|p| format!("{p} · local authorization required"))
            .unwrap_or_else(|e| e);
        format!(
            "{} · {} · FMI {} {} · {} · SHA-256 {}\n{} · {} · {}\nPlatforms {} · {}\nVariable step {} · event mode {} · intermediate update {} · early return via callback {} · state {} · serialization {} · rollback unverified\nFixed internal step {} · may stop early {} · single instance {} · execution tool {}",
            f.id,
            f.revision,
            p.fmi_version,
            f.kind,
            p.model_identifier,
            self.digest,
            f.rights.licence,
            f.rights.redistribute,
            f.rights.notes,
            p.platforms.join(", "),
            why,
            c.can_handle_variable_step,
            c.event_mode,
            c.provides_intermediate_update,
            c.can_return_early,
            c.can_get_and_set_state,
            c.can_serialize_state,
            c.internal_step_ns
                .map_or_else(|| "unspecified".to_owned(), |ns| format!("{ns} ns")),
            c.might_return_early,
            c.single_instance,
            c.needs_execution_tool,
        )
    }
    pub(super) fn variables(&self, page: usize) -> Result<String, String> {
        let n = self.model.interface.len();
        let pages = n.div_ceil(12).max(1);
        if !(1..=pages).contains(&page) {
            return Err(format!("Choose a variable page from 1 to {pages}"));
        }
        let mut text = format!("{n} scalar Float64 variable(s) · page {page} of {pages}");
        for v in self.model.interface.iter().skip((page - 1) * 12).take(12) {
            let feed = match self.model.dependencies.get(&v.name) {
                Some(Feedthrough::Declared(inputs)) if inputs.is_empty() => {
                    " · no direct input".into()
                }
                Some(Feedthrough::Declared(inputs)) => {
                    let preview = inputs
                        .iter()
                        .take(8)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(" · {} direct dependencies · {preview}", inputs.len())
                }
                Some(Feedthrough::Unknown) => {
                    " · direct dependencies unknown, assume all inputs".into()
                }
                None => String::new(),
            };
            let _ = write!(
                text,
                "\n{} [{}] · {} · {} · {} · {} · start {} · range {} to {}{feed}",
                v.name,
                v.value_reference,
                v.causality,
                v.variability,
                v.sign,
                if v.unit.is_empty() {
                    "no unit"
                } else {
                    &v.unit
                },
                v.start
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "unset".into()),
                v.min.map_or_else(|| "−∞".to_owned(), |v| v.to_string()),
                v.max.map_or_else(|| "∞".to_owned(), |v| v.to_string())
            );
        }
        Ok(text)
    }
}

pub(super) fn choose(w: &mut World, v: &Rc<Castle>) {
    if !v.is_attached() {
        return v.say(w, "Open a project first");
    }
    let state = &v.external;
    state.stop();
    state.model.take();
    state.changed(w);
    let request = state.request.get().wrapping_add(1);
    state.request.set(request);
    let attachment = w.get(v.attached);
    app::pick(
        w,
        v.item,
        app::Ask::ExternalModel {
            attachment,
            request,
        },
    );
}

pub(in crate::driver::ailuros_project) fn granted(
    w: &mut World,
    v: &Rc<Castle>,
    source: &str,
    attachment: u64,
    request: u64,
) {
    let item = v.item;
    v.say(
        w,
        "Inspecting the FMU description and archive layout. No library is loaded.",
    );
    app::fetch_bounded(w, source, MAX_ARCHIVE, move |w, read| {
        let Some(view) = app::view_of(w, item) else {
            return;
        };
        if w.get(view.attached) != attachment || view.external.request.get() != request {
            return;
        }
        let bytes = match read {
            Ok(b) => b,
            Err(e) => return view.say(w, e),
        };
        examine(w, &view, bytes, attachment, request)
    })
}

pub(super) fn stored(w: &mut World, view: &Rc<Castle>, bytes: Arc<[u8]>) {
    view.external.disconnect();
    view.external.changed(w);
    let attachment = w.get(view.attached);
    examine(w, view, bytes, attachment, view.external.request.get());
}

fn examine(w: &mut World, view: &Rc<Castle>, bytes: Arc<[u8]>, attachment: u64, request: u64) {
    let item = view.item;
    let Some(shared) = view.shared(w) else { return };
    let permit = match jobs::Permit::enter(&shared.project.0, "Inspect FMU") {
        Ok(p) => p,
        Err(e) => return view.say(w, e),
    };
    let poster = w.poster();
    let launched = std::thread::Builder::new()
        .name("inspect-fmu".into())
        .spawn(move || {
            let result = Candidate::read(bytes);
            poster.post(move |w: &mut World| {
                drop(permit);
                let Some(v) = app::view_of(w, item) else {
                    return;
                };
                if w.get(v.attached) != attachment || v.external.request.get() != request {
                    return;
                }
                match result {
                    Ok(model) => {
                        v.say(
                            w,
                            format!(
                                "Inspected {} · {} · no code executed",
                                model.model.id, model.digest
                            ),
                        );
                        v.external.model.replace(Some(Rc::new(model)));
                        v.external.changed(w);
                    }
                    Err(e) => v.say(w, format!("External model refused · {e}")),
                }
            });
        });
    if let Err(e) = launched {
        view.say(w, format!("Could not inspect the archive · {e}"))
    }
}
