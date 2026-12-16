//! Use the public owner API and the actual registered child. None of these
//! examples needs a user profile, a document in the workspace, or a provider.
use lince_kernel::{Activity, Master, devices};
use lince_laboratory::geist::control::{
    Binding, Channel, Command, Controller, Decision, Decode, Deployment, Feature, Mode,
    Observation, Reply, Response, Router, Schema, Sense,
    model::Model,
    ports::{self, Address, Grant, Ports},
    project::{self, Method, Package, Project},
    store::{self, Snapshot},
    train::{Config, Example},
    trial::World,
    worker::{self, Import, ResultData, Task},
};
use lince_worker::{CHILD_COMMAND, Cancel, Launcher};
use std::sync::Arc;

// Isolate pressure and release measurements from the other child tests.
static WORKER: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Owner {
    schema: Schema,
    reading: Option<f64>,
    applied: Option<f64>,
    releases: usize,
    deny: bool,
}
impl Owner {
    fn new(name: &str) -> Self {
        Self {
            schema: Schema {
                identity: name.into(),
                revision: 19,
                inputs: vec![Channel::real("sensor", "m", -10., 10.)],
                outputs: vec![Channel::real("setpoint", "m", -10., 10.)],
            },
            reading: Some(0.25),
            applied: None,
            releases: 0,
            deny: false,
        }
    }
}
impl Feature for Owner {
    fn schema(&self) -> Result<Schema, String> {
        Ok(self.schema.clone())
    }
    fn identity(&self) -> Option<&str> {
        Some(&self.schema.identity)
    }
    fn stamp(&self) -> Option<u64> {
        Some(self.schema.revision)
    }
    fn read(&self, i: usize) -> Option<f64> {
        if i == 0 { self.reading } else { None }
    }
    fn apply(&mut self, writes: &[Command]) -> Result<(), String> {
        let [command] = writes else {
            return Err("expected one proposal".into());
        };
        if command.port != 0 || self.deny || !self.schema.outputs[0].accepts(command.value) {
            return Err("owner refused".into());
        }
        self.applied = Some(command.value);
        Ok(())
    }
    fn release(&mut self) -> Result<(), String> {
        self.applied = None;
        self.releases += 1;
        Ok(())
    }
}

#[test]
fn rejection_rolls_back_memory_and_release_respects_ownership() {
    let mut f = Owner::new("stage A");
    let mut other = Owner::new("stage B");
    let rule = Model::rule("m0 = m0 + x0; m0", 1, 1).unwrap();
    let mut d = Deployment::direct(f.schema.clone(), rule, 10).unwrap();
    d.binding.hold_ns = 25;
    let mut c = Controller::new(&d, &f, Mode::Live).unwrap();
    assert_eq!(c.tick(&mut f, 0).unwrap(), Decision::Applied);
    assert_eq!(c.tick(&mut f, 8).unwrap(), Decision::Waiting);
    f.deny = true;
    assert!(c.tick(&mut f, 10).is_err());
    assert!(c.commands().is_empty());
    assert_eq!(f.applied, Some(0.25));
    assert!(c.tick(&mut other, 20).is_err());
    assert!(c.release(&mut other).is_err());
    assert_eq!(other.releases, 0);
    f.deny = false;
    c.tick(&mut f, 20).unwrap();
    assert_eq!(f.applied, Some(0.5));
    f.schema.revision += 1;
    assert!(c.tick(&mut f, 30).is_err());
    assert!(f.applied.is_none());
    assert_eq!(f.releases, 1);
    assert!(c.tick(&mut f, 31).is_err());
}

#[test]
fn delayed_external_responses_obey_the_same_grants_and_finite_holds() {
    let mut f = Owner::new("remote");
    let mut b = Binding::direct(&f.schema, 10);
    b.hold_ns = 15;
    b.actions[0].min = -1.;
    b.actions[0].max = 1.;
    b.senses[0] = Sense {
        source: Observation::Optional {
            port: 0,
            fallback: 2.,
        },
        scale: 2.,
        offset: -1.,
        wrap: None,
    };
    b.senses.push(Sense {
        source: Observation::Available(0),
        ..Sense::port(0)
    });
    f.reading = None;
    let mut r = Router::new(f.schema.clone(), b, &f, Mode::Live).unwrap();
    let request = r.request(&mut f, 0, [1; 32]).unwrap().unwrap();
    assert_eq!(request.input, vec![3., 0.]);
    let yes = Reply {
        ticket: request.ticket,
        action: Response::Values(vec![0.]),
    };
    assert_eq!(r.reply(&mut f, 1, yes.clone()).unwrap(), Decision::Applied);
    assert_eq!(f.applied, Some(0.));
    assert!(r.reply(&mut f, 2, yes).is_err());
    let next = r.request(&mut f, 10, [1; 32]).unwrap().unwrap();
    assert_eq!(
        r.reply(
            &mut f,
            11,
            Reply {
                ticket: next.ticket,
                action: Response::Pass
            }
        )
        .unwrap(),
        Decision::Pass
    );
    assert_eq!(f.applied, Some(0.));
    assert_eq!(r.next_deadline(), 16);
    assert!(r.request(&mut f, 16, [1; 32]).unwrap().is_none());
    assert_eq!(f.applied, None);
    let last = r.request(&mut f, 20, [1; 32]).unwrap().unwrap();
    assert!(
        r.reply(
            &mut f,
            30,
            Reply {
                ticket: last.ticket,
                action: Response::Values(vec![0.5])
            }
        )
        .is_err()
    );
    let last = r.request(&mut f, 30, [1; 32]).unwrap().unwrap();
    assert!(
        r.reply(
            &mut f,
            31,
            Reply {
                ticket: last.ticket,
                action: Response::Values(vec![2.])
            }
        )
        .is_err()
    );
    assert_eq!(f.applied, None);
}

#[test]
fn categorical_demonstrations_round_trip_and_a_gate_cannot_steal_a_class() {
    let s = Schema {
        identity: "selector".into(),
        revision: 1,
        inputs: vec![Channel::boolean("ready")],
        outputs: vec![Channel::boolean("toggle"), Channel::integer("mode", 0, 2)],
    };
    let mut b = Binding::bounded(&s, 20);
    b.outputs = 4;
    b.actions[1].decode = Decode::ArgMax(3);
    assert_eq!(b.targets(&s, &[1., 2.]).unwrap(), vec![1., 0., 0., 1.]);
    b.gate = Some(3);
    assert!(b.validate(&s).is_err());
    b.gate = None;
    b.actions.push(b.actions[0].clone());
    assert!(b.validate(&s).is_err());
}

fn counter(master: &mut Master, name: &str) -> (Address, Address) {
    let mut activity = Activity::new(name, 32);
    let node = activity
        .add("device", 1, Arc::new(devices::counter().unwrap()))
        .unwrap();
    let input = activity
        .expose(activity.end(node, "count").unwrap(), "advance")
        .unwrap();
    let output = activity
        .expose(activity.end(node, "value").unwrap(), "value")
        .unwrap();
    let id = master.add(Box::new(activity));
    assert_eq!(ports::discover(master, id).unwrap().len(), 2);
    (Address(id, input), Address(id, output))
}

#[test]
fn one_binding_drives_two_existing_kernel_domains_without_duplicate_events() {
    let mut master = Master::new();
    let (a, read_a) = counter(&mut master, "first");
    let (b, read_b) = counter(&mut master, "second");
    let grants = [a, b]
        .map(|address| Grant {
            address,
            min: 0.,
            max: 1.,
            ordinary: None,
        })
        .to_vec();
    let mut ports = Ports::new(&mut master, "bench", 42, vec![read_a, read_b], grants).unwrap();
    let schema = ports.schema().unwrap();
    let binding = project::mapping(&schema, "0,1", "0,1", 10, 10, true, true).unwrap();
    let rule = Model::rule("1, 1, if(x0 < 2, 1, 0)", 2, 3).unwrap();
    let d = Deployment {
        schema,
        binding,
        model: rule,
    };
    let mut c = Controller::new(&d, &ports, Mode::Live).unwrap();
    let mut trace = Vec::new();
    ports
        .drive(&mut c, 30, 4, |t, d, _| trace.push((t, d)))
        .unwrap();
    assert_eq!(
        trace,
        vec![
            (0, Decision::Applied),
            (10, Decision::Applied),
            (20, Decision::Pass),
            (30, Decision::Pass)
        ]
    );
    c.release(&mut ports).unwrap();
    assert_eq!((ports.read(0), ports.read(1)), (Some(2.), Some(2.)));
}

#[test]
fn installation_is_atomic_per_feature_and_separate_from_training_data() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path();
    let mut head = None;
    let mut installed = Vec::new();
    for id in ["camera", "focus"] {
        let f = Owner::new(id);
        let snap = Snapshot::capture(&f).unwrap();
        store::capture(dir, &snap.schema, &[0.25], Some(&[0.75]), 7).unwrap();
        let mut p = Project::new(World::Selection(snap.clone())).unwrap();
        let mapped = store::recording(dir).unwrap().mapped(p.binding()).unwrap();
        assert_eq!(mapped[0].target, vec![0.75]);
        p.set_rows(mapped).unwrap();
        p.install(Model::rule("x0 * 3", 1, 1).unwrap(), "threefold".into())
            .unwrap();
        let d = p.deployment().unwrap();
        let preview = p.preview().unwrap();
        assert_eq!(preview.commands[0].value, 0.75);
        let exported = Package::export(&p, &preview).unwrap();
        let package = Package::open(&exported).unwrap();
        assert_eq!(package.example, preview);
        let text = std::str::from_utf8(&exported).unwrap();
        assert!(!text.contains("\"episode\""));
        assert!(store::keep(dir, head, &d, &preview, "", || true).is_err());
        assert_eq!(store::head(dir).unwrap(), head);
        head = Some(store::keep(dir, head, &d, &preview, "", || false).unwrap());
        assert!(store::keep(dir, None, &d, &preview, "", || false).is_err());
        installed.push((snap, d.digest().unwrap()));
    }
    for (s, id) in &installed {
        assert_eq!(
            store::load_for(dir, &s.schema).unwrap().digest().unwrap(),
            *id
        );
    }
    store::undo(dir, head.unwrap()).unwrap();
    assert!(store::load_for(dir, &installed[1].0.schema).is_err());
    assert_eq!(store::load(dir).unwrap().digest().unwrap(), installed[0].1);
    store::offer(dir, &installed[0].0).unwrap();
    assert_eq!(store::recording(dir).unwrap().rows.len(), 1);
}

#[test]
fn registered_worker_learns_restarts_exports_and_replays_on_the_same_mapping() {
    let _worker = WORKER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let dispatch = |task| worker::dispatch(&launcher, task, &Cancel::new().unwrap()).unwrap();
    let mut p = Project::new(World::default()).unwrap();
    p.assign(Config {
        epochs: 2,
        hidden: vec![4],
        episodes: 3,
        population: 2,
        ..Default::default()
    })
    .unwrap();
    let teacher = Model::rule("-x0 - 0.3*x1", 2, 1).unwrap();
    let task = Task::Record {
        problem: p.problem.clone(),
        teacher,
        episodes: 3,
        seed: 5,
    };
    let ResultData::Rows(rows) = dispatch(task).result else {
        panic!("teacher capture")
    };
    p.set_rows(rows).unwrap();
    let method = Method::Demonstrations;
    for resume in [false, true] {
        let task = Task::Fit(Box::new(p.fit(method, 1, resume, false).unwrap()));
        let answer = dispatch(task);
        let ResultData::Training(report) = answer.result else {
            panic!("model report")
        };
        assert_eq!(report.complete, resume);
        p.accept(method, *report, answer.source, answer.enforcement)
            .unwrap();
        p = Project::open(&p.save().unwrap()).unwrap();
    }
    let model = p.model().unwrap();
    let text = String::from_utf8(model.bytes().unwrap()).unwrap();
    let ResultData::Policy {
        model: imported, ..
    } = dispatch(Task::Import(Import::Portable(text))).result
    else {
        panic!("import")
    };
    let compare = |m| {
        let ResultData::Comparison(c) = dispatch(Task::Compare(p.problem.clone(), m)).result else {
            panic!("rollout")
        };
        c
    };
    assert_eq!(compare(model.clone()), compare(imported));
    let ResultData::Assessment(score) = dispatch(Task::Evaluate {
        model: model.clone(),
        rows: p.rows.clone(),
        config: p.config.clone(),
    })
    .result
    else {
        panic!("assessment")
    };
    assert!(score.validation.is_some() && score.test.is_some());
    let c = Cancel::new().unwrap();
    c.cancel();
    assert!(worker::dispatch(&launcher, Task::Verify(model.clone()), &c).is_err());
}

#[test]
fn assignment_and_episode_identity_survive_itinerary_changes() {
    let mut p = Project::new(World::hover()).unwrap();
    let examples = vec![Example {
        episode: 1,
        input: vec![0., 0.],
        target: vec![1.962],
    }];
    p.set_rows(examples.clone()).unwrap();
    let b = project::mapping(
        &p.snapshot().unwrap().schema,
        "height,speed",
        "force",
        20_000_000,
        20_000_000,
        false,
        false,
    )
    .unwrap();
    p.rebind(b).unwrap();
    assert_eq!(p.rows, examples);
    p.rebind(
        project::mapping(
            &p.snapshot().unwrap().schema,
            "1,0",
            "0",
            20_000_000,
            20_000_000,
            false,
            false,
        )
        .unwrap(),
    )
    .unwrap();
    assert!(p.rows.is_empty());
}

#[test]
fn an_installed_controller_can_be_profiled_forked_and_replaced_at_an_owner_boundary() {
    use lince_laboratory::geist::control::{Policy, profile};
    let scratch = tempfile::tempdir().unwrap();
    let mut f = Owner::new("rail");
    let snap = Snapshot::capture(&f).unwrap();
    let mut p = Project::new(World::Selection(snap.clone())).unwrap();
    p.install(
        Model::rule("m0 = m0 + x0; m0", 1, 1).unwrap(),
        "integral".into(),
    )
    .unwrap();
    let d = p.deployment().unwrap();
    let proof = p.preview().unwrap();
    store::keep(scratch.path(), None, &d, &proof, &p.notes, || false).unwrap();
    let measured = profile::measure(&d, &snap, 5, || false).unwrap();
    assert!(measured.median_ns <= measured.p95_ns && measured.p95_ns <= measured.p99_ns);
    assert!(measured.p99_ns <= measured.worst_ns);
    assert_eq!(measured.batches.len(), 2);
    assert!(
        measured
            .batches
            .iter()
            .all(|b| b.p99_ns.is_some() && b.refused.is_none())
    );
    assert_eq!(f.applied, None);
    let owner: &mut dyn Feature = &mut f;
    let mut c = Policy::installed(scratch.path(), owner, Mode::Live, "").unwrap();
    c.tick(owner, 0, || false).unwrap();
    let Policy::Local(local) = &c else {
        panic!("no service was requested")
    };
    let mut view = snap.clone();
    let mut fork = local.fork(&view, Mode::Shadow).unwrap();
    fork.tick(&mut view, 0).unwrap();
    assert_eq!(fork.output(), &[0.25]);
    let mut replacement = d.clone();
    replacement.model = Model::rule("0", 1, 1).unwrap();
    replacement.schema.revision += 1;
    assert!(c.replace(&replacement, owner, Mode::Live, "").is_err());
    c.tick(owner, d.binding.period_ns, || false).unwrap();
    assert_eq!(c.commands()[0].value, 0.5);
    replacement.schema.revision -= 1;
    c.replace(&replacement, owner, Mode::Live, "").unwrap();
    assert_eq!(f.applied, None);
    c.tick(&mut f, 2 * d.binding.period_ns, || false).unwrap();
    assert_eq!(f.applied, Some(0.));
    c.release(&mut f).unwrap();
    assert_eq!(f.applied, None);
}

#[test]
fn service_and_local_controllers_share_reversible_per_feature_history() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let a = Snapshot::capture(&Owner::new("focus")).unwrap();
    let b = Snapshot::capture(&Owner::new("exposure")).unwrap();
    let proof =
        store::ServicePreview::run(&a, &Binding::direct(&a.schema, 100), Response::Pass).unwrap();
    let first = store::keep_service(root, None, &proof, || false).unwrap();
    let keep = |snapshot: &Snapshot, head| {
        let d = Deployment::direct(
            snapshot.schema.clone(),
            Model::rule("x0", 1, 1).unwrap(),
            100,
        )
        .unwrap();
        let p = store::Preview::run(&d, snapshot).unwrap();
        store::keep(root, Some(head), &d, &p, "local", || false).unwrap()
    };
    let second = keep(&b, first);
    assert!(matches!(
        store::attached(root, &a.schema).unwrap(),
        store::Installed::Service(_)
    ));
    let third = keep(&a, second);
    assert!(store::load_for(root, &a.schema).is_ok());
    assert!(store::load_for(root, &b.schema).is_ok());
    let restored = store::undo(root, third).unwrap();
    assert!(matches!(
        store::attached(root, &a.schema).unwrap(),
        store::Installed::Service(_)
    ));
    let fourth = store::keep_service(root, Some(restored), &proof, || false).unwrap();
    assert_eq!(store::head(root).unwrap(), Some(fourth));
    assert!(store::load_for(root, &b.schema).is_ok());
}

#[test]
fn read_only_and_payloadless_recordings_produce_inert_training_inputs() {
    use lince_laboratory::geist::control::jobs;
    let mut snap = Snapshot::capture(&Owner::new("Only an event")).unwrap();
    snap.schema.inputs.clear();
    snap.schema.outputs.clear();
    snap.values.clear();
    let p = jobs::starter(
        snap,
        1_000_000,
        vec![Example {
            episode: 2,
            input: vec![],
            target: vec![1., 0.],
        }],
    )
    .unwrap();
    assert_eq!(p.rows[0].input, [1.]);
    assert!(p.binding().actions.is_empty());
    assert_eq!(p.binding().outputs, 2);
}

#[test]
fn measured_forecast_reopens_with_the_same_fixed_inputs_in_candidate_world_and_export() {
    use lince_laboratory::geist::control::{
        forecast::{Capture, Report},
        jobs::{self, Lifetime, Operation, Queue},
        train::Split,
    };
    let _worker = WORKER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let root = scratch.path().join("private observations");
    let cancel = Cancel::new().unwrap();
    let call = |op| Queue::open(&root).unwrap().execute(op, &launcher, &cancel, None);
    let mut project = Project::new(World::hover()).unwrap();
    project.problem.goal.horizon = 8;
    project.problem.goal.jitter = 0.025;
    let config = Config {
        epochs: 2,
        hidden: vec![],
        splits: (1..=8).map(|episode| (episode, match episode {
            1..=4 => Split::Train,
            5..=6 => Split::Validation,
            _ => Split::Test,
        })).collect(),
        ..Config::default()
    };
    let draft = call(Operation::CaptureForecast {
        capture: Box::new(Capture {
            problem: project.problem.clone(),
            teacher: Some(Model::rule("2", 2, 1).unwrap()),
            episodes: 8,
            seed: 1,
        }),
        config: Box::new(config),
        method: jobs::Method::Demonstrations,
        lifetime: Lifetime::View,
    }).unwrap();
    let id = draft["id"].as_str().unwrap().to_owned();
    let active = call(Operation::Start { id: id.clone() }).unwrap();
    assert_eq!(active["status"], "Running");
    let queue = Queue::open(&root).unwrap();
    assert!(queue.candidate(&id, &launcher, &cancel).is_err());
    assert!(call(Operation::Export { id: id.clone() }).is_err());
    let complete = call(Operation::Step { id: id.clone() }).unwrap();
    assert_eq!(complete["status"], "Completed");
    let sealed = queue.project(&id).unwrap();
    assert!(sealed.session.is_some());
    let report: Report = serde_json::from_value(call(Operation::Forecast {
        id: id.clone(), horizon: 4, event: None, plan: None,
    }).unwrap()).unwrap();
    assert_eq!(report.invariant_inputs, [2]);
    assert_eq!(report.horizons[3].test.as_ref().unwrap().rmse[2], 0.);

    // Candidate resolution, the learned world, Offer and Export must all
    // agree with the model evaluated by the confined forecasting worker.
    let candidate = queue.candidate(&id, &launcher, &cancel).unwrap();
    assert!(candidate.session.is_none() && candidate.binding().actions.is_empty());
    let executable = candidate.deployment().unwrap();
    let model_digest = |model: &Model| *blake3::hash(&serde_json::to_vec(model).unwrap()).as_bytes();
    assert_eq!(model_digest(&executable.model), report.model);
    assert_ne!(model_digest(sealed.model().unwrap()), report.model);
    let world = call(Operation::TrainInForecast {
        id: id.clone(), project: Box::new(project), method: jobs::Method::Reward,
        lifetime: Lifetime::View, events: vec![],
    }).unwrap();
    let child = queue.project(world["id"].as_str().unwrap()).unwrap();
    let World::Prediction { transition, .. } = child.problem.world else {
        panic!("Expected the learned transition to back the private world")
    };
    assert_eq!(model_digest(&transition), report.model);
    let offered = call(Operation::Offer { id: id.clone() }).unwrap();
    assert_eq!(offered["deployment"], serde_json::to_value(&executable).unwrap());
    let exported = call(Operation::Export { id: id.clone() }).unwrap();
    let package = Package::open(&serde_json::to_vec(&exported).unwrap()).unwrap();
    assert_eq!(package.deployment.digest().unwrap(), executable.digest().unwrap());
    let answer = worker::dispatch(&launcher, Task::Infer {
        model: package.deployment.model,
        input: vec![0., 0., 1.25, 2.],
        state: vec![],
    }, &cancel).unwrap();
    let ResultData::Inference { output, .. } = answer.result else { panic!("Missing prediction") };
    assert_eq!(output[2], 1.25);
    let reopened = Queue::open(&root).unwrap().project(&id).unwrap();
    assert!(reopened.session.is_some());
    assert_eq!(model_digest(reopened.model().unwrap()), model_digest(sealed.model().unwrap()));
}

#[test]
fn queue_keeps_durable_progress_and_reopens_a_trainable_binding() {
    use lince_laboratory::geist::control::jobs::{self, Lifetime, Operation, Queue};
    let _worker = WORKER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let root = scratch.path().join("private jobs");
    let call = |op| {
        Queue::open(&root)
            .unwrap()
            .execute(op, &launcher, &Cancel::new().unwrap(), None)
    };
    let snap = Snapshot::capture(&Owner::new("A separate feature")).unwrap();
    let examples: Vec<_> = (0..8)
        .map(|episode| Example {
            episode,
            input: vec![episode as f64 * 0.1],
            target: vec![0.25],
        })
        .collect();
    for method in [
        jobs::Method::Demonstrations,
        jobs::Method::Rule,
        jobs::Method::Sequence { frames: 3 },
    ] {
        let mut p = jobs::starter(snap.clone(), 1_000_000, examples.clone()).unwrap();
        p.assign(Config {
            hidden: vec![3],
            epochs: 2,
            ..Config::default()
        })
        .unwrap();
        let draft = call(Operation::Create {
            project: Box::new(p),
            method,
            lifetime: Lifetime::View,
        })
        .unwrap();
        let id = draft["id"].as_str().unwrap().to_string();
        assert!(call(Operation::Step { id: id.clone() }).is_err());
        let initial = call(Operation::Estimate { id: id.clone() }).unwrap();
        assert!(initial["block_cost"].as_u64().unwrap() > 0);
        assert_eq!(initial["completed"], 0);
        let queued = call(Operation::Enqueue { id: id.clone() }).unwrap();
        let started = call(Operation::Start { id: id.clone() }).unwrap();
        assert_eq!(started["status"], "Running", "{started}");
        assert_eq!(started["epoch"], 1);
        let paused = call(Operation::Close { id: id.clone() }).unwrap();
        assert_eq!(paused["status"], "Paused");
        let branch = call(Operation::Fork {
            id: id.clone(),
            config: None,
        })
        .unwrap();
        assert_eq!(branch["status"], "Paused");
        assert_eq!(branch["checkpoint"], paused["checkpoint"]);
        let branch_id = branch["id"].as_str().unwrap().to_owned();
        let completed = call(Operation::Resume { id: id.clone() }).unwrap();
        assert_eq!(completed["status"], "Completed", "{completed}");
        let final_cost = call(Operation::Estimate { id: id.clone() }).unwrap();
        assert_eq!(final_cost["block_cost"], 0);
        assert_eq!(final_cost["completed"], 2);
        assert_eq!(final_cost["units"], initial["units"]);
        let events = call(Operation::Inspect {
            id: id.clone(),
            after: queued["cursor"].as_u64().unwrap(),
        })
        .unwrap();
        assert_eq!(events["events"][0]["status"], "Running");
        assert_eq!(events["cursor"], completed["cursor"]);
        assert!(call(Operation::Resume { id: id.clone() }).is_err());
        let export = call(Operation::Export { id: id.clone() }).unwrap();
        Package::open(&serde_json::to_vec(&export).unwrap()).unwrap();
        let fork = call(Operation::Fork {
            id: id.clone(),
            config: None,
        })
        .unwrap();
        let other = fork["id"].as_str().unwrap().to_owned();
        assert_ne!(id, other);
        assert_eq!(
            call(Operation::Cancel { id: other.clone() }).unwrap()["status"],
            "Cancelled"
        );
        assert!(call(Operation::Start { id: other }).is_err());
        let queue = Queue::open(&root).unwrap();
        let model = queue.project(&id).unwrap().model().unwrap().clone();
        let answer = worker::dispatch(
            &launcher,
            Task::Infer {
                model,
                input: vec![0.5],
                state: vec![],
            },
            &Cancel::new().unwrap(),
        )
        .unwrap();
        let ResultData::Inference { output, .. } = answer.result else {
            panic!("inference")
        };
        assert!(output[0].is_finite());
        call(Operation::Delete { id: id.clone() }).unwrap();
        assert!(queue.project(&id).is_err());
        let resumed = call(Operation::Resume {
            id: branch_id.clone(),
        })
        .unwrap();
        assert_eq!(resumed["status"], "Completed");
        assert_eq!(
            call(Operation::Export { id: branch_id }).unwrap()["deployment"],
            export["deployment"]
        );
    }
    assert!(
        call(Operation::Inspect {
            id: "../invalid".into(),
            after: 0
        })
        .is_err()
    );
}

#[test]
fn pressure_refuses_before_dispatch_but_cannot_block_cancellation_or_inspection() {
    use lince_laboratory::geist::{
        control::jobs::{self, Lifetime, Operation, Queue},
        worker::admission,
    };
    let _worker = WORKER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let queue = Queue::open(&scratch.path().join("pool")).unwrap();
    let cancel = Cancel::new().unwrap();
    let call = |op| queue.execute(op, &launcher, &cancel, None);
    let project = Project::new(World::default()).unwrap();
    let state = call(Operation::Create {
        project: Box::new(project),
        method: jobs::Method::Reward,
        lifetime: Lifetime::View,
    })
    .unwrap();
    let id = state["id"].as_str().unwrap().to_owned();
    let queued = call(Operation::Enqueue { id: id.clone() }).unwrap();
    let first = admission::preview().unwrap();
    let second = admission::preview().unwrap();
    let full = admission::pressure();
    assert_eq!(full.active, 2);
    assert_eq!(full.reserved_cores, full.core_capacity);
    assert_eq!(full.reserved_bytes, full.memory_capacity);
    assert!(admission::reconstruction().is_err());
    assert!(
        call(Operation::Start { id: id.clone() })
            .unwrap_err()
            .contains("pool is full")
    );
    let after = call(Operation::Inspect {
        id: id.clone(),
        after: 0,
    })
    .unwrap();
    assert_eq!(
        after["cursor"], queued["cursor"],
        "a refused dispatch must not claim an epoch"
    );
    assert_eq!(after["pool"]["active"], 2);
    assert_eq!(
        call(Operation::Cancel { id }).unwrap()["status"],
        "Cancelled"
    );
    assert!(admission::pressure().refused >= full.refused + 2);
    drop(first);
    let answer = worker::dispatch(
        &launcher,
        Task::Infer {
            model: Model::rule("x0*2", 1, 1).unwrap(),
            input: vec![3.],
            state: vec![],
        },
        &cancel,
    )
    .unwrap();
    assert_eq!(answer.usage.reserved_cores, 1);
    assert!(answer.usage.input_bytes > 0);
    assert!(matches!(answer.result,ResultData::Inference{output,..} if output==[6.]));
    assert_eq!(admission::pressure().active, 1);
    drop(second);
    let reconstruction = admission::reconstruction().unwrap();
    assert!(admission::preview().is_err());
    cancel.cancel();
    assert!(
        worker::dispatch(
            &launcher,
            Task::Verify(Model::rule("x0", 1, 1).unwrap()),
            &cancel
        )
        .err()
        .is_some_and(|s| s.contains("Cancelled"))
    );
    drop(reconstruction);
    let idle = admission::pressure();
    assert_eq!(
        (
            idle.active,
            idle.reserved_bytes,
            idle.reserved_tasks,
            idle.reserved_cores
        ),
        (0, 0, 0, 0)
    );
}
