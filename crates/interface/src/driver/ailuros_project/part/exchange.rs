use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Read;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::session::{Session, sha256_hex};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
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

use super::super::{Castle, value};
use super::{Editor, Proposal, current, labeled_field, status, text_field};

const PRODUCER: &str = "Lince brepkit cad.exchange/1";

struct Exchange {
    report: Signal<Arc<str>>,
    result: Signal<Arc<str>>,
    exported: RefCell<Option<Snapshot>>,
    running: RefCell<Option<Arc<Cancel>>>,
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, editor: &Rc<Editor>) {
    let ex = Rc::new(Exchange {
        report: w.signal(Arc::<str>::from("no STEP file imported")),
        result: w.signal(Arc::<str>::from("no export made")),
        exported: RefCell::default(),
        running: RefCell::default(),
    });

    let row = look::wrap_row(w, section);
    let file_field = text_field(w, row, "STEP file", 220., 1024);
    let name_field = labeled_field(w, row, "Import name", "foreign", 110.);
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
    let tolerance_field = labeled_field(w, row, "3MF tolerance", "0.01", 60.);
    let orientation_field = labeled_field(w, row, "Print orientation", "+z", 50.);
    let extensions_field = labeled_field(w, row, "Slicer extensions", "production", 130.);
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
                Err(why) => {
                    ex.exported.borrow_mut().take();
                    w.set(ex.result, Arc::from(format!("Refused: {why}.")));
                }
            }
        });
    }
    {
        let ex = ex.clone();
        look::button(w, row, "Cancel exchange", move |w| {
            ex.exported.borrow_mut().take();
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
        let (v, e, ex) = (view.clone(), editor.clone(), ex.clone());
        look::status(w, section, "Exchange result", move |w| {
            let text = w.get(ex.result);
            if let Some(snapshot) = ex.exported.borrow().as_ref()
                && let Some(why) = snapshot.stale(w, &v, &e)
            {
                return Arc::from(format!("Historical · {why} · Export this part again."));
            }
            text
        });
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

pub(crate) fn solid_record(session: &Session, part_path: &str) -> Result<Record, String> {
    let part = x::part_of(part_path)
        .ok_or_else(|| format!("{part_path} is not a part: a part is mechanical/<name>.json"))?;
    let history = session
        .bytes_of(part_path)
        .ok_or_else(|| format!("the project holds no {part_path}"))
        .and_then(|bytes| cad::from_json(bytes).map_err(|e| e.to_string()))?;
    checked_record(session, part, &history)
}

pub(crate) fn checked_record(
    session: &Session,
    part: &str,
    history: &History,
) -> Result<Record, String> {
    let path = x::record_path(part);
    let bytes = session
        .bytes_of(&path)
        .ok_or_else(|| format!("{path} is not derived yet: press Export STEP"))?;
    let record = Record::from_json(bytes)?;
    record.at(&history.revision())?;
    if record.part != part {
        return Err(format!(
            "{path} measures a different part. Export it again."
        ));
    }
    check_imports(session, history)?;
    session.require_current(&path)?;
    Ok(record)
}

fn check_imports(session: &Session, history: &History) -> Result<(), String> {
    for (id, imported) in &history.imports {
        if history.feature(*id).is_some_and(|f| !f.suppressed)
            && session.sources().get(&imported.file).map(|s| &s.digest) != Some(&imported.sha256)
        {
            return Err(format!(
                "{} changed or is missing. Reimport it before using this part.",
                imported.file
            ));
        }
    }
    Ok(())
}

fn freshness_text(session: &Session, path: &str, history: &History) -> String {
    let Some(part) = x::part_of(path) else {
        return format!("{path} is not a part this editor exports");
    };
    if let Err(why) = check_imports(session, history) {
        return format!("Stale result · {why}");
    }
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

#[derive(Clone)]
pub(super) struct ImportSource {
    path: String,
    previous: Option<String>,
    bytes: Vec<u8>,
}

impl ImportSource {
    fn new(session: &Session, path: String, bytes: Vec<u8>) -> Self {
        let previous = session.sources().get(&path).map(|s| s.digest.clone());
        Self {
            path,
            previous,
            bytes,
        }
    }

    pub(super) fn check(&self, session: &Session, part: &str) -> Result<(), String> {
        let held = session.sources().get(&self.path);
        if held.is_some_and(|s| s.bytes == self.bytes) {
            return Ok(());
        }
        if held.map(|s| &s.digest) != self.previous.as_ref() {
            return Err(format!(
                "{} changed during import. Preview the file again.",
                self.path
            ));
        }
        for (path, source) in session.sources() {
            if path == part || x::part_of(path).is_none() {
                continue;
            }
            if let Ok(history) = cad::from_json(&source.bytes)
                && history.imports.values().any(|i| i.file == self.path)
            {
                return Err(format!(
                    "{} is used by {path}. Choose a different Import name to keep both files.",
                    self.path
                ));
            }
        }
        Ok(())
    }

    pub(super) fn edit(&self, session: &Session) -> Option<lince_ailuros_project::session::Edit> {
        (session.bytes_of(&self.path) != Some(self.bytes.as_slice())).then(|| {
            lince_ailuros_project::session::Edit::Source {
                path: self.path.clone(),
                bytes: self.bytes.clone(),
            }
        })
    }
}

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
    editor.proposal.borrow_mut().take();
    editor.bump(w);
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
    let source = ImportSource::new(&shared.session.borrow(), target.clone(), bytes);
    if let Err(why) = source.check(&shared.session.borrow(), &path) {
        return refuse(w, format!("Refused: {why}"));
    }
    let owner = Rc::downgrade(&shared.session);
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
    let sent = source.bytes.clone();
    let file = target.clone();
    crate::study_waiter::wait(
        w,
        move || evaluator::import(&file, &sent, &cancel),
        move |w, outcome: Result<ImportReport, String>| {
            if x2
                .running
                .borrow_mut()
                .take()
                .is_none_or(|c| c.is_cancelled())
            {
                return w.set(x2.report, Arc::from("Import cancelled."));
            }
            if v.shared(w)
                .is_none_or(|s| !owner.ptr_eq(&Rc::downgrade(&s.session)))
            {
                return w.set(x2.report, Arc::from("Project changed during import."));
            }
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
                source,
            };
            preview_import(w, &v, &e, read);
        },
    );
}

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

struct ReadFile {
    path: String,
    history: History,
    name: String,
    imported: x::Imported,
    source: ImportSource,
}

fn preview_import(w: &mut World, view: &Rc<Castle>, editor: &Rc<Editor>, read: ReadFile) {
    let ReadFile {
        path,
        history: read_from,
        name,
        imported,
        source,
    } = read;
    let target = &source.path;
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
            && history
                .imports
                .get(&f.id)
                .is_some_and(|i| i.file == *target)
    });
    let change = match existing {
        Some(f) => Change::Reimport {
            feature: f.id,
            imported,
        },
        None => Change::Import { name, imported },
    };
    if let Err(why) = source.check(&shared.session.borrow(), &path) {
        return view.say(w, format!("Not previewed: {why}"));
    }
    let previewed = part_edit::preview_with(&history, &change, &mut editor.rebuilds.borrow_mut());
    match previewed {
        Ok(preview) => {
            let text = format!("{preview}. Accept change keeps {target} with it.");
            *editor.proposal.borrow_mut() = Some(Proposal {
                owner: Rc::downgrade(&shared),
                path: now_path,
                base,
                preview,
                import: Some(source),
            });
            editor.bump(w);
            view.say(
                w,
                format!("Previewed, not accepted: {text}"),
            );
        }
        Err(e) => view.say(w, format!("Refused: {e}. The part is unchanged.")),
    }
}

pub(super) fn attach(session: &Session, program: &mut Program) -> Result<(), String> {
    program.attach(&|file: &str| session.bytes_of(file).map(|b| (b.to_vec(), sha256_hex(b))))
}

pub(super) struct Snapshot {
    path: String,
    owner: std::rc::Weak<RefCell<Session>>,
    read: super::super::studies::Inputs,
}
impl Snapshot {
    pub(super) fn part(shared: &super::Shared, path: &str) -> Result<Self, String> {
        let mut read = super::super::studies::Inputs::default();
        read.add(&shared.session.borrow(), path)?;
        Ok(Self {
            path: path.to_owned(),
            owner: Rc::downgrade(&shared.session),
            read,
        })
    }

    pub(super) fn freeze(
        shared: &super::Shared,
        path: &str,
        program: &Program,
    ) -> Result<Self, String> {
        let mut snapshot = Self::part(shared, path)?;
        for imported in imported_files(program) {
            snapshot.read.add(&shared.session.borrow(), &imported)?;
        }
        Ok(snapshot)
    }

    pub(super) fn stale(&self, w: &mut World, view: &Castle, editor: &Editor) -> Option<String> {
        let _ = w.get(editor.tick);
        let Some(shared) = view.shared(w) else {
            return Some("Reopen the original project.".into());
        };
        let _ = w.get(shared.turn);
        if let Err(why) = self.current(&shared) {
            return Some(why);
        }
        if current(&shared, editor).is_none_or(|(path, _, _)| path != self.path) {
            return Some(format!("The result belongs to {}.", self.path));
        }
        None
    }

    pub(super) fn current(&self, shared:&super::Shared) -> Result<(),String> {
        if self.owner.upgrade().is_none_or(|owner| !Rc::ptr_eq(&shared.session,&owner)) {
            return Err("The original project session was closed.".into());
        }
        self.read.ensure(&shared.session.borrow())
    }
}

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

fn export(
    w: &mut World,
    view: &Rc<Castle>,
    editor: &Rc<Editor>,
    ex: &Rc<Exchange>,
    build: Option<BuildSettings>,
) {
    ex.exported.borrow_mut().take();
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
                    *x2.exported.borrow_mut() = Some(snapshot);
                    shared.changed(w);
                    w.set(x2.result, Arc::from(format!("{path} · {text}")));
                }
                Err(why) => w.set(x2.result, Arc::from(format!("{path} · not kept: {why}"))),
            }
        },
    );
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Role;
    use lince_ailuros_project::session::Seed;
    use lince_world::cad::solid::BodyMeasure;

    #[test]
    fn a_changed_step_source_invalidates_the_solid_and_assembly_without_a_part_edit() {
        use crate::driver::ailuros_project::assembly::model;

        let (mut session, _) = Session::new_project("Plate", Seed::Sheet).unwrap();
        let path = "mechanical/adapter.json";
        let file = "mechanical/imports/foreign.step";
        let bytes = b"ISO-10303-21; original";
        let previous = ImportSource::new(&session, file.into(), b"replacement".to_vec());
        session
            .stage_source(file, bytes.to_vec(), Role::Source)
            .unwrap();
        assert!(
            previous
                .check(&session, path)
                .unwrap_err()
                .contains("changed during import")
        );
        let body = BodyMeasure {
            body: "2".into(),
            volume_mm3: 24.,
            volume_error_mm3: 0.,
            area_mm2: 52.,
            centroid_mm: [1., 1.5, 2.],
            extent_mm: [[0., 2.], [0., 3.], [0., 4.]],
        };
        let imported = x::Imported {
            file: file.into(),
            sha256: sha256_hex(bytes),
            kernel: "brepkit".into(),
            version: "4.12.9".into(),
            volume_mm3: body.volume_mm3,
            volume_error_mm3: body.volume_error_mm3,
            area_mm2: body.area_mm2,
            centroid_mm: body.centroid_mm,
            extent_mm: body.extent_mm,
            faces: vec![],
            cylinders: vec![],
            edges: vec![],
        };
        let part = part_edit::propose(
            &part_edit::new_part("adapter").unwrap(),
            &Change::Import {
                name: "foreign".into(),
                imported,
            },
        )
        .unwrap();
        let history = part.to_json();
        session
            .stage_source(path, history.clone(), Role::Source)
            .unwrap();
        let record = Record {
            schema: RECORD_SCHEMA.into(),
            part: "adapter".into(),
            revision: part.revision(),
            kernel: "brepkit".into(),
            version: "4.12.9".into(),
            model_precision_mm: 0.001,
            offset_mm: [0.; 3],
            frames: BTreeMap::new(),
            axes: BTreeMap::new(),
            bodies: vec![body],
            step: None,
            build: None,
        };
        session
            .stage_derived(
                &x::record_path("adapter"),
                record.to_json(),
                vec![path.into(), file.into()],
                PRODUCER.into(),
            )
            .unwrap();
        assert_eq!(solid_record(&session, path).unwrap().mass().0, 24.);
        model::part_design_with(path, &history, &session).unwrap();
        let identical = ImportSource::new(&session, file.into(), bytes.to_vec());
        identical.check(&session, "mechanical/second.json").unwrap();
        assert!(identical.edit(&session).is_none());
        session
            .stage_source(file, b"ISO-10303-21; changed".to_vec(), Role::Source)
            .unwrap();
        assert!(solid_record(&session, path).unwrap_err().contains(file));
        assert!(freshness_text(&session, path, &part).starts_with("Stale result"));
        assert!(model::part_design_with(path, &history, &session).is_err());
    }
}
