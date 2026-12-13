//! Cross the actual household, archive and worker boundaries. A fresh owner
//! process also keeps pool accounting independent of the other test threads.
use super::{
    Branch, CHILD_COMMAND, Cancel, Evidence, InputData, Launcher, Method, ResultKind, Selection,
    Session, Subject, Will, archive, decimal, digest, fixture, run, worker,
};
use lince_laboratory::geist::{
    learning::Study, runtime::VisitTrial, scenarios::Comparison, worker::admission,
};
use std::{env, path::Path, process::Command};

#[test]
fn occupied_room_reopens_during_the_greeting() {
    const STORE: &str = "LINCE_GEIST_TEST_VISIT_ARCHIVE";
    if let Some(path) = env::var_os(STORE) {
        reopen(Path::new(&path));
        return;
    }

    let store = tempfile::tempdir().unwrap();
    let root = {
        let capture = run(Subject::Household(Box::default()));
        let actor = digest(b"occupied room owner");
        let selection = Selection {
            actor,
            parent: None,
            index: 0,
            transaction: archive::transaction(actor, None, &capture, 0).unwrap(),
        };
        let live = &capture.input.subject;
        let proposal = capture.prepare(live, selection).unwrap();
        Branch::open(store.path())
            .unwrap()
            .publish(&proposal, |m| archive::revalidate(m, live))
            .unwrap()
    };
    // Pass only the directory. An empty harness selection must not count
    // as a successful restart, so require the verified generation back.
    let output = Command::new(env::current_exe().unwrap())
        .env(STORE, store.path())
        .args([
            "--exact",
            "occupied_visit::occupied_room_reopens_during_the_greeting",
            "--nocapture",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains(&format!("resumed {root:?}")),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn reopen(store: &Path) {
    let branch = Branch::open(store).unwrap();
    let root = branch.head().unwrap().unwrap();
    let capture = archive::reopen(&branch, root).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let input = &capture.input;
    let task = input.subject.resolve(input.draft.clone()).unwrap();
    let mut session = Session::new(task).unwrap();
    let cancel = Cancel::new().unwrap();
    let mut resumed = capture
        .redispatch(&launcher, &mut session, &cancel)
        .unwrap();
    assert_eq!(
        digest(&serde_json::to_vec(&resumed.report).unwrap()),
        digest(&serde_json::to_vec(&capture.report).unwrap())
    );
    let Evidence::Household(house) = &mut resumed.report.evidence else {
        panic!("lost the furnished room")
    };
    let Subject::Household(study) = &input.subject else {
        panic!("lost the site")
    };
    house.verify_occupancy(study).unwrap();
    let midway = decimal(&fixture()["visit"]["arrivals_ns"][1]);
    let joined = house.timeline.iter().find(|s| s.at_ns == midway).unwrap();
    assert!(joined.actual.delivered && joined.actual.visible && !joined.ordinary.delivered);
    assert_eq!(joined.actual.right, joined.ordinary.right);
    let clock = house
        .clock
        .trace
        .iter()
        .position(|row| row.0 == midway)
        .unwrap();
    assert_eq!(joined.clock_bob_rad, house.clock.trace[clock].2);
    // Keep every pass flag true. Reopening must independently reject
    // substituted measurements, even if their summaries still look valid.
    let original = house.clock.trace[clock];
    house.clock.trace[clock].2 = 0.75;
    assert!(house.verify_occupancy(study).is_err());
    house.clock.trace[clock] = original;
    house.chair.simulated_steps += 1;
    assert!(house.verify_occupancy(study).is_err());
    house.chair.simulated_steps -= 1;
    let first = house.visit.ordinary.visit.samples[0];
    house.visit.ordinary.visit.samples[0].right.angle = 0.2;
    assert!(house.verify_occupancy(study).is_err());
    house.visit.ordinary.visit.samples[0] = first;
    // The worker has finished computing. Hold its result at the owner
    // boundary while the two new trials take the available permits.
    let late = delayed_result(&house.visit);
    let active = admission::preview().unwrap();
    let passive = admission::preview().unwrap();
    let before = admission::pressure();
    assert_eq!(before.active, 2);
    assert!(admission::reconstruction().is_err());
    let training = Subject::Epoch(Study::Swing {
        seed: 7,
        epochs: 1,
        reinforcement: false,
    });
    let draft = training.draft();
    let mut train = Session::new(training.resolve(draft.clone()).unwrap()).unwrap();
    let remaining = train.remaining();
    assert!(worker::dispatch(&launcher, &mut train, training, draft, &cancel).is_err());
    assert_eq!(train.remaining(), remaining);
    assert_eq!(admission::pressure().refused, before.refused + 2);

    compare_branches(&house.visit, late);
    drop((active, passive));
    let idle = admission::pressure();
    assert_eq!(
        (
            idle.active,
            idle.reserved_bytes,
            idle.reserved_cores,
            idle.reserved_tasks
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(branch.head().unwrap(), Some(root));
    println!("resumed {root:?}");
}

fn compare_branches(comparison: &Comparison, deliver: impl FnOnce()) {
    let trace = &comparison.actual.visit;
    let arrivals = &fixture()["visit"]["arrivals_ns"];
    let entry = decimal(&arrivals[0]);
    let midway = decimal(&arrivals[1]);
    let mut active = VisitTrial::with_plan(Will::Welcome, trace.plan.clone()).unwrap();
    active.advance_to(entry - 1_000_000).unwrap();
    assert!(active.trace().log.is_empty());
    let mut passive = VisitTrial::reopen(&active.save().unwrap()).unwrap();
    passive.release();
    active.advance_to(midway).unwrap();
    assert!(active.sample().delivered && !active.sample().firmware);
    assert_eq!(active.trace().override_edges.len(), 5);
    assert_eq!(active.save().unwrap(), comparison.checkpoint);
    deliver();
    active.advance_to(midway).unwrap();
    assert_eq!(active.save().unwrap(), comparison.checkpoint);

    // Release while both permits are occupied and the third pulse is high.
    // The uninterrupted continuation still owns the rest of its sequence.
    let mut unplugged = VisitTrial::reopen(&comparison.checkpoint).unwrap();
    unplugged.release();
    assert!(!unplugged.sample().delivered);
    let stopped = unplugged.finish().unwrap();
    assert_eq!(stopped.visit.override_edges.len(), 5);
    assert_eq!(stopped.visit.driver_rises_ns.last(), Some(&4_000_000_000));

    let actual = active.finish().unwrap();
    let ordinary = passive.finish().unwrap();
    assert_eq!(actual, comparison.actual);
    assert_eq!(ordinary.visit.plan.events, trace.plan.events);
    assert_eq!(ordinary.visit.samples, comparison.ordinary.visit.samples);
    assert_eq!(ordinary.visit.evaluations, 0);
    assert!(ordinary.visit.log.is_empty());
    assert!(ordinary.visit.override_edges.is_empty());
    assert_eq!(trace.first_difference(&ordinary.visit), Some(entry));
    assert_eq!(trace.impulses, 1);
    assert_eq!(trace.override_edges.len(), 8);
    assert_eq!(trace.samples.len(), ordinary.visit.samples.len());
    for (on, off) in trace.samples.iter().zip(&ordinary.visit.samples) {
        assert_eq!((on.at_ns, on.right), (off.at_ns, off.right));
    }
}

fn delayed_result(comparison: &Comparison) -> impl FnOnce() + '_ {
    let subject = Subject::Room {
        will: Will::Welcome,
        plan: comparison.actual.visit.plan.clone(),
    };
    let draft = subject.draft();
    let task = subject.resolve(draft.clone()).unwrap();
    let offer = task.offer();
    let source = offer.base;
    // The room adapter projects an allowlisted plan. An overbroad scene
    // message carrying a private observation is invalid even before dispatch.
    let mut overbroad = serde_json::to_value(&subject).unwrap();
    overbroad["Room"]["plan"]["pool"] = serde_json::json!({"water_level": 1.2});
    assert!(serde_json::from_value::<Subject>(overbroad).is_err());
    assert_eq!(offer.actions.len(), 2);
    for action in &offer.actions {
        assert!(matches!(
            action.resource.as_str(),
            "room/left/hinge" | "room/board/driver"
        ));
    }
    let mut session = Session::new(task.clone()).unwrap();
    let cost = subject.reservation();
    let reserve = move |s: &mut Session| s.reserve(Method::Direct, ResultKind::Binding, cost);
    let ticket = reserve(&mut session).unwrap();
    // Delay delivery of a real, otherwise valid worker answer.
    let request = serde_json::to_vec(&InputData {
        subject,
        draft,
        ticket,
    })
    .unwrap();
    let answer = worker::evaluate(&request, &digest(&request)).unwrap();
    let report = worker::decode(&answer, ticket, offer.base).unwrap();
    assert!(report.feasible);
    assert!(!serde_json::to_string(&report).unwrap().contains("pool"));
    move || {
        session.pause();
        assert!(reserve(&mut session).is_err());
        let trace = &comparison.actual.visit;
        assert_eq!(trace.replay().unwrap().visit.samples, trace.samples);
        session.revise(task).unwrap();
        let reset = reserve(&mut session).unwrap();
        assert_ne!(reset.epoch, ticket.epoch);
        assert!(worker::decode(&answer, reset, source).is_err());
        assert!(session.settle(report.ticket, None).is_err());
        assert!(reserve(&mut session).is_err());
        let selected = Subject::room(Will::Ordinary);
        session
            .revise(selected.resolve(selected.draft()).unwrap())
            .unwrap();
        assert_ne!(session.task(), reset.task);
        assert!(session.settle(reset, None).is_err());
        assert!(session.settle(report.ticket, None).is_err());
    }
}
