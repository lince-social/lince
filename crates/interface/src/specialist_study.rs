//! An authored study, its captured source, and its immutable last result are separate settings.
//! Workers run only on user demand. Cancellation fences late answers, including after item removal.
//! Every study of this kind shares one bounded worker: a run is admitted on it when asked for, or
//! refused with the reason; waiting on it holds no Content job thread ([`crate::study_waiter`]).
//! Asking again on the same placement supersedes the run going.
use crate::study_waiter::controls::{StudyControls, read};
use lince_content::{
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_laboratory::specialist::Profile;
use lince_scene::{Pid, Text, Value};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Lease, Limits, MIB, Outcome, Request,
    Requirement, SealedBlob,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::Read,
    path::Path,
    rc::Rc,
    sync::{Arc, OnceLock},
    time::Duration,
};
const CAP: usize = 512 * 1024;
/// One local CPU core, 128 MiB, four tasks and 40 s wall time: one job at a time for every study
/// of this kind together.
const LIMITS: Limits = Limits {
    memory: 128 * MIB,
    cores: 1,
    processes: 4,
    wall: Duration::from_secs(40),
};
fn capacity() -> &'static Budget {
    static CAPACITY: OnceLock<Budget> = OnceLock::new();
    CAPACITY.get_or_init(|| Budget::new(LIMITS.memory, LIMITS.cores))
}
/// This kind's worker allowance, taken for one run (or held by the Laboratory's allowance bench),
/// or why not.
pub(crate) fn hold() -> Result<Lease, String> {
    capacity().reserve(&LIMITS).map_err(|e| e.to_string())
}
struct State {
    /// The conditions and file of a run superseding the one going.
    runs: crate::study_waiter::Runs<(String, String)>,
    input: String,
    file: String,
    result: String,
    /// Only the input actually used by the last successful worker.
    accepted: Option<[String; 2]>,
}

fn source_values(input: &str, file: &str) -> [String; 2] {
    if file.trim().is_empty() {
        [input.trim().to_owned(), String::new()]
    } else {
        [String::new(), file.trim().to_owned()]
    }
}
#[derive(Default)]
struct Studies(RefCell<HashMap<ItemId, Rc<RefCell<State>>>>);
pub(crate) fn forget(w: &mut World, ids: &[ItemId]) {
    if let Some(all) = w.ext::<Studies>() {
        for id in ids {
            if let Some(state) = all.0.borrow_mut().remove(id) {
                state.borrow_mut().runs.cancel();
            }
        }
    }
}
fn run(
    p: &Profile,
    inline: String,
    file: String,
    lease: Lease,
    cancel: &Cancel,
) -> Result<String, String> {
    let limits = LIMITS;
    let mut bytes = inline.into_bytes();
    if !file.trim().is_empty() {
        let source = std::fs::File::open(Path::new(&file))
            .map_err(|e| format!("Open supplied study input: {e}"))?;
        if !source.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("Select a regular study file".into());
        }
        bytes.clear();
        source
            .take((CAP + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
    }
    if bytes.len() > CAP {
        return Err("Refused: study exceeds 512 KiB".into());
    }
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let req = Request {
        name: "specialist-study".into(),
        job: Job::Method {
            name: p.worker.name.into(),
            input: 0,
            parameters: vec![],
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("study", &bytes).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    let report = launcher.run(req, lease, cancel, &mut Discard);
    match report.outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => {
            // The retained report publishes the worker's bounds beside what it measured.
            let answer = String::from_utf8(answer).map_err(|e| e.to_string())?;
            let peak = report
                .counters
                .worker_memory_peak
                .map(|bytes| format!("{bytes} bytes"))
                .unwrap_or_else(|| "unavailable".into());
            let source = if file.trim().is_empty() {
                "Inline study conditions".to_owned()
            } else {
                format!("File · {file}")
            };
            Ok(format!(
                "{answer}\n{source}\nLimits {} core · {} MiB · {} tasks · {} s wall · {} KiB input · 192 KiB report\nWorker {:.3} s · {} input bytes · peak memory {peak}",
                limits.cores,
                limits.memory / MIB,
                limits.processes,
                limits.wall.as_secs(),
                CAP / 1024,
                report.elapsed.as_secs_f64(),
                report.counters.input_bytes
            ))
        }
        Outcome::Completed(JobResult::Failed(s)) => Err(s),
        other => Err(other.words()),
    }
}
pub(crate) fn open(
    w: &mut World,
    id: ItemId,
    pid: Pid,
    title: &str,
    settings: &[(Text, Value)],
    p: &'static Profile,
) {
    forget(w, &[id]);
    let get = |key: &str| {
        settings.iter().find_map(|(k, v)| match v {
            Value::Text(t) if &**k == key => Some(t.to_string()),
            _ => None,
        })
    };
    let state = Rc::new(RefCell::new(State {
        runs: crate::study_waiter::Runs::default(),
        input: get("study.conditions").unwrap_or_else(|| p.fixture.to_owned()),
        file: get("study.file").unwrap_or_default(),
        result: get("study.result").unwrap_or_default(),
        accepted: get("study.accepted.conditions")
            .zip(get("study.accepted.file"))
            .map(|(input, file)| [input, file]),
    }));
    let all = w.ext::<Studies>().unwrap_or_else(|| {
        let all = Rc::new(Studies::default());
        w.set_ext(all.clone());
        all
    });
    all.0.borrow_mut().insert(id, state.clone());
    let s = state.clone();
    crate::saving::watch(
        w,
        id,
        pid,
        settings,
        Rc::new(move |_, _| {
            let s = s.borrow();
            let mut values = vec![
                ("study.conditions", &s.input),
                ("study.file", &s.file),
                ("study.result", &s.result),
            ];
            if let Some([input, file]) = &s.accepted {
                values.push(("study.accepted.conditions", input));
                values.push(("study.accepted.file", file));
            }
            values
                .iter()
                .map(|(k, v)| (Text::from(*k), Value::Text(Text::from(v.as_str()))))
                .collect()
        }),
    );
    let title2 = title.to_owned();
    w.add_item(
        id,
        title,
        Rc::new(move |w, _, root| {
            let frame = look::castle_frame(w, root, &title2);
            let body = look::form_body(w, frame);
            look::paragraph(w, body, look::SMALL, look::MUTED, p.scope);
            let s = state.borrow();
            let input = look::field(w, body, "Study conditions (JSON)", &s.input, 65536);
            let file = look::field(w, body, "Optional local JSON file", &s.file, 4096);
            let ready = if s.result.is_empty() {
                "Ready to run the selected specimen."
            } else {
                "Saved result available."
            };
            let display = w.signal(Arc::<str>::from(s.result.as_str()));
            let accepted = s.accepted.as_ref().map(|values| values.to_vec());
            drop(s);
            if !w.is_inert(id) {
                look::report(w, body, "Study source", move |w| {
                    let path = read(w, file);
                    if path.is_empty() {
                        "Run uses the JSON in Study conditions.".into()
                    } else {
                        format!("Run reads {path}. Clear the file path to use the inline JSON.")
                            .into()
                    }
                });
                let ui = StudyControls::new(w, ready, accepted);
                let s = state.clone();
                let stopping = state.clone();
                ui.actions(
                    w,
                    body,
                    ["Run bounded study", "Stop study"],
                    move |w| {
                        let path = read(w, file);
                        let json = if path.is_empty() {
                            read(w, input)
                        } else {
                            String::new()
                        };
                        vec![json, path]
                    },
                    move |w, values| {
                        let path = values[1].clone();
                        let txt = look::field_text(w, input);
                        {
                            let mut v = s.borrow_mut();
                            v.input = txt.clone();
                            v.file = path.clone();
                        }
                        let now = s.borrow_mut().runs.ask((txt, path));
                        match now {
                            Some((txt, path)) => start(w, p, &s, ui, display, txt, path),
                            None => w.set(ui.status, Arc::from("Superseding the running study")),
                        }
                        Ok(())
                    },
                    move |_| {
                        stopping.borrow_mut().runs.cancel();
                    },
                );
            }
            look::report(
                w,
                body,
                "Independent comparison and retained report",
                move |w| w.get(display),
            );
        }),
    );
}
/// Admits a run on this kind's worker (or shows why not) and waits for it off the Content job
/// threads; when it ends, its result is shown unless it was superseded or stopped, and a run that
/// superseded it starts.
fn start(
    w: &mut World,
    p: &'static Profile,
    state: &Rc<RefCell<State>>,
    ui: StudyControls,
    display: Signal<Arc<str>>,
    txt: String,
    path: String,
) {
    let lease = match hold() {
        Ok(lease) => lease,
        Err(e) => {
            ui.refused(w, e);
            return;
        }
    };
    let cancel = match Cancel::new() {
        Ok(c) => Arc::new(c),
        Err(e) => {
            ui.refused(w, e.to_string());
            return;
        }
    };
    state.borrow_mut().runs.started(cancel.clone());
    w.set(ui.status, Arc::from("Waiting for the bounded CPU worker"));
    let (token, fence) = (cancel.clone(), cancel.clone());
    let s = state.clone();
    let submitted = source_values(&txt, &path);
    let waiting = crate::study_waiter::spawn(
        w,
        move || run(p, txt, path, lease, &cancel),
        move |w, r: Result<String, String>| {
            let (show, next) = s.borrow_mut().runs.stopped(&token);
            if show {
                match r {
                    Ok(result) => {
                        {
                            let mut state = s.borrow_mut();
                            state.result = result.clone();
                            state.accepted = Some(submitted);
                        }
                        if w.rt.signal_alive(display.id) {
                            w.set(display, Arc::from(result));
                            ui.saved(w);
                        }
                    }
                    Err(e) => {
                        if w.rt.signal_alive(ui.status.id) {
                            ui.refused(w, e);
                        }
                    }
                }
            }
            if let Some((txt, path)) = next
                && w.rt.signal_alive(ui.status.id)
            {
                start(w, p, &s, ui, display, txt, path);
            }
        },
    );
    if let Err(e) = waiting {
        let _ = state.borrow_mut().runs.stopped(&fence);
        ui.refused(w, e);
    }
}
macro_rules! declare_study {
    ($model:ident,$kind:literal) => {
        const P: &lince_laboratory::specialist::Profile = &lince_laboratory::$model::PROFILE;
        pub(crate) const ENTRY: crate::store::Entry = crate::store::Entry {
            kind: $kind,
            name: P.title,
            description: P.scope,
            size: [760., 760.],
            group: lince_workspace::model::StoreGroup::Castles,
        };
        pub(crate) const COMPONENTS: crate::store::ComponentKinds = crate::store::ComponentKinds {
            is_kind: |k| k == ENTRY.kind,
            is_default: |_| false,
            seeded: concat!("seeded.", $kind),
            starting: |_| vec![],
            seed_ops: |_, _| vec![],
            forget: crate::specialist_study::forget,
            declare: |w, id, k, title, settings, pid, _| {
                if k != ENTRY.kind {
                    return false;
                }
                crate::specialist_study::open(w, id, pid, title, settings, P);
                true
            },
        };
    };
}
pub(crate) use declare_study;
