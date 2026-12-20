//! The Part group's exchange (Ailuros 04, "Exchange accepted solids as STEP AP242 files (`.step`)
//! with precise boundary representation. Import a foreign solid as a versioned base feature and
//! allow new operations on it. Report missing or unsupported geometry. Reserve display
//! tessellations for visualization. Give 05 and 07 the geometry, frames, tolerances, volume and
//! centroid for the selected revision. For additive jobs derive a 3MF build with explicit units,
//! orientation, tessellation tolerance and the extensions the receiving slicer supports. Recheck
//! the sliced dimensions. Editing the original bore must invalidate both exports.").
//!
//! **Export.** `Export STEP` sends the open part's program to the released kernel's worker
//! ([`evaluator::export`]), off the Content thread, and stages what it answers, each as a derived
//! member naming the part (and any imported file) as its input:
//! `mechanical/<part>.step`, the AP242 file of the part's precise boundary representation, read
//! back by the kernel before it is kept; and `mechanical/<part>.solid.json`, the record 05 and 07
//! read for this revision of the part ([`Record`]: frames, axes, model precision, each body's
//! volume, error bound and centroid). `Export 3MF` does the same for `mechanical/<part>.3mf`,
//! built at `3MF tolerance`, standing on `Print orientation` and using only the `Slicer
//! extensions` named; a build whose recheck fails is shown and not kept.
//!
//! **Invalidation.** Each export is stamped with the part's revision ([`History::revision`]):
//! `Exchange` says, for the STEP and the build, whether it is current, stale (an accepted edit —
//! the bore, say — came after it) or not the file that was exported. `Solid record` is refused to
//! 05 and 07 once stale ([`solid_record`]).
//!
//! **Import.** `Import STEP` reads `STEP file` (a file on this computer, or a member of the
//! project such as `mechanical/carrier.step`) with the kernel and reports, in `STEP import`, each
//! unsupported surface or curve and each missing piece of geometry by name, display tessellations
//! read past. A readable solid is previewed as the import feature `Import name` (a new version
//! of a file the part already imports replaces it under the same feature), and `Accept change`
//! publishes the file under `mechanical/imports/` and the feature as one guarded edit, so the
//! project's Undo takes both back. `Imported faces` lists the faces and axes a later
//! `Solid command` names, such as `drill foreign/face:f6 6 at 20,10`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Read;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::session::{Session, sha256_hex};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_laboratory::bracket::solids as evaluator;
use lince_worker::Cancel;
use lince_world::cad::edit::{self as part_edit, Change};
use lince_world::cad::exchange::{
    self as x, BuildSettings, BuildStamp, ExportAnswer, ExportRequest, Freshness, ImportReport,
    RECORD_SCHEMA, Record, Stamp,
};
use lince_world::cad::history::{self as cad, FeatureKind, History};
use lince_world::cad::solid::{Axis, Frame, Program, Step};

use super::super::{Castle, caption, value};
use super::{Editor, Proposal, current, field, status};

/// What made the exports: the producer every derived member names.
const PRODUCER: &str = "lince-cad-brepkit cad.exchange/1";

/// The exchange this group runs, besides the project's own bytes.
struct Exchange {
    /// The last import's report, or why there is none.
    report: Signal<Arc<str>>,
    /// The last export's outcome.
    result: Signal<Arc<str>>,
    running: RefCell<Option<Arc<Cancel>>>,
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let ex = Rc::new(Exchange {
        report: w.signal(Arc::<str>::from("no STEP file imported")),
        result: w.signal(Arc::<str>::from("no export made")),
        running: RefCell::default(),
    });

    let row = look::wrap_row(w, section);
    caption(w, row, "STEP file");
    let file_field = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "STEP file",
        "",
        1024,
    );
    caption(w, row, "Import name");
    let name_field = field(w, row, "Import name", "foreign", 110.);
    {
        let (v, e, ex) = (view.clone(), editor.clone(), ex.clone());
        look::button(w, row, "Import STEP", move |w| {
            import(w, &v, &e, &ex, file_field, name_field)
        });
    }

    let row = look::wrap_row(w, section);
    {
        let (v, e, ex) = (view.clone(), editor.clone(), ex.clone());
        look::button(w, row, "Export STEP", move |w| export(w, &v, &e, &ex, None));
    }
    caption(w, row, "3MF tolerance");
    let tolerance_field = field(w, row, "3MF tolerance", "0.01", 60.);
    caption(w, row, "Print orientation");
    let orientation_field = field(w, row, "Print orientation", "+z", 50.);
    caption(w, row, "Slicer extensions");
    let extensions_field = field(w, row, "Slicer extensions", "production", 130.);
    {
        let (v, e, ex) = (view.clone(), editor.clone(), ex.clone());
        look::button(w, row, "Export 3MF", move |w| {
            let settings = BuildSettings::parse(
                &look::field_text(w, tolerance_field),
                &look::field_text(w, orientation_field),
                &look::field_text(w, extensions_field),
            );
            match settings {
                Ok(settings) => export(w, &v, &e, &ex, Some(settings)),
                Err(why) => w.set(ex.result, Arc::from(format!("Refused: {why}."))),
            }
        });
    }
    {
        let ex = ex.clone();
        look::button(w, row, "Cancel exchange", move |w| {
            let running = ex.running.borrow().clone();
            match running {
                Some(cancel) => {
                    cancel.cancel();
                    w.set(ex.result, Arc::from("cancelling the exchange…"));
                }
                None => w.set(ex.result, Arc::from("no exchange is running")),
            }
        });
    }

    {
        let ex = ex.clone();
        look::status(w, section, "STEP import", move |w| w.get(ex.report));
    }
    {
        let ex = ex.clone();
        look::status(w, section, "Exchange result", move |w| w.get(ex.result));
    }
    {
        let (v, e) = (view.clone(), editor.clone());
        look::status(w, section, "Exchange", move |w| {
            let _ = w.get(e.tick);
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let text = match current(&shared, &e) {
                None => "no part".to_owned(),
                Some((path, history, _)) => {
                    freshness_text(&shared.session.borrow(), &path, &history)
                }
            };
            Arc::from(text)
        });
    }
    {
        let (v, e) = (view.clone(), editor.clone());
        value(w, section, "Solid record", move |w| {
            let _ = w.get(e.tick);
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let text = match current(&shared, &e) {
                None => "no part".to_owned(),
                Some((path, _, _)) => match solid_record(&shared.session.borrow(), &path) {
                    Ok(record) => {
                        format!("{} · {}", x::record_path(&record.part), record.summary())
                    }
                    Err(why) => why,
                },
            };
            Arc::from(text)
        });
    }
    status(w, section, view, editor, "Imported faces", |_, _, part| {
        let Some((_, history, _)) = part else {
            return "no part".to_owned();
        };
        if history.imports.is_empty() {
            return "the part imports no solid".to_owned();
        }
        history
            .imports
            .iter()
            .map(|(id, imported)| {
                format!(
                    "{} · {} · {}",
                    history.label(*id),
                    imported.summary(),
                    imported.faces_text()
                )
            })
            .collect::<Vec<_>>()
            .join(" || ")
    });
}

/// The part's solid record at the revision the project holds now: what 05 and 07 read for the
/// selected revision. Refused by name when the part was never exported, or was edited since.
pub(crate) fn solid_record(session: &Session, part_path: &str) -> Result<Record, String> {
    let part = x::part_of(part_path)
        .ok_or_else(|| format!("{part_path} is not a part: a part is mechanical/<name>.json"))?;
    let history = session
        .bytes_of(part_path)
        .ok_or_else(|| format!("the project holds no {part_path}"))
        .and_then(|bytes| cad::from_json(bytes).map_err(|e| e.to_string()))?;
    let path = x::record_path(part);
    let bytes = session
        .bytes_of(&path)
        .ok_or_else(|| format!("{path} is not derived yet: press Export STEP"))?;
    let record = Record::from_json(bytes)?;
    record.at(&history.revision()).cloned()
}

/// Whether the STEP export and the 3MF build of the part at `path` stand for it now.
fn freshness_text(session: &Session, path: &str, history: &History) -> String {
    let Some(part) = x::part_of(path) else {
        return format!("{path} is not a part this editor exports");
    };
    let now = history.revision();
    let (step_path, build_path) = (x::step_path(part), x::build_path(part));
    let digest = |p: &str| session.bytes_of(p).map(sha256_hex);
    let record = session
        .bytes_of(&x::record_path(part))
        .map(Record::from_json);
    let (step, build) = match record {
        None => (Freshness::Missing, Freshness::Missing),
        Some(Err(why)) => return format!("{} is unreadable: {why}", x::record_path(part)),
        Some(Ok(record)) => record.freshness(
            &now,
            digest(&step_path).as_deref(),
            digest(&build_path).as_deref(),
        ),
    };
    format!(
        "revision {} · {step_path}: {step} · {build_path}: {build}",
        &now[..12]
    )
}

/// `Import STEP`: the named file read by the kernel off the Content thread, then previewed as
/// the part's import feature.
fn import(
    w: &mut World,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    ex: &Rc<Exchange>,
    file_field: NodeIdx,
    name_field: NodeIdx,
) {
    let refuse = |w: &mut World, why: String| w.set(ex.report, Arc::from(why));
    let Some(shared) = view.shared(w) else {
        return refuse(w, "Refused: open or start a project first.".into());
    };
    let Some((path, history, _)) = current(&shared, editor) else {
        return refuse(w, "Refused: press New part first: an import is a feature of a part.".into());
    };
    if ex.running.borrow().is_some() {
        return refuse(w, "An exchange is already running: wait for it or cancel it.".into());
    }
    let name = look::field_text(w, name_field).trim().to_owned();
    if !x::valid_name(&name) {
        return refuse(
            w,
            format!(
                "Refused: {name:?} is no import name: lower-case letters, digits and dashes \
                 starting with a letter."
            ),
        );
    }
    let target = match x::import_path(&name) {
        Ok(target) => target,
        Err(why) => return refuse(w, format!("Refused: {why}.")),
    };
    let typed = look::field_text(w, file_field);
    let bytes = match step_bytes(&shared.session.borrow(), &typed) {
        Ok(bytes) => bytes,
        Err(why) => return refuse(w, format!("Refused: {why}.")),
    };
    let cancel = match Cancel::new() {
        Ok(cancel) => Arc::new(cancel),
        Err(e) => return refuse(w, format!("Refused: no cancel handle ({e}).")),
    };
    *ex.running.borrow_mut() = Some(cancel.clone());
    w.set(
        ex.report,
        Arc::from(format!(
            "reading {} as {target} for {path} under the worker limits…",
            typed.trim()
        )),
    );
    let (v, e, x2) = (view.clone(), editor.clone(), ex.clone());
    let sent = bytes.clone();
    let file = target.clone();
    crate::study_waiter::wait(
        w,
        move || evaluator::import(&file, &sent, &cancel),
        move |w, outcome: Result<ImportReport, String>| {
            x2.running.borrow_mut().take();
            let report = match outcome {
                Ok(report) => report,
                Err(why) => {
                    return w.set(x2.report, Arc::from(format!("{target} · not read: {why}")));
                }
            };
            w.set(x2.report, Arc::from(format!("{target} · {}", report.summary())));
            let Some(imported) = report.imported else {
                return v.say(w, format!("Not imported: {}", report.summary()));
            };
            let read = ReadFile {
                path,
                history,
                name,
                imported,
                target,
                bytes,
            };
            preview_import(w, &v, &e, read);
        },
    );
}

/// The bytes `typed` names: a member of the project, else a file on this computer. Either must
/// be a STEP exchange file within the import bound.
fn step_bytes(session: &Session, typed: &str) -> Result<Vec<u8>, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(
            "name a STEP file in STEP file: a file on this computer, or a project member such as \
             mechanical/carrier.step"
                .into(),
        );
    }
    let bytes = match session.bytes_of(typed) {
        Some(bytes) => bytes.to_vec(),
        None => {
            let file = std::fs::File::open(crate::place_form::path(typed))
                .map_err(|e| format!("{typed} cannot be read: {e}"))?;
            let mut bytes = Vec::new();
            file.take(x::MAX_STEP_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{typed} cannot be read: {e}"))?;
            bytes
        }
    };
    if bytes.len() > x::MAX_STEP_BYTES {
        return Err(format!("{typed} is above the {} bytes an import reads", x::MAX_STEP_BYTES));
    }
    if !bytes.starts_with(b"ISO-10303-21;") {
        return Err(format!("{typed} is not a STEP exchange file (ISO 10303-21)"));
    }
    Ok(bytes)
}

/// A file the kernel read for the open part: where it goes and what it holds.
struct ReadFile {
    /// The part it was read for, and the part as it stood then.
    path: String,
    history: History,
    /// The import feature's name.
    name: String,
    imported: x::Imported,
    /// Its member under `mechanical/imports/`, and its exact bytes.
    target: String,
    bytes: Vec<u8>,
}

/// Previews a read solid as the part's import feature: a new body, or a new version of a file
/// the part already imports. Accepting publishes the file and the feature together.
fn preview_import(w: &mut World, view: &Rc<Castle>, editor: &Rc<Editor>, read: ReadFile) {
    let ReadFile {
        path,
        history: read_from,
        name,
        imported,
        target,
        bytes,
    } = read;
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let Some((now_path, history, base)) = current(&shared, editor) else {
        return view.say(w, "Press New part first: there is no part to import into.");
    };
    if now_path != path || history != read_from {
        return view.say(
            w,
            format!("Not previewed: {path} changed while the file was read. Import it again."),
        );
    }
    let existing = history.features.iter().find(|f| {
        f.kind == FeatureKind::Import
            && history.imports.get(&f.id).is_some_and(|i| i.file == target)
    });
    let change = match existing {
        Some(f) => Change::Reimport {
            feature: f.id,
            imported,
        },
        None => Change::Import { name, imported },
    };
    let held = shared.session.borrow().bytes_of(&target).map(<[u8]>::to_vec);
    let sources = if held.as_deref() == Some(bytes.as_slice()) {
        Vec::new()
    } else {
        vec![(target.clone(), bytes)]
    };
    let previewed = part_edit::preview_with(&history, &change, &mut editor.rebuilds.borrow_mut());
    match previewed {
        Ok(preview) => {
            let text = preview.to_string();
            *editor.proposal.borrow_mut() = Some(Proposal {
                path: now_path,
                base,
                preview,
                sources,
            });
            editor.bump(w);
            view.say(
                w,
                format!("Previewed, not accepted: {text}. Accept change keeps {target} with it."),
            );
        }
        Err(e) => view.say(w, format!("Refused: {e}. The part is unchanged.")),
    }
}

/// The text of every file the program imports, at the version the part recorded: what a kernel
/// needs before it runs the program. Refused by name when a file is gone or changed.
pub(super) fn attach(session: &Session, program: &mut Program) -> Result<(), String> {
    program.attach(&|file: &str| session.bytes_of(file).map(|b| (b.to_vec(), sha256_hex(b))))
}

/// Identity of the mounted session and every source a kernel will read.
/// Compare the bytes even after an undo or a switch to a different project
/// with the same part names. Unrelated edits leave the answer usable.
pub(super) struct Snapshot {
    owner: std::rc::Weak<RefCell<Session>>,
    read: super::super::studies::Inputs,
}
impl Snapshot {
    pub(super) fn freeze(shared:&super::Shared, path:&str, program:&Program) -> Result<Self,String> {
        let mut read = super::super::studies::Inputs::default();
        let s = shared.session.borrow();
        read.add(&s, path)?;
        for imported in imported_files(program) { read.add(&s, &imported)?; }
        Ok(Self { owner:Rc::downgrade(&shared.session), read })
    }

    pub(super) fn current(&self, shared:&super::Shared) -> Result<(),String> {
        if self.owner.upgrade().is_none_or(|owner| !Rc::ptr_eq(&shared.session,&owner)) {
            return Err("The original project session was closed.".into());
        }
        self.read.ensure(&shared.session.borrow())
    }
}

/// The files a program reads besides its part: each imported solid.
fn imported_files(program: &Program) -> Vec<String> {
    let mut files: Vec<String> = program
        .steps
        .iter()
        .filter_map(|s| match s {
            Step::Import { file, .. } => Some(file.clone()),
            _ => None,
        })
        .collect();
    files.sort();
    files.dedup();
    files
}

/// `Export STEP` (no settings) or `Export 3MF`: the open part exported off the Content thread,
/// then staged with its record.
fn export(
    w: &mut World,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    ex: &Rc<Exchange>,
    build: Option<BuildSettings>,
) {
    let refuse = |w: &mut World, why: String| w.set(ex.result, Arc::from(why));
    let Some(shared) = view.shared(w) else {
        return refuse(w, "Refused: open or start a project first.".into());
    };
    let Some((path, history, _)) = current(&shared, editor) else {
        return refuse(w, "Refused: press New part first: there is no part to export.".into());
    };
    let Some(part) = x::part_of(&path).map(str::to_owned) else {
        return refuse(w, format!("Refused: {path} is not a part this editor exports."));
    };
    if ex.running.borrow().is_some() {
        return refuse(w, "An exchange is already running: wait for it or cancel it.".into());
    }
    let built = match cad::rebuild(&history) {
        Ok(built) => built,
        Err(failures) => {
            return refuse(w, format!("Refused for {path}: {}.", cad::describe(&failures)));
        }
    };
    let mut program = built.program.clone();
    if let Err(why) = attach(&shared.session.borrow(), &mut program) {
        return refuse(w, format!("Refused for {path}: {why}."));
    }
    let snapshot = match Snapshot::freeze(&shared,&path,&program) {
        Ok(s) => s,
        Err(why) => return refuse(w,why),
    };
    let request = ExportRequest {
        schema: x::SCHEMA.into(),
        part: part.clone(),
        revision: history.revision(),
        program,
        step: build.is_none(),
        build,
    };
    if let Err(why) = request.check() {
        return refuse(w, format!("Refused for {path}: {why}."));
    }
    let cancel = match Cancel::new() {
        Ok(cancel) => Arc::new(cancel),
        Err(e) => return refuse(w, format!("Refused: no cancel handle ({e}).")),
    };
    *ex.running.borrow_mut() = Some(cancel.clone());
    w.set(
        ex.result,
        Arc::from(format!(
            "exporting {path} at revision {} under the worker limits…",
            &request.revision[..12]
        )),
    );
    let inputs = snapshot.read.paths();
    let frames: BTreeMap<String, Frame> =
        built.frames.iter().map(|(r, f)| (r.to_string(), *f)).collect();
    let axes: BTreeMap<String, Axis> =
        built.axes.iter().map(|(r, a)| (r.to_string(), *a)).collect();
    let offset = built.offset_mm;
    let (v, e, x2) = (view.clone(), editor.clone(), ex.clone());
    let sent = request.clone();
    crate::study_waiter::wait(
        w,
        move || evaluator::export(&sent, &cancel),
        move |w, outcome: Result<ExportAnswer, String>| {
            if x2.running.borrow_mut().take().is_none_or(|cancel|cancel.is_cancelled()) {
                return w.set(x2.result, Arc::from("Export cancelled. No output was adopted."));
            }
            let answer = match outcome {
                Ok(answer) => answer,
                Err(why) => {
                    return w.set(x2.result, Arc::from(format!("{path} · not exported: {why}")));
                }
            };
            let Some(shared) = v.shared(w) else {
                return w.set(x2.result, Arc::from("the project was closed while exporting"));
            };
            if let Err(why) = snapshot.current(&shared) {
                return w.set(x2.result, Arc::from(format!("Export was not kept · {why}")));
            }
            let still = current(&shared, &e).is_some_and(|(p, h, _)| {
                p == path && h.revision() == request.revision
            });
            if !still {
                return w.set(
                    x2.result,
                    Arc::from(format!(
                        "{path} · not kept: the part changed while it was exported; export it again"
                    )),
                );
            }
            let staged = keep(
                &mut shared.session.borrow_mut(),
                &request,
                &answer,
                inputs,
                frames,
                axes,
                offset,
            );
            match staged {
                Ok(text) => {
                    shared.changed(w);
                    w.set(x2.result, Arc::from(format!("{path} · {text}")));
                }
                Err(why) => w.set(x2.result, Arc::from(format!("{path} · not kept: {why}"))),
            }
        },
    );
}

/// Stages what an export answered: the STEP or the build, each only once read back faithfully,
/// and the record of this revision with a stamp for each.
fn keep(
    session: &mut Session,
    request: &ExportRequest,
    answer: &ExportAnswer,
    inputs: Vec<String>,
    frames: BTreeMap<String, Frame>,
    axes: BTreeMap<String, Axis>,
    offset: [f64; 3],
) -> Result<String, String> {
    let part = &request.part;
    let previous = session
        .bytes_of(&x::record_path(part))
        .and_then(|b| Record::from_json(b).ok());
    let mut record = Record {
        schema: RECORD_SCHEMA.into(),
        part: part.clone(),
        revision: request.revision.clone(),
        kernel: answer.kernel.clone(),
        version: answer.version.clone(),
        model_precision_mm: answer.model_precision_mm,
        offset_mm: offset,
        frames,
        axes,
        bodies: answer.bodies.clone(),
        step: previous.as_ref().and_then(|r| r.step.clone()),
        build: previous.and_then(|r| r.build),
    };
    let mut said = Vec::new();
    let stage = |session: &mut Session, path: &str, bytes: Vec<u8>| {
        session
            .stage_derived(path, bytes, inputs.clone(), PRODUCER.to_owned())
            .map_err(|e| e.to_string())
    };
    if let Some(step) = &answer.step {
        if let Some(Err(why)) = answer.step_faithful() {
            return Err(why);
        }
        let path = x::step_path(part);
        let bytes = step.text.clone().into_bytes();
        record.step = Some(Stamp {
            path: path.clone(),
            revision: request.revision.clone(),
            sha256: sha256_hex(&bytes),
        });
        stage(&mut *session, &path, bytes)?;
        said.push(format!(
            "{path} kept as AP242 ({}), read back as {} mm³",
            step.surfaces
                .iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect::<Vec<_>>()
                .join(", "),
            x::short(step.readback.iter().map(|b| b.volume_mm3).sum())
        ));
    }
    if let Some(build) = &answer.build {
        if !build.recheck.passed() {
            return Err(build.recheck.summary());
        }
        let path = x::build_path(part);
        let bytes = x::unhex(&build.hex)?;
        record.build = Some(BuildStamp {
            stamp: Stamp {
                path: path.clone(),
                revision: request.revision.clone(),
                sha256: sha256_hex(&bytes),
            },
            settings: build.settings.clone(),
            extensions: build.extensions.clone(),
            transform: build.transform,
            recheck: build.recheck.clone(),
        });
        stage(&mut *session, &path, bytes)?;
        said.push(format!(
            "{path} kept · {} · {} triangles · {}",
            build.settings.summary(),
            build.triangles,
            build.recheck.summary()
        ));
    }
    let record_path = x::record_path(part);
    stage(&mut *session, &record_path, record.to_json())?;
    said.push(format!("{record_path} · {}", record.summary()));
    Ok(said.join(" · "))
}
