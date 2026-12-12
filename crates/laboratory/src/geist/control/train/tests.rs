use super::*;
use std::cell::Cell;

fn linear() -> Config {
    Config {
        seed: 17,
        hidden: vec![],
        epochs: 8,
        batch: 3,
        learning_rate: 0.05,
        ..Config::default()
    }
}

fn rows() -> Vec<Example> {
    (0..12)
        .flat_map(|episode| {
            (0..4).map(move |i| {
                let x = 37. + 0.5 * episode as f64 + i as f64;
                Example {
                    episode,
                    input: vec![x],
                    target: vec![2. * x - 9.],
                }
            })
        })
        .collect()
}

fn round_trip(cp: &Checkpoint) -> Checkpoint {
    serde_json::from_slice(&serde_json::to_vec(cp).unwrap()).unwrap()
}

fn same_run(left: &Report, right: &Report) {
    assert_eq!(
        serde_json::to_vec(&left.checkpoint).unwrap(),
        serde_json::to_vec(&right.checkpoint).unwrap()
    );
    assert_eq!(left.model.bytes().unwrap(), right.model.bytes().unwrap());
    assert_eq!(left.test, right.test);
    assert_eq!(left.stress, right.stress);
}

#[test]
fn validation_and_test_never_contribute_to_normalization_or_gradients() {
    let config = linear();
    let mut data = rows();
    let partitions = config.partitions(&data).unwrap();
    assert_eq!(
        partitions.values().filter(|&&s| s == Split::Train).count(),
        8
    );
    data.reverse();
    assert_eq!(config.partitions(&data).unwrap(), partitions);
    // A fixed, nonzero initializer checks the inverse coordinate transform.
    let initial = Model::dense(vec![1, 1], vec![vec![2.]], vec![vec![-9.]]).unwrap();
    let original = fit(&data, &config, Some(&initial), None, 1, || false).unwrap();
    for row in &mut data {
        if partitions[&row.episode] == Split::Test {
            row.input[0] += 10_000.;
            row.target[0] = 1_000_000.;
        }
    }
    let changed = fit(&data, &config, Some(&initial), None, 1, || false).unwrap();
    assert_eq!(original.checkpoint.history(), changed.checkpoint.history());
    assert_eq!(
        original.model.bytes().unwrap(),
        changed.model.bytes().unwrap()
    );
    assert!(changed.test.is_none() && changed.stress.is_none());
    let mut output = [0.];
    changed
        .model
        .prepare()
        .unwrap()
        .infer(&[123.], &mut output)
        .unwrap();
    assert!((output[0] - 237.).abs() < 1e-8);
}

#[test]
fn single_episode_is_training_only_and_explicit_partitions_override_synthetic_stress() {
    let data = rows();
    let mut config = linear();
    let first = fit(&data[..4], &config, None, None, config.epochs, || false).unwrap();
    assert!(first.complete && !first.has_validation);
    assert!(first.test.is_none() && first.stress.is_none());
    assert!(
        first
            .checkpoint
            .history()
            .iter()
            .all(|e| e.validation.is_none())
    );
    config.splits = [
        (0, Split::Train),
        (1, Split::Validation),
        (2, Split::Test),
        (3, Split::Stress),
    ]
    .into();
    let report = fit(&data[..16], &config, None, None, config.epochs, || false).unwrap();
    assert!(report.complete && report.has_validation);
    assert_eq!(report.split_counts, [4; 4]);
    assert!(report.test.is_some() && report.stress.is_some() && !report.synthetic_stress);
    assert!(config.fit_steps(&data[..20], None, 1).is_err());
}

#[test]
fn frozen_best_survives_epoch_slicing_and_mid_batch_dispatch_boundaries() {
    let mut config = linear();
    config.hidden = vec![6, 4];
    let data = rows();
    let expected = config.fit_steps(&data, None, config.epochs).unwrap();
    let whole = fit(&data, &config, None, None, config.epochs, || false).unwrap();
    assert_eq!(expected, whole.steps);
    assert_eq!(whole.checkpoint.steps(), whole.steps);
    assert!(whole.complete && whole.synthetic_stress);
    assert_eq!(whole.checkpoint.history().len(), config.epochs as usize + 1);
    let best = &whole.checkpoint.history()[whole.best_epoch as usize];
    assert!(
        whole
            .checkpoint
            .history()
            .iter()
            .all(|e| e.validation >= best.validation)
    );
    let mut machine = whole.model.prepare().unwrap();
    let partitions = config.partitions(&data).unwrap();
    let mut from_model = 0.;
    for row in data
        .iter()
        .filter(|r| partitions[&r.episode] == Split::Validation)
    {
        let mut y = [0.];
        machine.infer(&row.input, &mut y).unwrap();
        from_model += (y[0] - row.target[0]).powi(2);
    }
    assert_eq!(whole.validation, from_model / whole.split_counts[1] as f64);
    let first = fit(&data, &config, None, None, 1, || false).unwrap();
    assert_eq!(first.epochs, 1);
    assert!(!first.complete && !first.stopped);
    let polls = Cell::new(0);
    let partial = fit(
        &data,
        &config,
        None,
        Some(&round_trip(&first.checkpoint)),
        1,
        || {
            polls.set(polls.get() + 1);
            polls.get() > 2
        },
    )
    .unwrap();
    assert!(partial.stopped);
    assert_eq!(partial.steps, (config.batch * 2) as u64);
    let cp = round_trip(&partial.checkpoint);
    let remaining = config.fit_steps(&data, Some(&cp), config.epochs).unwrap();
    let rest = fit(&data, &config, None, Some(&cp), config.epochs, || false).unwrap();
    assert_eq!(remaining, rest.steps);
    assert_eq!(whole.steps, first.steps + partial.steps + rest.steps);
    same_run(&whole, &rest);
    assert!(fit(&data, &config, None, Some(&rest.checkpoint), 1, || false).is_err());
}

#[test]
fn resume_rejects_changed_or_corrupt_data_without_publishing_partial_updates() {
    let mut config = linear();
    let mut data = rows();
    let report = fit(&data, &config, None, None, 1, || false).unwrap();
    let mut encoded = serde_json::to_value(&report.checkpoint).unwrap();
    encoded["state"]["params"][0] = serde_json::json!(99.0);
    let forged = serde_json::from_value(encoded).unwrap();
    assert!(config.fit_steps(&data, Some(&forged), 1).is_err());
    config.seed += 1;
    assert!(fit(&data, &config, None, Some(&report.checkpoint), 1, || false).is_err());
    config.seed -= 1;
    data[0].input[0] += 1.;
    assert!(fit(&data, &config, None, Some(&report.checkpoint), 1, || false).is_err());
    data[0].input[0] = f64::NAN;
    assert!(fit(&data, &config, None, None, 1, || false).is_err());
    data[0].input.clear();
    assert!(fit(&data, &config, None, None, 1, || false).is_err());
    assert!(config.fit_steps(&[], None, 1).is_err());
    config.hidden = vec![usize::MAX];
    assert!(config.fit_steps(&rows(), None, 1).is_err());
}

#[test]
fn masked_cross_entropy_is_stable_and_can_learn_a_non_hinge_action() {
    let mut delta = [0.; 3];
    let (loss, correct) = dense::cross_entropy(
        &[500., 1e9, -500.],
        &[0., 0., 1.],
        Some(&[true, false, true]),
        &mut delta,
    )
    .unwrap();
    assert_eq!(loss, 1000.);
    assert!(!correct);
    assert_eq!(delta, [1., 0., -1.]);
    let mut config = Config {
        loss: Loss::CrossEntropy,
        epochs: 8,
        masks: vec![vec![true, false, true]; 24],
        ..linear()
    };
    let data: Vec<_> = (0..24)
        .map(|i| Example {
            episode: i / 2,
            input: vec![if i % 2 == 0 { -1. } else { 1. }],
            target: if i % 2 == 0 {
                vec![1., 0., 0.]
            } else {
                vec![0., 0., 1.]
            },
        })
        .collect();
    let model = Model::dense(vec![1, 3], vec![vec![0., 0., 0.]], vec![vec![0., 1e6, 0.]]).unwrap();
    let report = fit(&data, &config, Some(&model), None, config.epochs, || false).unwrap();
    assert!(report.validation < std::f64::consts::LN_2);
    assert_eq!(report.class_histogram, [8, 0, 8]);
    assert_eq!(
        report.checkpoint.history()[report.best_epoch as usize].validation_accuracy,
        Some(1.)
    );
    config.masks[0][0] = false;
    assert!(config.fit_steps(&data, None, 1).is_err());
}

fn reward(model: &Model, seed: u64, split: Split) -> Result<f64, String> {
    // A two-step plant. Model output is the increment applied to state.
    let mut policy = model.prepare()?;
    let mut command = [0.];
    let mut position = (seed % 5) as f64 * 0.001;
    for _ in 0..2 {
        policy.infer(&[position], &mut command)?;
        position += command[0] * if split == Split::Stress { 0.8 } else { 1. };
    }
    Ok(-(position - 1.).powi(2))
}

#[test]
fn paired_rollouts_recover_partial_generations_and_never_tune_on_final_scores() {
    let config = Config {
        population: 4,
        episodes: 3,
        ..linear()
    };
    let model = Model::dense(vec![1, 1], vec![vec![0.]], vec![vec![0.]]).unwrap();
    let task = [42; 32];
    let mut calls = vec![];
    let all = search(
        1,
        1,
        task,
        &config,
        Some(&model),
        None,
        config.epochs,
        |m, seed, split| {
            calls.push((split, seed));
            reward(m, seed, split)
        },
        || false,
    )
    .unwrap();
    assert!(all.complete);
    assert_eq!(all.steps, config.search_steps(None, config.epochs).unwrap());
    assert_eq!(all.steps, calls.len() as u64);
    assert!(all.validation > all.checkpoint.history()[0].validation.unwrap());
    for split in [Split::Test, Split::Stress] {
        let held: Vec<_> = calls.iter().filter(|(s, _)| *s == split).collect();
        assert_eq!(held.len(), config.episodes);
        for &(_, seed) in held {
            assert_eq!(calls.iter().filter(|(_, other)| *other == seed).count(), 1);
        }
    }
    // All candidate directions and the updated policy share starts.
    let first = config.episodes * 2;
    for other in 1..=config.population {
        let start = first + other * config.episodes;
        assert_eq!(
            &calls[first..first + config.episodes],
            &calls[start..start + config.episodes]
        );
    }
    for limit in [0, 2, 7, 9, 15, 18, 22, calls.len() - 1] {
        let polls = Cell::new(0);
        let part = search(
            1,
            1,
            task,
            &config,
            Some(&model),
            None,
            config.epochs,
            reward,
            || {
                polls.set(polls.get() + 1);
                polls.get() > limit
            },
        )
        .unwrap();
        assert!(part.stopped && !part.complete && part.test.is_none());
        assert_eq!(part.steps, limit as u64);
        let cp = round_trip(&part.checkpoint);
        let rest = search(
            1,
            1,
            task,
            &config,
            None,
            Some(&cp),
            config.epochs,
            reward,
            || false,
        )
        .unwrap();
        assert_eq!(part.steps + rest.steps, all.steps);
        same_run(&all, &rest);
        assert!(search(1, 1, [0; 32], &config, None, Some(&cp), 1, reward, || false).is_err());
    }
}

#[test]
fn bad_rewards_or_missing_generations_fail_early() {
    let mut config = linear();
    assert!(
        search(
            1,
            1,
            [0; 32],
            &config,
            None,
            None,
            1,
            |_, _, _| Ok(f64::NAN),
            || false
        )
        .is_err()
    );
    assert!(config.search_steps(None, 0).is_err());
    config.population = 3;
    assert!(config.search_steps(None, 1).is_err());
}

#[test]
fn teachers_reset_between_interleaved_episodes_and_respect_action_masks() {
    let teacher = Model::rule("m0 = m0 + x0; m0, -m0", 1, 2).unwrap();
    let data: Vec<_> = [7, 4, 7, 4]
        .map(|id| Example {
            episode: id,
            input: vec![1.],
            target: vec![],
        })
        .into();
    let captured = teacher_examples(&teacher, &data, Loss::Mse, &[], || false).unwrap();
    assert_eq!(captured[0].target, [1., -1.]);
    assert_eq!(captured[1].target, [1., -1.]);
    assert_eq!(captured[2].target, [2., -2.]);
    assert_eq!(captured[3].target, [2., -2.]);
    let masks = vec![vec![false, true]; 4];
    let captured = teacher_examples(&teacher, &data, Loss::CrossEntropy, &masks, || false).unwrap();
    assert!(captured.iter().all(|r| r.target == [0., 1.]));
    assert!(teacher_examples(&teacher, &data, Loss::CrossEntropy, &masks[..3], || false).is_err());
    assert!(teacher_examples(&teacher, &data, Loss::Mse, &[], || true).is_err());
    assert!(teacher_target(&[1., 2.], Loss::CrossEntropy, Some(&[false, false])).is_err());
}

#[test]
fn stopping_inside_an_expensive_batch_preserves_the_unapplied_gradient() {
    let config = Config {
        batch: 512,
        epochs: 1,
        ..Config::default()
    };
    let data: Vec<_> = (0..300)
        .map(|i| Example {
            episode: 4,
            input: vec![i as f64],
            target: vec![(i as f64).sin()],
        })
        .collect();
    let full = fit(&data, &config, None, None, 1, || false).unwrap();
    let polls = Cell::new(0);
    let part = fit(&data, &config, None, None, 1, || {
        polls.set(polls.get() + 1);
        polls.get() > 4
    })
    .unwrap();
    assert!(part.stopped);
    let n = data.len() as u64;
    assert!(part.steps > n && part.steps < 2 * n);
    let restored = round_trip(&part.checkpoint);
    let rest = fit(&data, &config, None, Some(&restored), 1, || false).unwrap();
    assert_eq!(full.steps, part.steps + rest.steps);
    same_run(&full, &rest);
}

#[test]
fn assess_a_frozen_stateful_policy_on_separate_interleaved_episodes() {
    let model = Model::rule("m0 = m0 + x0; m0", 1, 1).unwrap();
    let mut data: Vec<_> = (0..24)
        .map(|i| Example {
            episode: i % 6,
            input: vec![1.],
            target: vec![(1 + i / 6) as f64],
        })
        .collect();
    let config = linear();
    let result = evaluate(&data, &config, &model, || false).unwrap();
    assert_eq!(result.training.loss, 0.);
    assert_eq!(result.validation.unwrap().loss, 0.);
    assert_eq!(result.test.unwrap().loss, 0.);
    assert!(result.synthetic_stress);
    assert!(result.stress.unwrap().loss > 0.);
    assert!(evaluate(&data, &config, &model, || true).is_err());
    data[0].target.push(0.);
    assert!(evaluate(&data, &config, &model, || false).is_err());
}

#[test]
fn numerical_gradients_match_backpropagation_for_multilayer_regression_and_classification() {
    for loss in [Loss::Mse, Loss::CrossEntropy] {
        let config = Config {
            loss,
            hidden: vec![3, 4],
            ..linear()
        };
        let row = Example {
            episode: 0,
            input: vec![0.75, -0.1],
            target: vec![0., 0., 1.],
        };
        let job = Job {
            config: &config,
            layout: Layout::new(2, 3, &config.hidden).unwrap(),
            task: [0; 32],
            schedule: Schedule::search(&config).unwrap(),
            scaling: Scaling::identity(2, 3),
            stop: &|| false,
        };
        let mut params = job
            .layout
            .initialize(None, &job.scaling, config.seed)
            .unwrap();
        let mut buffers = dense::Buffers::new(&job.layout);
        let mask = Some(&[true, false, true][..]);
        buffers.accumulate(&job, &params, &row, mask).unwrap();
        let score = |values: &[f64]| {
            let policy = job.layout.export(values, &job.scaling).unwrap();
            let mut output = [0.; 3];
            policy
                .prepare()
                .unwrap()
                .infer(&row.input, &mut output)
                .unwrap();
            match loss {
                Loss::Mse => {
                    output
                        .iter()
                        .zip(&row.target)
                        .map(|(x, y)| (x - y).powi(2))
                        .sum::<f64>()
                        / 3.
                }
                Loss::CrossEntropy => {
                    dense::cross_entropy(&output, &row.target, mask, &mut [0.; 3])
                        .unwrap()
                        .0
                }
            }
        };
        for i in 0..params.len() {
            let old = params[i];
            params[i] = old + 1e-5;
            let above = score(&params);
            params[i] = old - 1e-5;
            let below = score(&params);
            params[i] = old;
            assert!((buffers.gradient[i] - (above - below) / 2e-5).abs() < 1e-7);
        }
    }
}

fn balancing() -> ppo::Request {
    use crate::geist::control::{project::Project, trial::World};
    let mut p = Project::new(World::default()).unwrap();
    p.problem.goal.horizon = 16;
    p.problem.binding.outputs = 2;
    p.problem.binding.gate = Some(1);
    ppo::Request {
        problem: p.problem,
        config: Config {
            hidden: vec![4],
            batch: 8,
            epochs: 2,
            episodes: 1,
            ..Config::default()
        },
        settings: ppo::Settings {
            episodes: 2,
            segment: 5,
            masks: vec![None, None, Some(1)],
            ..Default::default()
        },
        resume: None,
    }
}

#[test]
fn general_ppo_replays_masked_rollouts_and_bootstraps_at_segments() {
    let mut request = balancing();
    let first = request.clone().run(|| false).unwrap();
    let samples = &first.first_trajectory;
    assert!(first.test.is_none());
    assert!(!samples[0].allowed[2]);
    assert_ne!(samples[0].chosen, 2);
    assert!(samples[4].segment_end && !samples[4].horizon);
    let row = &samples[4];
    let delta = row.reward + request.settings.discount * samples[5].value - row.value;
    assert!((row.advantage - delta).abs() < 1e-10);
    let last = samples.last().unwrap();
    assert!(last.horizon && last.segment_end);
    assert!((last.advantage - last.reward + last.value).abs() < 1e-10);
    let bytes = serde_json::to_vec(&first.checkpoint).unwrap();
    request.resume = Some(first.checkpoint);
    request.verify(&first.model).unwrap();
    let mut restart = request.clone();
    restart.resume = Some(serde_json::from_slice(&bytes).unwrap());
    let left = request.clone().run(|| false).unwrap();
    let right = restart.run(|| false).unwrap();
    assert!(left.complete && left.test.is_some() && left.stress.is_some());
    assert_eq!(left.model.bytes().unwrap(), right.model.bytes().unwrap());
    assert_eq!(
        serde_json::to_vec(&left.checkpoint).unwrap(),
        serde_json::to_vec(&right.checkpoint).unwrap()
    );
    assert!(request.clone().run(|| true).is_err());
    request.settings.clip = 0.3;
    assert!(request.run(|| false).is_err());
}

#[test]
fn a_still_observation_cannot_be_an_exploration_environment() {
    use crate::geist::control::trial::World;
    let mut request = balancing();
    request.problem.world = World::Selection(request.problem.world.snapshot().unwrap());
    assert!(request.cost().is_err());
    let mut other = balancing();
    other.settings.masks[0] = Some(0);
    assert!(other.cost().is_err());
}

#[test]
fn a_native_encoder_can_predict_an_unseen_binding_and_export_the_readout() {
    let world = ::geist::WorldModel::<2, 8, 1>::new(::geist::Config::default(), 7).unwrap();
    let encoder = latent::encoder(&world).unwrap();
    let mut frozen = encoder.prepare().unwrap();
    let mut encoded = [0.; 8];
    frozen.infer(&[0.25, 0.5], &mut encoded).unwrap();
    for (v, expected) in encoded.into_iter().zip(world.encode(&[0.25, 0.5]).unwrap()) {
        assert!((v - f64::from(expected)).abs() < 1e-6);
    }
    let rows: Vec<_> = (0..12)
        .map(|episode| {
            let x = episode as f64 / 12.;
            Example {
                episode,
                input: vec![x, x * 0.5, 0.1],
                target: vec![x + 0.1, x * 0.5 + 0.1],
            }
        })
        .collect();
    let mut request = latent::Request {
        rows,
        config: Config {
            epochs: 2,
            hidden: vec![4],
            ..Default::default()
        },
        encoder,
        resume: None,
    };
    let first = request.clone().run(|| false).unwrap();
    assert_eq!(first.model.shape().unwrap(), (3, 2));
    assert!(first.latent_test.is_none());
    request.resume = Some(first.checkpoint);
    let last = request.clone().run(|| false).unwrap();
    last.checkpoint
        .verify(
            &request.encoder,
            &request.rows,
            &request.config,
            &last.model,
            2,
        )
        .unwrap();
    assert!(last.complete && last.readout_test.is_some());
    request.rows[0].input[0] += 0.1;
    assert!(request.clone().run(|| false).is_err());
    request.resume = None;
    request.encoder = Model::rule("0", 2, 1).unwrap();
    assert!(request.run(|| false).is_err());
}
