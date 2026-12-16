//! Integration across the same experiment, worker codec, evidence and branch
//! owners used by Laboratory. Measured wall time stays outside deterministic replay.
use lince_laboratory::geist::{
    adoption::{Branch, Product},
    archive::{self, Selection},
    digest,
    goals::{Action, Cost, Freedom, Method, Product as ResultKind, Session, Ticket},
    matrix::Matrix,
    runtime::Will,
    wind,
    worker::{self, Capture, Evidence, InputData, Subject},
};
use lince_worker::{CHILD_COMMAND, Cancel, Launcher};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

const FIXTURE: &[u8] = include_bytes!("fixtures/geist/v1/manifest.json");
const FIXTURE_SHA256: &str = "a84d01a02dbaeb0bd0d0a989b78cfd0d178a36c916c0c074b05c0bd085e46a08";

// Exercise the same resolved JSON features in the standalone optimized
// harness and the desktop dependency graph. A reordered nested map or a
// differently rounded section property changes the stored evidence digest.
#[test]
fn standalone_and_desktop_workers_share_the_evidence_encoding() {
    use lince_laboratory::geist::engineering::cantilever_deflection;

    let beam = cantilever_deflection(0.0, 10.0, 1.0, 0.04, 0.06).unwrap();
    let sample = serde_json::json!({"stage": 5, "evidence": {"unit": "m", "deflection": beam}});
    assert_eq!(
        serde_json::to_string(&sample).unwrap(),
        r#"{"stage":5,"evidence":{"unit":"m","deflection":0.00042087542087542086}}"#
    );
}

fn fixture() -> Value {
    assert!(FIXTURE.len() < 16_384);
    let expected: [u8; 32] =
        std::array::from_fn(|n| u8::from_str_radix(&FIXTURE_SHA256[2 * n..2 * n + 2], 16).unwrap());
    assert_eq!(<[u8; 32]>::from(Sha256::digest(FIXTURE)), expected);
    let v: Value = serde_json::from_slice(FIXTURE).unwrap();
    assert_eq!(v["version"], 1);
    assert_eq!(v["encoder"], "geist-json-1");
    v
}

fn decimal(v: &Value) -> u64 {
    let s = v.as_str().unwrap();
    let n: u64 = s.parse().unwrap();
    assert_eq!(s, n.to_string());
    n
}

fn run(subject: Subject) -> Capture {
    let draft = subject.draft();
    assert_eq!(draft.seed, decimal(&fixture()["seed"]));
    let task = subject.resolve(draft.clone()).unwrap();
    let ticket = Ticket {
        task: task.id().unwrap(),
        epoch: 0,
        trial: 1,
    };
    let input = InputData {
        subject,
        draft,
        ticket,
    };
    let bytes = serde_json::to_vec(&input).unwrap();
    let answer = worker::evaluate(&bytes, &digest(&bytes)).unwrap();
    let report = worker::decode(&answer, ticket, task.offer().base).unwrap();
    assert!(report.steps <= input.draft.budget.steps);
    assert!(worker::decode(&answer, Ticket { epoch: 1, ..ticket }, task.offer().base).is_err());
    Capture {
        input,
        report,
        elapsed_ms: 0,
        enforcement: "in-process codec fixture".into(),
    }
}

#[test]
fn sealed_experiment_rejects_wrong_digest_duplicate_fields_and_stale_authority() {
    let s = Subject::Wind;
    let mut draft = s.draft();
    let offer = s.offer().unwrap();
    let torque = offer
        .actions
        .iter()
        .find(|a| a.action == Action::Torque)
        .unwrap();
    draft.freedom = Freedom::Only([torque.clone()].into());
    let e = s.resolve(draft.clone()).unwrap();
    let input = InputData {
        subject: s,
        draft,
        ticket: Ticket {
            task: e.id().unwrap(),
            epoch: 0,
            trial: 1,
        },
    };
    let bytes = serde_json::to_vec(&input).unwrap();
    assert!(worker::evaluate(&bytes, &[0; 32]).is_err());
    let double = String::from_utf8(bytes)
        .unwrap()
        .replacen('{', r#"{"subject":"Clock","#, 1);
    assert!(worker::evaluate(double.as_bytes(), &digest(double.as_bytes())).is_err());
    assert!(e.allowed(torque, &offer));
    let mut changed = offer.clone();
    changed.base[0] ^= 1;
    assert!(!e.allowed(torque, &changed));
    changed = offer.clone();
    changed.roles.get_mut(&torque.role).unwrap()[0] ^= 1;
    assert!(!e.allowed(torque, &changed));
    let mut changed_op = torque.clone();
    changed_op.version += 1;
    assert!(!e.allowed(&changed_op, &offer));
    let mut session = Session::new(e.clone()).unwrap();
    let budget = session.remaining();
    let reserve = |s: &mut Session| {
        s.reserve(
            Method::Search,
            ResultKind::Comparison,
            Cost {
                steps: 20,
                bytes: budget.bytes,
                ..Cost::default()
            },
        )
    };
    session.pause();
    assert!(reserve(&mut session).is_err());
    assert!(session.resume(&changed).is_err());
    session.resume(&offer).unwrap();
    let ticket = reserve(&mut session).unwrap();
    assert!(reserve(&mut session).is_err());
    session.settle(ticket, None).unwrap();
    assert_eq!(session.remaining().bytes, budget.bytes);
    assert_eq!(session.remaining().steps, budget.steps - 20);
    assert!(session.settle(ticket, None).is_err());
    let ticket = reserve(&mut session).unwrap();
    session.revise(e).unwrap();
    assert!(session.settle(ticket, None).is_err());
    session.cancel();
    assert!(reserve(&mut session).is_err());
}

#[test]
fn visit_from_a_real_child_is_repeatable_after_reopen_and_relaunch() {
    let scratch = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let dispatch = |subject: Subject| {
        let mut session = Session::new(subject.resolve(subject.draft()).unwrap()).unwrap();
        let stop = Cancel::new().unwrap();
        worker::dispatch(
            &launcher,
            &mut session,
            subject.clone(),
            subject.draft(),
            &stop,
        )
        .unwrap()
    };
    let c = dispatch(Subject::room(Will::Welcome));
    assert!(c.report.feasible);
    let Evidence::Room(room) = &c.report.evidence else {
        panic!()
    };
    let v = &fixture()["visit"];
    let trace = &room.actual.visit;
    assert_eq!(
        trace.driver_rises_ns,
        v["rises_ns"]
            .as_array()
            .unwrap()
            .iter()
            .map(decimal)
            .collect::<Vec<_>>()
    );
    assert_eq!(trace.impulses, v["impulses"].as_u64().unwrap() as u32);
    assert!(
        (trace.energy_j - v["energy_j"].as_f64().unwrap()).abs()
            <= v["absolute_j"].as_f64().unwrap()
    );
    assert_eq!(
        trace.override_edges.len(),
        v["override_edges"].as_u64().unwrap() as usize
    );
    assert_eq!(room.difference_ns, Some(decimal(&v["arrivals_ns"][0])));
    assert_eq!(room.ordinary.visit.impulses, 0);
    let mut m = Matrix::new("reference");
    m.record(&c).unwrap();
    let mut change = c
        .prepare(
            &c.input.subject,
            Selection {
                actor: [1; 32],
                transaction: [2; 32],
                index: 0,
                parent: None,
            },
        )
        .unwrap();
    change.products.insert(Product::Matrix, m.bytes().unwrap());
    let root = Branch::open(store.path())
        .unwrap()
        .publish(&change, |m| archive::revalidate(m, &c.input.subject))
        .unwrap();
    drop(c);
    let mut branch = Branch::open(store.path()).unwrap();
    let kept = archive::reopen(&branch, root).unwrap();
    let mut resumed = Session::new(
        kept.input
            .subject
            .resolve(kept.input.draft.clone())
            .unwrap(),
    )
    .unwrap();
    let fresh = kept
        .redispatch(&launcher, &mut resumed, &Cancel::new().unwrap())
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&kept.report).unwrap(),
        serde_json::to_vec(&fresh.report).unwrap()
    );
    let mut m = Matrix::reopen(&branch.product(root, Product::Matrix).unwrap()).unwrap();
    m.record(&fresh).unwrap();
    assert_eq!(m.trials[1].repeated_trace, Some(true));
    assert!(branch.restore(root, [3; 32], [5; 32], |_| Ok(())).is_err());
    let empty = branch.restore(root, [1; 32], [5; 32], |_| Ok(())).unwrap();
    assert!(branch.product(empty, Product::Binding).is_err());
    assert_eq!(branch.publish(&change, |_| panic!()).unwrap(), root);
    assert_eq!(branch.head().unwrap(), Some(empty));
}

#[test]
fn hillside_inventory_and_occupied_room_publish_at_one_generation() {
    let capture = run(Subject::Household(Box::default()));
    let Evidence::Household(h) = &capture.report.evidence else {
        panic!()
    };
    let plan = &h.site.alternatives[h.index];
    let f = &fixture()["grove"];
    let beam = &plan.members[0];
    assert_eq!(beam.tree, f["ridge_tree"].as_u64().unwrap());
    assert_eq!(beam.length_mm, f["member_mm"].as_u64().unwrap());
    assert_eq!(beam.offcut_mm, f["offcut_mm"].as_u64().unwrap());
    assert_eq!(h.ledger.origins(beam.lot), [beam.tree]);
    let pad = &h.site.alternatives[0].earth;
    assert_eq!(pad.bank_g, decimal(&f["soil_g"]));
    assert_eq!(pad.fill_g, decimal(&f["fill_g"]));
    assert_eq!(pad.pile_g, decimal(&f["pile_g"]));
    assert_eq!(plan.earth.bank_g, plan.earth.fill_g + plan.earth.pile_g);
    assert_eq!(h.ledger.postings().len(), plan.ledger.postings().len() + 1);
    for object in &h.inventory {
        assert!(h.ledger.lot(object.lot).is_some());
        assert!(plan.ledger.lot(object.lot).is_none());
    }
    assert!(h.visit.replay_equal && h.visit.checkpoint_equal && h.clock.working);
    assert_eq!(h.visit.actual.visit.impulses, 1);
    assert_eq!(h.visit.actual.visit.override_edges.len(), 8);
    assert_eq!(h.visit.ordinary.visit.impulses, 0);
    let live = &capture.input.subject;
    let p = capture
        .prepare(
            live,
            Selection {
                actor: [1; 32],
                transaction: [2; 32],
                index: 0,
                parent: None,
            },
        )
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut branch = Branch::open(dir.path()).unwrap();
    let mut changed = live.clone();
    let Subject::Household(s) = &mut changed else {
        panic!()
    };
    s.trees[3].revision += 1;
    assert!(
        branch
            .publish(&p, |m| archive::revalidate(m, &changed))
            .is_err()
    );
    assert!(branch.head().unwrap().is_none());
    let root = branch
        .publish(&p, |m| archive::revalidate(m, live))
        .unwrap();
    assert_eq!(branch.publish(&p, |_| panic!()).unwrap(), root);
    let saved = archive::reopen(&branch, root).unwrap();
    assert!(saved.replay().unwrap());
    let summary: Value = serde_json::from_slice(&archive::public_view(&saved).unwrap()).unwrap();
    assert_eq!(summary.as_object().unwrap().len(), 4);
    for private in [
        "actor",
        "source",
        "trees",
        "ticket",
        "ledger",
        "inventory",
        "steps_taken",
    ] {
        assert!(summary.get(private).is_none());
    }
}

#[test]
fn gusts_drive_four_candidates_and_a_stopped_clock_fails() {
    let f = &fixture()["wind"];
    for (i, t) in f["starts_ns"].as_array().unwrap().iter().enumerate() {
        let u = wind::Gust::Reference.speed(decimal(t) / 1_000_000);
        assert_eq!(u, f["speeds_m_s"][i].as_f64().unwrap());
        assert!(
            (wind::Design::default().force(u) - f["force_n"][i].as_f64().unwrap()).abs() < 1e-12
        );
    }
    let c = run(Subject::Wind);
    let Evidence::Wind(w) = &c.report.evidence else {
        panic!()
    };
    assert_eq!(c.alternatives(), 4);
    assert!(!w.frontier.is_empty());
    for (index, candidate) in w.candidates.iter().enumerate() {
        let selection = Selection {
            actor: [1; 32],
            transaction: [2; 32],
            index,
            parent: None,
        };
        assert_eq!(
            candidate.score.feasible(),
            c.prepare(&Subject::Wind, selection).is_ok()
        );
    }
    assert!(!wind::clock(true).unwrap().working);
    assert!(run(Subject::Clock).report.feasible);
}

#[test]
fn private_applications_roundtrip_without_a_provider() {
    for subject in [
        Subject::Area,
        Subject::Engineering,
        Subject::Chair,
        Subject::Bridge,
        Subject::Tank,
    ] {
        let c = run(subject);
        let mut matrix = Matrix::new("reference");
        matrix.record(&c).unwrap();
        assert!(c.replay().unwrap(), "{}", c.report.summary);
    }
}

/// The long path deliberately starts a fresh bounded process for each trial and
/// replay. It preserves failed evaluations as measurements, never as passes.
/// Native interaction and target hardware have their own acceptance runs.
#[test]
#[ignore = "full integrated study sweep including training, inference and cold replay"]
fn integrated_studies_one_worker_binary() {
    use lince_laboratory::geist::{
        learning::{Study, teaching::Lesson},
        site,
    };
    let scratch = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        std::env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let mut matrix = Matrix::new(option_env!("GIT_REVISION").unwrap_or("unknown"));
    let dispatch = |s: Subject| {
        let draft = s.draft();
        let mut session = Session::new(s.resolve(draft.clone()).unwrap()).unwrap();
        worker::dispatch(&launcher, &mut session, s, draft, &Cancel::new().unwrap()).unwrap()
    };
    let mut lesson = Lesson::default();
    lesson.press(1, 10).unwrap();
    lesson.press(0, 15).unwrap();
    lesson.press(-1, 10).unwrap();
    let mut subjects = vec![
        Subject::room(Will::Ordinary),
        Subject::room(Will::Welcome),
        Subject::room(Will::Shy),
        Subject::room(Will::Playful),
        Subject::room(Will::Careful),
        Subject::room(Will::Communicating),
        Subject::Area,
        Subject::Wind,
        Subject::Clock,
        Subject::Engineering,
        serde_json::from_str(include_str!("fixtures/geist/v1/die-neck.json")).unwrap(),
        serde_json::from_str(include_str!("fixtures/geist/v1/wind-live.json")).unwrap(),
        Subject::Learn(Study::Demonstrate { target_degrees: 20 }),
        Subject::Lesson(lesson),
        Subject::Learn(Study::Swing {
            seed: 7,
            epochs: 4,
            reinforcement: false,
        }),
        Subject::Learn(Study::Swing {
            seed: 7,
            epochs: 4,
            reinforcement: true,
        }),
        Subject::Learn(Study::Wind),
        Subject::Learn(Study::ImportExample),
        Subject::Learn(Study::Forecast { updates: 2000 }),
        Subject::Learn(Study::Bell),
        Subject::Site(Box::default()),
        Subject::Site(Box::new(site::Study {
            mode: site::Mode::Sequential,
            ..Default::default()
        })),
        Subject::Site(Box::new(site::Study {
            mode: site::Mode::Supernatural,
            ..Default::default()
        })),
        Subject::Bridge,
        Subject::Chair,
        Subject::Tank,
        Subject::Household(Box::default()),
    ];
    subjects.reverse();
    let actor = digest(b"local acceptance");
    let mut parent = None;
    let mut failures = Vec::new();
    while let Some(s) = subjects.pop() {
        let c = dispatch(s);
        let mut resumed =
            Session::new(c.input.subject.resolve(c.input.draft.clone()).unwrap()).unwrap();
        let fresh = c
            .redispatch(&launcher, &mut resumed, &Cancel::new().unwrap())
            .unwrap();
        matrix.record(&c).unwrap();
        matrix.record(&fresh).unwrap();
        assert_eq!(
            matrix.trials.last().unwrap().repeated_trace,
            Some(true),
            "{}",
            c.report.summary
        );
        // Keep the exact capture measured by the final matrix row. Repeated
        // evidence may be identical while elapsed time and enforcement differ.
        let c = fresh;
        if let Subject::Learn(Study::Swing { seed, epochs, reinforcement }) = &c.input.subject {
            let Evidence::Learning(report) = &c.report.evidence else {
                panic!("Missing controller comparison");
            };
            let data = &report.evidence;
            assert_eq!(report.summary, c.report.summary);
            println!("GEIST_SWING {}", serde_json::json!({
                "seed":seed, "epochs":epochs, "reinforcement":reinforcement,
                "successes":data["learned"]["successes"],
                "reference":data["reference"]["successes"],
                "recommended":data["recommended"], "summary":report.summary,
                "trace":matrix.trials.last().unwrap().trace_digest
            }));
        }
        if !c.report.feasible {
            failures.push(c.report.summary.clone());
        }
        let index = c.initial_selection();
        let selection = Selection {
            index,
            parent,
            actor,
            transaction: archive::transaction(actor, parent, &c, index).unwrap(),
        };
        let mut change = c.prepare(&c.input.subject, selection).unwrap();
        change
            .products
            .insert(Product::Matrix, matrix.bytes().unwrap());
        let root = {
            let mut branch = Branch::open(store.path()).unwrap();
            branch
                .publish(&change, |m| archive::revalidate(m, &c.input.subject))
                .unwrap()
        };
        let b = Branch::open(store.path()).unwrap();
        let restored = archive::reopen(&b, root).unwrap();
        let bytes = b.product(root, Product::Matrix).unwrap();
        matrix = Matrix::reopen(&bytes).unwrap();
        matrix.validate_latest(&restored).unwrap();
        assert_eq!(restored.input.ticket, c.input.ticket);
        assert_eq!(b.manifest(root).unwrap().parent, parent);
        if let Evidence::Learning(report) = &c.report.evidence
            && report.artifact.is_some()
            && !matches!(&c.input.subject, Subject::Learn(Study::Replay { .. }))
        {
            subjects.push(Subject::Learn(Study::Replay {
                artifact: b.product(root, Product::Policy).unwrap(),
                target_degrees: 20,
            }));
        }
        parent = Some(root);
    }
    println!("{}", String::from_utf8(matrix.bytes().unwrap()).unwrap());
    // A trial can legitimately lose to the human baseline. Record those outcomes
    // separately from a broken protocol, missing study or unreplayable trace.
    println!("unmet goals {}", serde_json::to_string(&failures).unwrap());
    assert!(matrix.trials.len() >= 50);
    for stage in &matrix.coverage {
        assert!(
            stage.passing_measurements + stage.failing_measurements > 0,
            "stage {} supplied no numerical evidence",
            stage.stage
        );
    }
    assert!(matrix.coverage[15].passing_measurements > 0);
}

#[test]
fn authored_pair_survives_codec_and_exports_the_exact_controller() {
    use lince_laboratory::geist::learning::package::offline_rule;
    let subject: Subject =
        serde_json::from_str(include_str!("fixtures/geist/v1/wind-live.json")).unwrap();
    let refused: Subject =
        serde_json::from_str(include_str!("fixtures/geist/v1/wind-refused.json")).unwrap();
    assert!(refused.resolve(refused.draft()).is_err());
    let mut capture = run(subject.clone());
    assert_eq!(capture.report.steps, 90_000);
    let selection = || Selection {
        index: 1,
        parent: None,
        actor: [1; 32],
        transaction: [2; 32],
    };
    let bundle = capture.prepare(&subject, selection()).unwrap();
    let controller = offline_rule(&bundle.products[&Product::Policy]).unwrap();
    assert_eq!(controller.rule().period_ns, 20_000_000);
    assert_eq!(controller.rule().k_nm_per_rad, 5.);
    assert_eq!(controller.rule().c_nm_s_per_rad, 3.);
    let Evidence::Wind(report) = &mut capture.report.evidence else {
        panic!()
    };
    assert_eq!(report.candidates.len(), 2);
    let open = &mut report.candidates[1];
    assert_eq!(open.mode, wind::Mode::Open);
    for m in &open.results {
        let change = m.change.unwrap();
        assert_eq!(change.at_ns, 4_000_000_000);
        assert_eq!(change.before, change.after);
        assert!(m.free && m.feasible);
    }
    // Editing just the winner after scoring used to leave its checks intact.
    open.design.pivot_m = [0.11, 0.];
    assert!(capture.prepare(&subject, selection()).is_err());
}

#[test]
fn wind_permission_method_product_and_step_limits_are_independent() {
    let s = Subject::Wind;
    let mut draft = s.draft();
    let torque = s
        .offer()
        .unwrap()
        .actions
        .into_iter()
        .find(|a| a.action == Action::Torque)
        .unwrap();
    draft.freedom = Freedom::Only([torque].into());
    draft.methods = [Method::Tune].into();
    draft.products = [ResultKind::Design].into();
    assert!(s.resolve(draft.clone()).is_err());
    draft.products = [ResultKind::Karma, ResultKind::Binding].into();
    let limited = s.resolve(draft.clone()).unwrap();
    assert_eq!(s.cost(&limited).unwrap().steps, 120_000);
    let attempt = |steps| {
        let mut d = draft.clone();
        d.budget.steps = steps;
        let task = s.resolve(d.clone()).unwrap();
        let ticket = Ticket {
            task: task.id().unwrap(),
            epoch: 0,
            trial: 1,
        };
        worker::run(
            &InputData {
                subject: s.clone(),
                draft: d,
                ticket,
            },
            || false,
        )
    };
    assert!(attempt(119_999).is_err());
    let report = attempt(120_000).unwrap();
    let Evidence::Wind(comparison) = report.evidence else {
        panic!()
    };
    assert_eq!(comparison.simulated_steps, 120_000);
    assert_eq!(comparison.candidates.len(), 2);
    assert_eq!(comparison.candidates[1].mode, wind::Mode::Motion);
    assert!(
        comparison
            .candidates
            .iter()
            .all(|a| a.design == wind::Design::default())
    );
    let mut d = s.draft();
    d.freedom = Freedom::Only(Default::default());
    let passive = s.resolve(d).unwrap();
    assert_eq!(s.cost(&passive).unwrap().steps, 45_000);
}

#[test]
fn assembly_keeps_the_actual_layout_and_fails_a_severed_sheet() {
    let mut s: Subject =
        serde_json::from_str(include_str!("fixtures/geist/v1/die-neck.json")).unwrap();
    let capture = run(s.clone());
    let Evidence::Engineering(e) = &capture.report.evidence else {
        panic!()
    };
    assert_eq!(e.extraction.cells, 450);
    assert!(e.strip_ohm > 504.);
    assert!((e.jaw_m - 0.025).abs() < 1e-8);
    let result = capture
        .prepare(
            &s,
            Selection {
                index: 0,
                actor: [1; 32],
                transaction: [10; 32],
                parent: None,
            },
        )
        .unwrap();
    assert_eq!(
        result.products[&Product::Layout],
        serde_json::to_vec(&e.layout).unwrap()
    );
    let Subject::Assembly(a) = &mut s else {
        panic!()
    };
    a.layout.cuts[0][3] = 10;
    let draft = s.draft();
    let task = s.resolve(draft.clone()).unwrap().id().unwrap();
    assert!(
        worker::run(
            &InputData {
                subject: s,
                draft,
                ticket: Ticket {
                    task,
                    epoch: 0,
                    trial: 1
                }
            },
            || false
        )
        .is_err()
    );
}

#[test]
fn draw_only_at_actual_observations_and_reject_a_tampered_fork() {
    use lince_laboratory::geist::goals::{Frame, Target, Unit};
    let s = Subject::room(Will::Welcome);
    let mut d = s.draft();
    d.targets.push(Target {
        role: "room".into(),
        frame: Frame::Gravity,
        unit: Unit::Radian,
        from_ns: 0,
        through_ns: 100_000_000,
        tolerance: 0.01,
        knots: vec![(0, 0.), (19_999_999, 0.)],
    });
    assert!(s.resolve(d.clone()).is_err());
    d.targets[0].knots[1].0 = 20_000_000;
    assert!(s.resolve(d.clone()).is_ok());
    d.targets[0].frame = Frame::Parent;
    assert!(s.resolve(d).is_err());
    let mut capture = run(s);
    let Evidence::Room(r) = &mut capture.report.evidence else {
        panic!()
    };
    r.checkpoint[16] ^= 1;
    assert!(capture.replay().is_err());
}

#[path = "geist/occupied_visit.rs"]
mod occupied_visit;

#[path = "geist/selection.rs"]
mod selection;

#[path = "geist/scenarios.rs"]
mod scenarios;
