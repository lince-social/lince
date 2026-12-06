//! Sealed specimen requests, cancellable CPU work, and per-placement result persistence.
use lince_content::{
    reactive::RtExt,
    rows::{Live, NodeIdx, Role, Semantics},
    style::LayoutStyle,
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_laboratory::scalar_study::{Specimen, Study};
use lince_scene::{Pid, Text, Value};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request,
    Requirement, SealedBlob,
};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, rc::Rc, sync::Arc};
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Saved {
    source: String,
    params: String,
    n: usize,
    answer: String,
}
static BUDGET: std::sync::LazyLock<Budget> = std::sync::LazyLock::new(|| {
    let limits = Limits::IMPORTER;
    Budget::new(2 * limits.memory, 2 * limits.cores)
});
const KEY: &str = "specialist-study.v1";
struct Active(Arc<Cancel>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
pub(super) fn run<S: Study>(spec: &Specimen, stop: &Cancel) -> Result<String, String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let launcher = Launcher::this_program(scratch.path()).map_err(|e| e.to_string())?;
    let limits = Limits::IMPORTER;
    let lease = BUDGET.reserve(&limits).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec(spec).map_err(|e| e.to_string())?;
    let job = Request {
        name: S::METHOD.replace('/', "-"),
        job: Job::Method {
            name: S::METHOD.into(),
            input: 0,
            parameters: S::METHOD.as_bytes().to_vec(),
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("specimen", &bytes).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    let report = launcher.run(job, lease, stop, &mut Discard);
    match report.outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => {
            let answer = String::from_utf8(answer).map_err(|e| e.to_string())?;
            let peak = report
                .counters
                .worker_memory_peak
                .map(|bytes| format!("{bytes} bytes"))
                .unwrap_or_else(|| "unavailable".into());
            Ok(format!(
                "{answer}\nWorker {:.3} s · {} input bytes · peak memory {peak}",
                report.elapsed.as_secs_f64(),
                report.counters.input_bytes
            ))
        }
        Outcome::Completed(JobResult::Failed(reason)) => Err(reason),
        other => Err(other.words()),
    }
}
pub fn open<S: Study + 'static>(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
) {
    open_with_projection::<S>(w, item, title, settings, pid, None);
}
pub(super) fn open_with_projection<S: Study + 'static>(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    projected: Option<fn(&Specimen) -> Option<String>>,
) {
    let initial = settings
        .iter()
        .find_map(|(k, v)| {
            if k.as_ref() == KEY
                && let Value::Text(s) = v
            {
                serde_json::from_str::<Saved>(s).ok()
            } else {
                None
            }
        })
        .unwrap_or_else(|| Saved {
            source: S::SOURCE.into(),
            params: S::DEFAULT.into(),
            n: 32,
            answer: "Ready".into(),
        });
    let scope = w.kept_scope(item);
    let cfg = w.within(scope, |w| w.signal(initial));
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(cfg)
                .and_then(|v| serde_json::to_string(&v).ok())
                .map(|s| vec![(KEY.into(), Value::Text(s.into()))])
                .unwrap_or_default()
        }),
    );
    let title = title.to_owned();
    w.add_item(
        item,
        &title.clone(),
        Rc::new(move |w, _, parent| {
            let p = look::castle_frame(w, parent, &title);
            let c = w.get(cfg);
            let status = w.signal(Arc::<str>::from(c.answer.as_str()));
            if !w.is_inert(item) {
                if let Some(project) = projected {
                    let shared = Rc::new(RefCell::new(None::<super::study_observer::Sharing>));
                    let grant = shared.clone();
                    look::button(w, p, "Share retained force ranges", move |w| {
                        let kept = w.get(cfg);
                        let prefix = format!(
                            "{} · {} · {} subdivisions\n",
                            S::METHOD,
                            kept.source,
                            kept.n
                        );
                        if !kept.answer.starts_with(&prefix) {
                            w.set(status, "Run this study before sharing a result.".into());
                            return;
                        }
                        let specimen = Specimen {
                            source: kept.source,
                            parameters: kept.params,
                            resolution: kept.n,
                        };
                        let Some(public) = project(&specimen) else {
                            w.set(status, "This result has no public force projection.".into());
                            return;
                        };
                        let feed = super::study_observer::Feed::new();
                        feed.publish(pid.0, 1, "retained", &public);
                        match super::study_observer::Sharing::open(feed) {
                            Ok(share) => {
                                w.set(
                                    status,
                                    format!("Observe on {} · grant {}", share.address, share.token)
                                        .into(),
                                );
                                *grant.borrow_mut() = Some(share);
                            }
                            Err(reason) => w.set(status, reason.into()),
                        }
                    });
                    look::button(w, p, "Revoke observation", move |w| {
                        shared.borrow_mut().take();
                        w.set(status, "Observation revoked.".into());
                    });
                }
                let source = field(w, p, "Source and revision", &c.source, 96);
                let params = field(w, p, S::LABELS, &c.params, 800);
                let n = field(w, p, "Subdivisions (4–128)", &c.n.to_string(), 4);
                let active = Rc::new(RefCell::new(None::<Active>));
                let a = active.clone();
                let busy = w.signal(false);
                look::button(w, p, "Run study", move |w| {
                    if w.get(busy) {
                        return;
                    }
                    let source = look::field_text(w, source);
                    let params = look::field_text(w, params);
                    let Ok(n) = look::field_text(w, n).parse::<usize>() else {
                        w.set(status, "Invalid subdivisions".into());
                        return;
                    };
                    let stop = match Cancel::new() {
                        Ok(c) => Arc::new(c),
                        Err(e) => {
                            w.set(status, e.to_string().into());
                            return;
                        }
                    };
                    *a.borrow_mut() = Some(Active(stop.clone()));
                    let live = Rc::downgrade(&a);
                    let worker_stop = stop.clone();
                    let spec = Specimen {
                        source: source.clone(),
                        parameters: params.clone(),
                        resolution: n,
                    };
                    w.set(busy, true);
                    w.set(status, "Running in a bounded worker…".into());
                    w.job(
                        move || run::<S>(&spec, &worker_stop),
                        move |w, result| {
                            let Some(active) = live.upgrade() else { return };
                            if w.peek(busy).is_none() {
                                return;
                            }
                            w.set(busy, false);
                            let cancelled = stop.is_cancelled();
                            active.borrow_mut().take();
                            if cancelled {
                                w.set(status, "Cancelled".into());
                                return;
                            }
                            match result {
                                Ok(answer) => {
                                    w.set(status, answer.clone().into());
                                    w.set(
                                        cfg,
                                        Saved {
                                            source,
                                            params,
                                            n,
                                            answer,
                                        },
                                    );
                                }
                                Err(reason) => w.set(status, reason.into()),
                            }
                        },
                    );
                });
                look::button(w, p, "Cancel", move |_| {
                    if let Some(a) = active.borrow().as_ref() {
                        a.0.cancel()
                    }
                });
            }
            // The answer is a named live label, so assistive technology (and the driver) reads
            // the result, its reference and its error as they change.
            let answer = w.bound_label(
                p,
                LayoutStyle::default(),
                look::text(look::BODY, look::INK),
                move |w| w.get(status),
            );
            w.semantics(
                answer,
                Semantics {
                    role: Role::Label,
                    name: Some("Study result".into()),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
        }),
    );
}
fn field(w: &mut World, p: NodeIdx, label: &str, s: &str, n: usize) -> NodeIdx {
    look::label(w, p, look::BODY, look::INK, label);
    look::input(w, p, LayoutStyle::default(), label, s, n)
}
