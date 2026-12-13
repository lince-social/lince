//! Exercise the registered worker protocol, private branch products and
//! offline replay. Process confinement is a separate launcher concern.
use ::geist::{Config, Transition, WorldModel};
use lince_laboratory::geist::{
    adoption::{Branch, Product},
    archive::{self, Selection},
    digest,
    goals::{Cost, Freedom, Outcome, Session},
    learning::{
        self, Study,
        network::{Network, Schema},
        package::{self, Binding, Prepared},
        predict::{self, Bell},
        swing::{self, Conditions, Pulse, Split, Start},
        training,
    },
    runtime::{Decision, Motion, Pendulum, Torque},
    worker::{self, Capture, Evidence, InputData, Subject},
};
use serde_json::Value;
use std::cell::Cell;

fn fixture() -> Value {
    let manifest: Value =
        serde_json::from_str(include_str!("fixtures/geist/v1/manifest.json")).unwrap();
    assert_eq!(manifest["version"], 1);
    assert_eq!(manifest["encoder"], "geist-json-1");
    manifest
}

fn decimal(value: &Value) -> u64 {
    value.as_str().unwrap().parse().unwrap()
}

fn admit(subject: Subject, limit: Option<u64>) -> (Session, InputData) {
    let mut draft = subject.draft();
    if let Some(steps) = limit {
        // Intentionally under-reserve to exercise preflight in the child.
        draft.budget.steps = steps;
    }
    let experiment = subject.resolve(draft.clone()).unwrap();
    let mut cost = subject.cost(&experiment).unwrap();
    cost.steps = cost.steps.min(draft.budget.steps);
    let mut session = Session::new(experiment).unwrap();
    let ticket = session
        .reserve(
            *draft.methods.first().unwrap(),
            *draft.products.first().unwrap(),
            cost,
        )
        .unwrap();
    (
        session,
        InputData {
            subject,
            draft,
            ticket,
        },
    )
}

fn evaluate(input: &InputData) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(input).unwrap();
    worker::evaluate(&bytes, &digest(&bytes))
}

fn run(subject: Subject) -> Capture {
    let (mut session, input) = admit(subject, None);
    let answer = evaluate(&input).unwrap();
    let source = input.subject.offer().unwrap().base;
    let report = worker::decode(&answer, input.ticket, source).unwrap();
    session
        .settle(
            input.ticket,
            Some(Cost {
                steps: report.steps,
                ..Cost::default()
            }),
        )
        .unwrap();
    assert_eq!(
        session.remaining().steps + report.steps,
        input.draft.budget.steps
    );
    assert_eq!(session.remaining().remote_calls, 0);
    Capture {
        input,
        report,
        elapsed_ms: 0,
        enforcement: "in-process protocol test".into(),
    }
}

fn result(capture: &Capture) -> &learning::Report {
    let Evidence::Learning(report) = &capture.report.evidence else {
        panic!("unexpected evidence for a learning study");
    };
    assert_eq!(report.feasible, capture.report.feasible);
    assert_eq!(report.simulated_steps, capture.report.steps);
    report
}

/// Drop the writer lease before opening the branch again. The policy must
/// survive independently of the checkpoint and the archived experiment.
fn keep(capture: &Capture, product: Product) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let actor = digest(b"local-test-author");
    let subject = &capture.input.subject;
    let selection = Selection {
        index: 0,
        parent: None,
        actor,
        transaction: archive::transaction(actor, None, capture, 0).unwrap(),
    };
    let proposal = capture.prepare(subject, selection).unwrap();
    let root = {
        let mut branch = Branch::open(dir.path()).unwrap();
        assert!(
            branch
                .publish(&proposal, |_| Err("expired grant".into()))
                .is_err()
        );
        assert_eq!(branch.head().unwrap(), None);
        branch
            .publish(&proposal, |m| archive::revalidate(m, subject))
            .unwrap()
    };
    let branch = Branch::open(dir.path()).unwrap();
    assert_eq!(branch.head().unwrap(), Some(root));
    let reopened = archive::reopen(&branch, root).unwrap();
    assert_eq!(reopened.report.ticket, capture.report.ticket);
    let products = branch.manifest(root).unwrap().products;
    assert_eq!(
        products.contains_key(&Product::State),
        result(capture).checkpoint.is_some()
    );
    assert_eq!(
        products.contains_key(&Product::Policy),
        result(capture).artifact.is_some()
    );
    let public: Value = serde_json::from_slice(&archive::public_view(&reopened).unwrap()).unwrap();
    assert_eq!(
        public,
        serde_json::json!({
            "version": 1,
            "outcome": capture.input.draft.outcome,
            "feasible": capture.report.feasible,
            "steps": capture.report.steps,
        })
    );
    let bytes = branch.product(root, product).unwrap();
    let expected = match product {
        Product::State => result(capture).checkpoint.as_deref(),
        Product::Policy => result(capture).artifact.as_deref(),
        _ => panic!("unexpected learning product"),
    };
    assert!(expected == Some(bytes.as_slice()));
    bytes
}

#[test]
fn protocol_rejects_a_changed_source_retired_ticket_and_insufficient_budget() {
    let subject = Subject::Learn(Study::Forecast { updates: 1 });
    assert_eq!(subject.draft().seed, 42);
    assert_eq!(Study::Bell.seed().unwrap(), 42);
    assert_eq!(Study::Wind.seed().unwrap(), decimal(&fixture()["seed"]));
    let (_, input) = admit(subject.clone(), None);
    let bytes = serde_json::to_vec(&input).unwrap();
    let source = input.subject.offer().unwrap().base;
    let mut registered = lince_laboratory::METHODS
        .iter()
        .filter(|m| m.name == worker::NAME);
    let method = registered.next().unwrap();
    assert!(registered.next().is_none());
    let answer = (method.run)(&bytes, &digest(&bytes)).unwrap();
    assert!(worker::decode(&answer, input.ticket, source).is_ok());
    let mut stale = input.ticket;
    stale.epoch += 1;
    assert!(worker::decode(&answer, stale, source).is_err());
    assert!(worker::decode(&answer, input.ticket, digest(b"changed")).is_err());
    assert!(worker::evaluate(&bytes, &source).is_err());
    assert!(worker::run(&input, || true).is_err());

    let (_, limited) = admit(subject, Some(1));
    assert_eq!(evaluate(&limited).unwrap_err(), "step limit");
    let stopped = Cell::new(false);
    let _ = worker::run(&limited, || stopped.replace(true));
    assert!(!stopped.get());
    let mut changed = input;
    changed.subject = Subject::Learn(Study::Forecast { updates: 2 });
    assert!(evaluate(&changed).is_err());
    let swing = Subject::Learn(Study::Demonstrate { target_degrees: 20 });
    let mut draft = swing.draft();
    draft.freedom = Freedom::Only(Default::default());
    assert!(swing.resolve(draft).is_err());
    let epoch = Subject::Epoch(Study::Bell);
    assert!(epoch.resolve(epoch.draft()).is_err());
}

#[test]
fn a_pre_batch_stop_preserves_state_but_grants_no_policy() {
    let seed = 27;
    let study = Study::Swing {
        seed,
        epochs: 2,
        reinforcement: false,
    };
    let pause = |subject| {
        let (mut session, input) = admit(subject, None);
        assert_eq!(input.draft.seed, seed);
        // Let the dispatcher admit the study, then withhold the first batch.
        let dispatched = Cell::new(false);
        let report = worker::run(&input, || dispatched.replace(true)).unwrap();
        assert_eq!(report.steps, 0);
        session.settle(input.ticket, Some(Cost::default())).unwrap();
        assert_eq!(session.remaining().steps, input.draft.budget.steps);
        let capture = Capture {
            input,
            report,
            elapsed_ms: 0,
            enforcement: "cooperative stop".into(),
        };
        assert!(result(&capture).artifact.is_none());
        assert_eq!(result(&capture).evidence["stopped"], true);
        keep(&capture, Product::State)
    };
    let checkpoint = pause(Subject::Learn(study));
    let repeated = pause(Subject::Learn(Study::Resume {
        checkpoint: checkpoint.clone(),
    }));
    assert!(checkpoint == repeated);
    let invalid = Study::Replay {
        artifact: checkpoint.clone(),
        target_degrees: 20,
    };
    assert!(invalid.seed().is_err());
    let mut bad: Value = serde_json::from_slice(&checkpoint).unwrap();
    bad["engine"] = "different solver".into();
    let mismatched = Study::Resume {
        checkpoint: serde_json::to_vec(&bad).unwrap(),
    };
    assert!(mismatched.seed().is_err());
    let subject = Subject::Learn(mismatched);
    assert!(subject.resolve(subject.draft()).is_err());
}

#[test]
fn dense_replay_retains_its_original_seed_before_sealing() {
    let seed = 17;
    let actor = Network::new(Schema::AngleRateTarget, seed);
    let study = Study::Replay {
        artifact: package::export_network(&actor, seed, false, 1).unwrap(),
        target_degrees: 10,
    };
    assert_eq!(study.seed().unwrap(), seed);
    let subject = Subject::Learn(study);
    let mut draft = subject.draft();
    assert_eq!(draft.seed, seed);
    draft.seed = decimal(&fixture()["seed"]);
    assert!(subject.resolve(draft).is_err());
}

#[test]
fn demonstrations_replay_as_manual_actions_and_train_a_separate_policy() {
    let fixture = fixture();
    let contract = &fixture["swing"];
    let targets: Vec<u8> = serde_json::from_value(contract["targets_deg"].clone()).unwrap();
    let dt_ns = decimal(&contract["dt_ns"]);
    let period_ns = decimal(&contract["period_ns"]);
    let steps = contract["steps"].as_u64().unwrap();
    let tolerance = contract["tolerance_deg"].as_f64().unwrap();
    assert_eq!(period_ns, swing::PERIOD_NS);
    for target_degrees in targets {
        let capture = run(Subject::Learn(Study::Demonstrate { target_degrees }));
        let report = result(&capture);
        assert!(report.feasible);
        assert_eq!(report.simulated_steps, 4 * steps);
        assert_eq!(report.evidence["passive"]["feasible"], false);
        let choices: Vec<Pulse> =
            serde_json::from_value(report.evidence["actions"].clone()).unwrap();
        assert_eq!(
            choices.len() as u64,
            contract["decisions"].as_u64().unwrap()
        );
        assert_eq!(steps * dt_ns, choices.len() as u64 * period_ns);
        assert!(choices.contains(&Pulse::Pass) && choices.contains(&Pulse::Positive));
        let replay = swing::record(Start::rest(target_degrees), &choices).unwrap();
        assert!(replay.score.feasible && replay.score.peaks.len() >= 4);
        assert!(
            replay
                .score
                .peaks
                .iter()
                .all(|p| { (p.angle_deg.abs() - f64::from(target_degrees)).abs() <= tolerance })
        );
        let actual = predict::from_swing(&replay, capture.report.source).unwrap();
        assert_eq!(actual.len(), choices.len());
        for (row, action) in actual.iter().zip(choices) {
            assert_eq!(row.action, [action.torque() as f32]);
        }
    }

    let seed = decimal(&fixture["seed"]);
    let start = training::starts(Split::Train)[0];
    let demo = swing::trial(start, Conditions::Nominal, dt_ns, true, |o| {
        Ok(swing::teacher(o))
    })
    .unwrap();
    let initial = Network::new(Schema::AngleRateTarget, seed);
    let (policy, counts) = training::fine_tune(initial, &[demo], seed, 1, || false).unwrap();
    assert!(counts.iter().all(|&count| count > 0));
    let artifact = package::export_network(&policy, seed, false, 1).unwrap();
    let replay = run(Subject::Learn(Study::Replay {
        artifact,
        target_degrees: 10,
    }));
    assert!(replay.replay().unwrap());
    let saved = keep(&replay, Product::Policy);
    let reopened = Prepared::open(&saved).unwrap();
    let repeated = swing::trial(Start::rest(10), Conditions::Nominal, dt_ns, true, |o| {
        reopened.choose(o).map_err(String::from)
    })
    .unwrap();
    let actions: Vec<_> = repeated.frames.iter().map(|f| f.requested).collect();
    assert_eq!(
        result(&replay).evidence["actions"],
        serde_json::to_value(actions).unwrap()
    );
    assert_eq!(repeated.score.feasible, replay.report.feasible);
}

#[test]
fn external_model_golden_vectors_and_closed_loop_performance_are_distinct() {
    let (manifest, payload) = package::affine_example();
    let capture = run(Subject::Learn(Study::Import {
        manifest: manifest.clone(),
        payload: payload.clone(),
    }));
    assert!(capture.report.feasible);
    assert_eq!(capture.report.steps, 0);
    let artifact = keep(&capture, Product::Policy);
    let prepared = Prepared::open(&artifact).unwrap();
    for v in &manifest.vectors {
        assert_eq!(prepared.choose(v.observation).unwrap(), v.choice);
    }
    let binding = Binding {
        grant: 9,
        ..Binding::default()
    };
    let mut instance = prepared.attach(binding).unwrap();
    assert!(instance.sample(0, [true; 3]).is_err());
    instance.activate(9, true).unwrap();
    let request = instance.sample(0, [true; 3]).unwrap().unwrap();
    let frame = Some(manifest.vectors[0].observation);
    assert!(instance.resolve(request, 0, 8, frame).is_err());
    assert_eq!(
        instance.resolve(request, 0, 9, frame).unwrap(),
        (Decision::Apply(Torque(-0.5)), swing::PERIOD_NS)
    );
    assert_eq!(instance.release(), Decision::Release);

    // At exact rest all logits tie. The graph passes import but produces no swings.
    let replay = run(Subject::Learn(Study::Replay {
        artifact,
        target_degrees: 20,
    }));
    assert!(!replay.report.feasible);
    assert_eq!(
        result(&replay).evidence["score"]["peaks"],
        serde_json::json!([])
    );
    assert_eq!(
        replay.report.steps,
        fixture()["swing"]["steps"].as_u64().unwrap()
    );

    let mut wrong = manifest.clone();
    wrong.version += 1;
    let (_, unknown) = admit(
        Subject::Learn(Study::Import {
            manifest: wrong,
            payload: payload.clone(),
        }),
        None,
    );
    assert!(evaluate(&unknown).is_err());
    let mut corrupted = payload;
    corrupted[0] ^= 1;
    let (_, damaged) = admit(
        Subject::Learn(Study::Import {
            manifest,
            payload: corrupted,
        }),
        None,
    );
    assert!(evaluate(&damaged).is_err());
}

#[test]
fn imported_cadence_keeps_the_same_physical_exam_and_action_horizon() {
    for period_ns in [50_000_000_u64, 75_000_000] {
        let (mut manifest, payload) = package::affine_example();
        manifest.period_ns = period_ns;
        let imported = run(Subject::Learn(Study::Import { manifest, payload }));
        let artifact = keep(&imported, Product::Policy);
        let replay = run(Subject::Learn(Study::Replay {
            artifact,
            target_degrees: 20,
        }));
        let e = &result(&replay).evidence;
        let samples = e["samples"].as_array().unwrap();
        assert_eq!(samples[0]["duration_ns"], period_ns);
        assert_eq!(
            e["actions"].as_array().unwrap().len() as u64,
            20_000_000_000_u64.div_ceil(period_ns)
        );
        assert_eq!(replay.report.steps, 20_000);
        assert!(!replay.report.feasible);
    }
}

#[test]
fn karma_is_a_self_contained_wind_product_after_reopening() {
    let fixture = fixture();
    let wind = &fixture["wind"];
    let capture = run(Subject::Learn(Study::Wind));
    assert!(result(&capture).checkpoint.is_none());
    let distillation: learning::Report =
        serde_json::from_value(result(&capture).evidence["distillation"].clone()).unwrap();
    assert_eq!(distillation.evidence["teacher"]["fit_gust"], "Reference");
    assert_eq!(
        distillation.evidence["teacher"]["distillation_samples"],
        500
    );
    assert_eq!(capture.report.steps, 405_000 + distillation.simulated_steps);
    if let Some(artifact) = distillation.artifact {
        assert!(package::is_wind(&artifact));
        let replay = run(Subject::Learn(Study::Replay {
            artifact,
            target_degrees: 20,
        }));
        assert_eq!(result(&replay).evidence["checked_karma_decisions"], 1_500);
        assert_eq!(
            result(&replay).evidence["reference_reversed_shifted"],
            distillation.evidence["reference_reversed_shifted"]
        );
    } else {
        assert!(!distillation.feasible);
    }
    let artifact = keep(&capture, Product::Policy);
    let rule = package::offline_rule(&artifact).unwrap();
    let fitted = rule.rule();
    let edited = run(Subject::Rule {
        stiffness: fitted.k_nm_per_rad,
        damping: fitted.c_nm_s_per_rad,
        sense_wind: fitted.reads_wind_nm,
    });
    assert_eq!(edited.report.steps, 45_000);
    assert!(result(&edited).evidence.get("search").is_none());
    assert!(keep(&edited, Product::Policy) == artifact);
    for d in wind["force_n"].as_array().unwrap() {
        let wind_nm = Some(d.as_f64().unwrap() * Pendulum::default().length_m * 0.1_f64.cos());
        let proposal = rule.torque(0.1, 0.2, wind_nm);
        assert_eq!(proposal, rule.evaluate(0.1, 0.2, wind_nm, true).unwrap());
        assert!(proposal.unwrap().abs() <= wind["torque_nm"].as_f64().unwrap());
    }
    let subject = Subject::Learn(Study::Replay {
        artifact,
        target_degrees: 20,
    });
    assert_eq!(subject.draft().outcome, Some(Outcome::StableBob));
    let repeated = run(subject);
    let trials = &result(&repeated).evidence["reference_reversed_shifted"];
    assert_eq!(
        trials,
        &result(&capture).evidence["reference_reversed_shifted"]
    );
    assert_eq!(trials.as_array().unwrap().len(), 3);
    for metrics in trials.as_array().unwrap() {
        let angle =
            metrics["angle_rad"].as_f64().unwrap() + metrics["angle_bound"].as_f64().unwrap();
        let speed =
            metrics["rate_rad_s"].as_f64().unwrap() + metrics["rate_bound"].as_f64().unwrap();
        let feasible = angle.to_degrees() < wind["angle_deg"].as_f64().unwrap()
            && speed < wind["rate_rad_s"].as_f64().unwrap()
            && metrics["free"].as_bool().unwrap();
        assert_eq!(metrics["feasible"], feasible);
    }
}

// Reconstruct training trajectories from the independent particle recurrence.
// The worker captures its transitions through the ordinary authority boundary.
fn check_forecast(updates: u16) {
    let fixture = fixture();
    let spec = &fixture["particle"];
    let trajectories = spec["trajectories"].as_u64().unwrap();
    let train = spec["train"].as_u64().unwrap();
    let horizon = spec["horizon"].as_u64().unwrap();
    let windows = spec["held_windows"].as_u64().unwrap();
    let capture = run(Subject::Learn(Study::Forecast { updates }));
    let report = result(&capture);
    assert_eq!(
        report.simulated_steps,
        trajectories * 16 + windows * horizon
    );
    assert!(report.artifact.is_none());
    let mut rows = Vec::new();
    for id in 0..train {
        let phase = id as f32 * 0.73;
        let mut state = [phase.sin() * 0.7, phase.cos() * 0.3];
        for i in 0..16 {
            let force = (phase + i as f32 * 0.31).sin() * 0.5;
            let v = 0.95 * state[1] - 0.1 * state[0] + 0.1 * force;
            let next = [state[0] + 0.1 * v, v];
            rows.push(Transition {
                observation: state,
                action: [force],
                next_observation: next,
            });
            state = next;
        }
    }
    let mut model = WorldModel::<2, 8, 1>::new(Config::default(), 42).unwrap();
    for _ in 0..updates {
        model.train_step(&rows).unwrap();
    }
    let phase = train as f32 * 0.73;
    let actions: Vec<_> = (0..horizon)
        .map(|i| [(phase + i as f32 * 0.31).sin() * 0.5])
        .collect();
    let prediction = model
        .rollout(&[phase.sin() * 0.7, phase.cos() * 0.3], &actions)
        .unwrap();
    let observed: Vec<[f32; 8]> =
        serde_json::from_value(report.evidence["held_probe"].clone()).unwrap();
    assert_eq!(prediction, observed);
    assert_eq!(
        report.evidence["latent_mse"].as_array().unwrap().len() as u64,
        horizon
    );
    let owner = report.evidence["owner_mse"].as_array().unwrap();
    assert_eq!(owner.len() as u64, horizon);
    assert!(owner.iter().all(|e| e.as_f64() == Some(0.0)));
}

#[test]
fn particle_probe_is_an_uninterrupted_held_trajectory() {
    check_forecast(2);
}

#[test]
#[ignore = "Full particle training and independent 2000-update reference"]
fn particle_forecast_matches_the_full_reference() {
    check_forecast(2_000);
}

#[test]
#[ignore = "Complete JEPA shadow fit and 100 exhaustive replans"]
fn bell_predictions_never_replace_owner_contact_measurements() {
    let fixture = fixture();
    let spec = &fixture["bell"];
    let capture = run(Subject::Learn(Study::Bell));
    let report = result(&capture);
    assert!(report.feasible && report.artifact.is_none());
    let comparisons = report.evidence["predicted_and_checked"].as_array().unwrap();
    let calibration = &report.evidence["event_calibration"];
    let probe = &report.evidence["contact_probe"];
    assert_eq!(probe["latent_mse"], 0.);
    for (start, outcome) in [("reference", "predicted"), ("query", "owner")] {
        let initial = serde_json::from_value(probe[start].clone()).unwrap();
        let plan = serde_json::from_value(probe[outcome]["plan"].clone()).unwrap();
        let replay = predict::simulate(initial, plan).unwrap();
        assert_eq!(replay.contact, outcome == "owner");
        assert_eq!(replay.feasible(), outcome == "predicted");
    }
    assert_eq!(report.evidence["passive"]["strikes"], 0);
    assert_eq!(report.evidence["full_searches"], 100);
    assert!((0.0..=1.0).contains(&calibration["held_brier_score"].as_f64().unwrap()));
    assert!(
        report.evidence["owner_search_steps"].as_u64().unwrap()
            >= report.evidence["shortlist_verification_steps"]
                .as_u64()
                .unwrap()
    );
    assert_eq!(
        comparisons.len() as u64,
        spec["alternatives"].as_u64().unwrap()
    );
    let mut rejected_contact = false;
    for pair in comparisons {
        let plan = serde_json::from_value(pair[1]["plan"].clone()).unwrap();
        let verified = predict::simulate(Bell::default(), plan).unwrap();
        assert_eq!(pair[1]["strikes"], verified.strikes);
        assert_eq!(pair[1]["contact"], verified.contact);
        if verified.contact {
            rejected_contact = true;
            assert!(!verified.feasible());
        }
    }
    assert!(rejected_contact);
    let actions: Vec<i8> = serde_json::from_value(report.evidence["applied"].clone()).unwrap();
    assert_eq!(actions.len(), 100);
    let mut motion = Motion::default();
    let mut strikes = 0;
    let mut contact = false;
    let mut last_push = None;
    let model = Pendulum::default();
    for (tick, sign) in actions.into_iter().enumerate() {
        assert!((-1..=1).contains(&sign));
        if sign != 0 {
            if let Some(previous) = last_push {
                assert!(tick - previous >= 10);
            }
            last_push = Some(tick);
            model.impulse(&mut motion, f64::from(sign) * 0.20).unwrap();
        }
        for _ in 0..20 {
            let before = motion.angle;
            model.step(&mut motion, 0.0, 1_000_000).unwrap();
            strikes += u32::from(before < 0.05 && motion.angle >= 0.05);
            contact |= motion.angle <= -0.08;
        }
    }
    assert_eq!(spec["strikes"], strikes);
    assert_eq!(spec["neighbor_contact"], contact);
    assert_eq!(report.evidence["owner"]["strikes"], strikes);
    assert_eq!(report.evidence["owner"]["contact"], contact);
}

fn compare_checkpoint(reinforcement: bool) {
    let seed = decimal(&fixture()["seed"]);
    let study = Study::Swing {
        seed,
        epochs: 2,
        reinforcement,
    };
    let first = run(Subject::Epoch(study.clone()));
    assert!(first.report.steps <= 4_800_000);
    assert!(result(&first).artifact.is_none());
    assert_eq!(result(&first).evidence["epoch_boundary"], true);
    let checkpoint = keep(&first, Product::State);
    assert!(Prepared::open(&checkpoint).is_err());
    let second = run(Subject::Epoch(Study::Resume { checkpoint }));
    assert!(second.report.steps <= 11_620_000);
    let uninterrupted = run(Subject::Learn(study));
    assert!(result(&second).checkpoint == result(&uninterrupted).checkpoint);
    assert!(result(&second).artifact == result(&uninterrupted).artifact);
    assert_eq!(
        result(&second).evidence["learned"],
        result(&uninterrupted).evidence["learned"]
    );
    let cost = &result(&second).evidence["block_cost"];
    assert_eq!(cost["complete"], true);
    assert_eq!(cost["epochs_remaining"], 0);
    let regenerated: u64 = if reinforcement { 0 } else { 3_840_000 };
    assert_eq!(cost["regenerated_steps"], regenerated);
    assert_eq!(
        first.report.steps + second.report.steps,
        uninterrupted.report.steps + regenerated
    );
    let artifact = keep(&second, Product::Policy);
    assert!(training::Trainer::resume(&artifact).is_err());
    let replay = run(Subject::Learn(Study::Replay {
        artifact,
        target_degrees: 20,
    }));
    assert_eq!(
        result(&replay).evidence["actions"],
        result(&second).evidence["actions"]
    );
    assert_eq!(
        result(&replay).evidence["samples"],
        result(&second).evidence["samples"]
    );
    let feasible = result(&replay).evidence["score"]["feasible"]
        .as_bool()
        .unwrap();
    assert_eq!(replay.report.feasible, feasible);
}

#[test]
#[ignore = "Two complete supervised epochs, resumed and uninterrupted"]
fn supervised_checkpoint_survives_a_private_branch_round_trip() {
    compare_checkpoint(false);
}

#[test]
#[ignore = "Two complete reinforcement epochs, resumed and uninterrupted"]
fn reinforcement_checkpoint_survives_a_private_branch_round_trip() {
    compare_checkpoint(true);
}
