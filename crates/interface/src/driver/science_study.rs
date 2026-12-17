//! Native per-occurrence studies. A result and the conditions that produced it are
//! saved together. The input file is opened only on an explicit run and is sealed
//! before dispatch. An obsolete or cancelled worker cannot publish its result.
//! Every study of this kind shares a two-run worker allowance: a run is admitted on it when asked
//! for, or refused with the reason; waiting on it holds no Content job thread
//! ([`crate::study_waiter`]). Asking again on the same placement supersedes the run going.
use lince_content::{
    image::ImageKey,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Lease, Limits, MIB, Outcome, Request,
    Requirement, SealedBlob,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    io::Read,
    rc::Rc,
    sync::{Arc, LazyLock},
    time::Instant,
};

pub(super) struct Setup {
    pub method: &'static str,
    pub source: &'static [u8],
    pub source_name: &'static str,
    pub file: bool,
    pub fields: &'static [(&'static str, &'static str)],
}
static BUDGET: LazyLock<Budget> = LazyLock::new(|| Budget::new(256 * MIB, 2));
/// One run's limits: two of them fill the allowance shared by every study of this kind.
fn limits() -> Limits {
    let mut limits = Limits::IMPORTER;
    limits.memory = 128 * MIB;
    limits
}
/// This kind's worker allowance, taken for one run (or held by the Laboratory's allowance bench),
/// or why not.
pub(crate) fn hold() -> Result<Lease, String> {
    BUDGET.reserve(&limits()).map_err(|e| e.to_string())
}
const SAVED: &str = "laboratory.study-receipt.v1";
#[derive(Serialize, Deserialize, Clone)]
struct Receipt {
    method: String,
    inputs: Vec<String>,
    source: String,
    hash: String,
    result: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    section_png: Vec<u8>,
    milliseconds: u128,
    peak: Option<u64>,
}
impl Receipt {
    fn display(&self) -> String {
        format!(
            "{} · {}\n{}\n{} ms · peak worker bytes {} · source {}",
            self.method,
            self.source,
            self.result,
            self.milliseconds,
            self.peak
                .map(|v| v.to_string())
                .unwrap_or_else(|| "unavailable".into()),
            self.hash
        )
    }
}
struct Run {
    accepted: Option<Receipt>,
    /// The inputs and path of a run superseding the one going.
    runs: crate::study_waiter::Runs<(Vec<String>, String)>,
}
/// The panel's signals a landing run writes, when they are still alive.
#[derive(Clone, Copy)]
struct Shown {
    status: Signal<Arc<str>>,
    receipt: Signal<Arc<str>>,
    section: Signal<Option<ImageKey>>,
}

fn solve(
    s: &'static Setup,
    path: String,
    inputs: Vec<String>,
    lease: Lease,
    cancel: &Cancel,
) -> Result<Receipt, String> {
    let limits = limits();
    let mut loaded = Vec::new();
    let bytes = if s.file {
        let file = std::fs::File::open(path.trim())
            .map_err(|e| format!("Open optional local dataset: {e}"))?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("expected a regular dataset file".into());
        }
        file.take(64 * MIB + 1)
            .read_to_end(&mut loaded)
            .map_err(|e| e.to_string())?;
        if loaded.len() as u64 > 64 * MIB {
            return Err("dataset exceeds 64 MiB".into());
        }
        &loaded[..]
    } else {
        s.source
    };
    if cancel.is_cancelled() {
        return Err("Study canceled".into());
    }
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let req = Request {
        name: s.method.into(),
        job: Job::Method {
            name: s.method.into(),
            input: 0,
            parameters: serde_json::to_vec(&inputs).map_err(|e| e.to_string())?,
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("study-source", bytes).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: Vec::new(),
        requirement: Requirement::Confined,
    };
    let start = Instant::now();
    let report = launcher.run(req, lease, cancel, &mut Discard);
    let answer = match report.outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => answer,
        Outcome::Completed(JobResult::Failed(e)) => return Err(e),
        other => return Err(other.words()),
    };
    let source = if s.file {
        format!("{} · {path}", s.source_name)
    } else {
        s.source_name.into()
    };
    let (result, section_png) = if s.method.ends_with(".section") {
        let (text, rgb): (String, Vec<u8>) =
            serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
        let pixels =
            image::RgbImage::from_raw(96, 96, rgb).ok_or("invalid study section dimensions")?;
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(pixels)
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        (text, png.into_inner())
    } else {
        (
            String::from_utf8(answer).map_err(|e| e.to_string())?,
            Vec::new(),
        )
    };
    Ok(Receipt {
        method: s.method.into(),
        inputs,
        source,
        hash: lince_laboratory::specimen::identity(bytes),
        result: format!("{result}\n{}", limits.summary()),
        section_png,
        milliseconds: start.elapsed().as_millis(),
        peak: report.counters.worker_memory_peak,
    })
}
pub(super) fn open(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    s: &'static Setup,
) {
    let accepted = settings.iter().find_map(|(k, v)| match v {
        Value::Text(t) if k.as_ref() == SAVED => {
            serde_json::from_str::<Receipt>(t).ok().filter(|r| {
                r.method == s.method || s.method.strip_suffix(".section") == Some(r.method.as_str())
            })
        }
        _ => None,
    });
    let state = Rc::new(RefCell::new(Run {
        accepted,
        runs: crate::study_waiter::Runs::default(),
    }));
    let saved = state.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            saved
                .borrow()
                .accepted
                .as_ref()
                .and_then(|r| serde_json::to_string(r).ok())
                .map(|t| vec![(SAVED.into(), Value::Text(t.into()))])
                .unwrap_or_default()
        }),
    );
    let caption = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let frame = look::castle_frame(w, root, &caption);
            let p = w.node(
                frame,
                NodeKind::Scroll,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .gap(look::CASTLE_GAP)
                    .scroll_y(),
                Visual::NONE,
            );
            panel(w, p, item, s, &state)
        }),
    );
}
/// Admits a run on this kind's worker allowance (or shows why not) and waits for it off the
/// Content job threads; when it ends, its receipt is accepted unless it was superseded or
/// cancelled, and a run that superseded it starts.
fn start(
    w: &mut World,
    s: &'static Setup,
    model: &Rc<RefCell<Run>>,
    ui: Shown,
    inputs: Vec<String>,
    path: String,
) {
    let lease = match hold() {
        Ok(lease) => lease,
        Err(e) => {
            w.set(ui.status, e.into());
            return;
        }
    };
    let cancel = match Cancel::new() {
        Ok(c) => Arc::new(c),
        Err(e) => {
            w.set(ui.status, e.to_string().into());
            return;
        }
    };
    model.borrow_mut().runs.started(cancel.clone());
    w.set(ui.status, "Running in a confined worker".into());
    let (token, fence) = (cancel.clone(), cancel.clone());
    let reply = Rc::downgrade(model);
    let waiting = crate::study_waiter::spawn(
        w,
        move || solve(s, path, inputs, lease, &cancel),
        move |w, result: Result<Receipt, String>| {
            let Some(reply) = reply.upgrade() else { return };
            let (show, next) = reply.borrow_mut().runs.stopped(&token);
            if show {
                match result {
                    Ok(r) => {
                        if w.peek(ui.receipt).is_some() {
                            let key = (!r.section_png.is_empty())
                                .then(|| w.image_from_bytes(Arc::from(r.section_png.as_slice())));
                            w.set(ui.section, key);
                            w.set(ui.receipt, r.display().into());
                            w.set(ui.status, "Study finished".into());
                        }
                        reply.borrow_mut().accepted = Some(r);
                    }
                    Err(e) => {
                        if w.peek(ui.status).is_some() {
                            w.set(ui.status, e.into());
                        }
                    }
                }
            }
            if let Some((inputs, path)) = next
                && w.peek(ui.status).is_some()
            {
                start(w, s, &reply, ui, inputs, path);
            }
        },
    );
    if let Err(e) = waiting {
        let _ = model.borrow_mut().runs.stopped(&fence);
        w.set(ui.status, e.into());
    }
}
fn panel(w: &mut World, p: NodeIdx, item: ItemId, s: &'static Setup, state: &Rc<RefCell<Run>>) {
    look::paragraph(w, p, look::BODY, look::INK, s.source_name);
    let accepted = state.borrow().accepted.clone();
    let shown = w.signal(Arc::<str>::from(
        accepted.as_ref().map(Receipt::display).unwrap_or_default(),
    ));
    let initial = accepted
        .as_ref()
        .filter(|r| !r.section_png.is_empty())
        .map(|r| w.image_from_bytes(Arc::from(r.section_png.as_slice())));
    let section = w.signal(initial);
    let status = w.signal(Arc::<str>::from(""));
    if !w.is_inert(item) {
        let fields = s
            .fields
            .iter()
            .enumerate()
            .map(|(i, (label, default))| {
                let value = accepted
                    .as_ref()
                    .and_then(|r| r.inputs.get(i))
                    .map(String::as_str)
                    .unwrap_or(default);
                look::field(w, p, label, value, 128)
            })
            .collect::<Vec<_>>();
        let file = s
            .file
            .then(|| look::field(w, p, "Optional SPK kernel path", "", 1024));
        let model = state.clone();
        let row = look::row(w, p, 4.);
        let ui = Shown {
            status,
            receipt: shown,
            section,
        };
        look::button(w, row, "Run study", move |w| {
            let inputs = fields.iter().map(|&f| look::field_text(w, f)).collect();
            let path = file.map(|f| look::field_text(w, f)).unwrap_or_default();
            let now = model.borrow_mut().runs.ask((inputs, path));
            match now {
                Some((inputs, path)) => start(w, s, &model, ui, inputs, path),
                None => w.set(status, "Superseding the running study".into()),
            }
        });
        let model = state.clone();
        look::button(w, row, "Cancel study", move |w| {
            if model.borrow_mut().runs.cancel() {
                w.set(status, "Study canceled".into());
            }
        });
    }
    look::status(w, p, "Study status", move |w| w.get(status));
    look::status(w, p, "Accepted study", move |w| w.get(shown));
    let holder = look::column(w, p, 0.);
    look::keyed(
        w,
        holder,
        move |w| w.get(section).into_iter().collect(),
        |w, p, key: &lince_content::image::ImageKey| {
            let n = w.image(
                p,
                LayoutStyle::default().fixed(176., 176.),
                lince_content::style::Visual::NONE,
                *key,
                lince_content::image::ImageFit::Contain,
            );
            w.semantics(
                n,
                lince_content::rows::Semantics {
                    role: lince_content::rows::Role::Image,
                    name: Some("Source cross-section of the accepted study".into()),
                    ..Default::default()
                },
            );
            n
        },
    );
}
