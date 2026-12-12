use super::*;
use crate::geist::control::train;
use std::cell::Cell;

fn prediction(text: &str) -> Problem {
    let schema = Schema {
        identity: "counter".into(),
        revision: 1,
        inputs: vec![Channel::real("position", "m", -100., 100.)],
        outputs: vec![Channel::real("stride", "m", -1., 1.)],
    };
    let binding = Binding::bounded(&schema, 20_000_000);
    Problem {
        binding,
        world: World::Prediction {
            start: Snapshot {
                schema,
                values: vec![Some(0.)],
            },
            ordinary: vec![0.25],
            transition: Model::rule(text, 2, 1).unwrap(),
        },
        goal: Objective {
            horizon: 3,
            jitter: 0.,
            ..Objective::default()
        },
    }
}

fn constant(x: f64) -> Model {
    Model::dense(vec![1, 1], vec![vec![0.]], vec![vec![x]]).unwrap()
}

#[test]
fn paired_trials_find_a_change_between_display_samples() {
    use crate::geist::control::worker::{Data, Pair};
    let mut p = prediction("x0+x1");
    p.goal.horizon = 512;
    let pair = Pair {
        data: Data::Simulation(Box::new(p)),
        config: Config::default(),
        left: constant(0.),
        right: Model::rule("m0=m0+1; if(m0==4,1,0)", 1, 1).unwrap(),
    };
    let report = pair.run(|| false).unwrap();
    let frame = report.first_action.unwrap();
    assert_eq!(frame.at_ns, Some(60_000_000));
    assert_eq!(frame.action, Some([vec![0.], vec![1.]]));
}

#[test]
fn learned_world_uses_a_separate_stateful_objective_for_policy_and_ordinary_trials() {
    let mut problem = prediction("x0+x1");
    // x0 before, x1 effective, x2 after, x3 clock, x4 terminal.
    let score = Model::rule("m0=m0+x1; abs(x2-x0-x1), x4==0 || m0<=1", 5, 2).unwrap();
    problem.goal.measure = Some(Box::new(score));
    let run = || {
        rollout(
            &problem,
            &constant(0.5),
            None,
            true,
            |_, _, _| Ok(()),
            || false,
        )
        .unwrap()
    };
    let first = run();
    assert_eq!(first.violations, 1);
    assert_eq!(first.first_violation_ns, Some(60_000_000));
    assert_eq!(first.ordinary_violations, 0);
    assert!(first.score < -1.);
    assert_eq!(first, run());
    problem.goal.measure = Some(Box::new(Model::rule("2,1", 5, 2).unwrap()));
    assert!(
        rollout(
            &problem,
            &constant(0.5),
            None,
            true,
            |_, _, _| Ok(()),
            || false
        )
        .is_err()
    );
}

#[test]
fn capture_records_pass_hold_expiry_saturation_and_actual_next_state() {
    let mut problem = prediction("m0 = m0 + 1; x0 + x1 + m0");
    problem.binding.hold_ns = 2 * problem.binding.period_ns;
    problem.binding.outputs = 2;
    problem.binding.gate = Some(1);
    let teacher = Model::rule("m0 = m0 + 1; 7, m0 == 1", 1, 2).unwrap();
    let report = rollout(&problem, &teacher, None, true, |_, _, _| Ok(()), || false).unwrap();
    assert!(report.predicted);
    assert_eq!(report.applied, 1);
    assert_eq!(report.frames[0].at_ns, 0);
    assert_eq!(report.frames[0].at, 20_000_000);
    assert_eq!(report.frames[0].input, [0.]);
    assert_eq!(report.frames[0].output, [7., 1.]);
    assert_eq!(report.frames[0].action, [1.]);
    assert_eq!(report.frames[0].state, [2.]);
    assert_eq!(report.frames[1].at_ns, report.frames[0].at);
    assert_eq!(report.frames[1].input, [2.]);
    assert_eq!(report.frames[1].output, [7., 0.]);
    assert_eq!(report.frames[1].state, [5.]);
    assert_eq!(report.frames[1].decision, Decision::Pass);
    assert_eq!(report.frames[1].action, [1.]);
    assert_eq!(report.frames[2].state, [8.25]);
    assert_eq!(report.frames[2].ordinary, [6.75]);
    let controls = teach(&problem, &teacher, 2, 90, || false).unwrap();
    let dynamics = transitions(&problem, &teacher, 2, 90, || false).unwrap();
    assert_eq!(controls.len(), 6);
    assert_eq!(dynamics.len(), 6);
    for (episode, (policy, world)) in controls.chunks(3).zip(dynamics.chunks(3)).enumerate() {
        assert_eq!(policy[0].episode, 90 + episode as u64);
        assert_eq!(world[0].episode, policy[0].episode);
        assert_eq!(policy[0].input, [0.]);
        assert_eq!(policy[0].target, [7., 1.]);
        assert_eq!(policy[1].input, [2.]);
        assert_eq!(policy[1].target, [7., 0.]);
        assert_eq!(world[0].input, [0., 1.]);
        assert_eq!(world[1].input, [2., 1.]);
        assert_eq!(world[2].input, [5., 0.25]);
        assert_eq!(world[2].target, [8.25]);
        for i in 0..2 {
            assert_eq!(world[i].target[0], world[i + 1].input[0]);
        }
    }
}

#[test]
fn cached_runner_restarts_predictor_leases_and_clock_after_cancellation() {
    let mut problem = prediction("m0 = m0 + 1; x0 + x1 + m0");
    problem.goal.jitter = 0.1;
    let policy = constant(-0.5);
    let mut runner = Runner::new(&problem).unwrap();
    let expected = rollout(
        &problem,
        &policy,
        Some((17, Split::Validation)),
        true,
        |_, _, _| Ok(()),
        || false,
    )
    .unwrap()
    .score;
    let calls = Cell::new(0);
    assert!(
        runner
            .score(&policy, 17, Split::Validation, || {
                calls.set(calls.get() + 1);
                calls.get() > 1
            })
            .is_err()
    );
    for _ in 0..2 {
        assert_eq!(
            runner
                .score(&policy, 17, Split::Validation, || false)
                .unwrap(),
            expected
        );
    }
    assert_ne!(
        runner.score(&policy, 17, Split::Stress, || false).unwrap(),
        expected
    );
    assert_ne!(
        runner
            .score(&constant(0.5), 17, Split::Validation, || false)
            .unwrap(),
        expected
    );
    assert_eq!(
        runner
            .score(&policy, 17, Split::Validation, || false)
            .unwrap(),
        expected
    );
}

#[test]
fn rejected_prediction_rolls_back_both_state_and_memory() {
    let problem = prediction("m0 = m0 + 1; m0 + 100 * x1");
    let mut sim = Simulation::new(&problem, None).unwrap();
    sim.apply(&[Command { port: 0, value: 1. }]).unwrap();
    assert!(sim.advance().is_err());
    assert_eq!(sim.state(), [0.]);
    assert_eq!(sim.now(), 0);
    assert!(sim.apply(&[Command { port: 1, value: 0. }]).is_err());
    assert_eq!(sim.levels(), [1.]);
    sim.release().unwrap();
    sim.advance().unwrap();
    assert_eq!(sim.state(), [26.]);
    assert_eq!(sim.now(), 20_000_000);
}

#[test]
fn simulator_rewards_train_the_actual_policy_and_export_it_to_the_same_offer() {
    let mut problem = prediction("x0 + x1");
    problem.goal.target = 0.8;
    problem.goal.horizon = 1;
    problem.goal.effort = 0.;
    let config = Config {
        hidden: vec![],
        epochs: 5,
        learning_rate: 0.1,
        population: 4,
        episodes: 2,
        ..Config::default()
    };
    let reserved = config.search_steps(None, config.epochs).unwrap();
    assert_eq!(problem.charge(reserved).unwrap(), reserved);
    assert_eq!(
        problem.search_cost(&config, None, config.epochs).unwrap(),
        reserved
    );
    let mut runner = Runner::new(&problem).unwrap();
    let task = crate::geist::fingerprint(&problem, 1 << 20).unwrap().0;
    let report = train::search(
        1,
        1,
        task,
        &config,
        Some(&constant(0.)),
        None,
        config.epochs,
        |model, seed, split| runner.score(model, seed, split, || false),
        || false,
    )
    .unwrap();
    assert!(report.complete);
    assert_eq!(report.steps, reserved);
    assert!(report.validation > report.checkpoint.history()[0].validation.unwrap());
    let model = Model::open(&report.model.bytes().unwrap()).unwrap();
    let comparison = rollout(&problem, &model, None, true, |_, _, _| Ok(()), || false).unwrap();
    assert_eq!(comparison.score, report.validation);
    assert!(comparison.score > comparison.ordinary);
}

#[test]
fn physical_world_and_prediction_preflight_reject_invalid_experiments() {
    for world in [World::default(), World::hover()] {
        let snap = world.snapshot().unwrap();
        let mut problem = Problem {
            binding: Binding::bounded(&snap.schema, 2_500_000),
            world,
            goal: Objective {
                horizon: 5,
                ..Objective::default()
            },
        };
        assert_eq!(problem.charge(2).unwrap(), 30);
        let idle = Model::rule("0", snap.schema.inputs.len(), 1).unwrap();
        let result = rollout(&problem, &idle, None, true, |_, _, _| Ok(()), || false).unwrap();
        assert_eq!(result.score, result.ordinary);
        assert_eq!(result.frames[4].at, 12_500_000);
        problem.goal.port = 2;
        assert!(problem.validate().is_err());
        problem.goal.port = 0;
        problem.binding.hold_ns += 1;
        assert!(problem.validate().is_err());
        problem.binding.hold_ns -= 1;
        problem.world = World::Selection(snap);
        assert!(problem.validate().is_err());
    }
    let mut problem = prediction("x0 + x1");
    assert!(problem.charge(u64::MAX).is_err());
    assert!(transitions(&problem, &constant(1.), 2, 7, || true).is_err());
    if let World::Prediction { transition, .. } = &mut problem.world {
        *transition = constant(1.);
    }
    assert!(problem.validate().is_err());
}
