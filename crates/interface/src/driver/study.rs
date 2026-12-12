//! The Protein study: the Laboratory's showcase of an experiment on a standalone specimen (stage
//! 135, contract 17's D17.4 and D17.6, [`lince_laboratory`]). A protein opened as a root of its
//! own from a bounded PDBx/mmCIF file, and a bounded protocol run on it in a worker: a structure
//! measurement against a known reference, and elastic-network normal modes of the alpha
//! carbons compared with the file's B-factors, at a control cutoff and a changed one. Placed from
//! the Laboratory's shelf ("Protein study") or the store. It is not the Protein Castle, which
//! finds Records.
//!
//! - **Its data**: the specimen (the bundled one, or a file named in "Specimen file"); the
//!   conditions; the retained result: the worker's answer, its BLAKE3 hash and the worker's
//!   identity. The placement saves the file name, the conditions and the retained result; a
//!   reopened study shows the retained result again after checking its hash.
//! - **Its rows**: the heading and "Remove"; "Specimen file" and "Open specimen"; "Cutoff",
//!   "Modes" and "Replicas" (the conditions; the control's cutoff is fixed at 15 Å); "Run study",
//!   "Cancel", "Reopen retained result" and "Export results"; the B-factor profile as one
//!   picture; the status lines: the run, the specimen, the measurement, the control, the
//!   condition, the comparison, the modes, the replicas, the worker and the retained result.
//!   "Share observation" and "Revoke observation" (stage 138's read grant), and a participant on
//!   the same host that holds only that grant: "Connect observer", "Disconnect observer", its
//!   denied requests to start or cancel, and what it reads ("Study observer").
//! - **Its handlers**: a run starts a bounded worker from this program on a thread of its own
//!   (`lince_laboratory::bounded`), one at a time per study; "Cancel" ends it, and the retained
//!   result stays as it was. Opening and exporting run as jobs off the Content thread.

mod deposit;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::image::{ImageFit, ImageKey};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_laboratory::bounded::{self, Bounded};
use lince_laboratory::report::{self, LEGEND, PLOT};
use lince_laboratory::specimen::{self, Specimen};
use lince_laboratory::study::{
    self, CONTROL_CUTOFF, CUTOFFS, Conditions, MODE_COUNTS, REPLICA_COUNTS, Results,
};
use lince_laboratory::{FIXTURE, FIXTURE_NAME};
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_worker::{Cancel, Discard, Launcher, Outcome};
use lince_workspace::model::StoreGroup;

use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.study";
/// The workspace setting of its seeding (it has no default elements).
pub const SEEDED: &str = "laboratory.study.seeded";
pub const TITLE: &str = "Protein study";
pub const STATUS: &str = "Protein study status";
pub const SPECIMEN: &str = "Protein study specimen";
pub const MEASUREMENT: &str = "Protein study measurement";
pub const CONTROL: &str = "Protein study control";
pub const CONDITION: &str = "Protein study condition";
pub const COMPARISON: &str = "Protein study comparison";
pub const MODES: &str = "Protein study modes";
pub const REPLICAS: &str = "Protein study replicas";
pub const WORKER: &str = "Protein study worker";
pub const RETAINED: &str = "Protein study retained";
pub const OBSERVER: &str = "Study observer";
pub const OBSERVER_REQUESTS: &str = "Study observer requests";
/// The picture's group.
pub const PROFILE: &str = "B-factor profile";
pub const SOURCE_FIELD: &str = "Specimen file";
const REMOVE: &str = "Remove this Castle from the workspace";

/// The settings the placement saves.
const SOURCE_KEY: &str = "study.source";
const CUTOFF_KEY: &str = "study.cutoff";
const MODES_KEY: &str = "study.modes";
const BULK_KEY: &str = "study.bulk-decade";
const BULK_COUNTS: [u64; 5] = [1, 10, 100, 1_000, 1_000_000];
const REPLICAS_KEY: &str = "study.replicas";
const ANSWER_KEY: &str = "study.answer";
const HASH_KEY: &str = "study.answer-hash";
const WORKER_KEY: &str = "study.worker";

/// The most bytes a specimen file may hold (stage 049's reader caps a source at 256 MiB).
const MAX_SOURCE: u64 = 256 * 1024 * 1024;
/// The condition's cutoff a new study has: 10 Å.
const CUTOFF: usize = 1;
const MODE_COUNT: usize = 1;
const NOTHING: &str = "Nothing yet.";

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "Open a protein file as its own study and compare its elastic-network normal modes with the file's B-factors, in a bounded worker.",
    size: [720.0, 1_040.0],
    group: StoreGroup::Castles,
};

/// The Protein study on the component seam.
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind,
    is_default,
    declare,
    forget,
    starting: starting_settings,
    seeded: SEEDED,
    seed_ops,
};

pub fn is_kind(kind: &str) -> bool {
    kind == KIND
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

pub fn starting_settings(_kind: &str) -> Vec<(Text, Value)> {
    Vec::new()
}

/// The Laboratory shelf's "Protein study": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Protein study could not be placed here."));
    }
}

/// A specimen opened: its bytes (the worker's input) and what was read.
struct Opened {
    name: String,
    bytes: Arc<[u8]>,
    specimen: Specimen,
}

/// The retained result: the worker's answer, its hash and the worker that computed it.
#[derive(Clone)]
struct Retained {
    answer: Arc<[u8]>,
    hash: String,
    worker: String,
}

/// One study's state, kept for its item.
struct Study {
    placement: Pid,
    feed: super::study_observer::Feed,
    sharing: RefCell<Option<super::study_observer::Sharing>>,
    /// The participant on the same host polling the shared endpoint, while connected.
    observer: RefCell<Option<super::study_observer::Participant>>,
    observed: Signal<Arc<str>>,
    /// The answer to the participant's last request to start or cancel.
    requests: Signal<Arc<str>>,
    item: ItemId,
    inert: bool,
    gone: Cell<bool>,
    /// The specimen file's path as typed; empty for the bundled specimen.
    source: RefCell<String>,
    field: Cell<Option<NodeIdx>>,
    opened: RefCell<Option<Arc<Opened>>>,
    /// The run in flight (its serial), or 0.
    running: Cell<u64>,
    serial: Cell<u64>,
    cancel: RefCell<Option<Arc<Cancel>>>,
    retained: RefCell<Option<Retained>>,
    reference: RefCell<Option<deposit::Reference>>,
    evidence: Signal<Arc<str>>,
    /// The results shown (the last run's, or the retained ones reopened).
    shown: RefCell<Option<Arc<Results>>>,
    key: Cell<Option<ImageKey>>,
    latest: RefCell<Option<Arc<[u8]>>>,
    picture: Signal<Option<ImageKey>>,
    cutoff: Signal<usize>,
    modes: Signal<usize>,
    bulk: Signal<usize>,
    count_history: RefCell<Vec<(usize, usize)>>,
    replicas: Signal<usize>,
    status: Signal<Arc<str>>,
    specimen_line: Signal<Arc<str>>,
    measurement: Signal<Arc<str>>,
    control: Signal<Arc<str>>,
    condition: Signal<Arc<str>>,
    comparison: Signal<Arc<str>>,
    modes_line: Signal<Arc<str>>,
    replicas_line: Signal<Arc<str>>,
    worker: Signal<Arc<str>>,
    retained_line: Signal<Arc<str>>,
}

fn remember_counts(w: &mut World, study: &Study) {
    let mut h = study.count_history.borrow_mut();
    if h.len() == 32 {
        h.remove(0);
    }
    h.push((
        w.peek(study.bulk).unwrap_or(0),
        w.peek(study.replicas).unwrap_or(0),
    ));
}

/// The studies declared.
#[derive(Default)]
struct Studies(RefCell<Vec<Rc<Study>>>);

fn setting<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Value> {
    settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v)
}

fn int_setting(settings: &[(Text, Value)], key: &str, below: usize, default: usize) -> usize {
    match setting(settings, key) {
        Some(Value::Int(i)) if (0..below as i64).contains(i) => *i as usize,
        _ => default,
    }
}

fn text_setting(settings: &[(Text, Value)], key: &str) -> Option<String> {
    match setting(settings, key) {
        Some(Value::Text(t)) => Some(t.to_string()),
        _ => None,
    }
}

/// The retained result in saved settings, when its bytes have the saved hash.
fn retained_setting(settings: &[(Text, Value)]) -> Option<Retained> {
    let Some(Value::Bytes(answer)) = setting(settings, ANSWER_KEY) else {
        return None;
    };
    let hash = text_setting(settings, HASH_KEY)?;
    let worker = text_setting(settings, WORKER_KEY).unwrap_or_default();
    (specimen::identity(answer) == hash).then(|| Retained {
        answer: answer.clone(),
        hash,
        worker,
    })
}

fn short(hash: &str) -> &str {
    &hash[..hash.len().min(16)]
}

/// The conditions the study's choices make.
fn conditions(w: &mut World, study: &Study) -> Conditions {
    let cutoff = w
        .peek(study.cutoff)
        .unwrap_or(CUTOFF)
        .min(CUTOFFS.len() - 1);
    let modes = w
        .peek(study.modes)
        .unwrap_or(MODE_COUNT)
        .min(MODE_COUNTS.len() - 1);
    let replicas = w
        .peek(study.replicas)
        .unwrap_or(0)
        .min(REPLICA_COUNTS.len() - 1);
    Conditions {
        cutoff: CUTOFFS[cutoff],
        control_cutoff: CONTROL_CUTOFF,
        modes: MODE_COUNTS[modes],
        replicas: REPLICA_COUNTS[replicas],
        ..Conditions::default()
    }
}

/// Declares item `item` as a Protein study; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let root = w.rt.root();
    let inert = w.is_inert(item);
    let cutoff = int_setting(settings, CUTOFF_KEY, CUTOFFS.len(), CUTOFF);
    let modes = int_setting(settings, MODES_KEY, MODE_COUNTS.len(), MODE_COUNT);
    let replicas = int_setting(settings, REPLICAS_KEY, REPLICA_COUNTS.len(), 0);
    let study = w.within(root, |w| {
        Rc::new(Study {
            placement: pid,
            feed: super::study_observer::Feed::new(),
            sharing: RefCell::default(),
            observer: RefCell::default(),
            observed: w.signal(Arc::<str>::from("No observer connected.")),
            requests: w.signal(Arc::<str>::from("The observer has asked for nothing.")),
            item,
            inert,
            gone: Cell::new(false),
            source: RefCell::new(text_setting(settings, SOURCE_KEY).unwrap_or_default()),
            field: Cell::new(None),
            opened: RefCell::new(None),
            running: Cell::new(0),
            serial: Cell::new(0),
            cancel: RefCell::new(None),
            retained: RefCell::new(retained_setting(settings)),
            reference: RefCell::new(
                text_setting(settings, deposit::KEY).and_then(|s| serde_json::from_str(&s).ok()),
            ),
            evidence: w.signal("No independent comparison recorded.".into()),
            shown: RefCell::new(None),
            key: Cell::new(None),
            latest: RefCell::new(None),
            picture: w.signal(None::<ImageKey>),
            cutoff: w.signal(cutoff),
            modes: w.signal(modes),
            bulk: w.signal(int_setting(settings, BULK_KEY, BULK_COUNTS.len(), 0)),
            count_history: RefCell::default(),
            replicas: w.signal(replicas),
            status: w.signal(Arc::<str>::from("Opening the specimen…")),
            specimen_line: w.signal(Arc::<str>::from("No specimen yet.")),
            measurement: w.signal(Arc::<str>::from(NOTHING)),
            control: w.signal(Arc::<str>::from(NOTHING)),
            condition: w.signal(Arc::<str>::from(NOTHING)),
            comparison: w.signal(Arc::<str>::from(NOTHING)),
            modes_line: w.signal(Arc::<str>::from(NOTHING)),
            replicas_line: w.signal(Arc::<str>::from(NOTHING)),
            worker: w.signal(Arc::<str>::from("No worker has run.")),
            retained_line: w.signal(Arc::<str>::from("Nothing retained yet.")),
        })
    });
    if w.ext::<Studies>().is_none() {
        w.set_ext(Rc::new(Studies::default()));
    }
    if let Some(s) = w.ext::<Studies>() {
        s.0.borrow_mut().push(study.clone());
    }
    let s = study.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, _item: ItemId| saved(w, &s)),
    );
    w.add_item(item, title, builder(study.clone()));
    if inert {
        w.set(
            study.status,
            Arc::from("A protein studied on its own: normal modes against the file's B-factors."),
        );
        return true;
    }
    if study.retained.borrow().is_some() {
        reopen(w, &study);
    }
    open(w, &study);
    true
}

/// Items removed: their studies go, and a run in flight is cancelled.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(s) = w.ext::<Studies>() {
        s.0.borrow_mut().retain(|study| {
            let gone = items.contains(&study.item);
            if gone {
                study.gone.set(true);
                study.observer.borrow_mut().take();
                study.sharing.borrow_mut().take();
                if let Some(cancel) = study.cancel.borrow().as_ref() {
                    cancel.cancel();
                }
            }
            !gone
        });
    }
}

fn find(w: &World, item: ItemId) -> Option<Rc<Study>> {
    let studies = w.ext::<Studies>()?;
    let found = studies.0.borrow().iter().find(|s| s.item == item).cloned();
    found
}

/// The settings the placement saves, as of now.
fn saved(w: &mut World, study: &Study) -> Vec<(Text, Value)> {
    let mut out = vec![
        (
            Text::from(BULK_KEY),
            Value::Int(w.peek(study.bulk).unwrap_or(0) as i64),
        ),
        (
            Text::from(SOURCE_KEY),
            Value::Text(Text::from(study.source.borrow().as_str())),
        ),
        (
            Text::from(CUTOFF_KEY),
            Value::Int(w.peek(study.cutoff).unwrap_or(CUTOFF) as i64),
        ),
        (
            Text::from(MODES_KEY),
            Value::Int(w.peek(study.modes).unwrap_or(MODE_COUNT) as i64),
        ),
        (
            Text::from(REPLICAS_KEY),
            Value::Int(w.peek(study.replicas).unwrap_or(0) as i64),
        ),
    ];
    if let Some(r) = study.reference.borrow().as_ref()
        && let Ok(text) = serde_json::to_string(r)
    {
        out.push((deposit::KEY.into(), Value::Text(text.into())));
    }
    if let Some(r) = study.retained.borrow().as_ref() {
        out.push((Text::from(ANSWER_KEY), Value::Bytes(r.answer.clone())));
        out.push((
            Text::from(HASH_KEY),
            Value::Text(Text::from(r.hash.as_str())),
        ));
        out.push((
            Text::from(WORKER_KEY),
            Value::Text(Text::from(r.worker.as_str())),
        ));
    }
    out
}

/// Reads the specimen named in the field (the bundled one when empty) as a job.
fn open(w: &mut World, study: &Rc<Study>) {
    if study.inert {
        return;
    }
    if let Some(field) = study.field.get() {
        *study.source.borrow_mut() = look::field_text(w, field);
    }
    let path = study.source.borrow().clone();
    w.set(study.status, Arc::from("Opening the specimen…"));
    let s = study.clone();
    w.job(
        move || -> Result<Opened, String> {
            let (name, bytes): (String, Arc<[u8]>) = if path.is_empty() {
                (FIXTURE_NAME.to_string(), Arc::from(FIXTURE.as_bytes()))
            } else if path == deposit::SOURCE {
                ("1ubq-v1.3.cif".into(), Arc::from(deposit::BYTES))
            } else {
                let len = std::fs::metadata(&path)
                    .map_err(|e| format!("{path}: {e}"))?
                    .len();
                if len > MAX_SOURCE {
                    return Err(format!("{path} holds more than 256 MiB"));
                }
                let bytes = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
                let name = std::path::Path::new(&path)
                    .file_name()
                    .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                (name, Arc::from(bytes))
            };
            let specimen = specimen::open(&name, &bytes)?;
            Ok(Opened {
                name,
                bytes,
                specimen,
            })
        },
        move |w: &mut World, opened: Result<Opened, String>| {
            if s.gone.get() {
                return;
            }
            match opened {
                Ok(opened) => {
                    let mut line = opened.specimen.line();
                    if opened.specimen.source == specimen::identity(deposit::BYTES) {
                        line.push_str(" · ");
                        line.push_str(deposit::CREDIT);
                    }
                    if opened.specimen.alternates_left + opened.specimen.missing > 0 {
                        line.push_str(&format!(
                            " · {} alternate sites left, {} missing",
                            opened.specimen.alternates_left, opened.specimen.missing
                        ));
                    }
                    w.set(s.specimen_line, Arc::from(line));
                    w.set(
                        s.status,
                        Arc::from(format!(
                            "Opened {} as its own study: no parent object, material or scene.",
                            opened.name
                        )),
                    );
                    *s.opened.borrow_mut() = Some(Arc::new(opened));
                }
                Err(why) => {
                    w.set(
                        s.status,
                        Arc::from(format!("The specimen did not open: {why}")),
                    );
                }
            }
        },
    );
}

/// "Run study": the protocol in a bounded worker started from this program, on a thread of its
/// own that outlives the worker.
fn run(w: &mut World, study: &Rc<Study>) {
    if study.inert {
        return;
    }
    if study.running.get() != 0 {
        w.set(
            study.status,
            Arc::from("A run is in flight: cancel it or wait for it."),
        );
        return;
    }
    let Some(opened) = study.opened.borrow().clone() else {
        w.set(study.status, Arc::from("Open a specimen first."));
        return;
    };
    let conditions = conditions(w, study);
    if let Err(why) = conditions.check(opened.specimen.residues.len()) {
        w.set(study.status, Arc::from(format!("Refused: {why}")));
        return;
    }
    let cancel = match Cancel::new() {
        Ok(cancel) => Arc::new(cancel),
        Err(e) => {
            w.set(
                study.status,
                Arc::from(format!("The run could not start: {e}")),
            );
            return;
        }
    };
    let serial = study.serial.get() + 1;
    study.serial.set(serial);
    study.running.set(serial);
    study
        .feed
        .publish(study.placement.0, serial, "running", &conditions.line());
    *study.cancel.borrow_mut() = Some(cancel.clone());
    w.set(
        study.status,
        Arc::from(format!(
            "Running in a bounded worker: {}",
            conditions.line()
        )),
    );
    let item = study.item;
    let poster = w.poster();
    let started = std::thread::Builder::new()
        .name("laboratory-study".into())
        .spawn(move || {
            let scratch =
                std::env::temp_dir().join(format!("lince-laboratory-study-{}", std::process::id()));
            let outcome = Launcher::this_program(&scratch)
                .map_err(|e| format!("this program's file was not found: {e}"))
                .and_then(|launcher| {
                    bounded::run(
                        &launcher,
                        &opened.name,
                        &opened.bytes,
                        opened.specimen.residues.len(),
                        &conditions,
                        &cancel,
                        &mut Discard,
                    )
                });
            let _ = std::fs::remove_dir(&scratch);
            let picture = match &outcome {
                Ok(Bounded {
                    results: Some(results),
                    ..
                }) => Some(drawn(results)),
                _ => None,
            };
            poster.post(move |w: &mut World| finished(w, item, serial, outcome, picture));
        });
    if let Err(e) = started {
        study
            .feed
            .publish(study.placement.0, serial, "failed", &e.to_string());
        study.running.set(0);
        *study.cancel.borrow_mut() = None;
        w.set(
            study.status,
            Arc::from(format!("The run could not start: {e}")),
        );
    }
}

/// The plot's pixels and, encoded as PNG, its first picture.
fn drawn(results: &Results) -> (Arc<[u8]>, Option<Arc<[u8]>>) {
    let pixels: Arc<[u8]> = report::plot(results).into();
    (pixels.clone(), png(&pixels))
}

fn png(pixels: &[u8]) -> Option<Arc<[u8]>> {
    let img = image::RgbaImage::from_raw(PLOT[0], PLOT[1], pixels.to_vec())?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner().into())
}

/// Run `serial` of the study of `item` ended, on the Content thread.
fn finished(
    w: &mut World,
    item: ItemId,
    serial: u64,
    outcome: Result<Bounded, String>,
    picture: Option<(Arc<[u8]>, Option<Arc<[u8]>>)>,
) {
    let Some(study) = find(w, item) else { return };
    if study.running.get() == serial {
        study.running.set(0);
        *study.cancel.borrow_mut() = None;
    }
    if study.gone.get() || study.serial.get() != serial {
        return;
    }
    let bounded = match outcome {
        Ok(bounded) => bounded,
        Err(why) => {
            study
                .feed
                .publish(study.placement.0, serial, "failed", &why);
            w.set(
                study.status,
                Arc::from(format!("The study did not run: {why}")),
            );
            return;
        }
    };
    w.set(study.worker, Arc::from(worker_line(&bounded)));
    let what = match &bounded.report.outcome {
        Outcome::Cancelled => "Cancelled".to_string(),
        _ => format!("Not completed ({})", bounded.status()),
    };
    let Bounded {
        results,
        answer,
        worker,
        ..
    } = bounded;
    match (results, answer) {
        (Some(results), Some((answer, hash))) => {
            study.feed.publish(
                study.placement.0,
                serial,
                "completed",
                &format!(
                    "{} · {} · {}",
                    worker,
                    hash,
                    report::measurement_line(&results)
                ),
            );
            *study.retained.borrow_mut() = Some(Retained {
                answer: Arc::from(answer),
                hash: hash.clone(),
                worker: worker.clone(),
            });
            show(w, &study, Arc::new(results), picture);
            w.set(
                study.retained_line,
                Arc::from(format!("Retained result {} from {worker}", short(&hash))),
            );
            w.set(
                study.status,
                Arc::from(format!("Completed in a bounded worker: {worker}")),
            );
        }
        _ => {
            study
                .feed
                .publish(study.placement.0, serial, "ended", &what);
            let kept = study
                .retained
                .borrow()
                .as_ref()
                .map(|r| short(&r.hash).to_string());
            let said = match kept {
                Some(hash) => format!("{what}: the retained result stays ({hash})"),
                None => format!("{what}: nothing is retained"),
            };
            w.set(study.status, Arc::from(said));
        }
    }
}

/// "Worker: laboratory.normal-modes 0.8.0 · confined · 98 MiB, 1 core, 60 s · 412.0 ms".
fn worker_line(bounded: &Bounded) -> String {
    let peak = bounded
        .report
        .counters
        .worker_memory_peak
        .map(|p| format!(" · memory peak {:.1} MiB", p as f64 / (1024.0 * 1024.0)))
        .unwrap_or_default();
    format!(
        "Worker: {} · {:.1} ms{peak}",
        bounded.worker,
        bounded.report.elapsed.as_secs_f64() * 1e3
    )
}

/// Shows `results`: the lines and the plot (`picture` when it was drawn already).
fn show(
    w: &mut World,
    study: &Study,
    results: Arc<Results>,
    picture: Option<(Arc<[u8]>, Option<Arc<[u8]>>)>,
) {
    let t = results.conditions.temperature;
    w.set(
        study.measurement,
        Arc::from(report::measurement_line(&results)),
    );
    w.set(
        study.control,
        Arc::from(report::run_line(&results.control, t)),
    );
    w.set(
        study.condition,
        Arc::from(report::run_line(&results.condition, t)),
    );
    w.set(
        study.comparison,
        Arc::from(report::comparison_line(&results)),
    );
    w.set(study.modes_line, Arc::from(report::modes_line(&results)));
    w.set(
        study.replicas_line,
        Arc::from(report::replicas_line(&results)),
    );
    let (pixels, png) = picture.unwrap_or_else(|| drawn(&results));
    match (png, study.key.get()) {
        (Some(png), None) => {
            let key = w.image_from_bytes(png);
            study.key.set(Some(key));
            w.set(study.picture, Some(key));
        }
        (_, Some(key)) => w.set_image_pixels(key, PLOT, pixels.clone()),
        (None, None) => {}
    }
    *study.latest.borrow_mut() = Some(pixels);
    let report = study.reference.borrow().as_ref()
        .filter(|r| r.applies_to(&results.specimen.source))
        .map(|r|r.compare(&results).unwrap_or_else(|e|e))
        .unwrap_or_else(|| {
            let name = if results.specimen.source == specimen::identity(deposit::BYTES) {
                deposit::CREDIT
            } else {
                &results.specimen.name
            };
            format!("{name} · BLAKE3 {} · {} summarised modes · {} zero modes · {} matched observations · independent reference pending",
                results.specimen.source, results.control.modes.len(), results.control.zero_modes,
                results.specimen.residues.iter().filter(|r|r.b_factor.is_some()).count())
        });
    w.set(study.evidence, report.into());
    *study.shown.borrow_mut() = Some(results);
}

/// "Cancel": the run in flight ends; the retained result stays.
fn cancel(w: &mut World, study: &Study) {
    match study.cancel.borrow().as_ref() {
        Some(cancel) => {
            cancel.cancel();
            w.set(study.status, Arc::from("Cancelling the run…"));
        }
        None => w.set(study.status, Arc::from("No run is in flight.")),
    }
}

/// "Reopen retained result": the retained answer read again, its hash checked, with its source
/// and worker.
fn reopen(w: &mut World, study: &Rc<Study>) {
    let Some(retained) = study.retained.borrow().clone() else {
        w.set(study.retained_line, Arc::from("Nothing retained yet."));
        return;
    };
    let requested_hash = retained.hash.clone();
    let s = study.clone();
    w.job(
        move || -> Result<(Results, (Arc<[u8]>, Option<Arc<[u8]>>)), String> {
            if specimen::identity(&retained.answer) != retained.hash {
                return Err("its bytes no longer have its hash".into());
            }
            let results = study::decode(&retained.answer)?;
            let picture = drawn(&results);
            Ok((results, picture))
        },
        move |w: &mut World, reopened| {
            if s.gone.get() {
                return;
            }
            let Some(retained) = s.retained.borrow().clone() else {
                return;
            };
            if retained.hash != requested_hash {
                return;
            }
            match reopened {
                Ok((results, picture)) => {
                    let line = format!(
                        "Reopened {} · source {} ({}) · worker {}",
                        short(&retained.hash),
                        short(&results.specimen.source),
                        results.specimen.name,
                        retained.worker
                    );
                    show(w, &s, Arc::new(results), Some(picture));
                    w.set(s.retained_line, Arc::from(line));
                }
                Err(why) => w.set(
                    s.retained_line,
                    Arc::from(format!("The retained result did not reopen: {why}")),
                ),
            }
        },
    );
}

/// "Export results": the results shown, as JSON (with the worker and the retained hash) and as
/// a CSV table, in the temporary directory, written off the Content thread.
fn export(w: &mut World, study: &Rc<Study>) {
    let Some(results) = study.shown.borrow().clone() else {
        w.set(
            study.status,
            Arc::from("Run the study first: nothing to export."),
        );
        return;
    };
    let retained = study.retained.borrow().clone();
    let reference = study
        .reference
        .borrow()
        .clone()
        .and_then(|r| r.compare(&results).ok().map(|line| (r, line)));
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let base = std::env::temp_dir().join(format!("protein-study-{seconds}"));
    let s = study.clone();
    w.job(
        move || -> Result<String, String> {
            let json = serde_json::json!({
                "schema": 1,
                "deposited_comparison":reference,
                "results": *results,
                "lines": report::lines(&results),
                "retained_hash": retained.as_ref().map(|r| r.hash.clone()),
                "worker": retained.as_ref().map(|r| r.worker.clone()),
            });
            let json_path = base.with_extension("json");
            let csv_path = base.with_extension("csv");
            std::fs::write(&json_path, format!("{json:#}")).map_err(|e| e.to_string())?;
            std::fs::write(&csv_path, report::csv(&results)).map_err(|e| e.to_string())?;
            Ok(format!(
                "Exported to {} and {}",
                json_path.display(),
                csv_path.display()
            ))
        },
        move |w: &mut World, written: Result<String, String>| {
            let said = written.unwrap_or_else(|e| format!("Could not export the results: {e}"));
            w.set(s.status, Arc::from(said));
        },
    );
}

/// The builder of a Protein study.
fn builder(study: Rc<Study>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root| {
        let frame = w.node(
            root,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(6.0)
                .scroll_y(),
            look::panel_visual(),
        );
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        let header = look::row(w, frame, 12.0);
        let title = w.label(
            header,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(22.0, look::INK),
            TITLE,
        );
        w.rows.handlers.entry(title).or_default().drag = true;
        let remove = w.label(
            header,
            LayoutStyle::default().pad(4.0),
            look::text(look::BODY, look::ACCENT),
            "Remove",
        );
        look::make_button(w, remove, Some(REMOVE.into()), move |w| w.remove(&[item]));
        look::paragraph(
            w,
            frame,
            look::SMALL,
            look::MUTED,
            "A protein opened as its own study. Run study measures its alpha-carbon geometry against the trans-peptide reference and computes elastic-network normal modes at the control cutoff (15 Å) and the one chosen, each compared with the file's B-factors, in a bounded worker. Harmonic fluctuations only: no folding or dynamics is inferred.",
        );

        // The specimen.
        let line = look::row(w, frame, 6.0);
        let source = study.source.borrow().clone();
        let field = look::input(
            w,
            line,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            SOURCE_FIELD,
            &source,
            4096,
        );
        study.field.set(Some(field));
        let s = study.clone();
        look::on_submit(w, field, move |w| open(w, &s));
        let s = study.clone();
        look::button(w, line, "Open specimen", move |w| open(w, &s));
        let s = study.clone();
        look::button(w, frame, "Open deposited 1UBQ v1.3 offline", move |w| {
            if !s.inert {
                w.set_field_text(field, deposit::SOURCE);
                open(w, &s);
            }
        });
        look::paragraph(
            w,
            frame,
            look::SMALL,
            look::MUTED,
            "Leave the field empty for the synthetic hairpin. Choose 1UBQ or enter a PDBx/mmCIF path to compare deposited alpha-carbon B-factors.",
        );

        // The conditions.
        let line = look::row(w, frame, 6.0);
        let (cutoff, s) = (study.cutoff, study.clone());
        look::bound_button(
            w,
            line,
            "Cutoff",
            move |w| {
                let c = CUTOFFS[w.get(cutoff).min(CUTOFFS.len() - 1)];
                Arc::from(format!("Cutoff: {c} Å (control {CONTROL_CUTOFF} Å)"))
            },
            move |w| {
                let next = (w.peek(s.cutoff).unwrap_or(CUTOFF) + 1) % CUTOFFS.len();
                w.set(s.cutoff, next);
            },
        );
        let (modes, s) = (study.modes, study.clone());
        look::bound_button(
            w,
            line,
            "Modes",
            move |w| {
                let m = MODE_COUNTS[w.get(modes).min(MODE_COUNTS.len() - 1)];
                Arc::from(format!("Modes: {m}"))
            },
            move |w| {
                let next = (w.peek(s.modes).unwrap_or(MODE_COUNT) + 1) % MODE_COUNTS.len();
                w.set(s.modes, next);
            },
        );
        let (replicas, s) = (study.replicas, study.clone());
        look::bound_button(
            w,
            line,
            "Replicas",
            move |w| {
                Arc::from(
                    match REPLICA_COUNTS[w.get(replicas).min(REPLICA_COUNTS.len() - 1)] {
                        0 => "Replicas: none".to_string(),
                        n => format!("Replicas: {n}"),
                    },
                )
            },
            move |w| {
                let next = (w.peek(s.replicas).unwrap_or(0) + 1) % REPLICA_COUNTS.len();
                remember_counts(w, &s);
                w.set(s.replicas, next);
            },
        );

        let line = look::wrap_row(w, frame);
        let bulk = study.bulk;
        let s = study.clone();
        look::bound_button(
            w,
            line,
            "Represented amount",
            move |w| {
                Arc::from(format!(
                    "Represented: {} specimen equivalents",
                    BULK_COUNTS[w.get(bulk)]
                ))
            },
            move |w| {
                remember_counts(w, &s);
                let next = (w.peek(s.bulk).unwrap_or(0) + 1) % BULK_COUNTS.len();
                w.set(s.bulk, next);
            },
        );
        let s = study.clone();
        look::button(w, line, "Request one replica", move |w| {
            remember_counts(w, &s);
            w.set(s.replicas, REPLICA_COUNTS.len() - 1);
        });
        let s = study.clone();
        look::button(w, line, "Undo amount or replicas", move |w| {
            if let Some((b, r)) = s.count_history.borrow_mut().pop() {
                w.set(s.bulk, b);
                w.set(s.replicas, r);
            }
        });
        let s = study.clone();
        look::status(w, frame, "Study numerical work", move |w| {
            let _ = w.get(s.specimen_line);
            let count = REPLICA_COUNTS[w.get(s.replicas)];
            let opened = s.opened.borrow();
            let Some(o) = opened.as_ref() else {
                return Arc::from("Sample pending");
            };
            let residues = o.specimen.residues.len();
            let budget = study::replica_budget(residues);
            Arc::from(format!(
                "One simulated specimen · {residues} modeled residues · one profile image · two control/condition solves · {count} requested replicas (budget {budget})"
            ))
        });
        let s = study.clone();
        look::button(w, line, "Share observation", move |w| {
            if s.inert {
                return;
            }
            let mut share = s.sharing.borrow_mut();
            if share.is_none() {
                match super::study_observer::Sharing::open(s.feed.clone()) {
                    Ok(v) => *share = Some(v),
                    Err(e) => {
                        w.set(s.status, Arc::from(e));
                        return;
                    }
                }
            }
            if let Some(v) = share.as_ref() {
                w.set(
                    s.status,
                    Arc::from(format!("Observe on {} · grant {}", v.address, v.token)),
                );
            }
        });
        let s = study.clone();
        look::button(w, line, "Revoke observation", move |w| {
            s.sharing.borrow_mut().take();
            w.set(s.status, Arc::from("Observation revoked."));
        });
        // A participant on the same host, as `observe_study` is: it holds only the grant.
        let line = look::wrap_row(w, frame);
        let s = study.clone();
        look::button(w, line, "Connect observer", move |w| {
            if s.inert {
                return;
            }
            let Some((address, grant)) = s
                .sharing
                .borrow()
                .as_ref()
                .map(|v| (v.address, v.token.clone()))
            else {
                w.set(
                    s.observed,
                    Arc::from("Share observation first: the observer has no grant."),
                );
                return;
            };
            s.observer.borrow_mut().take();
            let poster = w.poster();
            match super::study_observer::Participant::connect(address, grant, poster, s.observed) {
                Ok(p) => {
                    *s.observer.borrow_mut() = Some(p);
                    w.set(s.observed, Arc::from("Observer connecting…"));
                }
                Err(e) => w.set(s.observed, Arc::from(format!("Observer not started: {e}"))),
            }
        });
        let s = study.clone();
        look::button(w, line, "Disconnect observer", move |w| {
            if s.observer.borrow_mut().take().is_some() {
                w.set(s.observed, Arc::from("Observer disconnected."));
            }
        });
        for (label, verb) in [
            ("Observer asks to start", "start"),
            ("Observer asks to cancel", "cancel"),
        ] {
            let s = study.clone();
            look::button(w, line, label, move |w| {
                let Some((address, grant)) = s
                    .sharing
                    .borrow()
                    .as_ref()
                    .map(|v| (v.address, v.token.clone()))
                else {
                    w.set(
                        s.requests,
                        Arc::from("Share observation first: the observer has no grant."),
                    );
                    return;
                };
                let poster = w.poster();
                let shown = s.requests;
                std::thread::spawn(move || {
                    let reply = super::study_observer::ask(address, &format!("{verb} {grant}"))
                        .map(|r| super::study_observer::describe(&r))
                        .unwrap_or_else(|e| format!("not answered ({e})"));
                    poster.post(move |w: &mut World| {
                        if w.peek(shown).is_some() {
                            w.set(
                                shown,
                                Arc::from(format!("Observer asked to {verb}: {reply}")),
                            );
                        }
                    });
                });
            });
        }
        let observed = study.observed;
        look::status(w, frame, OBSERVER, move |w| w.get(observed));
        let requests = study.requests;
        look::status(w, frame, OBSERVER_REQUESTS, move |w| w.get(requests));
        // The run.
        let line = look::row(w, frame, 6.0);
        let s = study.clone();
        look::button(w, line, "Run study", move |w| run(w, &s));
        let s = study.clone();
        look::button(w, line, "Cancel", move |w| cancel(w, &s));
        let s = study.clone();
        look::button(w, line, "Reopen retained result", move |w| reopen(w, &s));
        let s = study.clone();
        look::button(w, line, "Export results", move |w| export(w, &s));

        let status = study.status;
        look::status(w, frame, STATUS, move |w| w.get(status));
        let specimen_line = study.specimen_line;
        look::status(w, frame, SPECIMEN, move |w| w.get(specimen_line));

        // The B-factor profile, one picture.
        let plot = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::default().fixed(PLOT[0] as f32, PLOT[1] as f32),
            Visual {
                fill: lince_content::style::rgba(28, 32, 38, 255),
                border: 1.0,
                border_colour: look::INK,
                ..Visual::NONE
            },
        );
        w.semantics(
            plot,
            Semantics {
                role: Role::Group,
                name: Some(PROFILE.into()),
                ..Default::default()
            },
        );
        let picture = study.picture;
        let shown = study.clone();
        look::keyed(
            w,
            plot,
            move |w| w.get(picture).into_iter().collect(),
            move |w, parent, key: &ImageKey| {
                let n = w.image(
                    parent,
                    LayoutStyle::default().fixed(PLOT[0] as f32, PLOT[1] as f32),
                    Visual::NONE,
                    *key,
                    ImageFit::Fill,
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Image,
                        name: Some(LEGEND.into()),
                        ..Default::default()
                    },
                );
                // Once the picture is decoded and has its slot, the latest plot goes to it.
                let natural = w.image_natural(n);
                let s = shown.clone();
                let key = *key;
                w.effect(move |w| {
                    if w.get(natural).is_none() {
                        return;
                    }
                    w.untrack(|w| {
                        let latest = s.latest.borrow().clone();
                        if let Some(pixels) = latest {
                            w.set_image_pixels(key, PLOT, pixels);
                        }
                    });
                });
                n
            },
        );
        look::paragraph(w, frame, look::SMALL, look::MUTED, LEGEND);

        let lines = [
            (MEASUREMENT, study.measurement),
            (CONTROL, study.control),
            (CONDITION, study.condition),
            (COMPARISON, study.comparison),
            (MODES, study.modes_line),
            (REPLICAS, study.replicas_line),
            (WORKER, study.worker),
            (RETAINED, study.retained_line),
        ];
        deposit::controls(w, frame, &study);
        for (name, signal) in lines {
            look::status(w, frame, name, move |w| w.get(signal));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_and_the_retained_result_read_back() {
        let answer: Arc<[u8]> = Arc::from(&b"{\"schema\":1}"[..]);
        let hash = specimen::identity(&answer);
        let settings = vec![
            (Text::from(CUTOFF_KEY), Value::Int(2)),
            (Text::from(MODES_KEY), Value::Int(9)),
            (
                Text::from(SOURCE_KEY),
                Value::Text(Text::from("/tmp/1ubq.cif")),
            ),
            (Text::from(ANSWER_KEY), Value::Bytes(answer.clone())),
            (Text::from(HASH_KEY), Value::Text(Text::from(hash.as_str()))),
            (Text::from(WORKER_KEY), Value::Text(Text::from("w"))),
        ];
        assert_eq!(int_setting(&settings, CUTOFF_KEY, CUTOFFS.len(), CUTOFF), 2);
        assert_eq!(
            int_setting(&settings, MODES_KEY, MODE_COUNTS.len(), MODE_COUNT),
            MODE_COUNT,
            "out of range: the default"
        );
        assert_eq!(
            text_setting(&settings, SOURCE_KEY).as_deref(),
            Some("/tmp/1ubq.cif")
        );
        let retained = retained_setting(&settings).expect("retained");
        assert_eq!(retained.hash, hash);
        assert_eq!(retained.worker, "w");
        let mut tampered = settings.clone();
        tampered[3] = (Text::from(ANSWER_KEY), Value::Bytes(Arc::from(&b"{}"[..])));
        assert!(
            retained_setting(&tampered).is_none(),
            "a changed answer is not reopened"
        );
        assert!(is_kind(KIND) && !is_default(KIND) && !is_kind("laboratory.garden"));
    }

    #[test]
    fn the_bundled_specimen_draws_its_profile() {
        let results = study::run(FIXTURE_NAME, FIXTURE.as_bytes(), &Conditions::default())
            .expect("the study runs");
        let (pixels, png) = drawn(&results);
        assert_eq!(pixels.len(), (PLOT[0] * PLOT[1] * 4) as usize);
        assert!(png.is_some_and(|b| b.starts_with(&[0x89, b'P', b'N', b'G'])));
    }
}
