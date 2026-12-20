//! Work only with frozen data off the content thread. Keep admission bounded
//! across views. The exact input hashes are checked again at publication.
use super::super::{Castle, Shared, project, view_of};
use super::Generated;
use lince_content::{reactive::RtExt, world::World};
use std::{
    rc::Rc,
    sync::Mutex,
    time::{Duration, Instant},
};

static ACTIVE: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub(crate) struct Permit((String, String));

impl Permit {
    pub(crate) fn enter(project: &str, title: &str) -> Result<Self, String> {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let key = (project.to_owned(), title.to_owned());
        if active.contains(&key) {
            return Err(format!("{title} is already running on this project"));
        }
        if active.len() >= 2 {
            return Err(
                "Two studies are already running. Wait for a result before starting another".into(),
            );
        }
        active.push(key.clone());
        Ok(Self(key))
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key| key != &self.0);
    }
}

pub(crate) type Job = Box<dyn FnOnce() -> Result<Generated, String> + Send + 'static>;

pub(crate) fn submit(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    title: &'static str,
    max_wall_ms: u64,
    job: impl FnOnce() -> Result<Generated, String> + Send + 'static,
) {
    submit_if(w,view,shared,title,max_wall_ms,job,||true)
}

/// The final admission check runs on the content thread, including when
/// cancellation arrives between worker completion and delivery of the reply.
pub(crate) fn submit_if(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    title: &'static str,
    max_wall_ms: u64,
    job: impl FnOnce() -> Result<Generated, String> + Send + 'static,
    accept: impl FnOnce() -> bool + Send + 'static,
) {
    dispatch(w, view, shared, title, max_wall_ms, None, job, accept)
}

pub(crate) fn submit_study(
    w:&mut World, view:&Rc<Castle>, shared:&Rc<Shared>, title:&'static str,
    max_wall_ms:u64, key:super::Key, job:Job,
) {
    let tracked=super::supported(&key.kind).then_some(key);
    dispatch(w,view,shared,title,max_wall_ms,tracked,job,||true);
}

fn dispatch(
    w: &mut World,
    view: &Rc<Castle>,
    shared: &Rc<Shared>,
    title: &'static str,
    max_wall_ms: u64,
    target:Option<super::Key>,
    job: impl FnOnce() -> Result<Generated, String> + Send + 'static,
    accept: impl FnOnce() -> bool + Send + 'static,
) {
    let permit = match Permit::enter(&shared.project.0, title) {
        Ok(p) => p,
        Err(e) => return view.say(w, e),
    };
    let id = view.item;
    let attempt=if let Some(key)=target{
        let started=super::Attempt::start(&mut shared.session.borrow_mut(),&key.kind,&key.id);
        let entry=match started{
            Ok(a)=>a,Err(e)=>return view.say(w,format!("{title} refused · {e}")),
        };
        *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
        shared.changed(w);
        Some(entry)
    }else{None};
    let unstarted=attempt.clone();
    let poster = w.poster();
    let attached = w.get(view.attached);
    let owner = shared.project.clone();
    let generation = shared.session.borrow().generation();
    let derived = shared.session.borrow().derived_versions();
    let launched = std::thread::Builder::new()
        .name("ailuros-study".into())
        .spawn(move || {
            let started = Instant::now();
            let result = job().and_then(|output| {
                if started.elapsed() > Duration::from_millis(max_wall_ms) {
                    Err(format!(
                        "Exceeded {max_wall_ms} ms. Shorten the run or reduce refinement"
                    ))
                } else {
                    Ok(output)
                }
            });
            poster.post(move |w: &mut World| {
                drop(permit);
                let Some(v) = view_of(w, id) else { return };
                if w.get(v.attached) != attached {
                    return;
                }
                let Some(current) = v.shared(w) else { return };
                if current.project != owner {
                    return;
                }
                if !accept(){
                    return v.say(w,format!("{title} cancelled · previous results kept"));
                }
                if current.session.borrow().generation() != generation {
                    return v.say(
                        w,
                        format!(
                            "{title} discarded · the project changed during computation. Run again."
                        ),
                    );
                }
                if attempt.as_ref().is_some_and(|a|!a.owns(&current.session.borrow())){
                    return v.say(w,format!("{title} superseded · newer attempt retained"));
                }
                let mut answer = result.and_then(|out| {
                    let mut s = current.session.borrow_mut();
                    let now = s.derived_versions();
                    if let Some(path) = out.inputs.0.keys().find(|p| derived.get(*p) != now.get(*p)) {
                        return Err(format!("{path} changed producer or inputs while the study ran."));
                    }
                    out.stage(&mut s)
                });
                if let Some(a)=attempt &&
                    let Err(reason)=a.end(&mut current.session.borrow_mut(),answer.is_ok()){
                    answer=Err(reason);
                }
                *current.work.contents.borrow_mut() =
                    project::staged_contents(&current.session.borrow());
                current.changed(w);
                match answer {
                    Ok(()) => v.say(w, format!("{title} complete.")),
                    Err(e) => v.say(w, format!("{title} refused · {e}")),
                }
            });
        });
    match launched {
        Ok(_) => view.say(w, format!("Running {title} · {max_wall_ms} ms budget")),
        Err(e) => {
            if let Some(entry)=unstarted{
                let _=entry.end(&mut shared.session.borrow_mut(),false);
                shared.changed(w);
            }
            view.say(w, format!("{title} could not start · {e}"));
        }
    }
}
