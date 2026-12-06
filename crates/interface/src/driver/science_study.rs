//! Native per-occurrence studies. A result and the conditions that produced it are
//! saved together. The input file is opened only on an explicit run and is sealed
//! before dispatch. An obsolete or cancelled worker cannot publish its result.
use lince_content::{
    reactive::RtExt, rows::NodeIdx, style::LayoutStyle, vocab::ItemId, world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, MIB, Outcome, Request,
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
#[derive(Default)]
struct Run {
    accepted: Option<Receipt>,
    current: Option<Arc<Cancel>>,
}
impl Drop for Run {
    fn drop(&mut self) {
        if let Some(c) = self.current.take() {
            c.cancel()
        }
    }
}

fn solve(
    s: &'static Setup,
    path: String,
    inputs: Vec<String>,
    cancel: &Cancel,
) -> Result<Receipt, String> {
    let mut limits = Limits::IMPORTER;
    limits.memory = 128 * MIB;
    let lease = BUDGET.reserve(&limits).map_err(|e| e.to_string())?;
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
        result,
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
        current: None,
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
            let p = look::castle_frame(w, root, &caption);
            panel(w, p, item, s, &state)
        }),
    );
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
                look::input(w, p, LayoutStyle::default(), label, value, 128)
            })
            .collect::<Vec<_>>();
        let file = s.file.then(|| {
            look::input(
                w,
                p,
                LayoutStyle::default(),
                "Optional SPK kernel path",
                "",
                1024,
            )
        });
        let model = state.clone();
        let row = look::row(w, p, 4.);
        look::button(w, row, "Run study", move |w| {
            let cancel = match Cancel::new() {
                Ok(c) => Arc::new(c),
                Err(e) => {
                    w.set(status, e.to_string().into());
                    return;
                }
            };
            if let Some(old) = model.borrow_mut().current.replace(cancel.clone()) {
                old.cancel()
            }
            let inputs = fields.iter().map(|&f| look::field_text(w, f)).collect();
            let path = file.map(|f| look::field_text(w, f)).unwrap_or_default();
            let token = cancel.clone();
            let reply = Rc::downgrade(&model);
            w.set(status, "Running in a confined worker".into());
            w.job(
                move || solve(s, path, inputs, &cancel),
                move |w, result| {
                    let Some(reply) = reply.upgrade() else { return };
                    let mut model = reply.borrow_mut();
                    if !model
                        .current
                        .as_ref()
                        .is_some_and(|c| Arc::ptr_eq(c, &token))
                    {
                        return;
                    }
                    model.current = None;
                    match result {
                        Ok(r) => {
                            if w.peek(shown).is_some() {
                                let key = (!r.section_png.is_empty()).then(|| {
                                    w.image_from_bytes(Arc::from(r.section_png.as_slice()))
                                });
                                w.set(section, key);
                                w.set(shown, r.display().into());
                                w.set(status, "Study finished".into());
                            }
                            model.accepted = Some(r);
                        }
                        Err(e) => {
                            if w.peek(status).is_some() {
                                w.set(status, e.into());
                            }
                        }
                    }
                },
            );
        });
        let model = state.clone();
        look::button(w, row, "Cancel study", move |w| {
            if let Some(c) = model.borrow_mut().current.take() {
                c.cancel();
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
