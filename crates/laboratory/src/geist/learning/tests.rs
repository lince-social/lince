use super::network::{Network, Schema};
use super::package::{Binding, Prepared};
use super::swing::{Conditions, Observation, Pulse, Split, Start};
use super::*;
use crate::geist::goals::{Constraint, Score, Unit, Verdict};
use crate::geist::runtime::{
    Decision, LimitPolicy, Motion, Pendulum, Policy, Reading, Reason, Rights, SwingClock, Torque,
    Welcome,
};
use std::collections::BTreeSet;

fn observation() -> Observation {
    Observation {
        motion: Motion {
            angle: 0.1,
            rate: 0.2,
        },
        target_rad: 20_f64.to_radians(),
        elapsed_ns: None,
        mask: [true; 3],
    }
}

#[test]
fn reference_closes_the_loop_and_replays_on_the_kernel_clock() {
    for target in swing::TARGETS {
        let run = swing::trial(
            Start::rest(target),
            Conditions::Nominal,
            1_000_000,
            true,
            |o| Ok(swing::teacher(o)),
        )
        .unwrap();
        assert!(run.score.feasible);
        assert_eq!(run.score.steps, 20_000);
        assert_eq!(run.frames.len(), 1_000);
        assert!(!run.frames.iter().all(|f| f.requested == Pulse::Pass));
        assert!(run.frames.iter().any(|f| f.requested == Pulse::Pass));
        let mut clock = SwingClock::new(Pendulum::default(), Motion::default(), 1_000_000).unwrap();
        for frame in &run.frames {
            assert_eq!(clock.now(), frame.at_ns);
            assert_eq!(clock.motion(), frame.observation.motion);
            clock.advance(frame.applied_nm, swing::PERIOD_NS).unwrap();
            assert_eq!(clock.motion(), frame.after);
        }
        let mut fixed = run.frames.iter();
        let replay = swing::trial(
            Start::rest(target),
            Conditions::Nominal,
            500_000,
            false,
            |_| Ok(fixed.next().unwrap().requested),
        )
        .unwrap();
        assert!(replay.score.feasible);
        assert_eq!(replay.score.steps, 40_000);
        let parked = swing::trial(
            Start::rest(target),
            Conditions::Nominal,
            1_000_000,
            false,
            |_| Ok(Pulse::Pass),
        )
        .unwrap();
        assert!(!parked.score.feasible);
        assert!(parked.score.peaks.is_empty());
    }
}

#[test]
fn masks_rejections_and_time_history_do_not_relabel_pass() {
    assert_eq!(
        swing::decode([0., 2., 1.], [true, false, true]),
        Ok(Pulse::Positive)
    );
    assert_eq!(swing::decode([1.; 3], [true; 3]), Ok(Pulse::Pass));
    assert!(swing::decode([1., f32::NAN, 0.], [true; 3]).is_err());
    assert!(swing::decode([1.; 3], [false; 3]).is_err());
    let mut o = observation();
    assert_eq!(o.features()[4..], [1., 1.]);
    o.elapsed_ns = Some(2_500_000_000);
    o.mask = [true, false, false];
    assert_eq!(o.features()[4..], [0.5, 0.]);
    assert_eq!(Schema::AngleRateTarget.parameters(), 1_315);
    let actor = Network::new(Schema::WithAvailability, 7);
    assert_eq!(actor.choose(o).unwrap(), Pulse::Pass);
    assert_eq!(actor.decide(&o, &mut ()).unwrap(), Decision::Pass);
}

#[test]
fn splits_are_disjoint_and_rollout_bootstraps_once_per_segment() {
    let mut seen = BTreeSet::new();
    for (split, count) in [
        (Split::Train, 192),
        (Split::Validation, 48),
        (Split::Final, 48),
    ] {
        let starts = training::starts(split);
        assert_eq!(starts.len(), count);
        for start in starts {
            assert!(seen.insert((start.motion.angle.to_bits(), start.motion.rate.to_bits())));
        }
    }
    let actor = Network::new(Schema::AngleRateTarget, 17);
    let (rows, _) =
        training::rollout(&actor, &[0.0, 0.0, 0.0, 0.0, 0.25], 19, Start::rest(10), 27).unwrap();
    let last = rows.last().unwrap();
    assert!(last.horizon ^ last.failure);
    assert!((last.advantage - (last.reward - last.value)).abs() < 1e-5);
    for r in rows
        .iter()
        .filter(|r| r.segment_end && !r.failure && !r.horizon)
    {
        assert!((r.advantage - (r.reward + 0.99 * 0.25 - r.value)).abs() < 1e-5);
    }
    assert!(
        rows.iter()
            .all(|r| r.version == 19 && r.mask[r.chosen as usize] && r.old_log_p.is_finite())
    );
}

#[test]
fn forecast_and_policy_training_validate_the_original_clock_and_delayed_reading() {
    let start = training::starts(Split::Train)[0];
    let capture = swing::trial(start, Conditions::Delayed, 1_000_000, true, |_| {
        Ok(Pulse::Pass)
    }).unwrap();
    let revision = [3; 32];
    assert!(predict::from_swing(&capture, revision).is_ok());
    let reject = |episode: swing::Episode| {
        assert!(predict::from_swing(&episode, revision).is_err());
        let policy = Network::new(Schema::AngleRateTarget, 7);
        assert!(training::fine_tune(policy, &[episode], 7, 1, || false).is_err());
    };
    let mut changed = capture.clone();
    changed.frames[1].observation.motion = changed.frames[1].before;
    reject(changed);
    let mut changed = capture.clone();
    let prior = changed.frames[1].before.rate;
    changed.frames[1].before.rate = prior.next_up();
    assert_eq!(prior as f32, prior.next_up() as f32);
    reject(changed);
    let mut changed = capture;
    changed.frames.last_mut().unwrap().after.angle = f64::NAN;
    reject(changed);
}

#[test]
fn demonstration_can_be_corrected_without_training_on_evaluation_data() {
    let start = training::starts(Split::Train)[0];
    let demo = swing::trial(start, Conditions::Nominal, 1_000_000, true, |o| {
        Ok(swing::teacher(o))
    })
    .unwrap();
    let actions: Vec<_> = demo.frames.iter().map(|f| f.requested).collect();
    let mut record = swing::record(start, &actions).unwrap();
    assert!(swing::record(start, &actions[..100]).is_err());
    record.frames[0].accepted = false;
    let actor = Network::new(Schema::AngleRateTarget, 7);
    let (fit, histogram) =
        training::fine_tune(actor.clone(), &[record.clone()], 7, 1, || false).unwrap();
    assert_eq!(histogram.iter().sum::<u32>(), 999);
    assert_ne!(
        actor.scores(observation().features()),
        fit.scores(observation().features())
    );
    record.start.split = Split::Final;
    assert!(training::fine_tune(actor, &[record], 7, 1, || false).is_err());
}

#[test]
fn karma_proof_and_synchronous_arithmetic_agree_when_reopened_offline() {
    let rule = karma::Controller::new(1.6, 0.4, true).unwrap();
    let bytes = package::export_rule(rule.rule()).unwrap();
    assert!(package::is_wind(&bytes));
    let rule = package::offline_rule(&bytes).unwrap();
    assert_eq!(rule.torque(0.1, 0.2, Some(0.05)), Some(-0.29));
    assert_eq!(rule.torque(0.0, 0.0, None), None);
    assert_eq!(rule.torque(0.0, 0.0, Some(f64::NAN)), None);
    assert_eq!(rule.torque(1.0, 0.0, Some(0.0)), Some(-0.5));
    assert_eq!(rule.torque(-1.0, 0.0, Some(0.0)), Some(0.5));
    for d in [-0.500001, -0.5, -0.499999, 0., 0.499999, 0.5, 0.500001] {
        assert_eq!(
            rule.torque(0., 0., Some(d)),
            rule.evaluate(0., 0., Some(d), true).unwrap()
        );
    }
    let mut sample = karma::Sample {
        motion: Motion::default(),
        wind_nm: Some(0.),
        active: true,
        age_ns: 0,
    };
    assert_eq!(
        rule.decide(&sample, &mut ()).unwrap(),
        Decision::Apply(Torque(0.0))
    );
    sample.age_ns = 20_000_000;
    assert_eq!(rule.decide(&sample, &mut ()).unwrap(), Decision::Pass);
    let without = karma::Controller::new(1.6, 0.4, false).unwrap();
    assert_eq!(without.torque(0.1, 0.2, None), Some(-0.24));
}

#[test]
fn fit_gains_preserves_sign_and_can_refuse_a_bad_grammar() {
    let mut examples =
        [(0.1, 0.0), (0.0, 0.2), (-0.1, 0.1), (0.5, 0.3)].map(|(theta, omega)| karma::Example {
            theta,
            omega,
            wind_nm: Some(0.05),
            teacher_nm: Some((-1.6_f64 * theta - 0.4 * omega - 0.05).clamp(-0.5, 0.5)),
        });
    let (rule, _) = karma::distill(&examples, true, 1e-6).unwrap().unwrap();
    assert_eq!(rule.rule().k_nm_per_rad, 1.6);
    assert_eq!(rule.rule().c_nm_s_per_rad, 0.4);
    examples[3].teacher_nm = None;
    assert!(karma::distill(&examples, true, 1e-6).unwrap().is_none());
}

#[test]
fn hysteresis_is_signed_symmetric_and_ignores_cooldown() {
    for sign in [-1.0, 1.0] {
        let mut brace = karma::Brace::default();
        assert!(!brace.update(0, sign * 0.02).unwrap());
        assert!(brace.update(20_000_000, sign * 0.02).unwrap());
        assert!(brace.update(30_000_000, 0.0).unwrap());
        assert!(!brace.update(130_000_000, 0.0).unwrap());
        assert!(!brace.update(180_000_000, sign * 0.02).unwrap());
        assert!(brace.update(0, 0.0).is_err());
    }
}

#[test]
fn internal_export_is_independent_of_training_state() {
    for schema in [Schema::AngleRateTarget, Schema::WithAvailability] {
        let network = Network::new(schema, 7);
        let mut bytes = package::export_network(&network, 7, false, 1).unwrap();
        let restored = Prepared::open(&bytes).unwrap();
        assert_eq!(
            restored.choose(observation()),
            network.choose(observation())
        );
        bytes[10] ^= 1;
        assert!(Prepared::open(&bytes).is_err());
    }
}

#[test]
fn categorical_onnx_export_preserves_native_scores_and_masked_choices() {
    for schema in [Schema::AngleRateTarget,Schema::WithAvailability] {
        let actor=Network::new(schema,33);
        let frozen=package::export_network(&actor,33,false,1).unwrap();
        let (manifest,payload)=package::export_onnx(&frozen).unwrap();
        let shift=manifest.output_name.strip_prefix("decision_logits_div_2_pow_")
            .unwrap().parse::<i32>().unwrap();
        assert!(shift>0);
        for vector in &manifest.vectors {
            let scaled=vector.logits;
            assert!(scaled.iter().all(|score|score.abs()<=1.));
            let raw=actor.scores(vector.observation.features()).unwrap();
            assert_eq!(scaled.map(|score|score*2_f32.powi(shift)),raw);
            assert_eq!(vector.choice,swing::decode(raw,vector.observation.mask).unwrap());
        }
        let mut damaged=manifest.clone();
        damaged.vectors[1].logits[0]+=2e-6;
        assert!(package::import(damaged,payload.clone()).is_err());
        let transfer=package::import(manifest,payload).unwrap();
        let original=Prepared::open(&frozen).unwrap();
        let imported=Prepared::open(transfer.artifact.as_deref().unwrap()).unwrap();
        for i in -32..=32 {
            let mut o=observation();
            o.motion.rate=f64::from(i)*0.01;
            o.mask=[true,i>=0,i<=0];
            assert_eq!(imported.choose(o).unwrap(),original.choose(o).unwrap());
        }
    }
}

#[test]
fn imported_graph_is_validated_and_attachments_cannot_exchange_tickets() {
    let (mut manifest, payload) = package::affine_example();
    manifest.period_ns = 50_000_000;
    let observed = manifest.vectors[0].observation;
    let report = run(Study::Import { manifest, payload }, || false).unwrap();
    let prepared = Prepared::open(report.artifact.as_ref().unwrap()).unwrap();
    assert_eq!(prepared.choose(observed), Ok(Pulse::Negative));
    let binding = Binding {
        grant: 4,
        step_ns: 5_000_000,
        ..Binding::default()
    };
    assert_eq!(prepared.compatibility(binding).unwrap().hold_steps, 10);
    assert!(
        prepared
            .compatibility(Binding {
                has_angle: false,
                ..binding
            })
            .is_err()
    );
    assert!(
        prepared
            .compatibility(Binding {
                step_ns: 6_000_000,
                ..binding
            })
            .is_err()
    );
    let mut a = prepared.attach(binding).unwrap();
    let mut b = prepared.attach(binding).unwrap();
    assert!(a.sample(0, [true; 3]).is_err());
    a.activate(4, true).unwrap();
    b.activate(4, true).unwrap();
    let x = a.sample(0, [true; 3]).unwrap().unwrap();
    let y = b.sample(0, [true; 3]).unwrap().unwrap();
    assert!(a.resolve(y, 0, 4, Some(observed)).is_err());
    assert_eq!(
        a.resolve(x, 0, 4, Some(observed)).unwrap(),
        (Decision::Apply(Torque(-0.5)), 50_000_000)
    );
    for i in 1..10 {
        assert!(a.sample(i * 5_000_000, [true; 3]).unwrap().is_none());
    }
    assert!(a.sample(50_000_000, [true; 3]).unwrap().is_some());
    assert!(b.resolve(y, 1, 4, Some(observed)).is_err());
    assert_eq!(a.release(), Decision::Release);
    assert!(a.resolve(x, 0, 4, Some(observed)).is_err());
}

#[test]
fn import_refuses_unsupported_operations_and_bad_shapes_before_runtime() {
    use prost::Message;
    use tract_onnx::pb::ModelProto;
    for bad_op in [true, false] {
        let (mut manifest, bytes) = package::affine_example();
        let mut model = ModelProto::decode(bytes.as_slice()).unwrap();
        let graph = model.graph.as_mut().unwrap();
        if bad_op {
            graph.node[0].op_type = "NotSupported".into();
        } else {
            graph.initializer[0].dims = vec![3, 2];
        }
        let payload = model.encode_to_vec();
        manifest.payload_bytes = payload.len();
        manifest.digest = crate::geist::digest(&payload);
        assert!(run(Study::Import { manifest, payload }, || false).is_err());
    }
}

#[test]
fn clockwise_angles_wrap_at_the_half_open_boundary() {
    use std::f64::consts::{FRAC_PI_2, PI};
    for (q, angle) in [(0., -180.), (PI, 0.), (FRAC_PI_2, 90.), (-FRAC_PI_2, -90.)] {
        assert_eq!(package::model_angle_deg(q), Some(angle));
    }
    assert_eq!(package::model_angle_deg(f64::INFINITY), None);
}

#[test]
fn particle_sequences_use_the_actual_input_and_check_revision_boundaries() {
    let (mut rows, receipts) = predict::particle(1, 0.01, LimitPolicy::Saturate).unwrap();
    assert!(receipts.iter().any(|r| r.reason == Reason::Saturated));
    let transitions = predict::transitions(&rows, 100_000_000).unwrap();
    assert!(transitions.iter().all(|r| r.action[0].abs() <= 0.01));
    assert!(
        transitions
            .windows(2)
            .all(|pair| pair[0].next_observation == pair[1].observation)
    );
    rows[4].revision[0] ^= 1;
    assert!(predict::transitions(&rows, 100_000_000).is_err());
    let (rows, receipts) = predict::particle(1, 0.01, LimitPolicy::Refuse).unwrap();
    assert_eq!(rows[0].actual, 0.0);
    assert_eq!(receipts[0].reason, Reason::Range);
    let report = run(Study::Forecast { updates: 2 }, || false).unwrap();
    assert_eq!(report.evidence["held_probe"].as_array().unwrap().len(), 8);
    assert_eq!(report.evidence["owner_mse"][7], 0.0);
    use crate::geist::control::forecast::journal::Journal;
    for (split,range) in [("training",0..16),("validation",24..32),("held",16..24)] {
        let log:Journal=serde_json::from_value(report.evidence["recordings"][split].clone()).unwrap();
        assert_eq!(log.episodes.iter().map(|e|e.id).collect::<Vec<_>>(),range.collect::<Vec<u64>>());
        assert!(log.episodes.iter().all(|e|e.boundaries.len()==17 && e.intervals.len()==16));
        let rows=log.compile().unwrap().rows;
        assert_eq!(rows.len(),16*log.episodes.len());
        if split=="held" {
            for (row,reported) in rows.iter().take(8).zip(report.evidence["actions"].as_array().unwrap()) {
                assert_eq!(row.applied[0] as f32,reported[0].as_f64().unwrap() as f32);
            }
        }
    }
}

#[test]
fn the_editor_can_reuse_clamped_or_refused_particle_journals_without_relabeling() {
    use crate::geist::control::forecast::Source;
    for (mode,source,reason) in [
        (LimitPolicy::Saturate,Source::Applied,"Saturated"),
        (LimitPolicy::Refuse,Source::Refused,"Range"),
    ] {
        let mut journal=predict::particle_journal(1..2,0.01,mode,&||false).unwrap();
        let (captured,_)=predict::particle(1,0.01,mode).unwrap();
        let data=journal.compile().unwrap();
        assert_eq!(journal.episodes[0].branch,1);
        assert_eq!(journal.episodes[0].reset,1);
        assert_eq!(journal.episodes[0].intervals[0].segments[0].annotation,reason);
        assert_eq!(data.rows[0].source,source);
        assert!(data.rows[0].proposed.as_ref().unwrap()[0]>0.01);
        for (row,measured) in data.rows.iter().zip(captured) {
            assert_eq!(row.applied,[f64::from(measured.actual)]);
            assert_eq!(row.before,measured.before.map(f64::from));
            assert_eq!(row.after,measured.after.map(f64::from));
            assert_eq!(row.receipts.len(),1);
        }
        journal.episodes[0].boundaries[3].at.ns+=1;
        assert!(journal.compile().is_err());
    }
}

#[test]
fn bell_refuses_neighbor_contact_and_preserves_deadline() {
    let plans = predict::plans();
    assert_eq!(plans.len(), 19);
    let mut success = false;
    let mut contact = false;
    for &plan in &plans {
        let score = predict::simulate(predict::Bell::default(), plan).unwrap();
        if score.contact {
            contact = true;
            assert!(!score.feasible());
        }
        success |= score.feasible();
    }
    assert!(success && contact);
    let late = predict::Bell {
        tick: 99,
        ..Default::default()
    };
    let delayed = plans.iter().find(|p| p.pushes[1] != 0).unwrap();
    assert!(predict::simulate(late, *delayed).is_err());
    let done = predict::Bell {
        strikes: 1,
        first_strike_ms: Some(30),
        ..late
    };
    assert!(predict::simulate(done, plans[0]).unwrap().feasible());
}

#[test]
fn feedback_keeps_a_contradiction_and_rechecks_the_physical_constraint() {
    use feedback::{Candidate, Comparisons, Judge, Preference};
    let candidate = |id, verdict| Candidate {
        policy: [id; 32],
        clip: [id; 32],
        start_and_disturbances: [4; 32],
        duration_ns: 100,
        score: Score {
            task: [1; 32],
            checks: vec![Constraint {
                name: "peak".into(),
                source: "hinge".into(),
                unit: Unit::Radian,
                worst: Some(0.1),
                at_ns: 100,
                verdict,
            }],
            objectives: [0.; 5],
        },
    };
    let first = candidate(2, Verdict::Pass);
    let second = candidate(3, Verdict::Fail);
    let mut queue = Comparisons::new([1; 32], [4; 32], 7, 2, 50);
    let pair = queue.present(&first, &second, false).unwrap();
    let choice = if pair.clips[0] == second.clip {
        Preference::Left
    } else {
        Preference::Right
    };
    let judge = Judge::Model {
        model: [2; 32],
        prompt: [3; 32],
        cost_micros: 50,
    };
    assert!(
        queue
            .answer(pair.request, judge, choice)
            .unwrap()
            .infeasible_choice
    );
    let other = queue.present(&first, &second, false).unwrap();
    assert_ne!(pair.clips[0], other.clips[0]);
    assert_eq!(
        queue
            .answer(other.request, Judge::Human, choice)
            .unwrap()
            .contradicts,
        Some(pair.request)
    );
    let ranking = queue.rank(&[first, second]);
    assert_eq!(ranking.len(), 1);
    assert_eq!(ranking[0].0, [2; 32]);

    let mut first = candidate(2, Verdict::Pass);
    let mut second = candidate(3, Verdict::Pass);
    let mut human = Comparisons::new([1; 32], [4; 32], 7, 3, 0);
    let train = human.present(&first, &second, false).unwrap();
    human
        .answer(train.request, Judge::Human, Preference::Left)
        .unwrap();
    assert!(human.present(&first, &second, true).is_err());
    let fitted = human.rank(&[first.clone(), second.clone()]);
    first.start_and_disturbances = [8; 32];
    second.start_and_disturbances = [8; 32];
    let held = human.present(&first, &second, true).unwrap();
    human
        .answer(held.request, Judge::Human, Preference::Right)
        .unwrap();
    let cases = [first, second];
    assert_eq!(human.rank(&cases), fitted);
    let (count, error) = human.held_out_error(&cases).unwrap();
    assert_eq!(count, 1);
    assert!((0.0..=1.0).contains(&error));

    let train_pair = feedback::Match {
        first: 0,
        second: 1,
        evaluation_only: false,
    };
    let mut study = feedback::Study {
        task: [1; 32],
        rubric: [4; 32],
        seed: 7,
        budget: 2,
        cost_micros: 0,
        candidates: vec![candidate(2, Verdict::Pass), candidate(3, Verdict::Pass)],
        votes: vec![],
        next: Some(train_pair),
    };
    let shown = study.clone().run(|| false).unwrap().next.unwrap();
    study.votes.push(feedback::Vote {
        pair: train_pair,
        viewed: shown,
        judge: Judge::Human,
        preference: Preference::Left,
    });
    let next = study.clone().run(|| false).unwrap();
    assert_eq!(next.next.unwrap().clips[1], shown.clips[0]);
    assert_eq!(next.ranking, fitted);
    study.votes[0].viewed.clips.swap(0, 1);
    assert!(study.run(|| false).is_err());
}

#[test]
fn local_and_delegated_greetings_match_and_parent_cancellation_wins() {
    let offer = skills::Offer {
        target: 5,
        rights: Rights::READ.with(Rights::PUSH),
        revision: 1,
        until_ns: 100,
    };
    let mut queue = skills::Calls::new(4);
    let message = br#"{"skill":"welcome","target":5,"version":1}"#;
    let parent = queue.invoke(None, offer, message, 0).unwrap();
    assert!(queue.invoke(Some(parent.id), offer, message, 1).is_err());
    let child = queue
        .invoke(
            Some(parent.id),
            offer,
            br#"{"skill":"wait","target":5,"version":1}"#,
            2,
        )
        .unwrap();
    queue.cancel(parent.id);
    assert!(queue.complete(child.id, offer, 3).is_err());
    let call = queue.invoke(None, offer, message, 4).unwrap();
    let skill = queue.complete(call.id, offer, 5).unwrap();
    let reading = Reading {
        entered: true,
        at_ns: 5,
        last_push_ns: None,
    };
    assert_eq!(skill.welcome(reading), Welcome.decide(&reading, &mut ()));
    assert!(queue.invoke(None, offer, b"free text", 6).is_err());
}

#[test]
fn saturated_skill_queue_retires_the_whole_chain_without_refunding_its_budget() {
    let offer = skills::Offer {
        target: 5,
        rights: Rights::READ.with(Rights::PUSH).with(Rights::TORQUE).with(Rights::LIFT),
        revision: 1,
        until_ns: 100,
    };
    // Four nested requests, sixty independent requests, then exactly four
    // more admissions. Refused requests must not spend the shared budget.
    let mut queue = skills::Calls::new(68);
    let welcome = br#"{"skill":"welcome","target":5,"version":1}"#;
    let follow = br#"{"skill":"follow","target":5,"version":1}"#;
    let brace = br#"{"skill":"brace","target":5,"version":1}"#;
    let hover = br#"{"skill":"hover","target":5,"version":1,"height_m":1}"#;
    let wait = br#"{"skill":"wait","target":5,"version":1}"#;
    let parent = queue.invoke(None, offer, welcome, 0).unwrap();
    let child = queue.invoke(Some(parent.id), offer, follow, 1).unwrap();
    let third = queue.invoke(Some(child.id), offer, brace, 2).unwrap();
    let fourth = queue.invoke(Some(third.id), offer, hover, 3).unwrap();
    // A fifth distinct skill has enough rights and time, but exceeds depth.
    assert!(queue.invoke(Some(fourth.id), offer, wait, 4).is_err());
    let other = queue.invoke(None, offer, wait, 5).unwrap();
    for _ in 1..60 {
        queue.invoke(None, offer, wait, 5).unwrap();
    }
    assert!(queue.invoke(None, offer, wait, 6).is_err());
    queue.cancel(parent.id);
    for old in [parent, child, third, fourth] {
        assert!(queue.complete(old.id, offer, 7).is_err());
    }
    for _ in 0..4 {
        queue.invoke(None, offer, wait, 8).unwrap();
    }
    let unrelated = queue.complete(other.id, offer, 9).unwrap();
    assert_eq!(unrelated.receipt().id, other.id);
    // One slot is now free. Cancellation freed space, never spent work.
    assert!(queue.invoke(None, offer, wait, 10).is_err());
}

#[test]
fn performance_harness_exercises_all_scales_without_timing_assertions() {
    use performance::{Schedule, batches, stop_latency};
    let model = Network::new(Schema::AngleRateTarget, 7);
    let bytes = package::export_network(&model, 7, false, 1).unwrap();
    let prepared = Prepared::open(&bytes).unwrap();
    let schedule = Schedule {
        samples: 2,
        warmup: 1,
        repetitions: 2,
        wall_paced: false,
    };
    let reports = batches(&prepared, schedule, || None, || false).unwrap();
    assert_eq!(reports.len(), 12);
    for (index, pair) in reports.chunks_exact(2).enumerate() {
        let instances = [1, 10, 100][index / 2];
        assert!(pair.iter().all(|r| r.instances == instances && r.repetition as usize == index % 2));
        assert_ne!(pair[0].enabled, pair[1].enabled);
        assert_eq!(pair[1].refusals, 0);
        assert_eq!(pair[1].allocation_count, None);
    }
    for task in [
        Study::Swing {
            seed: 7,
            epochs: 1,
            reinforcement: false,
        },
        Study::Bell,
    ] {
        let cancellation = stop_latency(task, std::time::Duration::ZERO).unwrap();
        assert!(cancellation.acknowledgement_ns.is_some());
    }
}

#[test]
fn reversed_output_preserves_model_ties_and_local_grants() {
    use prost::Message;
    use tract_onnx::pb::ModelProto;
    let (mut manifest, bytes) = package::affine_example();
    let mut model = ModelProto::decode(bytes.as_slice()).unwrap();
    model.graph.as_mut().unwrap().initializer[0].float_data = vec![0., 1., 1., 0., 0., 0.];
    let payload = model.encode_to_vec();
    manifest.clockwise_torque = true;
    manifest.digest = crate::geist::digest(&payload);
    manifest.payload_bytes = payload.len();
    for vector in &mut manifest.vectors {
        let x = vector.features[0];
        vector.logits = [0., x, x];
        vector.choice = if x > 0. { Pulse::Negative } else { Pulse::Pass };
    }
    manifest.vectors[0].observation.mask = [true, false, true];
    let mut o = manifest.vectors[0].observation;
    let report = run(Study::Import { manifest, payload }, || false).unwrap();
    let model = Prepared::open(report.artifact.as_deref().unwrap()).unwrap();
    assert_eq!(model.choose(o), Ok(Pulse::Positive));
    o.mask = [true; 3];
    assert_eq!(model.choose(o), Ok(Pulse::Positive));
    o.mask = [true, true, false];
    assert_eq!(model.choose(o), Ok(Pulse::Negative));
    o.mask = [true, false, false];
    assert_eq!(model.choose(o), Ok(Pulse::Pass));
}

#[test]
fn delayed_replies_cannot_turn_back_time_or_move_the_decision_clock() {
    let (mut manifest, payload) = package::affine_example();
    let observed = manifest.vectors[0].observation;
    manifest.period_ns = 50_000_000;
    manifest.max_latency_ns = 10_000_000;
    let report = run(Study::Import { manifest, payload }, || false).unwrap();
    let prepared = Prepared::open(report.artifact.as_deref().unwrap()).unwrap();
    let mut live = prepared
        .attach(Binding {
            step_ns: 5_000_000,
            grant: 19,
            ..Binding::default()
        })
        .unwrap();
    live.activate(19, true).unwrap();
    let first = live.sample(0, [true; 3]).unwrap().unwrap();
    assert!(live.sample(5_000_000, [true; 3]).unwrap().is_none());
    assert!(live.resolve(first, 0, 19, Some(observed)).is_err());
    assert!(live.sample(55_000_000, [true; 3]).unwrap().is_none());
    let next = live.sample(100_000_000, [true; 3]).unwrap().unwrap();
    assert_eq!(
        live.resolve(next, 105_000_000, 19, Some(observed)).unwrap(),
        (Decision::Apply(Torque(-0.5)), 45_000_000)
    );
    let missing = live.sample(150_000_000, [true; 3]).unwrap().unwrap();
    assert_eq!(
        live.resolve(missing, 150_000_000, 19, None).unwrap(),
        (Decision::Pass, 0)
    );
}

#[test]
fn a_child_reply_still_depends_on_its_parent_and_its_own_deadline() {
    use crate::geist::runtime::{Board, Command};
    use skills::{Calls, Offer, Senses};
    let mut queue = Calls::new(8);
    let offer = Offer {
        target: 1,
        rights: Rights::READ.with(Rights::LIFT).with(Rights::TORQUE),
        revision: 9,
        until_ns: 60_000_000,
    };
    let parent = queue
        .invoke(
            None,
            offer,
            br#"{"skill":"follow","target":1,"version":1}"#,
            0,
        )
        .unwrap();
    let child = queue
        .invoke(
            Some(parent.id),
            offer,
            br#"{"skill":"wait","target":1,"version":1}"#,
            1,
        )
        .unwrap();
    let completed = queue.complete(child.id, offer, 2).unwrap();
    queue.cancel(parent.id);
    assert!(completed.propose(3, Senses::None).is_err());

    let hover = br#"{"skill":"hover","target":1,"version":1,"height_m":1.0}"#;
    let board = Board {
        mass_kg: 0.2,
        height_m: 1.0,
        speed_m_s: 0.0,
    };
    let proposal = |q: &mut Calls, board| {
        let trigger = q.invoke(None, offer, hover, 3).unwrap();
        q.complete(trigger.id, offer, 4)
            .unwrap()
            .propose(5, Senses::Board(board))
    };
    assert_eq!(
        proposal(&mut queue, board).unwrap(),
        Decision::Apply(Command::Lift {
            newtons: board.hover(1.0),
            duration_ns: swing::PERIOD_NS
        })
    );
    assert!(
        proposal(
            &mut queue,
            Board {
                mass_kg: 1.,
                ..board
            }
        )
        .is_err()
    );
    let short = queue.invoke(None, offer, hover, 6).unwrap();
    let response = queue
        .complete(
            short.id,
            Offer {
                until_ns: 100,
                ..offer
            },
            7,
        )
        .unwrap();
    assert!(response.propose(8, Senses::Board(board)).is_err());
    let follow = queue
        .invoke(
            None,
            offer,
            br#"{"skill":"follow","target":1,"version":1}"#,
            9,
        )
        .unwrap();
    let paired = Senses::Pair {
        controlled: Motion::default(),
        observed: Motion::default(),
    };
    assert_eq!(
        queue
            .complete(follow.id, offer, 10)
            .unwrap()
            .propose(10, paired)
            .unwrap(),
        Decision::Pass
    );
}

#[test]
fn final_comparisons_are_matched_and_disjoint_from_earlier_trials() {
    let mut occupied = BTreeSet::new();
    for split in [Split::Train, Split::Validation, Split::Stress, Split::Final] {
        for s in training::starts(split) {
            assert!(occupied.insert((s.motion.angle.to_bits(), s.motion.rate.to_bits())));
        }
    }
    for n in 1..=20 {
        let cases = training::final_starts(n).unwrap();
        assert_eq!(cases.len(), 48);
        for s in cases {
            assert_eq!(s.split, Split::Final);
            assert_ne!(s.motion, Motion::default());
            assert!(occupied.insert((s.motion.angle.to_bits(), s.motion.rate.to_bits())));
            // All earlier published starts are multiples of a quarter grid step.
            for x in [
                (s.motion.angle.to_degrees() + 5.) / 10.,
                (s.motion.rate + 0.1) / 0.2,
            ] {
                assert!(((x * 16_777_216.).fract() - 0.125).abs() < 1e-7);
            }
        }
    }
    for reinforcement in [false, true] {
        let trainer = training::Trainer::new(7, 20, reinforcement).unwrap();
        assert_eq!(trainer.reservation_steps(true), 4_800_000);
        assert_eq!(
            trainer.reservation_steps(false),
            training::reservation_steps(20, reinforcement, false)
        );
        assert!(trainer.reservation_steps(false) <= 103_000_000);
        let paused = trainer.run(&|| true).unwrap().checkpoint.unwrap();
        let mut damaged: serde_json::Value = serde_json::from_slice(&paused).unwrap();
        damaged["state"]["seed"] = 27.into();
        assert!(training::Trainer::resume(&serde_json::to_vec(&damaged).unwrap()).is_err());
    }
}

#[test]
fn shared_owner_reports_passive_checked_and_prepared_traces_without_wall_claims() {
    let bytes = package::export_network(&Network::new(Schema::AngleRateTarget,27),27,false,0).unwrap();
    let schedule = performance::Schedule { warmup: 2, samples: 4, repetitions: 1, wall_paced: false };
    let reports = performance::owner_batches(&bytes,schedule,||None,||false).unwrap();
    assert_eq!(reports.len(),12);
    for count in [1,10,100] {
        let active = reports.iter().filter(|r| r.roles == count && r.route != performance::Path::Passive)
            .collect::<Vec<_>>();
        assert_eq!(active.len(),3);
        assert!(active.iter().all(|r| r.trace == active[0].trace && r.allocations.is_none()
            && r.skipped == 0 && r.duplicate == 0 && !r.wall_paced));
        let phases = performance::owner_lifecycle(&bytes, count, || 0).unwrap();
        for state in [phases.activated, phases.prepared_replacement, phases.replaced] {
            assert_eq!(state.deadlines, count);
            assert!(state.held_outputs > 0);
        }
        for state in [phases.released, phases.retired] {
            assert_eq!((state.deadlines, state.held_outputs), (0, 0));
        }
    }
    assert!(performance::owner_batches(&bytes,schedule,||None,||true).is_err());
}
