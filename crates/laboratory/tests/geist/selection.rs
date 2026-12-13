//! Same authored occurrence and same checked experiment on both entry paths.
use super::*;
use lince_laboratory::geist::{
    goals::Edit,
    learning::skills::{Calls, Offer, Senses},
    runtime::{Command, Decision, Freedom as Grant, Hinge, Pendulum, Reading},
};
use lince_scene::doc::{Occurrence, arm_mechanism};

#[test]
fn passive_and_corrective_episodes_reopen_and_share_the_held_out_swing_exam() {
    use lince_laboratory::geist::learning::{
        network::{Network, Schema},
        package::{self, Prepared},
        swing::{self, Conditions, Pulse, Split},
        training,
    };
    let train = training::starts(Split::Train);
    let passive = swing::trial(train[0], Conditions::Nominal, 1_000_000, true, |_| {
        Ok(Pulse::Pass)
    })
    .unwrap();
    let corrective = swing::trial(train[1], Conditions::Nominal, 1_000_000, true, |obs| {
        Ok(swing::teacher(obs))
    })
    .unwrap();
    let seed = 7;
    let start = Network::new(Schema::AngleRateTarget, seed);
    let (inert, counts) = training::fine_tune(start, &[passive], seed, 1, || false).unwrap();
    assert_eq!(counts, [1_000, 0, 0]);
    let before = package::export_network(&inert, seed, false, 1).unwrap();
    let (learned, counts) = training::fine_tune(inert, &[corrective], seed, 1, || false).unwrap();
    assert_eq!(counts.iter().sum::<u32>(), 1_000);
    assert!(counts[0] > 0 && counts[1] + counts[2] > 0);
    let after = package::export_network(&learned, seed, false, 1).unwrap();
    let first = Prepared::open(&before).unwrap();
    let second = Prepared::open(&after).unwrap();
    let exam = training::starts(Split::Stress)[0];
    assert!(train.iter().all(|s| s.motion != exam.motion));
    let mut passive_outcomes = Vec::new();
    for condition in [
        Conditions::Nominal,
        Conditions::Delayed,
        Conditions::Heavy,
        Conditions::Gust,
    ] {
        let reference = swing::trial(exam, condition, 1_000_000, true, |obs| {
            Ok(swing::teacher(obs))
        })
        .unwrap();
        let baseline = swing::trial(exam, condition, 1_000_000, true, |_| Ok(Pulse::Pass)).unwrap();
        assert_eq!(reference.start.motion, baseline.start.motion);
        assert_eq!(baseline.score.active_ms, 0);
        assert_eq!(baseline.score.steps, 20_000);
        for (policy, compare_weights) in [(&first, false), (&second, true)] {
            let result = swing::trial(exam, condition, 1_000_000, true, |obs| {
                policy.choose(obs).map_err(String::from)
            })
            .unwrap();
            assert_eq!(result.start.motion, reference.start.motion);
            assert_eq!(result.score.decisions as usize, result.frames.len());
            assert!(result.score.terminal_failure || result.score.steps == baseline.score.steps);
            if matches!(condition, Conditions::Delayed) {
                assert_eq!(result.frames[1].observation.motion, result.frames[0].before);
            }
            if compare_weights {
                for frame in &result.frames {
                    assert_eq!(learned.choose(frame.observation).unwrap(), frame.requested);
                }
            }
        }
        passive_outcomes.push(baseline);
    }
    let nominal = &passive_outcomes[0].frames;
    let heavy = &passive_outcomes[2].frames;
    let gust = &passive_outcomes[3].frames;
    assert_ne!(nominal[0].after, heavy[0].after);
    let arrival = 13_500_000_000u64 / swing::PERIOD_NS;
    assert_eq!(
        nominal[arrival as usize].before,
        gust[arrival as usize].before
    );
    assert_ne!(
        nominal[arrival as usize].after,
        gust[arrival as usize].after
    );
}

#[test]
fn narrow_a_running_redesign_before_the_worker_delivers_then_cancel_the_replacement() {
    let subject = Subject::Wind;
    let original = subject.draft();
    assert_eq!(original.freedom, Freedom::AllOffered);
    let all = subject.resolve(original.clone()).unwrap();
    let source = all.offer().base;
    let mut session = Session::new(all.clone()).unwrap();
    let cost = subject.cost(&all).unwrap();
    let old = session
        .reserve(Method::Search, ResultKind::Comparison, cost)
        .unwrap();
    let request = serde_json::to_vec(&InputData {
        subject: subject.clone(),
        draft: original.clone(),
        ticket: old,
    })
    .unwrap();
    let answer = worker::evaluate(&request, &digest(&request)).unwrap();
    let report = worker::decode(&answer, old, source).unwrap();
    let Evidence::Wind(candidates) = &report.evidence else {
        panic!("Expected wind candidates")
    };
    assert!(
        candidates
            .candidates
            .iter()
            .any(|c| c.mode == wind::Mode::Open)
    );

    let torque = all
        .offer()
        .actions
        .iter()
        .filter(|a| a.action == Action::Torque)
        .cloned()
        .collect();
    let edit = Edit::Restrict(Freedom::Only(torque));
    let mut manual = original.clone();
    manual.edit(edit.clone());
    let scripted = original
        .from_fiote(&serde_json::to_vec(&[edit]).unwrap())
        .unwrap();
    let revised = subject.resolve(manual).unwrap();
    assert_eq!(
        revised.id().unwrap(),
        subject.resolve(scripted).unwrap().id().unwrap()
    );
    assert_ne!(old.task, revised.id().unwrap());
    for operation in &all.offer().actions {
        assert_eq!(
            revised.allowed(operation, all.offer()),
            operation.action == Action::Torque
        );
    }
    session.revise(revised.clone()).unwrap();
    assert_eq!(
        session.remaining().steps,
        original.budget.steps - cost.steps
    );
    let next = session
        .reserve(
            Method::Search,
            ResultKind::Comparison,
            subject.cost(&revised).unwrap(),
        )
        .unwrap();
    let held = session.remaining();
    assert_ne!(next.epoch, old.epoch);
    assert!(worker::decode(&answer, next, source).is_err());
    assert!(session.settle(report.ticket, None).is_err());
    assert_eq!(session.remaining(), held);
    assert_eq!(session.task(), revised.id().unwrap());
    session.cancel();
    assert!(session.settle(next, None).is_err());
    assert!(session.resume(revised.offer()).is_err());
    assert!(
        session
            .reserve(Method::Search, ResultKind::Comparison, cost)
            .is_err()
    );
}

#[test]
fn selecting_welcome_locally_or_by_a_scripted_skill_preserves_the_same_hinge_trajectory() {
    let (doc, ids) = arm_mechanism();
    let original = doc.clone();
    let target = Occurrence::top(ids.arm);
    let bind = || {
        Hinge::bind(
            &doc,
            &target,
            "Shoulder",
            Pendulum::default(),
            Grant::Torque,
            1,
        )
        .unwrap()
    };
    let mut local = bind();
    let mut delegated = bind();
    for hinge in [&mut local, &mut delegated] {
        let manual = Command::Torque {
            nm: 0.1,
            duration_ns: 20_000_000,
        };
        assert!(
            hinge
                .act(&doc, 1, Decision::Apply(manual))
                .unwrap()
                .accepted
        );
        hinge.advance(10_000_000).unwrap();
        let before = hinge.preview();
        assert_eq!(before.torque_nm, Some(0.1));
        hinge.switch(&doc, 2, Grant::Impulse).unwrap();
        assert_eq!(hinge.preview().motion, before.motion);
        assert!(hinge.preview().torque_nm.is_none());
    }
    let mut calls = Calls::new(4);
    let grant = Offer {
        target: 5,
        revision: 2,
        rights: Grant::Impulse.rights(),
        until_ns: 10_000_000_000,
    };
    let provider = br#"{"skill":"welcome","target":5,"version":1}"#;
    let mut pushes = 0;
    // The skill proposes a command. The original owner validates the
    // target, grant, physical bounds, cooldown and actual applied impulse.
    for (delay, entered) in [(20, true), (100, true), (1_000, false), (4_000, true)] {
        for hinge in [&mut local, &mut delegated] {
            hinge.advance(delay * 1_000_000_u64).unwrap();
        }
        let direct = local.welcome(&doc, 2, entered).unwrap();
        let preview = delegated.preview();
        let now = preview.at_ns;
        let invocation = calls.invoke(None, grant, provider, now).unwrap();
        let command = calls
            .complete(invocation.id, grant, now)
            .unwrap()
            .propose(
                now,
                Senses::Visit(Reading {
                    entered,
                    at_ns: now,
                    last_push_ns: preview.last_push_ns,
                }),
            )
            .unwrap();
        assert!(calls.complete(invocation.id, grant, now).is_err());
        let remote = delegated.act(&doc, 2, command).unwrap();
        assert_eq!(direct.decision, remote.decision);
        assert_eq!(direct.applied, remote.applied);
        assert_eq!(direct.reason, remote.reason);
        assert_eq!(direct.measured, remote.measured);
        assert_eq!(delegated.preview(), local.preview());
        pushes += usize::from(matches!(remote.applied, Some(Command::Impulse(_))));
    }
    assert_eq!(pushes, 2);
    assert_eq!(local.pose(&doc).unwrap(), delegated.pose(&doc).unwrap());
    for hinge in [&mut local, &mut delegated] {
        hinge.switch(&doc, 3, Grant::Torque).unwrap();
        assert!(hinge.act(&doc, 3, Decision::Release).is_ok());
        hinge.release();
    }
    assert_eq!(doc, original);
}
