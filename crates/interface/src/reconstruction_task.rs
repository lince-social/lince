//! A native reconstruction task owns its sealed input and fenced candidate. A late result cannot
//! publish after cancellation, replacement or removal of the item. Every reconstruction shares
//! one worker allowance: a run is admitted on it when asked for, or refused with the reason; its
//! wait holds no Content job thread ([`crate::study_waiter`]); asking again on the same item
//! supersedes the run going.
use lince_content::{
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Pid, Text, Value};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Lease, Limits, Outcome, Request,
    Requirement, SealedBlob,
};
use std::{
    cell::RefCell,
    io::Read,
    path::Path,
    rc::Rc,
    sync::{Arc, OnceLock},
};
pub(crate) struct Operation {
    pub method: &'static str,
    pub pack: fn(&Path, &Cancel) -> Result<Vec<u8>, String>,
    pub action: &'static str,
    pub check_current: Option<fn(&Path, &[u8]) -> Result<(), String>>,
}
pub(crate) fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if f.metadata().map_err(|e| e.to_string())?.len() > limit {
        return Err("Selected resource exceeds its byte limit".into());
    }
    let mut out = Vec::new();
    f.take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() as u64 > limit {
        return Err("Source grew beyond its limit".into());
    }
    Ok(out)
}
pub(crate) fn sibling(recipe: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let parent = recipe
        .canonicalize()
        .map_err(|e| e.to_string())?
        .parent()
        .ok_or("No input directory")?
        .to_owned();
    let p = parent
        .join(name)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !p.starts_with(&parent) {
        return Err("A capture resource must be inside the selected recording directory".into());
    }
    read(&p, limit)
}
/// The reconstruction worker allowance every item shares, taken for one run, or why not.
fn hold() -> Result<Lease, String> {
    let limits = Limits::RECONSTRUCTION;
    static SHARED: OnceLock<Budget> = OnceLock::new();
    SHARED
        .get_or_init(|| Budget::new(limits.memory, limits.cores))
        .reserve(&limits)
        .map_err(|e| e.to_string())
}
fn run(op: &Operation, path: &Path, lease: Lease, cancel: &Cancel) -> Result<Vec<u8>, String> {
    let limits = Limits::RECONSTRUCTION;
    let bytes = (op.pack)(path, cancel)?;
    if cancel.is_cancelled() {
        return Err("Cancelled during collection".into());
    }
    if bytes.len() > 32 << 20 {
        return Err("Sealed input exceeds 32 MiB".into());
    }
    let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(staging.path()).map_err(|e| e.to_string())?;
    let request = Request {
        name: op.method.into(),
        job: Job::Method {
            name: op.method.into(),
            input: 0,
            parameters: vec![],
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("capture", &bytes).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    drop(bytes);
    match launcher.run(request, lease, cancel, &mut Discard).outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => Ok(answer),
        other => Err(other.words()),
    }
}
struct Session {
    /// The capture path of a run superseding the one going.
    runs: crate::study_waiter::Runs<String>,
    candidate: Option<(String, Vec<u8>)>,
    paths: [String; 2],
}
impl Session {
    fn stop(&mut self) {
        self.runs.cancel();
        self.candidate = None
    }
}
#[derive(Default)]
struct Jobs(RefCell<Vec<(ItemId, Rc<RefCell<Session>>)>>);
pub(crate) fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(j) = w.ext::<Jobs>() {
        j.0.borrow_mut().retain(|(id, s)| {
            if items.contains(id) {
                s.borrow_mut().stop();
                false
            } else {
                true
            }
        })
    }
}
/// Admits a run on the shared allowance (or shows why not) and waits for it off the Content job
/// threads; when it ends, its candidate is kept unless it was superseded, cancelled or released,
/// and a run that superseded it starts.
fn start(
    w: &mut World,
    op: &'static Operation,
    session: &Rc<RefCell<Session>>,
    msg: Signal<Arc<str>>,
    path: String,
) {
    let lease = match hold() {
        Ok(lease) => lease,
        Err(e) => {
            w.set(msg, Arc::from(e));
            return;
        }
    };
    let cancel = match Cancel::new() {
        Ok(c) => Arc::new(c),
        Err(e) => {
            w.set(msg, Arc::from(e.to_string()));
            return;
        }
    };
    session.borrow_mut().runs.started(cancel.clone());
    w.set(msg, Arc::from("Running bounded reconstruction…"));
    let (token, fence) = (cancel.clone(), cancel.clone());
    let target = session.clone();
    let input = path.clone();
    let waiting = crate::study_waiter::spawn(
        w,
        move || run(op, Path::new(&input), lease, &cancel),
        move |w, r: Result<Vec<u8>, String>| {
            let (show, next) = target.borrow_mut().runs.stopped(&token);
            let alive = w.rt.signal_alive(msg.id);
            if show && alive {
                match r {
                    Ok(bytes) => {
                        let evidence = serde_json::from_slice::<serde_json::Value>(&bytes)
                            .ok()
                            .map(|v| v["extras"]["report"].to_string())
                            .unwrap_or_default();
                        w.set(msg, Arc::from(format!("Review candidate: {evidence}")));
                        target.borrow_mut().candidate = Some((path, bytes));
                    }
                    Err(e) => {
                        w.set(msg, Arc::from(e));
                    }
                }
            }
            if let Some(path) = next
                && alive
            {
                start(w, op, &target, msg, path);
            }
        },
    );
    if let Err(e) = waiting {
        let _ = session.borrow_mut().runs.stopped(&fence);
        w.set(msg, Arc::from(e));
    }
}
pub(crate) fn open(
    w: &mut World,
    item: ItemId,
    pid: Pid,
    title: &str,
    settings: &[(Text, Value)],
    op: &'static Operation,
) {
    forget(w, &[item]);
    let paths = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(s) if &**k == "place.reconstruction.paths" => {
                serde_json::from_str::<[String; 2]>(s).ok()
            }
            _ => None,
        })
        .unwrap_or_default();
    let s = Rc::new(RefCell::new(Session {
        runs: crate::study_waiter::Runs::default(),
        candidate: None,
        paths,
    }));
    let jobs = w.ext::<Jobs>().unwrap_or_else(|| {
        let j = Rc::new(Jobs::default());
        w.set_ext(j.clone());
        j
    });
    jobs.0.borrow_mut().push((item, s.clone()));
    let read = s.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_, _| {
            vec![(
                Text::from("place.reconstruction.paths"),
                Value::Text(Text::from(
                    serde_json::to_string(&read.borrow().paths)
                        .unwrap_or_default()
                        .as_str(),
                )),
            )]
        }),
    );
    let caption = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let body = look::castle_frame(w, root, &caption);
            let source = look::field(
                w,
                body,
                "Authorized local capture manifest",
                &s.borrow().paths[0],
                2048,
            );
            let output = look::field(
                w,
                body,
                "New candidate glTF path",
                &s.borrow().paths[1],
                2048,
            );
            let msg = w.signal(Arc::<str>::from(
                "Choose a capture and run the bounded geometry worker.",
            ));
            let row = look::wrap_row(w, body);
            let session = s.clone();
            look::button(w, row, op.action, move |w| {
                let path = look::field_text(w, source);
                let to = look::field_text(w, output);
                let now = {
                    let mut state = session.borrow_mut();
                    state.candidate = None;
                    state.paths = [path.clone(), to];
                    state.runs.ask(path)
                };
                match now {
                    Some(path) => start(w, op, &session, msg, path),
                    None => w.set(msg, Arc::from("Superseding the running reconstruction…")),
                }
            });
            let session = s.clone();
            look::button(w, row, "Cancel and release", move |w| {
                session.borrow_mut().stop();
                w.set(
                    msg,
                    Arc::from("Stopped. The pending geometry was released."),
                );
            });
            let session = s.clone();
            look::button(w, row, "Accept candidate", move |w| {
                let src = look::field_text(w, source);
                let to = look::field_text(w, output);
                let mut state = session.borrow_mut();
                let Some((source, bytes)) = &state.candidate else {
                    w.set(msg, Arc::from("Run and review a candidate first."));
                    return;
                };
                if &src != source {
                    w.set(msg, Arc::from("The selected capture changed."));
                    return;
                }
                let publish = op
                    .check_current
                    .map_or(Ok(()), |check| check(Path::new(&src), bytes))
                    .and_then(|_| crate::place_mesh_file::publish(Path::new(&to), bytes));
                match publish {
                    Ok(()) => {
                        state.paths = [src, to];
                        w.set(msg, Arc::from("Accepted the reviewed geometry."));
                    }
                    Err(e) => {
                        w.set(msg, Arc::from(e));
                    }
                }
            });
            look::button(w, row, "Reopen accepted geometry", move |w| {
                let path = look::field_text(w, output);
                w.job(
                    move || {
                        lince_world::model::import_file(Path::new(&path))
                            .map(|m| format!("Opened {} native model triangles.", m.triangles))
                            .map_err(|e| e.to_string())
                    },
                    move |w, r| {
                        if w.rt.signal_alive(msg.id) {
                            w.set(msg, Arc::from(r.unwrap_or_else(|e| e)));
                        }
                    },
                );
            });
            look::status(w, body, "Reconstruction result", move |w| w.get(msg));
        }),
    );
}
