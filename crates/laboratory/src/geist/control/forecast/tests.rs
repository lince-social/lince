use super::*;

mod invariants;

fn readings() -> Dataset {
    let schema = Schema {
        identity: "Unseen stock counter".into(),
        revision: 3,
        inputs: vec![Channel::real("quantity", "g", -100., 100.)],
        outputs: vec![Channel::real("dispensed", "g", -10., 10.)],
    };
    let generation = schema.digest().unwrap();
    let mut rows = vec![];
    for episode in 0..6 {
        for i in 0..8 {
            let dx = if i % 2 == 0 { 1. } else { -1. };
            let x = if dx > 0. { 0. } else { 1. };
            rows.push(Transition {
                episode,
                generation,
                before_id: [(1 + episode * 10 + i) as u8; 32],
                after_id: [(2 + episode * 10 + i) as u8; 32],
                at_ns: i * 10,
                duration_ns: 10,
                uncertainty_ns: 1,
                before: vec![x],
                after: vec![x + dx],
                proposed: Some(vec![8.]),
                applied: vec![dx],
                events: vec![],
                source: Source::Refused,
                receipts: vec![[1; 32]],
            });
        }
    }
    Dataset {
        schema,
        invariant_inputs: vec![],
        event_channels: vec![],
        period_ns: Some(10),
        ordinary: vec![0.],
        rows,
    }
}

#[test]
fn a_passive_or_actuated_simulation_feeds_the_same_prediction_project() {
    let mut problem = Project::new(World::default()).unwrap().problem;
    problem.goal.horizon = 4;
    problem.binding.hold_ns = 2 * problem.binding.period_ns;
    problem.binding.gate = Some(1);
    problem.binding.outputs = 2;
    let mut capture = Capture {
        problem,
        teacher: None,
        episodes: 3,
        seed: 5,
    };
    let passive = capture.clone().run(|| false).unwrap();
    assert!(passive.rows.iter().all(|r| r.source == Source::Passive));
    capture.teacher = Some(Model::rule("m0=m0+1; 3, m0==1", 2, 2).unwrap());
    let data = capture.run(|| false).unwrap();
    assert_eq!(data.rows[0].proposed.as_deref(), Some(&[3.][..]));
    assert_eq!(data.rows[0].applied, [0.5]);
    assert_eq!(data.rows[1].source, Source::Held);
    assert_eq!(data.rows[1].applied, [0.5]);
    assert_eq!(data.rows[2].source, Source::Released);
    assert_eq!(data.rows[2].applied, [0.]);
    assert_eq!(data.rows[3].source, Source::Passive);
    let project = data.project(Config::default()).unwrap();
    assert_eq!(project.rows.len(), 12);
    assert_eq!(project.rows[0].input.last(), Some(&0.5));
    assert!(project.binding().actions.is_empty());
}

#[test]
fn categorical_capture_records_the_requested_class_in_owner_units() {
    let mut problem = Project::new(World::default()).unwrap().problem;
    problem.goal.horizon = 2;
    problem.binding.outputs = 3;
    let route = &mut problem.binding.actions[0];
    route.decode = crate::geist::control::Decode::ArgMax(3);
    route.scale = 0.5;
    route.offset = -0.5;
    let capture = Capture {
        problem,
        teacher: Some(Model::rule("0, 1, 2", 2, 3).unwrap()),
        episodes: 1,
        seed: 5,
    };
    let data = capture.run(|| false).unwrap();
    for row in data.rows {
        assert_eq!(row.source, Source::Applied);
        assert_eq!(row.proposed.as_deref(), Some(&[0.5][..]));
        assert_eq!(row.applied, [0.5]);
    }
}

#[test]
fn measured_inputs_use_applied_levels_and_observation_identity() {
    let mut data = readings();
    let rows = data.examples().unwrap();
    assert_eq!(rows[0].input, [0., 1.]);
    data.rows[1].before_id = [50; 32];
    assert!(data.examples().is_err());
    let mut data = readings();
    data.rows[1].at_ns += 1;
    assert!(data.examples().is_err());
    let mut data = readings();
    data.schema.revision += 1;
    assert!(data.examples().is_err());
    let mut data = readings();
    data.period_ns = None;
    data.rows[7].duration_ns = 15;
    let inputs = data.examples().unwrap();
    assert!((inputs[7].input[2] - 1.5e-8).abs() < 1e-20);
}

#[test]
fn simulated_forcing_is_explicit_and_uses_only_training_support() {
    let mut data = readings();
    data.event_channels
        .push(Channel::real("supply", "g", 0., 10.));
    data.period_ns = None;
    for row in &mut data.rows {
        row.events = vec![if row.episode == 0 { 1. } else { 2. }];
    }
    let map = BTreeMap::from([(0, Split::Train), (1, Split::Test)]);
    let model = Model::rule("x0+x1+x2+x3*1e8", 4, 1).unwrap();
    assert!(data.scenario(model.clone(), &map, &[2.], 10).is_err());
    assert!(data.scenario(model.clone(), &map, &[1.], 11).is_err());
    let mut sim = data
        .scenario(model, &map, &[1.], 10)
        .unwrap()
        .prepare()
        .unwrap();
    let mut value = [0.];
    sim.infer(&[1., 1.], &mut value).unwrap();
    assert_eq!(value, [4.]);
}

struct Private {
    generation: Digest,
    id: Digest,
    changed: bool,
}

impl Preview for Private {
    fn root(&self) -> Result<(Digest, Digest), String> {
        Ok((self.generation, self.id))
    }
    fn trial(&mut self, steps: &[Step]) -> Result<Vec<Vec<f64>>, String> {
        if self.changed {
            self.id = [0; 32];
        }
        if steps[0].action == [1.] {
            return Err("Out of stock".into());
        }
        Ok(vec![vec![0.]; steps.len()])
    }
}

#[test]
fn unseen_observations_and_owner_refusals_withdraw_a_candidate() {
    let data = readings();
    let candidate = |name: &str, a: f64| Candidate {
        label: name.into(),
        steps: (0..8)
            .map(|i| Step {
                action: vec![if i == 0 { a } else { 0. }],
                events: vec![],
                duration_ns: 10,
            })
            .collect(),
    };
    let plan = Plan {
        generation: data.schema.digest().unwrap(),
        start_id: [5; 32],
        start: vec![0.],
        memory: vec![],
        goals: vec![Goal {
            port: 0,
            target: 1.,
            min: -3.,
            max: 3.,
            weight: 1.,
            terminal_weight: 1.,
            max_error: 0.1,
        }],
        effort: 0.,
        minimum_validation_episodes: 1,
        candidates: vec![
            candidate("pass", 0.),
            candidate("request", 1.),
            candidate("unfamiliar", 2.),
        ],
    };
    let request = Request {
        data: data.clone(),
        model: Model::rule("x0+x1", 2, 1).unwrap(),
        config: Config::default(),
        horizon: 8,
        event: Some(Event {
            port: 0,
            threshold: 0.5,
        }),
        plan: Some(plan.clone()),
    };
    let report = request.run(|| false).unwrap();
    let held = report.horizons[7].test.as_ref().unwrap();
    assert_eq!(held.rmse, [0.]);
    assert_eq!(held.mean_timing_error_ns, Some(0.));
    let rank = report.ranking.unwrap();
    assert_eq!(rank.best, Some(1));
    assert!(rank.scores[2].declined.is_some());
    let mut owner = Private {
        generation: plan.generation,
        id: plan.start_id,
        changed: false,
    };
    let verified = plan
        .verify(&data, Some(&rank), 2, &mut owner, || false)
        .unwrap();
    assert_eq!(verified.false_safe, 1);
    assert_eq!(verified.selected, Some(0));
    assert!(verified.proposal.is_none());
    owner.changed = true;
    assert!(plan.verify(&data, None, 3, &mut owner, || false).is_err());
}

#[test]
fn rankings_require_consistent_scores_winner_and_trajectory_before_preview() {
    let data = readings();
    let plan = Plan {
        generation: data.schema.digest().unwrap(),
        start_id: [9; 32],
        start: vec![0.],
        memory: vec![],
        goals: vec![Goal {
            port: 0,
            target: 0.5,
            min: -3.,
            max: 3.,
            weight: 0.,
            terminal_weight: 1.,
            max_error: 0.01,
        }],
        effort: 0.,
        minimum_validation_episodes: 1,
        candidates: [0., 1., -1.]
            .into_iter()
            .map(|x| Candidate {
                label: format!("level {x}"),
                steps: vec![Step {
                    action: vec![x],
                    events: vec![],
                    duration_ns: 10,
                }],
            })
            .collect(),
    };
    let rank = Request {
        data: data.clone(),
        model: Model::rule("x0+x1", 2, 1).unwrap(),
        config: Config::default(),
        horizon: 1,
        event: None,
        plan: Some(plan.clone()),
    }
    .run(|| false)
    .unwrap()
    .ranking
    .unwrap();
    assert_eq!(rank.best, Some(0));
    assert_eq!(
        rank.scores
            .iter()
            .map(|s| s.cost.unwrap())
            .collect::<Vec<_>>(),
        [0.25, 0.25, 2.25]
    );

    // This private process responds differently. Choosing its true winner
    // as the reported forecast winner would conceal a 0.25 regret.
    struct Counter {
        version: (Digest, Digest),
        calls: usize,
    }
    impl Preview for Counter {
        fn root(&self) -> Result<(Digest, Digest), String> {
            Ok(self.version)
        }
        fn trial(&mut self, steps: &[Step]) -> Result<Vec<Vec<f64>>, String> {
            self.calls += 1;
            Ok(vec![vec![-0.5 * steps[0].action[0]]])
        }
    }
    let mut owner = Counter {
        version: (plan.generation, plan.start_id),
        calls: 0,
    };
    let mut refuse = |bad: Ranking| {
        assert!(
            plan.verify(&data, Some(&bad), 3, &mut owner, || false)
                .is_err()
        );
        assert_eq!(owner.calls, 0);
    };
    for best in [Some(1), Some(2), Some(usize::MAX), None] {
        refuse(Ranking {
            best,
            ..rank.clone()
        });
    }
    for (cost, reason) in [
        (Some(2.25), Some("refused")),
        (None, None),
        (None, Some(" ")),
        (Some(f64::NAN), None),
        (Some(-1.), None),
    ] {
        let mut bad = rank.clone();
        bad.scores[2].cost = cost;
        bad.scores[2].declined = reason.map(str::to_owned);
        refuse(bad);
    }
    for best_trajectory in [vec![], vec![vec![]], vec![vec![f64::NAN]], vec![vec![2.]]] {
        refuse(Ranking {
            best_trajectory,
            ..rank.clone()
        });
    }
    let mut withdrawn = rank.clone();
    withdrawn.best = None;
    for row in &mut withdrawn.scores {
        row.cost = None;
        row.declined = Some("No support".into());
    }
    refuse(withdrawn);
    let mut stale = rank.clone();
    stale.task = [0; 32];
    refuse(stale);
    let mut swapped = rank.clone();
    swapped.scores.swap(1, 2);
    refuse(swapped);

    // A report from before prefix counters still verifies. No failed or
    // cancelled attempt may spend a trial or poison the next request.
    let mut wire = serde_json::to_value(&rank).unwrap();
    for field in ["model_steps", "reused_prefix_steps"] {
        wire.as_object_mut().unwrap().remove(field);
    }
    let prior: Ranking = serde_json::from_value(wire).unwrap();
    assert!(
        plan.verify(&data, Some(&prior), 3, &mut owner, || true)
            .is_err()
    );
    assert_eq!(owner.calls, 0);
    let verified = plan
        .verify(&data, Some(&prior), 3, &mut owner, || false)
        .unwrap();
    assert_eq!(owner.calls, 3);
    assert_eq!(verified.selected, Some(2));
    assert_eq!(verified.regret, Some(0.25));
}

#[test]
fn same_hover_request_compares_native_learned_and_withdrawn_predictions() {
    use crate::geist::control::train;

    let mut problem = Project::new(World::hover()).unwrap().problem;
    problem.goal.horizon = 1;
    problem.goal.jitter = 0.;
    let snapshot = problem.validate().unwrap();
    let plan = Plan {
        generation: snapshot.schema.digest().unwrap(),
        start_id: Reference::start_id(&problem).unwrap(),
        start: snapshot.values.into_iter().map(Option::unwrap).collect(),
        memory: vec![],
        goals: vec![Goal {
            port: 1,
            target: 0.2,
            min: -0.5,
            max: 0.5,
            weight: 0.,
            terminal_weight: 1.,
            max_error: 0.02,
        }],
        effort: 0.,
        minimum_validation_episodes: 6,
        candidates: [0., 2., 4.]
            .into_iter()
            .map(|force| Candidate {
                label: format!("{force} N"),
                steps: vec![Step {
                    action: vec![force],
                    events: vec![],
                    duration_ns: problem.binding.period_ns,
                }],
            })
            .collect(),
    };
    let reference = |ranking: Option<Ranking>, trials| Reference {
        problem: problem.clone(),
        plan: plan.clone(),
        ranking,
        trials,
    };
    let native = reference(None, 3).run(|| false).unwrap();
    // At 0.2 kg and 20 ms the three final speeds are -0.1962,
    // +0.0038 and +0.2038 m/s under the same 9.81 m/s² acceleration.
    for (row, v) in native.scores.iter().zip([-0.1962_f64, 0.0038, 0.2038]) {
        assert!((row.cost.unwrap() - (v - 0.2).powi(2)).abs() < 1e-12);
    }
    assert_eq!(native.selected, Some(2));

    // Every label is an actual owner observation. A height of zero is
    // reserved for the decision itself. Fit a linear transition on the
    // outer pair of heights, then calibrate and test on disjoint starts.
    let mut data = Dataset {
        schema: snapshot.schema,
        invariant_inputs: Dataset::native_invariants(&problem.world).to_vec(),
        event_channels: vec![],
        period_ns: Some(problem.binding.period_ns),
        ordinary: vec![0.],
        rows: vec![],
    };
    let mut config = Config {
        hidden: vec![],
        epochs: 200,
        batch: 6,
        learning_rate: 0.05,
        ..Config::default()
    };
    for (split, magnitude) in [
        (Split::Train, 0.1),
        (Split::Validation, 0.04),
        (Split::Test, 0.03),
    ] {
        for height in [-magnitude, magnitude] {
            for force in ["0", "2", "4"] {
                let mut branch = problem.clone();
                let World::Hover { board, .. } = &mut branch.world else {
                    unreachable!()
                };
                board.height_m = height;
                let seed = (data.rows.len() + 1) as u64;
                let capture = Capture {
                    problem: branch,
                    teacher: Some(Model::rule(force, 2, 1).unwrap()),
                    episodes: 1,
                    seed,
                }
                .run(|| false)
                .unwrap();
                assert_eq!(capture.schema, data.schema);
                assert_eq!(capture.rows[0].before[0], height);
                assert_eq!(capture.rows[0].applied, [force.parse::<f64>().unwrap()]);
                config.splits.insert(seed, split);
                data.rows.extend(capture.rows);
            }
        }
    }
    let fit = train::fit(
        &data.examples().unwrap(),
        &config,
        None,
        None,
        config.epochs,
        || false,
    )
    .unwrap();
    assert!(fit.complete && fit.has_validation && fit.test.is_some());
    let predict = |model| {
        Request {
            data: data.clone(),
            config: config.clone(),
            model,
            horizon: 1,
            event: None,
            plan: Some(plan.clone()),
        }
        .run(|| false)
        .unwrap()
    };
    let learned = predict(fit.model);
    let poor = predict(Model::rule("x0,0,x2", 4, 3).unwrap());
    assert_eq!(learned.source, poor.source);
    assert_eq!(learned.generation, plan.generation);
    assert_eq!(learned.horizons[0].validation_episodes, 6);
    let speed_rmse = |report: &Report| report.horizons[0].test.as_ref().unwrap().rmse[1];
    assert!(speed_rmse(&learned) < 0.02);
    assert!(speed_rmse(&poor) > 0.1);
    let ranked = learned.ranking.unwrap();
    assert_eq!(ranked.best, Some(2));
    let checked = reference(Some(ranked.clone()), 3).run(|| false).unwrap();
    assert_eq!(checked.selected, native.selected);
    assert_eq!(checked.regret, Some(0.));
    assert_eq!(checked.false_safe, 0);
    assert_eq!(checked.proposal.unwrap().action, [4.]);

    let declined = poor.ranking.unwrap();
    assert_eq!(declined.best, None);
    assert!(
        declined
            .scores
            .iter()
            .all(|s| s.cost.is_none() && s.declined.is_some())
    );
    let limited = reference(Some(declined.clone()), 2).run(|| false).unwrap();
    assert_eq!(limited.scores.len(), 1);
    assert_eq!(limited.selected, Some(0));
    assert!(!limited.exhaustive && limited.proposal.is_none());
    let retried = reference(Some(declined), 3).run(|| false).unwrap();
    assert!(retried.exhaustive);
    assert_eq!(retried.selected, native.selected);
    assert_eq!(retried.missed_feasible, 3);
    assert_eq!(retried.regret, None);

    // Reusing an earlier successful ranking after a physical change is
    // rejected even though the input/output names and units are intact.
    let mut changed = reference(Some(ranked), 3);
    let World::Hover { board, .. } = &mut changed.problem.world else {
        unreachable!()
    };
    board.mass_kg *= 2.;
    assert!(changed.run(|| false).is_err());
}

#[test]
fn exact_search_works_before_any_training_and_rechecks_the_action_limit() {
    use crate::geist::control::{project::Project, trial::World};
    let mut problem = Project::new(World::default()).unwrap().problem;
    problem.goal.horizon = 2;
    problem.binding.actions[0].min = -0.25;
    let snapshot = problem.validate().unwrap();
    let plan = Plan {
        generation: snapshot.schema.digest().unwrap(),
        start_id: Reference::start_id(&problem).unwrap(),
        start: snapshot.values.into_iter().map(Option::unwrap).collect(),
        memory: vec![],
        goals: vec![Goal {
            port: 0,
            target: 0.,
            min: -1.,
            max: 1.,
            weight: 1.,
            terminal_weight: 1.,
            max_error: 0.05,
        }],
        effort: 0.,
        minimum_validation_episodes: 1,
        candidates: [0., -0.5, -0.25]
            .into_iter()
            .map(|v| Candidate {
                label: format!("level {v}"),
                steps: vec![
                    Step {
                        action: vec![v],
                        events: vec![],
                        duration_ns: problem.binding.period_ns
                    };
                    2
                ],
            })
            .collect(),
    };
    let result = Reference {
        problem,
        plan,
        ranking: None,
        trials: 3,
    }
    .run(|| false)
    .unwrap();
    assert!(result.exhaustive);
    assert!(result.scores[1].declined.is_some());
    assert_eq!(result.selected, Some(2));
}

#[test]
fn indexed_recording_preserves_terminal_observations_and_effective_changes() {
    let mut journal = journal::Journal::from_capture(readings()).unwrap();
    assert_eq!(journal.episodes[0].boundaries.len(), 9);
    let original = journal.compile().unwrap();
    assert_eq!(original.examples().unwrap(), readings().examples().unwrap());
    journal.max_segments = 2;
    journal.impulse_channels = vec![Channel::real("kick", "N·s", -2., 2.)];
    for episode in &mut journal.episodes {
        for interval in &mut episode.intervals {
            interval.segments[0].impulses = vec![0.];
        }
    }
    let interval = &mut journal.episodes[0].intervals[0];
    interval.segments[0].impulses[0] = 0.25;
    interval.segments[0].legal = Some(vec![false]);
    interval.segments.push(journal::Segment {
        start: journal::Stamp { ns: 4, microstep: 2 },
        effective: vec![0.], impulses: vec![-0.25],
        source: Source::Released, receipts: vec![[2; 32], [3; 32]],
        proposed: None, legal: None, annotation: String::new(),
    });
    let compiled = journal.compile().unwrap();
    assert_ne!(compiled.schema.digest().unwrap(), original.schema.digest().unwrap());
    assert_eq!(compiled.rows[0].receipts.len(), 3);
    assert_eq!(compiled.rows[0].applied, [1., 0.25, 1., 4., 2., 0., -0.25]);
    let mut invalid = journal.clone();
    invalid.episodes[0].intervals[0].segments[1].start.ns = 10;
    assert!(invalid.compile().is_err(), "impulse belongs to the next interval");
    invalid = journal.clone();
    invalid.episodes[0].intervals[0].segments[0].source = Source::Manual;
    assert!(invalid.compile().is_err());
    invalid = journal.clone();
    invalid.episodes[0].boundaries.pop();
    assert!(invalid.compile().is_err());
    journal.episodes[0].generation = [0; 32];
    assert!(journal.compile().is_err());
}

#[test]
fn prefix_sharing_restores_recurrent_state_and_breaks_ties_by_index() {
    let data = readings();
    let candidate = |label: &str, final_action| Candidate {
        label: label.into(),
        steps: (0..4).map(|i| Step {
            duration_ns: 10,
            events: vec![],
            action: vec![if i == 3 { final_action } else { 0. }],
        }).collect(),
    };
    let plan = Plan {
        generation: data.schema.digest().unwrap(), start_id: [5; 32],
        start: vec![0.], memory: vec![0.],
        goals: vec![Goal { port: 0, target: 3., min: -10., max: 10.,
            weight: 0., terminal_weight: 1., max_error: 10. }],
        effort: 0., minimum_validation_episodes: 1,
        candidates: vec![candidate("pass", 0.), candidate("a", -1.),
            candidate("b", 1.), candidate("tied", -1.)],
    };
    let horizons = vec![Horizon { steps: 1, validation: None, test: None, stress: None,
        radius: Some(vec![0.]), validation_episodes: 1 }; 4];
    let mut model = Model::rule("m0 = m0 + 1; m0+x1", 2, 1).unwrap().prepare().unwrap();
    let ranking = plan.rank(&data, &horizons, &[(-10., 10.), (-1., 1.)], &mut model, &|| false).unwrap();
    assert_eq!(ranking.best, Some(1));
    assert_eq!(ranking.model_steps, 6);
    assert_eq!(ranking.reused_prefix_steps, 10);
    assert_eq!(ranking.scores.iter().map(|s| s.cost.unwrap()).collect::<Vec<_>>(), [1., 0., 4., 0.]);
}

#[test]
fn changing_owner_dynamics_retires_the_forecast_even_with_the_same_ports() {
    for world in [World::default(),World::hover()] {
        let snapshot = world.snapshot().unwrap();
        let mut moved=world.clone();
        match &mut moved {
            World::Hinge{start,..}=>start.angle+=0.1,
            World::Hover{board,..}=>board.height_m+=0.1,
            _=>unreachable!(),
        }
        assert_eq!(moved.snapshot().unwrap().schema,snapshot.schema);
        let mut problem = Project::new(world).unwrap().problem;
        problem.goal.horizon=8;
        let mut measured=Capture{problem:problem.clone(),episodes:2,seed:7,teacher:None}.run(||false).unwrap();
        match &mut problem.world {
            World::Hinge{body,..}=>body.damping+=0.01,
            World::Hover{board,..}=>board.mass_kg+=0.01,
            _=>unreachable!(),
        }
        let changed=problem.validate().unwrap().schema;
        assert_eq!(changed.inputs,snapshot.schema.inputs);
        assert_eq!(changed.outputs,snapshot.schema.outputs);
        assert_ne!(changed.revision,snapshot.schema.revision);
        measured.schema=changed;
        assert!(measured.validate().is_err());
    }
}
