//! Route local desktop calls to the actual placed bench. A weak registry
//! cannot keep a Castle alive, reopen its journal, bypass the native worker
//! slot, or apply an old preview to a replacement instance.
mod preview;
mod tools;
use super::{Bench, Castle, Done, Lifetime, Session, World, control, run, settle};
use engine::geist::Intent;
use lince_scene::Pid;
use nucleus::geist::{Call, Revision};
pub(super) use preview::Proposal;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::Path,
    rc::{Rc, Weak},
    sync::{
        Arc, Weak as SharedWeak,
        atomic::{AtomicBool, Ordering},
    },
};
pub(super) use tools::{ACTIONS, FIELDS, native};

type Reply = tokio::sync::oneshot::Sender<Result<Value, String>>;

pub(crate) fn describe() -> Value {
    json!({
        "read":"bench",
        "subject":"Local bench placement UID",
        "selection":"Comma-separated part names or #numbers, ? for read-only, * for all top-level parts",
        "args":preview::Input::example(),
        "settings":"SI units. Use overrides keyed by zero-based selection index. For free parts velocity and wrench use parent-frame directions, lever uses local directions. For joints use the first rate and an optional joint_load.",
        "area":lince_laboratory::geist::control::scene::motion::Area::default(),
        "mechanism":{
            "boxes":{"0":lince_laboratory::geist::control::scene::motion::Collider::default(),
            "1":lince_laboratory::geist::control::scene::motion::Collider::default()},
            "hinges":[{"name":"pin","parts":[0,1],"anchors_m":[[0,0,0],[0,0,0]],"axis":[0,0,1]}],
            "closure_m":0.001,"axis_error_rad":0.005,"iterations":8
        },
        "engineering":[
            {"reading":{"port":0,"unit":"rad","min":-1,"max":1}},
            {"separation":{"first":0,"second":1,"min_m":0.01,"max_m":1}},
            {"reach":{"radius_port":0,"payload_kg":1,"acceleration_rad_s2":3,"limit_nm":4}},
            {"beam":{"length_port":0,"width_port":1,"depth_port":2,"grain_rad":0,"load_n":1,"limit_m":0.01}},
            {"mass":{"selection":0,"density_kg_m3":720,"limit_kg":1}},
            {"residual":{"selection":0,"limit":0.000001}}
        ],
        "actions":{
            "bench/preview":"Apply sorted scene edits privately. Set simulate for motion. Use one of drive, deployment or installed. Each command supplies port and value. Impulses in drive fire once. The reply includes the candidate UID.",
            "bench/keep":"Adopt the exact candidate UID once if the original journal and preview are still current.",
            "bench/undo":"Revert the latest kept scene edit while it is the current revision.",
            "bench/release":"Discard this candidate and withdraw its authority."
        },
        "limits":"Use settings.mechanism with contact boxes keyed by selection index for coupled dynamics. ? parts become fixed supports. Anchors use each box’s local metre frame. The axis is a root unit vector at activation and limits are relative to the initial angle. Solver pins support loops independently of the authored relation tree. Only the resulting pose is adopted. Omitting mechanism uses independent coordinates. The medium is prescribed."
    })
}

pub(crate) fn handles(intent: &Intent) -> bool {
    match intent {
        Intent::Read(call) => call.member == "bench",
        Intent::Apply { call, .. } | Intent::Check(call) => call.member.starts_with("bench/"),
        Intent::Release(_) => true,
        _ => false,
    }
}

trait Target {
    fn post(self: Rc<Self>, w: &mut World, request: Request, sender: Reply);
}

struct Entry {
    handle: Weak<dyn Target>,
    instance: String,
}

#[derive(Default)]
struct Registry {
    entries: RefCell<HashMap<String, Entry>>,
    leases: RefCell<Vec<(Revision, SharedWeak<AtomicBool>)>>,
}

pub(super) fn register<B: Bench>(w: &mut World, c: &Rc<Castle<B>>, pid: Pid) {
    let registry = w.ext::<Registry>().unwrap_or_else(|| {
        let r = Rc::new(Registry::default());
        w.set_ext(r.clone());
        r
    });
    let erased: Rc<dyn Target> = c.clone();
    let mut entries = registry.entries.borrow_mut();
    entries.retain(|_, e| e.handle.strong_count() != 0);
    entries.insert(
        pid.ulid(),
        Entry {
            handle: Rc::downgrade(&erased),
            instance: Pid::generate().ulid(),
        },
    );
}

enum Operation {
    Read,
    Check,
    Apply {
        ticket: String,
        guard: Value,
        expires_at_ms: i64,
    },
}

struct Request {
    call: Call,
    operation: Operation,
    cancelled: Arc<AtomicBool>,
    instance: String,
}

fn resolve(
    w: &World,
    registry: &Registry,
    intent: Intent,
) -> Result<(Rc<dyn Target>, Request), String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let (call, operation) = match intent {
        Intent::Read(call) => (call, Operation::Read),
        Intent::Check(call) => (call, Operation::Check),
        Intent::Apply {
            call,
            guard,
            ticket,
            binding,
            expires_at_ms,
        } => {
            let mut leases = registry.leases.borrow_mut();
            leases.retain(|(_, flag)| flag.strong_count() != 0);
            leases.push((binding, Arc::downgrade(&cancelled)));
            (
                call,
                Operation::Apply {
                    ticket,
                    guard,
                    expires_at_ms,
                },
            )
        }
        _ => return Err("Invalid bench request".into()),
    };
    if call.version != 1 || !call.part.is_empty() || call.owner != "desktop" {
        return Err("Use desktop version 1 with the placement UID and no part path".into());
    }
    if !matches!(operation, Operation::Read) && (w.pressed.is_some() || w.gated()) {
        return Err("Manual input has priority".into());
    }
    let entries = registry.entries.borrow();
    let entry = entries
        .get(&call.subject)
        .ok_or("Choose a local bench placement")?;
    let handle = entry.handle.upgrade().ok_or("The bench was closed")?;
    Ok((
        handle,
        Request {
            call,
            operation,
            cancelled,
            instance: entry.instance.clone(),
        },
    ))
}

pub(crate) fn dispatch(w: &mut World, intent: Intent, sender: Reply) {
    let registry = w.ext::<Registry>().unwrap_or_default();
    if let Intent::Release(revision) = intent {
        let mut count = 0;
        registry.leases.borrow_mut().retain(|(r, weak)| {
            let Some(flag) = weak.upgrade() else {
                return false;
            };
            if r != &revision {
                return true;
            }
            flag.store(true, Ordering::Release);
            count += 1;
            false
        });
        let _ = sender.send(Ok(json!({"holds":0,"withdrawn":count})));
        return;
    }
    match resolve(w, &registry, intent) {
        Ok((target, request)) => target.post(w, request, sender),
        Err(e) => {
            let _ = sender.send(Err(e));
        }
    }
}

impl<B: Bench> Target for Castle<B> {
    fn post(self: Rc<Self>, w: &mut World, request: Request, sender: Reply) {
        if self.inert
            || self.lifetime.as_ref().is_some_and(Lifetime::closed)
            || w.is_inert(self.item)
            || !w.items.contains_key(&self.item)
            || w.cell_source(self.item).is_some()
            || w.ext::<crate::areas::Placed>()
                .and_then(|p| p.pid_of(self.item))
                .map(Pid::ulid)
                .as_ref()
                != Some(&request.call.subject)
        {
            let _ = sender.send(Err("This placement no longer owns a local scene".into()));
            return;
        }
        let Some(dir) = self.dir.clone() else {
            let _ = sender.send(Err(super::NO_FOLDER.into()));
            return;
        };
        let Some(mut session) = self.bench.borrow_mut().take() else {
            let _ = sender.send(Err(if self.busy.get() {
                super::BUSY
            } else {
                "The bench has no open model"
            }
            .into()));
            return;
        };
        self.busy.set(true);
        let life = self.lifetime.clone();
        let c = self.clone();
        let job = w.job(
            move || {
                let stop = || {
                    let expires = match &request.operation {
                        Operation::Apply { expires_at_ms, .. } => *expires_at_ms,
                        _ => i64::MAX,
                    };
                    sender.is_closed()
                        || request.cancelled.load(Ordering::Acquire)
                        || life.as_ref().is_some_and(|l| l.closed() || l.releasing())
                        || nucleus::execution::now().timestamp_millis() >= expires
                };
                let result = perform(&mut session, &dir, &request, &stop);
                let review = session.controller.review();
                let check =
                    matches!(request.operation, Operation::Apply { .. }).then(|| match &result {
                        Err(e) => format!("Bench · {e}"),
                        Ok(_) => review.clone(),
                    });
                let done = Done {
                    lines: session.owner.lines(),
                    review,
                    check: check.unwrap_or_default(),
                    bench: Some(session),
                };
                (done, sender, result)
            },
            move |w: &mut World, (done, sender, result)| {
                c.job.set(None);
                if c.lifetime.as_ref().is_some_and(Lifetime::closed) {
                    return;
                }
                if c.lifetime.as_ref().is_some_and(Lifetime::take_release) {
                    *c.bench.borrow_mut() = done.bench;
                    c.busy.set(false);
                    run(w, &c, c.priority.take().or(B::RELEASE_ACTION));
                } else if done.check.is_empty() {
                    *c.bench.borrow_mut() = done.bench;
                    c.busy.set(false);
                } else {
                    settle(w, &c, done);
                }
                let _ = sender.send(result);
            },
        );
        if B::ITEM_SCOPED {
            self.job.set(Some(job));
        }
    }
}

fn perform<B: Bench>(
    session: &mut Session<B>,
    dir: &Path,
    request: &Request,
    stop: &dyn Fn() -> bool,
) -> Result<Value, String> {
    if stop() {
        return Err("This request expired".into());
    }
    let Session { owner, controller } = session;
    let store = owner.model().ok_or("The bench has no document")?;
    let call = &request.call;
    let input = preview::Input::parse(&call.args, B::SELECTION)?;
    let candidate = controller
        .proposal
        .as_ref()
        .filter(|p| p.current(store))
        .map(|p| &p.id);
    let guard = json!({"instance":request.instance,"revision":store.revision().to_string(),"seen":store.seen(),"candidate":candidate});
    if matches!(request.operation, Operation::Read) {
        return preview::read::<B>(store, input, guard);
    }
    match call.member.as_str() {
        "bench/preview" => input.check()?,
        "bench/release" | "bench/keep" => {
            if candidate.is_none() || candidate != input.candidate.as_ref() {
                return Err("Choose the current candidate UID".into());
            }
        }
        "bench/undo" => {}
        _ => return Err("Unknown bench operation".into()),
    }
    let Operation::Apply {
        guard: accepted,
        ticket,
        ..
    } = &request.operation
    else {
        return Ok(
            json!({"guard":guard,"review":matches!(call.member.as_str(),"bench/keep"|"bench/undo")}),
        );
    };
    if accepted != &guard {
        return Err("The bench or preview changed".into());
    }
    let (status, outcome) = match call.member.as_str() {
        "bench/preview" => preview::prepare::<B>(
            controller,
            store,
            dir,
            input,
            "",
            request.cancelled.clone(),
            stop,
        )?,
        "bench/release" => {
            controller.proposal = None;
            (
                "Released private candidate".into(),
                json!({"released":true}),
            )
        }
        member => {
            let receipt = if member == "bench/keep" {
                preview::keep(controller, store, dir, stop)?
            } else {
                lince_laboratory::geist::control::scene::undo(store, dir, || !stop())?.seq
            };
            controller.reset();
            owner.model_changed();
            (
                format!("Accepted {member} · receipt {receipt}"),
                json!({"receipt":receipt}),
            )
        }
    };
    controller.status = status;
    Ok(json!({"owner":"desktop","ticket":ticket,"outcome":outcome}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::joint::Joint;
    fn request(member: &str, args: Value, operation: Operation) -> Request {
        Request {
            call: Call {
                owner: "desktop".into(),
                member: member.into(),
                version: 1,
                subject: "placement".into(),
                part: vec![],
                args,
            },
            operation,
            cancelled: Arc::new(AtomicBool::new(false)),
            instance: "bench generation".into(),
        }
    }
    fn approve(guard: Value) -> Operation {
        Operation::Apply {
            ticket: "approved".into(),
            guard,
            expires_at_ms: i64::MAX,
        }
    }
    #[test]
    fn desktop_shares_the_native_candidate_and_rechecks_generation_and_release() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("joint").join("placement");
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session {
            owner: Joint::open(&dir).unwrap(),
            controller: control::Host::default(),
        };
        let mut call = |r: &Request| perform(&mut s, &dir, r, &|| false);
        let source = call(&request("bench", Value::Null, Operation::Read)).unwrap();
        assert!(source["project"]["problem"]["world"]["Physical"].is_object());
        let preview = json!({"edits":[{"port":0,"value":0.25}]});
        let offered = call(&request("bench/preview", preview.clone(), Operation::Check)).unwrap();
        assert_eq!(offered["guard"], source["guard"]);
        let apply = request("bench/preview", preview, approve(offered["guard"].clone()));
        let proposal = call(&apply).unwrap();
        let args = json!({"candidate":proposal["outcome"]["candidate"]});
        let keep = call(&request("bench/keep", args.clone(), Operation::Check)).unwrap();
        assert_eq!(keep["review"], true);
        assert!(
            call(&request(
                "bench/keep",
                args.clone(),
                approve(source["guard"].clone())
            ))
            .is_err()
        );
        apply.cancelled.store(true, Ordering::Release);
        assert!(call(&request("bench/keep", args, approve(keep["guard"].clone()))).is_err());
        let unchanged = call(&request("bench", Value::Null, Operation::Read)).unwrap();
        assert_eq!(unchanged["scene"], source["scene"]);
    }
}
