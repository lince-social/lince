use super::*;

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
    assert_eq!(data.rows[2].applied, [0.]);
    let project = data.project(Config::default()).unwrap();
    assert_eq!(project.rows.len(), 12);
    assert_eq!(project.rows[0].input.last(), Some(&0.5));
    assert!(project.binding().actions.is_empty());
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
