//! Route local desktop calls to the actual placed bench. A weak registry
//! cannot keep a Castle alive, reopen its journal, bypass the native worker
//! slot, or apply an old preview to a replacement instance.
mod group;
pub(super) use group::Registry as Groups;
mod preview;
mod rail;
pub(super) use rail::Motor;
mod tools;
use super::{Bench, Castle, Done, Lifetime, Session, World, control, run, settle};
use engine::geist::Intent;
use lince_content::reactive::RtExt;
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
        "position_arguments":schemars::schema_for!(rail::Position),
        "target_arguments":schemars::schema_for!(rail::Target),
        "group":{"member":"bench/group","args":{"selection":"*",
            "group":{"id":"room","mode":"live","by":"occurrence","capacity":128,
                "listed":"all","excluded":"none","remember_ms":0,"definitions":{}},
            "settings":{"area":{"scope":"Inside","centre_m":[0,0,1],"half_m":[1,1,1]}}},
            "selectors":["all","none","named","occurrence","record","query","group","any","every","except"],
            "selector_schema":schemars::schema_for!(group::Selector),
            "conditions":["all","none","query",{"named":"Chair"},{"occurrence":"UID"},
                {"record":"r_UID"},{"group":"name"},{"any":["all","none"]},
                {"every":["all","none"]},{"except":["all","none"]}],
            "subscription":{"query":{"source":"record","where":[]},"capacity":256},
            "rule":"Optional subscription selects matching authorized Records. Use by=record to collapse copies on reads. Use by=occurrence for a group effect. Snapshot mode freezes the initial set. Exclusions and fresh permissions always apply."},
        "position":{"member":"bench/position","args":{"selection":"Carriage","axis":0},
            "value":"position_m on the committed occurrence, null on a missing rail",
            "drive":"Attach a local rail drive first. The target uses its pinned body and effort limits."},
        "subject":"Local bench placement UID",
        "selection":"Comma-separated names, #numbers or stable @placement/child paths. Prefix ? for read-only. * selects all top-level parts.",
        "catalog":{"member":"bench","args":{"catalog":{"offset":0,"limit":64}},
            "paths":"Use the exact target from parts. Repeat with next as offset to browse independent of motion capacity."},
        "mapping":"Read bench on the authorized selection. Each selection row maps design inputs and edits to mechanical axes. Use physical.schema and physical.values for axis position, rate and membership. Drive takes effort or impulse ports in physical.schema.outputs. Copy pin to require the same occurrences and mechanical schema.",
        "playback":{"member":"bench","args":{"playback":"Candidate from the applied preview"},
            "source":"The selected preview frame on this bench. Actual and ordinary motion are measured at simulation time. Release ends playback. Committed positions are available separately."},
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
        "motion":{
            "operations":["move_object","add_momentum","target"],
            "operation_schema":schemars::schema_for!(lince_laboratory::geist::control::scene::motion::Operation),
            "selection":"Zero-based occurrence index in the selected list",
            "time":"Simulation nanoseconds. Increasing event ids per target. Release at rest or carry final velocity.",
            "settings":{"program":{"cues":[
                {"id":1,"selection":0,"at_ns":0,"operation":{"move_object":{
                    "space":"world","coordinates_m":[0.1,0,0],"relative":true,"axis":[0,0,1],
                    "angle_rad":0.5,"duration_ns":500000000,"release":"rest","interpolation":"linear"}}},
                {"id":2,"selection":0,"at_ns":500000000,"operation":{"add_momentum":{
                    "space":"world","impulse_ns":[0,0,0.25],"offset_m":[0,0,0]}}}
            ]}},
            "joint":{"drives":{"0":{"axis":0,"stiffness":80,"damping":16,"max_effort":10}},
                "cues":[{"id":1,"selection":0,"at_ns":0,"operation":{"target":{
                    "position":0.2,"velocity":0,"duration_ns":2000000000}}}]},
            "contacts":"Independent motion uses expanded world clearance boxes and an optional horizontal floor at the occurrence origin. Coupled contact requires the mechanism offer."
        },
        "actions":{
            "bench/group":"Supply one move_object or add_momentum effect on a complete group. Every selected occurrence must accept it before the private simulation runs.",
            "bench/target":"Request a motor target in a private simulation. Supply selection, axis, position_m and duration_ns. Read tracking and the comparison samples before keeping a result.",
            "bench/motion":"Rehearse a bounded motion program on selected occurrences. Set simulate and provide settings.program.cues and a sufficient period count. The path and ordinary motion remain private. Keeping requires separate approval.",
            "bench/preview":"Apply sorted scene edits privately. Set simulate for motion. Use one of drive, deployment or installed. Each command supplies port and value. Impulses in drive fire once. The reply includes the candidate UID.",
            "bench/keep":"Adopt the current candidate UID once. A group candidate also requires group_query with the original bench/group arguments so the membership and grants can be resolved again.",
            "bench/undo":"Revert the latest kept scene edit while it is the current revision.",
            "bench/release":"Discard this candidate and withdraw its authority."
        },
        "limits":"Use settings.mechanism with contact boxes keyed by selection index for coupled dynamics. ? parts become fixed supports. Anchors use each box’s local metre frame. The axis is a root unit vector at activation and limits are relative to the initial angle. Solver pins support loops independently of the authored relation tree. Only the resulting pose is adopted. Omitting mechanism uses independent coordinates. Fields are prescribed by default. Map field names to positive masses in settings.medium_kg for two-way momentum exchange."
    })
}

pub(crate) fn handles(intent: &Intent) -> bool {
    match intent {
        Intent::Read(call) => call.member == "bench" || call.member == "bench/position" || call.member == "bench/group",
        Intent::Apply { call, .. } | Intent::Check(call) => call.member.starts_with("bench/"),
        Intent::Release(_) => true,
        _ => false,
    }
}

trait Target {
    fn post(self: Rc<Self>, w: &mut World, request: Request, sender: Reply);
    fn retire(self: Rc<Self>, w: &mut World);
}

struct Entry {
    handle: Weak<dyn Target>,
    instance: String,
}

#[derive(Default)]
struct Registry {
    entries: RefCell<HashMap<String, Entry>>,
    leases: RefCell<Vec<(Revision, SharedWeak<AtomicBool>, Weak<dyn Target>)>>,
}

pub(crate) fn available(w: &World, uid: &str) -> bool {
    w.ext::<Registry>().is_some_and(|registry| {
        registry.entries.borrow().get(uid).is_some_and(|entry| entry.handle.strong_count() != 0)
    })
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
    let replaced = entries.insert(
        pid.ulid(),
        Entry {
            handle: Rc::downgrade(&erased),
            instance: Pid::generate().ulid(),
        },
    );
    drop(entries);
    if let Some(old) = replaced && let Some(target) = old.handle.upgrade() {
        registry.leases.borrow_mut().retain(|(_, flag, holder)| {
            if !holder.ptr_eq(&old.handle) { return true; }
            if let Some(flag) = flag.upgrade() { flag.store(true, Ordering::Release); }
            false
        });
        target.retire(w);
    }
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
    press: Option<&str>,
) -> Result<(Rc<dyn Target>, Request), String> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let mut lease = None;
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
            lease = Some(binding);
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
    if !matches!(operation, Operation::Read) {
        if w.gated() { return Err("Manual input has priority".into()); }
        match press {
            Some(key) if matches!(call.member.as_str(),"bench/motion"|"bench/target") =>
                crate::geist::events::hold(w,key,&cancelled)?,
            Some(_) => return Err("Only a private motion can be held".into()),
            None if w.pressed.is_some() => return Err("Manual input has priority".into()),
            None => (),
        }
    }
    let entries = registry.entries.borrow();
    let entry = entries
        .get(&call.subject)
        .ok_or("Choose a local bench placement")?;
    let handle = entry.handle.upgrade().ok_or("The bench was closed")?;
    if let Some(binding) = lease {
        let mut leases = registry.leases.borrow_mut();
        leases.retain(|(_, flag, target)| flag.strong_count()!=0 && target.strong_count()!=0);
        leases.push((binding, Arc::downgrade(&cancelled), entry.handle.clone()));
    }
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

pub(crate) fn dispatch(w: &mut World, intent: Intent, sender: Reply, press: Option<&str>) {
    let registry = w.ext::<Registry>().unwrap_or_default();
    if let Intent::Release(revision) = intent {
        let mut count = 0;
        let mut targets = Vec::new();
        registry.leases.borrow_mut().retain(|(r, weak, target)| {
            let Some(flag) = weak.upgrade() else {
                return false;
            };
            if r != &revision {
                return true;
            }
            flag.store(true, Ordering::Release);
            if let Some(target) = target.upgrade() {
                targets.push(target);
            }
            count += 1;
            false
        });
        for target in targets { target.retire(w); }
        let _ = sender.send(Ok(json!({"holds":0,"withdrawn":count})));
        return;
    }
    match resolve(w, &registry, intent,press) {
        Ok((target, request)) => target.post(w, request, sender),
        Err(e) => {
            let _ = sender.send(Err(e));
        }
    }
}

impl<B: Bench> Target for Castle<B> {
    fn retire(self: Rc<Self>, w: &mut World) {
        if self.lifetime.as_ref().is_some_and(Lifetime::closed) { return; }
        self.player.clear_revoked(w);
        if let Some(bench) = self.bench.borrow_mut().as_mut()
            && bench.controller.retire()
        {
            let message: Arc<str> = Arc::from(bench.controller.review());
            w.set(self.review, message.clone());
            w.set(self.check, message);
        }
    }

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
        if matches!(request.operation, Operation::Read) && request.call.member == "bench"
            && let Some(id) = request.call.args.get("playback")
        {
            let response = id.as_str().filter(|id| !id.is_empty()
                && request.call.args.as_object().is_some_and(|args| args.len()==1))
                .ok_or_else(|| "Supply one preview candidate ID".to_string())
                .and_then(|id| self.player.read(id));
            let _ = sender.send(response);
            return;
        }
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
        let pending = request.cancelled.clone();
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
                session.controller.retire();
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
                if sender.is_closed() { pending.store(true, Ordering::Release); }
                if c.lifetime.as_ref().is_some_and(Lifetime::closed) {
                    return;
                }
                c.player.clear_revoked(w);
                if c.lifetime.as_ref().is_some_and(Lifetime::take_release) {
                    *c.bench.borrow_mut() = done.bench;
                    c.busy.set(false);
                    run(w, &c, c.priority.take().or(B::RELEASE_ACTION));
                } else if done.check.is_empty() {
                    *c.bench.borrow_mut() = done.bench;
                    c.busy.set(false);
                    c.clone().retire(w);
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
    let mut resolved = if call.member == "bench/group" {
        Some(group::resolve::<B>(controller, store, &call.args, !matches!(request.operation, Operation::Read))?)
    } else { None };
    let mut args = call.args.clone();
    let renewed = if call.member == "bench/keep"
        && let Some(query) = args.as_object_mut().and_then(|m| m.remove("group_query"))
    {
        Some(group::resolve::<B>(controller,store,&query,false)?.guard)
    } else { None };
    let candidate = controller
        .proposal
        .as_ref()
        .filter(|p| p.current(store))
        .map(|p| &p.id);
    let mut guard = json!({"instance":request.instance,"subject":call.subject,"revision":store.revision().to_string(),"seen":store.seen(),"candidate":candidate,
        "motor":controller.motor.as_ref().map(|motor| &motor.id)});
    if let Some(group) = &resolved {
        guard["group"] = group.guard.clone();
    }
    if call.member == "bench/keep" {
        if controller.proposal.as_ref().and_then(|p| p.group.as_ref()) != renewed.as_ref() {
            return Err("Repeat this group query on the current membership before keeping a group result".into());
        }
        if let Some(current) = &renewed {
            guard["group"] = current.clone();
        }
    }
    if matches!(request.operation, Operation::Read) {
        if let Some(mut group) = resolved {
            group.report["guard"] = guard;
            return Ok(group.report);
        }
        if call.member == "bench/position" {
            return rail::position::<B>(controller, store, &call.args, guard);
        }
        if let Some(catalog) = call.args.get("catalog") {
            if call.args.as_object().is_none_or(|obj| obj.len()!=1) {
                return Err("Browse the catalog separately from the selected target".into());
            }
            return preview::browse(store, catalog, guard);
        }
        let input = preview::Input::parse(&call.args, B::SELECTION)?;
        return preview::read::<B>(store, input, guard);
    }
    let mut input = if let Some(group) = &mut resolved {
        group.input.take().ok_or("Missing delegated group effect")?
    } else if call.member == "bench/target" {
        let request = serde_json::from_value(call.args.clone()).map_err(|e| e.to_string())?;
        rail::target::<B>(controller, store, request)?
    } else {
        preview::Input::parse(&args, B::SELECTION)?
    };
    guard["call"] = json!(nucleus::json::sha256_hex(call).map_err(|e|e.to_string())?);
    match call.member.as_str() {
        "bench/preview" | "bench/motion" | "bench/target" | "bench/group" => {
            if call.member == "bench/preview" && input.settings.program.cues.is_empty() {
                input.check()?;
            } else {
                input.check_motion()?;
            }
            if controller.proposal.as_ref().is_some_and(|p| p.current(store) && p.playing()) {
                return Err("The previous motion is still playing".into());
            }
            if let Some(installation) = preview::inspect::<B>(store,dir,&input,&mut guard)? {
                guard["installation"] = json!(installation);
                input.authorized_installation = Some(installation);
            }
            if call.member=="bench/target" {
                let rail=guard["channels"]["/settings/program/cues/0/operation/target/position"].clone();
                if rail["unit"]!="m" { return Err("A rail target requires a linear feedback axis".into()); }
                guard["channels"]["/position_m"]=rail;
            }
        }
        "bench/release" | "bench/keep" => {
            if candidate.is_none() || candidate != input.candidate.as_ref()
                || args.as_object().is_none_or(|v| v.len()!=1) {
                return Err("Choose the current candidate UID".into());
            }
        }
        "bench/undo" if args.is_null() || args.as_object().is_some_and(|o|o.is_empty()) => {}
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
    let (status, mut outcome) = match call.member.as_str() {
        "bench/preview" | "bench/motion" | "bench/target" | "bench/group" => preview::prepare::<B>(
            controller,
            store,
            dir,
            input,
            "",
            request.cancelled.clone(),
            stop,
        )?,
        "bench/release" => {
            if let Some(proposal) = controller.proposal.take() { proposal.cancel(); }
            (
                "Released private candidate".into(),
                json!({"released":true}),
            )
        }
        member => {
            let receipt = if member == "bench/keep" {
                preview::keep(controller, store, dir, stop, renewed.as_ref())?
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
    if let Some(group) = resolved {
        controller.proposal.as_mut().ok_or("Missing group preview")?.group = Some(group.guard);
        outcome["group"] = group.report;
        outcome["keep"] = json!({"candidate":outcome["candidate"],"group_query_required":true});
    }
    if call.member == "bench/target"
        && let Err(e) = rail::receipt(&mut outcome, controller.motor.as_ref().ok_or("Drive removed")?)
    {
        controller.proposal = None;
        return Err(e);
    }
    controller.status = status;
    Ok(json!({"owner":"desktop","ticket":ticket,"outcome":outcome}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::joint::Joint;

    // These independent fixtures each require an immediately available native
    // preview. Keep one of the two process-wide Laboratory slots available to
    // other mounted owners. The normal admission and refusal paths still run.
    static PREVIEW: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    fn named_drive_uses_physical_ports_and_release_stops_paused_playback() {
        let _preview = PREVIEW.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use lince_content::{harness::{headless_content,StageDouble},rows::Role,vocab::Lod};
        use lince_laboratory::geist::control::{Deployment, model::Model, store::{self,Preview,Snapshot}};
        use crate::driver::joint;
        let root = tempfile::tempdir().unwrap();
        let (content,block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content,block,[1720.,8192.]);
        let pid = Pid::generate();
        super::super::install(stage.w(),root.path());
        crate::areas::placed(stage.w(),1,pid);
        assert!(joint::declare(stage.w(),1,joint::KIND,joint::TITLE,&[],pid,0));
        stage.place(1,[0.,0.],[1600.,7900.],Lod::Live);
        stage.attach();
        let send = |stage: &mut StageDouble, intent| {
            let (tx,mut rx) = tokio::sync::oneshot::channel();
            dispatch(stage.w(),intent,tx,None);
            stage.pump();
            rx.try_recv().expect("owner answered the mounted operation")
        };
        let call = |member:&str,args:Value| Call {
            owner:"desktop".into(), version:1, part:vec![], subject:pid.ulid(),
            member:member.into(), args,
        };
        let binding = Revision {uid:"private controller".into(),revision:1};
        let apply = |call:Call,guard:Value,ticket:&str| Intent::Apply {
            call,guard,ticket:ticket.into(),binding:binding.clone(),expires_at_ms:i64::MAX,
        };
        let browse = send(&mut stage,Intent::Read(call("bench",json!({"catalog":{"limit":1}})))).unwrap();
        assert_eq!(browse["parts"].as_array().unwrap().len(),1);
        let offer = send(&mut stage,Intent::Read(call("bench",json!({"selection":"Carriage"})))).unwrap();
        let target = &offer["selection"][0]["target"];
        assert!(target.as_str().unwrap().starts_with('@'));
        let axis = &offer["selection"][0]["axes"][0];
        let port = axis["effort"].as_u64().unwrap() as usize;
        let snap:Snapshot = serde_json::from_value(offer["physical"].clone()).unwrap();
        assert_eq!(snap.schema.outputs[port].unit,"N");
        assert_eq!(snap.values[axis["position"].as_u64().unwrap() as usize],Some(0.2));
        let mut preview = call("bench/preview",json!({"selection":target,"pin":offer["pin"],
            "simulate":true,"period_ns":20_000_000,"periods":25,"drive":[{"port":port,"value":0.25}]}));
        let check = send(&mut stage,Intent::Check(preview.clone())).unwrap();
        let guard = check["guard"].clone();
        let drive=|unit:&str|serde_json::from_value::<nucleus::geist::Action>(json!({
            "call":preview,"slots":{"/drive/0/value":{"value":{"read":"/event/value"},
                "domain":{"number":{"unit":unit,"min":0,"max":0.25}}}}
        })).unwrap();
        nucleus::geist::mechanics::validate(&drive("N"),Some(&guard)).unwrap();
        assert!(nucleus::geist::mechanics::validate(&drive("N·s"),Some(&guard)).is_err());
        let mut changed = preview.clone();
        changed.args["drive"][0]["value"] = json!(0.75);
        assert!(send(&mut stage,apply(changed,guard.clone(),"redirected")).is_err());
        let result = send(&mut stage,apply(preview.clone(),guard,"manual")).unwrap();
        let trace = &result["outcome"]["comparison"];
        assert_eq!(trace["playback"]["target"],*target);
        let samples = trace["samples"].as_array().unwrap();
        assert!(samples.last().unwrap()[0]["joint"].as_f64().unwrap()>0.2);
        assert_eq!(samples.last().unwrap()[1]["joint"],0.2);
        stage.click(Role::Button,"Pause trace").unwrap();
        stage.pump();
        let frame = || Intent::Read(call("bench",json!({"playback":result["outcome"]["candidate"]})));
        let paused = send(&mut stage,frame()).unwrap();
        assert_eq!(paused["source"],"preview");
        assert_eq!(paused["playing"],false);
        let release = send(&mut stage,Intent::Release(binding.clone())).unwrap();
        assert_eq!(release["withdrawn"],1);
        assert!(send(&mut stage,frame()).is_err());
        let committed = || Intent::Read(call("bench/position",json!({"selection":target,"axis":0})));
        assert_eq!(send(&mut stage,committed()).unwrap()["position_m"],0.2);
        let mut source = vec!["0"; snap.schema.outputs.len()];
        source[port] = "0.25";
        let policy = Model::rule(&source.join(","),snap.values.len(),source.len()).unwrap();
        let deployment = Deployment::direct(snap.schema.clone(),policy,20_000_000).unwrap();
        let proof = Preview::run(&deployment,&snap).unwrap();
        store::keep(&root.path().join("geist"),None,&deployment,&proof,"same rail",||false).unwrap();
        preview.args.as_object_mut().unwrap().remove("drive");
        preview.args["installed"] = json!(true);
        let offer = send(&mut stage,Intent::Check(preview.clone())).unwrap();
        let controlled = send(&mut stage,apply(preview,offer["guard"].clone(),"automatic")).unwrap();
        assert_eq!(controlled["outcome"]["comparison"]["samples"],trace["samples"]);
        let keep = call("bench/keep",json!({"candidate":controlled["outcome"]["candidate"]}));
        let approval = send(&mut stage,Intent::Check(keep.clone())).unwrap();
        assert_eq!(approval["review"],true);
        send(&mut stage,apply(keep,approval["guard"].clone(),"accepted")).unwrap();
        assert!(send(&mut stage,committed()).unwrap()["position_m"].as_f64().unwrap()>0.2);
        let undo = call("bench/undo",Value::Null);
        let approval = send(&mut stage,Intent::Check(undo.clone())).unwrap();
        send(&mut stage,apply(undo,approval["guard"].clone(),"undo")).unwrap();
        assert_eq!(send(&mut stage,committed()).unwrap()["position_m"],0.2);
    }
    #[test]
    fn rail_owner_has_no_placement_fallback_or_stale_drive_authority() {
        let _preview = PREVIEW.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use lince_laboratory::geist::control::scene::motion::{Drive, Settings};
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("joint").join("placement");
        std::fs::create_dir_all(&dir).unwrap();
        let mut session = Session {
            owner: Joint::open(&dir).unwrap(),
            controller: control::Host::default(),
        };
        let read = request("bench/position", json!({"selection":"Carriage","axis":0}), Operation::Read);
        let target = json!({"selection":"Carriage","axis":0,"position_m":0.8,"duration_ns":2000000000u64});
        let check = request("bench/target", target.clone(), Operation::Check);
        let pos = perform(&mut session, &dir, &read, &|| false).unwrap();
        assert_eq!(pos["source"], "committed");
        assert_eq!(pos["position_m"], 0.2);
        assert!(pos["drive"].is_null());
        assert!(perform(&mut session, &dir, &check, &|| false).is_err());
        let attach = |s: &mut Session<Joint>| {
            Motor::attach::<Joint>(&mut s.controller, s.owner.model().unwrap(), "Carriage", 0,
                Settings::default(), Drive { axis:0, stiffness:100., damping:20., max_effort:10. },
                20_000_000).unwrap();
        };
        attach(&mut session);
        let old = perform(&mut session, &dir, &check, &|| false).unwrap();
        attach(&mut session);
        let stale = request("bench/target", target.clone(), approve(old["guard"].clone()));
        assert!(perform(&mut session, &dir, &stale, &|| false).is_err());
        let offer = perform(&mut session, &dir, &check, &|| false).unwrap();
        let apply = request("bench/target", target, approve(offer["guard"].clone()));
        let value = perform(&mut session, &dir, &apply, &|| false).unwrap();
        let tracking = &value["outcome"]["tracking"];
        assert_eq!(tracking["requested_m"], 0.8);
        assert!(tracking["error_m"].as_f64().unwrap().abs() < 0.005);
        let after = perform(&mut session, &dir, &read, &|| false).unwrap();
        assert_eq!(after["position_m"], pos["position_m"]);
        session.controller.motor = None;
        assert!(perform(&mut session, &dir, &apply, &|| false).is_err());
    }

    #[test]
    fn replaced_and_blocked_rail_never_falls_back_to_a_placement_edit() {
        let _preview = PREVIEW.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use lince_journal::model::{Edit, ModelStore};
        use lince_laboratory::geist::control::scene::motion::{Drive, Settings};
        use lince_scene::doc::{Pose, relation};
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("joint").join("placement");
        std::fs::create_dir_all(&dir).unwrap();
        let (doc, ids) = relation::arm_mechanism();
        drop(ModelStore::create_dir(&dir, doc.clone()).unwrap());
        let mut session = Session {
            owner: Joint::open(&dir).unwrap(),
            controller: control::Host::default(),
        };
        let target = json!({"selection":"Carriage","axis":0,"position_m":0.8,"duration_ns":2_000_000_000u64});
        let check = request("bench/target", target.clone(), Operation::Check);
        let read = request("bench/position", json!({"selection":"Carriage","axis":0}), Operation::Read);
        let mut settings = Settings::default();
        settings.program.stops_m.insert(0,[0.,0.2]);
        Motor::attach::<Joint>(&mut session.controller, session.owner.model().unwrap(), "Carriage", 0,
            settings, Drive { axis:0, stiffness:100., damping:20., max_effort:10. }, 20_000_000).unwrap();
        let approved = perform(&mut session, &dir, &check, &|| false).unwrap();
        let apply = request("bench/target", target, approve(approved["guard"].clone()));
        let blocked = perform(&mut session, &dir, &apply, &|| false).unwrap();
        let report = &blocked["outcome"]["tracking"];
        assert_eq!(report["requested_m"],0.8);
        assert_eq!(report["position_m"],0.2);
        assert_eq!(report["applied_effort_n"],10.);
        assert!(report["bounded_steps"].as_u64().unwrap() > 0);
        assert_eq!(session.owner.model().unwrap().document(), &doc);
        session.controller.reset();

        // Replace the old distance, key and concentric mates with a single
        // prismatic joint. The occurrence and its current position are the same.
        let mut replacement = relation::relation("Travel", ids.arm, relation::Motion::Prismatic,
            Pose::IDENTITY, relation::rail_frame());
        replacement.value = 0.2;
        replacement.limits = Some(relation::Limits { lower: 0., upper: 1. });
        let ops = relation::edit(&doc, ids.carriage, vec![replacement], None).unwrap();
        let store = session.owner.model().unwrap();
        store.accept(&Edit { request:"Replace rail".into(), actor:None, ops }).unwrap();
        let replaced = store.document().clone();
        let now = perform(&mut session, &dir, &read, &|| false).unwrap();
        assert_eq!(now["rail"]["relation"],"Travel");
        assert_eq!(now["position_m"],0.2);
        assert!(now["drive"].is_null());
        assert!(perform(&mut session, &dir, &apply, &|| false).is_err());
        assert!(perform(&mut session, &dir, &check, &|| false).is_err());
        assert_eq!(session.owner.model().unwrap().document(), &replaced);
        assert!(session.controller.proposal.is_none());
    }

    #[test]
    fn desktop_shares_the_native_candidate_and_rechecks_generation_and_release() {
        let _preview = PREVIEW.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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
        assert_eq!(offered["guard"]["revision"], source["guard"]["revision"]);
        assert!(offered["guard"]["call"].is_string());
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
