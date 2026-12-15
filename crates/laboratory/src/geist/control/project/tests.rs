use super::*;
use crate::geist::control::{
    Channel,
    train::{self, Loss, Split},
    trial::{self, Simulation},
};

fn teacher() -> Project {
    let start = Snapshot {
        schema: Schema {
            identity: "demo/counter".into(),
            revision: 5,
            inputs: vec![Channel::real("counter", "1", -1000., 1000.)],
            outputs: vec![Channel::real("increment", "1", -1., 1.)],
        },
        values: vec![Some(0.)],
    };
    let world = World::Prediction {
        start,
        ordinary: vec![0.25],
        transition: Model::rule("x0+x1", 2, 1).unwrap(),
    };
    let mut p = Project::new(world).unwrap();
    let mapping = mapping(
        &p.snapshot().unwrap().schema,
        "time,0",
        "0",
        15_000_000,
        30_000_000,
        false,
        true,
    )
    .unwrap();
    p.rebind(mapping).unwrap();
    p.problem.goal = Objective {
        horizon: 4,
        target: 1.,
        jitter: 0.,
        ..Objective::default()
    };
    p.install(
        Model::rule("x1 + 0.25, x0 == 0", 2, 2).unwrap(),
        "counter policy".into(),
    )
    .unwrap();
    p.set_rows(vec![Example {
        episode: 37,
        input: vec![0., 0.],
        target: vec![1., 0.],
    }])
    .unwrap();
    p.assign(Config {
        epochs: 2,
        hidden: vec![],
        loss: Loss::CrossEntropy,
        masks: vec![vec![true, false]],
        splits: [(37, Split::Train)].into(),
        ..Config::default()
    })
    .unwrap();
    p
}

fn recorded(p: &Project) -> Vec<Example> {
    trial::transitions(&p.problem, p.model().unwrap(), 4, 3, || false).unwrap()
}

#[test]
fn independent_owner_survives_predictor_replacement_and_rejects_changed_generation() {
    let mut project=Project::new(World::default()).unwrap();
    let snapshot=project.snapshot().unwrap();
    let predicted=|| World::Prediction {
        start:snapshot.clone(),
        ordinary:vec![0.],
        transition:Model::rule("x0,x1,x2,x3",5,4).unwrap(),
    };
    project.enter_prediction(predicted());
    project.enter_prediction(predicted());
    let saved=project.save().unwrap();
    let mut reloaded=Project::open(&saved).unwrap();
    let source=reloaded.reference_problem().unwrap().unwrap();
    assert!(matches!(source.world,World::Hinge{..}));
    assert_eq!(source.world.snapshot().unwrap(),snapshot);
    if let World::Prediction{start,..}=&mut reloaded.problem.world {
        start.schema.revision+=1;
    }
    assert!(reloaded.reference_problem().is_err());
    assert!(reloaded.save().is_err());
    let mut recovered=Project::open(&saved).unwrap();
    recovered.restore_reference().unwrap();
    assert!(matches!(recovered.problem.world,World::Hinge{..}));
    assert!(recovered.reference_problem().unwrap().is_none());
    assert!(Project::new(predicted()).unwrap().restore_reference().is_err());
}

#[test]
fn interrupted_predictor_training_keeps_teacher_mapping_and_original_data() {
    let mut p = teacher();
    let binding = p.binding().clone();
    let config = p.config.clone();
    let original = p.rows.clone();
    let policy = p.model().unwrap().bytes().unwrap();
    let data = recorded(&p);
    p.begin_prediction(data).unwrap();
    assert!(p.model.is_none() && p.binding().actions.is_empty());
    assert_eq!(p.config.loss, Loss::Mse);
    assert!(p.config.splits.is_empty() && p.config.masks.is_empty());
    // A known exact linear transition is retained on ties.
    let transition = Model::dense(vec![2, 1], vec![vec![1., 1.]], vec![vec![0.]]).unwrap();
    let first = train::fit(&p.rows, &p.config, Some(&transition), None, 1, || false).unwrap();
    p.accept(Method::Demonstrations, first, [1; 32], "local".into())
        .unwrap();
    let mut reopened = Project::open(&p.save().unwrap()).unwrap();
    let request = reopened
        .fit(Method::Demonstrations, 1, true, false)
        .unwrap();
    let final_fit = train::fit(
        &reopened.rows,
        &request.config,
        None,
        request.resume.as_ref(),
        1,
        || false,
    )
    .unwrap();
    assert!(final_fit.complete);
    reopened
        .accept(Method::Demonstrations, final_fit, [2; 32], "local".into())
        .unwrap();
    reopened.use_prediction().unwrap();
    assert_eq!(reopened.binding(), &binding);
    assert_eq!(reopened.config, config);
    assert_eq!(reopened.rows, original);
    assert_eq!(reopened.model().unwrap().bytes().unwrap(), policy);
    assert!(reopened.session.is_none());
    let mut sim = Simulation::new(&reopened.problem, None).unwrap();
    assert_eq!(sim.levels(), [0.25]);
    sim.advance().unwrap();
    assert!((sim.state()[0] - 0.25).abs() < 1e-10);
    assert_eq!(sim.now(), 15_000_000);
}

#[test]
fn failed_conversion_is_atomic_and_discard_restores_the_unmodified_project() {
    let mut p = teacher();
    let original = encode(&p).unwrap();
    let mut invalid = recorded(&p);
    invalid[1].input[0] += 1.;
    assert!(p.begin_prediction(invalid).is_err());
    assert_eq!(encode(&p).unwrap(), original);
    let rows = recorded(&p);
    p.begin_prediction(rows).unwrap();
    let before = encode(&p).unwrap();
    assert!(p.use_prediction().is_err());
    assert_eq!(encode(&p).unwrap(), before);
    for invalid in [
        Model::rule("x0", 1, 1).unwrap(),
        Model::rule("9999", 2, 1).unwrap(),
    ] {
        p.install(invalid, "invalid".into()).unwrap();
        let before = encode(&p).unwrap();
        assert!(p.use_prediction().is_err());
        assert_eq!(encode(&p).unwrap(), before);
    }
    let mut reopened = Project::open(&p.save().unwrap()).unwrap();
    reopened.cancel_prediction().unwrap();
    assert_eq!(encode(&reopened).unwrap(), original);
}

#[test]
fn warm_start_rejects_another_interface_before_replacing_optimizer_settings() {
    let mut p = teacher();
    p.install(
        Model::dense(vec![1, 1], vec![vec![0.]], vec![vec![0.]]).unwrap(),
        "one channel".into(),
    )
    .unwrap();
    let before = encode(&p).unwrap();
    assert!(p.warm_start().is_err());
    assert_eq!(before, encode(&p).unwrap());
    let dense = Model::dense(
        vec![2, 3, 2],
        vec![vec![0.; 6], vec![0.; 6]],
        vec![vec![0.; 3], vec![0.; 2]],
    )
    .unwrap();
    p.install(dense, "matching".into()).unwrap();
    p.warm_start().unwrap();
    assert_eq!(p.config.hidden, [3]);
}

#[test]
fn unused_model_channels_do_not_shift_later_actions() {
    let mut schema = teacher().snapshot().unwrap().schema;
    schema.outputs.push(Channel::boolean("switch"));
    let b = mapping(&schema, "0", "0,-,switch", 1, 1, false, true).unwrap();
    assert_eq!(b.outputs, 4);
    assert_eq!(b.gate, Some(3));
    assert_eq!(b.actions[1].output, 2);
}

#[test]
fn restore_rejects_a_repacked_project_with_an_unrelated_winner_or_training_set() {
    let mut p = teacher();
    let report = train::fit(&p.rows, &p.config, None, None, 1, || false).unwrap();
    p.accept(Method::Demonstrations, report, [9; 32], "local".into())
        .unwrap();
    let restored = Project::open(&p.save().unwrap()).unwrap();
    assert_eq!(restored.session.unwrap().class_histogram, [1, 0]);
    p.rows[0].episode = 38;
    assert!(p.save().is_err());
    assert!(Project::open(&p.encode_session().unwrap()).is_err());
    p.rows[0].episode = 37;
    p.model = Some(Model::rule("0, 0", 2, 2).unwrap());
    assert!(p.save().is_err());
    assert!(Project::open(&p.encode_session().unwrap()).is_err());
}

#[test]
fn a_reward_checkpoint_is_bound_to_the_frozen_simulator_and_goal() {
    use crate::geist::control::worker::{self, ResultData, Task};

    let mut p = Project::new(World::hover()).unwrap();
    p.problem.goal.horizon = 2;
    p.assign(Config {
        hidden: vec![],
        epochs: 2,
        episodes: 2,
        population: 2,
        ..Config::default()
    })
    .unwrap();
    let fit = p.fit(Method::Reward, 1, false, false).unwrap();
    let ResultData::Training(report) = worker::run(Task::Fit(Box::new(fit)), || false).unwrap()
    else {
        panic!("expected a reward fit");
    };
    p.accept(Method::Reward, *report, [8; 32], "local".into())
        .unwrap();
    let before = p.save().unwrap();
    let mut reopened = Project::open(&before).unwrap();
    assert!(reopened.fit(Method::Reward, 1, true, false).is_ok());
    reopened.problem.goal.effort += 1.;
    assert!(reopened.save().is_err());
    assert!(Project::open(&reopened.encode_session().unwrap()).is_err());
}

#[test]
fn portable_example_shares_only_selected_values_and_preserves_presence_without_the_reading() {
    let snapshot = Snapshot {
        schema: Schema {
            identity: "example".into(),
            revision: 3,
            inputs: ["visible", "unselected", "presence", "absent"]
                .map(|s| Channel::real(s, "m", -10., 10.))
                .to_vec(),
            outputs: vec![Channel::real("drive", "1", -10., 10.)],
        },
        values: vec![Some(1.25), Some(9.8123456), Some(6.777777), None],
    };
    let mut p = Project::new(World::Selection(snapshot.clone())).unwrap();
    p.rebind(mapping(&snapshot.schema, "?0,0,?2,?3", "0", 20, 20, true, false).unwrap())
        .unwrap();
    p.install(Model::rule("x1+x2+x3", 4, 1).unwrap(), "visibility".into())
        .unwrap();
    let preview = p.preview().unwrap();
    let bytes = Package::export(&p, &preview).unwrap();
    let example = Package::open(&bytes).unwrap().example;
    assert_eq!(example.values, [Some(1.25), None, Some(-10.), None]);
    assert_eq!(example.input, preview.input);
    assert_eq!(example.output, preview.output);
    assert_eq!(example.commands, preview.commands);
    assert_eq!(preview.values, snapshot.values);
    assert_eq!(preview, p.preview().unwrap());
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(!text.contains("9.8123456") && !text.contains("6.777777"));
}

#[test]
fn measured_feature_can_learn_dynamics_before_it_has_a_controller() {
    let start = teacher().snapshot().unwrap();
    let mut p = Project::new(World::Selection(start.clone())).unwrap();
    let binding = p.binding().clone();
    let original = p.save().unwrap();
    assert!(p.begin_measurements(vec![5.], vec![]).is_err());
    assert_eq!(p.save().unwrap(), original);
    p.begin_measurements(vec![0.], vec![]).unwrap();
    assert_eq!(p.binding().senses.len(), 2);
    let mut after = start.clone();
    after.values[0] = Some(0.5);
    let row = p.measured_step(7, &[0.5], &after).unwrap();
    assert_eq!(row.input, vec![0., 0.5]);
    assert_eq!(row.target, vec![0.5]);
    p.validate_addition(&row).unwrap();
    p.rows.push(row.clone());
    assert!(p.validate_addition(&row).is_err());
    after.values[0] = Some(0.25);
    let next = p.measured_step(7, &[-0.25], &after).unwrap();
    assert_eq!(next.input, vec![0.5, -0.25]);
    assert_eq!(
        p.measured_step(8, &[0.25], &after).unwrap().input,
        vec![0., 0.25]
    );
    after.schema.revision += 1;
    assert!(p.measured_step(7, &[0.], &after).is_err());
    p.set_rows(vec![row, next]).unwrap();
    let mut p = Project::open(&p.save().unwrap()).unwrap();
    let transition = Model::dense(vec![2, 1], vec![vec![1., 1.]], vec![vec![0.]]).unwrap();
    p.install(transition, "measured dynamics".into()).unwrap();
    p.warm_start().unwrap();
    let report = train::fit(&p.rows, &p.config, p.model.as_ref(), None, 1, || false).unwrap();
    p.accept(Method::Demonstrations, report, [2; 32], "local".into())
        .unwrap();
    p.use_prediction().unwrap();
    assert_eq!(p.binding(), &binding);
    assert!(p.model.is_none() && p.rows.is_empty());
    let mut sim = Simulation::new(&p.problem, None).unwrap();
    sim.advance().unwrap();
    assert!(sim.state()[0].abs() < 1e-9);
    p.fit(Method::Reward, 1, false, false).unwrap();
}
