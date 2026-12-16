use super::*;
use crate::geist::control::{
    project::Package,
    worker::{self, Data, Fit, ResultData, Task},
};

// Exercise the registered worker variants, including their wire contracts.
fn call(task: Task) -> ResultData {
    let bytes = serde_json::to_vec(&task).unwrap();
    let result = worker::run(serde_json::from_slice(&bytes).unwrap(), || false).unwrap();
    serde_json::from_slice(&serde_json::to_vec(&result).unwrap()).unwrap()
}

#[test]
fn trained_multistep_forecast_carries_fixed_inputs_through_owner_and_export() {
    let mut problem = Project::new(World::hover()).unwrap().problem;
    problem.goal.horizon = 8;
    problem.goal.jitter = 0.;
    let snapshot = problem.validate().unwrap();
    let period = problem.binding.period_ns;
    let plan = Plan {
        generation: snapshot.schema.digest().unwrap(),
        start_id: Reference::start_id(&problem).unwrap(),
        start: snapshot.values.into_iter().map(Option::unwrap).collect(),
        memory: vec![],
        goals: vec![Goal {
            port: 1, target: 1.5, min: -4., max: 4., weight: 0., terminal_weight: 1., max_error: 0.05,
        }],
        effort: 0.,
        minimum_validation_episodes: 12,
        candidates: [0., 2., 4.].map(|force| Candidate {
            label: format!("{force} N"),
            steps: vec![Step { action: vec![force], events: vec![], duration_ns: period }; 8],
        }).into(),
    };

    // The three partitions have disjoint initial heights and speeds. The
    // decision starts at rest at zero height, outside all three start sets.
    let mut config = Config {
        hidden: vec![],
        epochs: 400,
        batch: 144,
        learning_rate: 0.05,
        ..Config::default()
    };
    let mut measured: Option<Dataset> = None;
    for (split, h, v) in [
        (Split::Train, 0.25, 0.8),
        (Split::Validation, 0.04, 0.1),
        (Split::Test, 0.03, 0.3),
    ] {
        for (height, speed) in [(-h, -v), (-h, v), (h, -v), (h, v)] {
            for force in ["0", "2", "4"] {
                let mut branch = problem.clone();
                branch.goal.horizon = 12;
                let World::Hover { board, .. } = &mut branch.world else { unreachable!() };
                board.height_m = height;
                board.speed_m_s = speed;
                let seed = 1 + config.splits.len() as u64;
                config.splits.insert(seed, split);
                let capture = Capture {
                    problem: branch, teacher: Some(Model::rule(force, 2, 1).unwrap()),
                    episodes: 1, seed,
                };
                let ResultData::Measurements(batch) = call(Task::Measure(Box::new(capture))) else {
                    panic!("Missing native measurements")
                };
                assert_eq!(batch.rows[0].before, [height, speed, 1.]);
                assert_eq!(batch.invariant_inputs, [2]);
                if let Some(data) = &mut measured {
                    data.rows.extend(batch.rows);
                } else {
                    measured = Some(*batch);
                }
            }
        }
    }
    let data = measured.unwrap();
    let source = fingerprint(&data, 96 << 20).unwrap().0;
    let journal = journal::Journal::from_capture(data).unwrap();
    let log: journal::Journal = serde_json::from_slice(&serde_json::to_vec(&journal).unwrap()).unwrap();
    let data = log.compile().unwrap();
    assert_eq!(fingerprint(&data, 96 << 20).unwrap().0, source);
    let fit = Fit {
        data: Data::Examples(data.examples().unwrap()), config: config.clone(),
        initial: None, resume: None, epochs: config.epochs,
    };
    let ResultData::Training(fit) = call(Task::Fit(Box::new(fit))) else { panic!("Missing fitted model") };
    assert!(fit.complete && fit.has_validation && fit.test.is_some());

    let forecast = |data: &Dataset, model: Model| {
        let request = Request {
            data: data.clone(), config: config.clone(), model, horizon: 8,
            event: None, plan: Some(plan.clone()),
        };
        let ResultData::Forecast(report) = call(Task::Forecast(Box::new(request))) else {
            panic!("Missing forecast")
        };
        report
    };
    let verify = |ranking| Reference {
        problem: problem.clone(), plan: plan.clone(), ranking: Some(ranking), trials: 3,
    };
    // Add a deterministic bias only on the externally fixed target. The
    // learned height and velocity still run freely for all eight steps.
    let perturb = |rule| Model::chain(vec![
        fit.model.clone(), Model::rule(rule, 3, 3).unwrap(),
    ]).unwrap();
    let biased = perturb("x0,x1,x2+0.125");
    for model in [fit.model.clone(), biased.clone()] {
        let report = forecast(&data, model.clone());
        assert_eq!(report.invariant_inputs, [2]);
        assert_eq!(report.source, source);
        let horizon = &report.horizons[7];
        let test = horizon.test.as_ref().unwrap();
        assert_eq!(horizon.validation_episodes, 12);
        assert_eq!(test.samples, 60);
        assert_eq!(test.rmse[2], 0.);
        assert_eq!(test.linear_rmse.as_ref().unwrap()[2], 0.);
        assert!(test.rmse[1] < 0.05 && test.rmse[1] < test.persistence_rmse[1], "{test:?}");
        let mut ranked = report.ranking.unwrap();
        assert!(ranked.scores.iter().all(|s| s.cost.is_some()), "{ranked:?}");
        assert_eq!(ranked.best, Some(2));
        assert!(ranked.best_trajectory.iter().all(|s| s[2] == 1.));
        let ResultData::VerifiedPlan(checked) = call(Task::VerifyPlan(Box::new(verify(ranked.clone())))) else {
            panic!("Missing physical trial")
        };
        assert!(checked.exhaustive);
        assert_eq!(checked.selected, ranked.best);
        assert_eq!(checked.regret, Some(0.));
        assert_eq!(checked.false_safe, 0);
        // Check the selected physical trial independently of the predictor.
        let speed = 8. * (period as f64 * 1e-9) * (4. / 0.2 - 9.81);
        assert!((checked.scores.iter().find(|s| s.index == 2).unwrap().cost.unwrap()
            - (speed - 1.5).powi(2)).abs() < 1e-12);
        assert_eq!(checked.proposal.unwrap().action, [4.]);
        ranked.best_trajectory[3][2] += 0.1;
        assert!(verify(ranked).run(|| false).unwrap_err().contains("fixed owner input"));

        // The evaluator, private simulated world and portable candidate
        // must have exactly the same executable weights and projections.
        let scenario = data.scenario(model.clone(), &config.splits, &[], period).unwrap();
        assert_eq!(fingerprint(&scenario, 32 << 20).unwrap().0, report.model);
        let ResultData::Policy { model: checked, description, requirements } =
            call(Task::Verify(scenario.clone())) else { panic!("Missing verified transition") };
        assert_eq!(checked.retained_inputs(), [2]);
        assert!(description.contains("Outputs [2] copy the matching current inputs"));
        assert_eq!(requirements, Some(scenario.prepare().unwrap().requirements()));
        let mut project = data.project(config.clone()).unwrap();
        project.install(data.transition_model(model).unwrap(), String::new()).unwrap();
        let bytes = Package::export(&project, &project.preview().unwrap()).unwrap();
        let deployment = Package::open(&bytes).unwrap().deployment;
        assert!(deployment.binding.actions.is_empty());
        assert_eq!(fingerprint(&deployment.model, 32 << 20).unwrap().0, report.model);
        let mut machine = deployment.model.prepare().unwrap();
        let mut output = [0.; 3];
        for target in [1., 1.25] {
            machine.infer(&[0., 0., target, 4.], &mut output).unwrap();
            assert_eq!(output[2], target);
        }
    }

    // Without an explicit owner contract a constant sample cannot authorize
    // correction. A mutable channel leaving support is never projected.
    let mut legacy = data.clone();
    legacy.invariant_inputs.clear();
    for report in [
        forecast(&legacy, biased),
        forecast(&data, perturb("x0,x1+100,x2")),
    ] {
        let ranking = report.ranking.unwrap();
        assert_eq!(ranking.best, None);
        assert!(ranking.scores.iter().all(|s|
            s.declined.as_deref() == Some("Unfamiliar state or action at step 2")
        ), "{ranking:?}");
    }
}

#[test]
fn only_proven_owner_inputs_can_be_fixed_across_a_forecast() {
    let mut problem = Project::new(World::default()).unwrap().problem;
    problem.goal.horizon = 3;
    let data = Capture { problem, teacher: None, episodes: 1, seed: 17 }.run(|| false).unwrap();
    assert_eq!(data.invariant_inputs, [2, 3]);
    let model = Model::rule("x0,x1,x2+1,x3+1", 5, 4).unwrap();
    let scenario = data.scenario(model, &BTreeMap::new(), &[], data.period_ns.unwrap()).unwrap();
    let mut machine = scenario.prepare().unwrap();
    let mut output = [0.; 4];
    machine.infer(&[0., 0., 0.3, -0.1, 0.], &mut output).unwrap();
    assert_eq!(output, [0., 0., 0.3, -0.1]);

    for inputs in [vec![0, 1], vec![3, 2], vec![2], vec![2, 2], vec![2, usize::MAX]] {
        let mut bad = data.clone();
        bad.invariant_inputs = inputs;
        assert!(bad.validate().is_err());
    }
    let mut manual = data.clone();
    manual.rows[0].source = Source::Manual;
    assert!(manual.validate().is_err());
    for index in [2, 3] {
        let mut changed = data.clone();
        changed.rows.last_mut().unwrap().after[index] += 0.01;
        assert!(changed.validate().is_err());
        let mut log = journal::Journal::from_capture(data.clone()).unwrap();
        log.episodes[0].boundaries.last_mut().unwrap().values[index] += 0.01;
        assert!(log.compile().is_err());
    }

    // Preserve the bytes and fingerprints of unmarked recordings. The
    // sample is eligible only as ordinary data, never as a native source.
    let mut legacy = readings();
    let log = journal::Journal::from_capture(legacy.clone()).unwrap();
    let encoded = serde_json::to_vec(&log).unwrap();
    assert!(!String::from_utf8_lossy(&encoded).contains("invariant_inputs"));
    let decoded: journal::Journal = serde_json::from_slice(&encoded).unwrap();
    assert!(decoded.invariant_inputs.is_empty());
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
    let encoded = serde_json::to_vec(&legacy).unwrap();
    assert!(!String::from_utf8_lossy(&encoded).contains("invariant_inputs"));
    let decoded: Dataset = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
    legacy.invariant_inputs = vec![2];
    assert!(legacy.validate().is_err());
}
