//! An authored study, its captured source, and its immutable last result are separate settings.
//! Workers run only on user demand. Cancellation fences late answers, including after item removal.
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use lince_controls::look;
use lince_laboratory::specialist::Profile;
use lince_scene::{Pid, Text, Value};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, MIB, Outcome, Request,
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
struct State {
    generation: u64,
    cancel: Option<Arc<Cancel>>,
    input: String,
    file: String,
    result: String,
}
impl State {
    fn stop(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(c) = self.cancel.take() {
            c.cancel()
        }
    }
}
#[derive(Default)]
struct Studies(RefCell<HashMap<ItemId, Rc<RefCell<State>>>>);
pub(crate) fn forget(w: &mut World, ids: &[ItemId]) {
    if let Some(all) = w.ext::<Studies>() {
        for id in ids {
            if let Some(state) = all.0.borrow_mut().remove(id) {
                state.borrow_mut().stop()
            }
        }
    }
}
fn run(p: &Profile, inline: String, file: String, cancel: &Cancel) -> Result<String, String> {
    static CAPACITY: OnceLock<Budget> = OnceLock::new();
    let limits = Limits {
        memory: 128 * MIB,
        cores: 1,
        processes: 4,
        wall: Duration::from_secs(40),
    };
    let lease = CAPACITY
        .get_or_init(|| Budget::new(limits.memory, limits.cores))
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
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
            Ok(format!(
                "{answer}\nLimits {} core · {} MiB · {} tasks · {} s wall · {} KiB input · 192 KiB report\nWorker {:.3} s · {} input bytes · peak memory {peak}",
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
        generation: 0,
        cancel: None,
        input: get("study.conditions").unwrap_or_else(|| p.fixture.to_owned()),
        file: get("study.file").unwrap_or_default(),
        result: get("study.result").unwrap_or_default(),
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
            [
                ("study.conditions", &s.input),
                ("study.file", &s.file),
                ("study.result", &s.result),
            ]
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
            let body = look::castle_frame(w, root, &title2);
            look::paragraph(w, body, look::SMALL, look::MUTED, p.scope);
            let s = state.borrow();
            let input = look::field(w, body, "Study conditions (JSON)", &s.input, 65536);
            let file = look::field(w, body, "Optional local JSON file", &s.file, 4096);
            let status = w.signal(Arc::<str>::from(if s.result.is_empty() {
                "Ready to run the selected specimen."
            } else {
                "Saved result available."
            }));
            let display = w.signal(Arc::<str>::from(s.result.as_str()));
            drop(s);
            if !w.is_inert(id) {
                let row = look::wrap_row(w, body);
                let s = state.clone();
                look::button(w, row, "Run bounded study", move |w| {
                    let txt = look::field_text(w, input);
                    let path = look::field_text(w, file);
                    let mut v = s.borrow_mut();
                    v.stop();
                    let cancel = match Cancel::new() {
                        Ok(x) => Arc::new(x),
                        Err(e) => {
                            w.set(status, Arc::from(e.to_string()));
                            return;
                        }
                    };
                    let g = v.generation;
                    v.cancel = Some(cancel.clone());
                    v.input = txt.clone();
                    v.file = path.clone();
                    drop(v);
                    let s = s.clone();
                    w.set(status, Arc::from("Waiting for the bounded CPU worker"));
                    w.job(
                        move || run(p, txt, path, &cancel),
                        move |w, r| {
                            let mut v = s.borrow_mut();
                            if v.generation != g {
                                return;
                            }
                            v.cancel = None;
                            match r {
                                Ok(result) => {
                                    v.result = result.clone();
                                    if w.rt.signal_alive(display.id) {
                                        w.set(display, Arc::from(result));
                                        w.set(status, Arc::from("Retained study result"))
                                    }
                                }
                                Err(e) => {
                                    if w.rt.signal_alive(status.id) {
                                        w.set(status, Arc::from(e))
                                    }
                                }
                            }
                        },
                    );
                });
                let s = state.clone();
                look::button(w, row, "Stop study", move |w| {
                    s.borrow_mut().stop();
                    w.set(status, Arc::from("Stopped; previous result retained."));
                });
            }
            look::status(w, body, "Study status", move |w| w.get(status));
            look::status(
                w,
                body,
                "Independent comparison and retained report",
                move |w| w.get(display),
            );
        }),
    );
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
