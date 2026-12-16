//! Use the same experiment requests as the editable controls. Keep selected
//! products privately, then check them without any help from the planner.
use super::{
    Branch, CHILD_COMMAND, Cancel, Evidence, Launcher, Product, Selection, Session, Subject, Value,
    archive, digest, worker,
};
use lince_laboratory::geist::scenarios::{
    bridge::{Arrangement, Outcome, Placement, Policy, Stream, cross, plan},
    chair::{Design, Floor, Push, Response, Trial},
    portable::{self, Drawing, Report},
    study::Study,
};
use serde_json::json;
use std::{env, path::Path, process::Command};

fn evaluate(request: Value) -> Result<Value, String> {
    let study: Study = serde_json::from_value(request).map_err(|e| e.to_string())?;
    study.evaluate()
}

const BRIDGE_PLANNERS: [Policy; 2] = [
    Policy::Central,
    Policy::Neighbours {
        delay_ticks: 0,
        drop_sender: None,
    },
];

fn crossing(stream: &Stream, policy: Policy, offsets: &[f64], removed: &[u64]) -> Value {
    evaluate(json!({"crossing":{
        "stream":stream, "policy":policy, "offsets_m":offsets, "removed":removed
    }}))
    .unwrap()
}

#[test]
fn bridge_planners_screen_weak_stock_and_replan_real_removals() {
    for policy in BRIDGE_PLANNERS {
        let mut stream = Stream::default();
        // A fourth slab costs less to move than any of the working set.
        // Its tensile limit is insufficient even under its own weight.
        stream.stones[3] = stream.stones[0];
        stream.stones[3].id = 4;
        stream.stones[3].initial = [-1.25, 0.];
        stream.stones[3].tensile_pa = 1.;
        let good = plan(&stream, policy).unwrap();
        assert_eq!(good.unresolved, 0);
        assert_eq!(good.placements.len(), 3);
        assert!(good.placements.iter().all(|p| p.stone != 4));
        let removed = good.placements[2].stone;
        for offset in [0., 0.15] {
            let load = cross(&stream, &good.placements, offset, true).unwrap();
            assert_eq!(load.outcome, Outcome::Passive);
            assert_eq!(load.restraint_ns, 0.);
        }
        // The owner scores a manually proposed weak substitute independently.
        let mut unsafe_deck = good.placements.clone();
        unsafe_deck[2].stone = 4;
        let fracture = cross(&stream, &unsafe_deck, 0., true).unwrap();
        assert_eq!(fracture.outcome, Outcome::Incomplete);
        assert!(fracture.peak_stress_pa > stream.stones[3].tensile_pa);
        assert_eq!(fracture.wheel_drops, 0);
        let denied = crossing(&stream, policy, &[0., 0.15], &[removed]);
        let attempt = &denied["replanned"];
        let damaged: Arrangement = serde_json::from_value(attempt["arrangement"].clone()).unwrap();
        assert_eq!(damaged.placements.len(), 2);
        assert_eq!(damaged.unresolved, 1);
        assert!(damaged.ledger.lot(removed).is_none());
        assert_eq!(damaged.ledger.lot(4).unwrap().at, 4);
        assert_eq!(attempt["released"][0]["outcome"], "Incomplete");

        // A sound replacement further along the same bank is available to
        // both planners. The already-damaged deck still fails on its own.
        stream.stones[3].tensile_pa = 2e6;
        stream.stones[3].initial = [-3.8, 0.];
        let recovered = crossing(&stream, policy, &[0., 0.15], &[removed]);
        let replacement = &recovered["replanned"];
        let fixed: Arrangement =
            serde_json::from_value(replacement["arrangement"].clone()).unwrap();
        assert_eq!(fixed.policy, policy);
        assert_eq!(fixed.unresolved, 0);
        assert!(fixed.ledger.lot(removed).is_none());
        assert!(fixed.ledger.lot(4).unwrap().at >= 10_000);
        assert_eq!(fixed.placements.len(), 3);
        assert!(fixed.work_j > good.work_j);
        fixed.ledger.audit().unwrap();
        let mut reduced = stream.clone();
        reduced.stones.retain(|s| s.id != removed);
        assert_eq!(json!(plan(&reduced, policy).unwrap()), json!(fixed));
        for (i, d) in [0., 0.15].into_iter().enumerate() {
            assert_eq!(recovered["traversals"][i][1]["outcome"], "Incomplete");
            let check = cross(&reduced, &fixed.placements, d, true).unwrap();
            assert_eq!(check.outcome, Outcome::Passive);
            assert_eq!(replacement["released"][i], json!(check));
        }
    }
}

#[test]
fn bridge_layout_uses_the_requested_path_and_local_survey() {
    let mut stream = Stream {
        track_m: 0.72,
        approach_m: 0.19,
        ..Stream::default()
    };
    stream.stones.truncate(3);
    for (i, s) in stream.stones.iter_mut().enumerate() {
        s.initial[0] *= -1.; // opposite bank
        s.id += 80;
        s.size = [2.45, [0.50, 0.49, 0.44][i], 0.19];
    }
    stream.stones[1].size.swap(0, 1);
    stream.stones.reverse();
    let offsets = [0., 0.2, -0.2];
    for policy in BRIDGE_PLANNERS {
        let narrow = crossing(&stream, policy, &[0.], &[]);
        assert_eq!(
            narrow["arrangement"]["placements"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(narrow["traversals"][0][1]["outcome"], "Passive");
        let wide = crossing(&stream, policy, &offsets, &[]);
        let layout: Arrangement = serde_json::from_value(wide["arrangement"].clone()).unwrap();
        assert_eq!(layout.placements.len(), 3);
        assert_eq!(layout.unresolved, 0);
        assert_eq!(wide["stream"]["approach_m"], 0.19);
        assert_eq!(layout.collisions, 0);
        for p in &layout.placements {
            assert!(p.centre[0].abs() < 1e-12);
            assert_eq!(p.quarter_turn, p.stone != 82);
        }
        assert!(layout.placements[0].centre[1] < -0.4);
        for (i, offset) in offsets.iter().enumerate() {
            let run = cross(&stream, &layout.placements, *offset, true).unwrap();
            assert_eq!(run.outcome, Outcome::Passive);
            assert_eq!(wide["traversals"][i][1], json!(run));
        }
        // A physically changed channel invalidates the old placement. No
        // replacement receives a lot if the measured conditions preclude it.
        for revised in [
            Stream {
                slope: 0.,
                ..stream.clone()
            },
            Stream {
                water_depth_m: 0.75,
                ..stream.clone()
            },
            Stream {
                width_m: 2.2,
                ..stream.clone()
            },
            Stream {
                approach_m: 0.16,
                ..stream.clone()
            },
        ] {
            let invalid = cross(&revised, &layout.placements, 0., true).unwrap();
            assert_eq!(invalid.outcome, Outcome::Incomplete);
            let refused = crossing(&revised, policy, &offsets, &[]);
            assert_eq!(refused["arrangement"]["placements"], json!([]));
            assert_eq!(refused["arrangement"]["work_j"], 0.);
            assert_eq!(refused["traversals"][0][1]["outcome"], "Incomplete");
        }
    }
    // Only the centralized planner can see a third compatible strip after
    // it moves beyond radio range. A local agent cannot read the catalogue.
    stream.stones[0].initial = [20., 0.];
    let central = crossing(&stream, BRIDGE_PLANNERS[0], &offsets, &[]);
    let local = crossing(&stream, BRIDGE_PLANNERS[1], &offsets, &[]);
    assert_eq!(central["traversals"][1][1]["outcome"], "Passive");
    assert!(local["arrangement"]["unresolved"].as_u64().unwrap() > 0);
    assert!(
        local["traversals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[1]["outcome"] == "Incomplete")
    );
}

#[test]
fn a_fast_cart_must_touch_the_deck_between_integration_ticks() {
    // The front axle is inside the channel at (0, 10) ms and the rear at
    // (40, 50) ms. Both can miss every 20 ms sample, including the endpoint.
    let mut stream = Stream {
        width_m: 0.125,
        speed_m_s: 12.5,
        wheelbase_m: 0.5,
        ..Stream::default()
    };
    let continuous = plan(&stream, Policy::Central).unwrap();
    let good = cross(&stream, &continuous.placements, 0., true).unwrap();
    assert_eq!(good.outcome, Outcome::Passive);
    assert!(good.first_failure_s.is_none() && good.wheel_drops == 0);
    let missing = cross(&stream, &[], 0., true).unwrap();
    assert_eq!(missing.outcome, Outcome::Incomplete);
    assert_eq!(missing.wheel_drops, 4);
    assert!((0.0..0.01).contains(&missing.first_failure_s.unwrap()));
    let times = stream.traversal_times(&[]).unwrap();
    assert_eq!(times.len() as u64, missing.steps);
    assert_eq!(Some(times[1]), missing.first_failure_s);
    assert!((times[1] - 0.005).abs() < 1e-12);
    assert!(times.iter().any(|t| (*t - 0.045).abs() < 1e-12));
    assert!((*times.last().unwrap() - 0.05).abs() < 1e-12);

    // A held deck can span the usual 20 ms grid and still have a 20 mm gap.
    stream.width_m = 2.;
    stream.stones[0].size = [1.09, 1.2, 0.16];
    stream.stones[1].size = [0.95, 1.2, 0.16];
    let slab = |stone, x| Placement {
        stone,
        centre: [x, 0.],
        bottom_m: stream.bank_height_m,
        quarter_turn: true,
        held: true,
    };
    let left = slab(1, -0.485);
    let held = cross(&stream, &[left, slab(2, 0.535)], 0., false).unwrap();
    assert_eq!(held.outcome, Outcome::Assisted);
    let gap = cross(&stream, &[left, slab(2, 0.555)], 0., false).unwrap();
    assert_eq!(gap.outcome, Outcome::Incomplete);
    assert!(gap.wheel_drops >= 4);
    let times = stream.traversal_times(&[left, slab(2, 0.555)]).unwrap();
    assert_eq!(times.len() as u64, gap.steps);
    assert!(times.contains(&gap.first_failure_s.unwrap()));
    assert!(stream.traversal_times(&[left, left]).is_err());
    stream.width_m = 20.;
    stream.speed_m_s = 0.01;
    assert!(stream.traversal_times(&[]).is_err());
    assert!(cross(&stream, &[], 0., true).is_err());
}

#[test]
fn a_kept_local_bridge_reopens_and_survives_only_the_supported_changes() {
    const STORE: &str = "LINCE_GEIST_TEST_BRIDGE_ARCHIVE";
    if let Some(path) = env::var_os(STORE) {
        reopen_bridge(Path::new(&path));
        return;
    }
    let store = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launcher = Launcher::new(
        env::var_os("LINCE_GEIST_TEST_WORKER")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_lince-laboratory-worker").into()),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let live = Subject::Bridge;
    let draft = live.draft();
    let mut session = Session::new(live.resolve(draft.clone()).unwrap()).unwrap();
    let capture = worker::dispatch(
        &launcher,
        &mut session,
        live.clone(),
        draft,
        &Cancel::new().unwrap(),
    )
    .unwrap();
    let actor = digest(b"local bridge trial");
    let proposal = capture
        .prepare(
            &live,
            Selection {
                parent: None,
                actor,
                index: 1,
                transaction: archive::transaction(actor, None, &capture, 1).unwrap(),
            },
        )
        .unwrap();
    assert!(!proposal.products.contains_key(&Product::Binding));
    let root = Branch::open(store.path())
        .unwrap()
        .publish(&proposal, |m| archive::revalidate(m, &live))
        .unwrap();
    let child = Command::new(env::current_exe().unwrap())
        .env(STORE, store.path())
        .args([
            "--exact",
            "scenarios::a_kept_local_bridge_reopens_and_survives_only_the_supported_changes",
            "--nocapture",
        ])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && log.contains(&format!("restored {root:?}")),
        "{log}\n{}",
        String::from_utf8_lossy(&child.stderr)
    );

    // Simulate a previous writer on independent, sealed branches. Old
    // evidence must still agree byte for byte with every recorded outcome.
    let mut copy = proposal;
    let mut restore = |saved: &worker::Capture| {
        let root = tempfile::tempdir().unwrap();
        let mut branch = Branch::open(root.path()).unwrap();
        copy.transaction = archive::transaction(actor, None, saved, 1).unwrap();
        copy.products
            .insert(Product::Evidence, serde_json::to_vec(saved).unwrap());
        let head = branch
            .publish(&copy, |m| archive::revalidate(m, &live))
            .unwrap();
        archive::reopen(&branch, head)
    };
    let mut source_only = capture.clone();
    let Evidence::Bridge(report) = &mut source_only.report.evidence else {
        panic!()
    };
    // Before per-policy disturbances there were 4 × 3 ordinary runs,
    // one missing slab and two restraint cases, each with 561 samples.
    for t in &mut report.trials {
        t.removal = None;
    }
    report.simulated_steps = 15 * 561;
    source_only.report.steps = 15 * 561;
    assert!(restore(&source_only).unwrap().replay().unwrap());

    let mut legacy = source_only.clone();
    let Evidence::Bridge(report) = &mut legacy.report.evidence else {
        panic!()
    };
    let original = report.stream.take().unwrap();
    assert!(json!(&*report).get("stream").is_none());
    // BLAKE3 of the complete original Bridge evidence, including both
    // planners' allocations and costs, in Actions 49704206558 / 47486e37d.
    let wire = serde_json::to_vec(&legacy.report.evidence).unwrap();
    assert_eq!(wire.len(), 46_250);
    assert_eq!(
        digest(&wire),
        [
            238, 72, 31, 204, 24, 93, 181, 247, 176, 230, 12, 134, 23, 92, 228, 109, 208, 135, 212,
            233, 106, 241, 158, 22, 124, 72, 141, 167, 234, 243, 114, 196,
        ]
    );
    let restored = restore(&legacy).unwrap();
    assert!(restored.replay().unwrap());
    let Evidence::Bridge(older) = &restored.report.evidence else {
        panic!()
    };
    assert!(older.stream.is_none());
    assert_eq!(older.inspection_stream().as_ref(), &original);

    // Studio replays on a fresh ticket. The comparison uses the original
    // measurements, while the session pays for every modern disturbance.
    let replay = |saved: &worker::Capture| {
        let mut session = Session::new(live.resolve(live.draft()).unwrap()).unwrap();
        let steps = session.remaining().steps;
        let result = saved.replay_with_worker(&launcher, &mut session, &Cancel::new().unwrap());
        assert_eq!(steps - session.remaining().steps, capture.report.steps);
        result
    };
    assert!(capture.report.steps > restored.report.steps);
    for saved in [&restored, &restore(&source_only).unwrap(), &capture] {
        let before = serde_json::to_vec(saved).unwrap();
        let expected = digest(&serde_json::to_vec(&saved.report.evidence).unwrap());
        assert_eq!(replay(saved).unwrap(), expected);
        assert_eq!(serde_json::to_vec(saved).unwrap(), before);
    }
    let mut changed_steps = restored.clone();
    changed_steps.report.steps += 1;
    assert_eq!(replay(&changed_steps).unwrap_err(), "Replay diverged");

    // Internally consistent hashes cannot certify a forged outcome in
    // any format, or a changed density even on a stone left on shore.
    for mut forged in [legacy, source_only, capture.clone()] {
        let Evidence::Bridge(report) = &mut forged.report.evidence else {
            panic!()
        };
        report.trials[1].released.wheel_drops = 4;
        assert!(restore(&forged).is_err());
        assert_eq!(replay(&forged).unwrap_err(), "Replay diverged");
    }
    let mut changed = capture;
    let Evidence::Bridge(report) = &mut changed.report.evidence else {
        panic!()
    };
    report.stream.as_mut().unwrap().stones[29].density_kg_m3 += 1.;
    assert!(restore(&changed).is_err());
    let Evidence::Bridge(report) = &mut changed.report.evidence else {
        panic!()
    };
    report.stream = Some(original);
    report.trials[1].removal = None;
    assert!(
        restore(&changed).is_err(),
        "Partial loss cannot identify an old capture"
    );
}

fn reopen_bridge(path: &Path) {
    let branch = Branch::open(path).unwrap();
    let root = branch.head().unwrap().unwrap();
    let capture = archive::reopen(&branch, root).unwrap();
    let Evidence::Bridge(report) = capture.report.evidence else {
        panic!()
    };
    let saved: Arrangement =
        serde_json::from_slice(&branch.product(root, Product::State).unwrap()).unwrap();
    let placements: Vec<Placement> =
        serde_json::from_slice(&branch.product(root, Product::Scene).unwrap()).unwrap();
    assert_eq!(
        saved.policy,
        Policy::Neighbours {
            delay_ticks: 0,
            drop_sender: None
        }
    );
    assert_eq!(json!(saved), json!(report.trials[1].arrangement));
    assert_eq!(json!(placements), json!(saved.placements));
    assert!(saved.messages > 0 && saved.messages <= 30 * 4);
    assert!(saved.work_j > 0. && saved.lost == 0 && saved.collisions == 0 && saved.unresolved == 0);
    saved.ledger.audit().unwrap();
    for (lane, pose) in placements.iter().enumerate() {
        let lot = saved.ledger.lot(pose.stone).unwrap();
        assert_eq!(lot.at, 10_000 + lane as u64);
        assert_eq!(lot.mass().unwrap(), 399_360);
        assert!(!pose.held && pose.quarter_turn);
    }
    assert!(report.stream.is_some());
    assert_eq!(report.simulated_steps, (4 * 6 + 2) * 561);
    for trial in &report.trials {
        let loss = trial.removal.as_ref().unwrap();
        assert_eq!(loss.stone, 3);
        assert_eq!(loss.interrupted.outcome, Outcome::Incomplete);
        assert!(loss.interrupted.wheel_drops > 0);
        let attempt = loss.replanned.arrangement.as_ref().unwrap();
        assert!(attempt.ledger.lot(loss.stone).is_none());
        assert!(attempt.unresolved > 0);
        assert_eq!(loss.replanned.released.len(), 2);
        assert!(
            loss.replanned
                .released
                .iter()
                .all(|c| c.outcome == Outcome::Incomplete
                    && c.wheel_drops > 0
                    && c.restraint_ns == 0.)
        );
    }
    let mut stream = report.inspection_stream().into_owned();
    assert_eq!(stream.stones.len(), 30);
    assert_eq!(stream.width_m, 2.);
    assert_eq!(stream.bank_height_m, 0.8);
    assert_eq!(stream.water_depth_m, 0.5);
    assert_eq!(stream.track_m, 0.6);
    assert_eq!(stream.speed_m_s, 0.25);
    for (i, stone) in stream.stones.iter().enumerate() {
        assert_eq!(
            stone.size,
            if i < 3 {
                [2.4, 0.4, 0.16]
            } else {
                [0.5, 0.3, 0.2]
            }
        );
        assert_eq!(stone.density_kg_m3, 2600.);
        assert_eq!(stone.friction, 0.6);
    }
    stream.stones.reverse();
    let placed = |poses: &[Placement], removed: &[u64]| {
        evaluate(json!({"crossing":{
            "stream":stream,"placements":poses,"offsets_m":[0.0,0.15],"removed":removed
        }}))
    };
    let plain = placed(&placements, &[]).unwrap();
    assert!(plain["arrangement"].is_null());
    for (i, expected) in [&report.trials[1].centered, &report.trials[1].offset]
        .into_iter()
        .enumerate()
    {
        for j in 0..2 {
            let run = &plain["traversals"][i][j];
            assert_eq!(*run, json!(expected));
            assert_eq!(run["outcome"], "Passive");
            assert!(run["peak_reaction_n"].as_f64().unwrap() > 0.);
            assert_eq!(run["restraint_ns"], 0.);
            assert_eq!(run["drift_m"], 0.);
            assert!((run["min_bearing_m"].as_f64().unwrap() - 0.2).abs() < 1e-12);
            assert_eq!(run["open_area_m2"], 1.6);
            assert_eq!(run["discharge_m3_s"], run["baseline_m3_s"]);
        }
    }
    let missing = placed(&placements, &[placements[2].stone]).unwrap();
    for run in missing["traversals"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r.as_array().unwrap())
    {
        assert_eq!(run["outcome"], "Incomplete");
        assert!(run["wheel_drops"].as_u64().unwrap() > 0);
    }
    let mut duplicate = placements.clone();
    duplicate.push(placements[2]);
    assert!(placed(&duplicate, &[placements[2].stone]).is_err());
    let mut invalid = placements.clone();
    invalid[2].bottom_m = -1.;
    assert!(placed(&invalid, &[invalid[2].stone]).is_err());
    invalid[2] = Placement {
        centre: placements[1].centre,
        ..placements[2]
    };
    assert!(placed(&invalid, &[invalid[2].stone]).is_err());
    assert!(placed(&placements, &[placements[2].stone; 2]).is_err());
    assert!(placed(&placements, &[30]).is_err());
    assert!(placed(&placements, &[1234]).is_err());
    let local = |delay_ticks: u8, drop_sender: Option<u64>| {
        evaluate(json!({"crossing":{
            "stream":stream,"policy":{"Neighbours":{"delay_ticks":delay_ticks,"drop_sender":drop_sender}},
            "offsets_m":[0,0.15],"removed":[]
        }}))
    };
    let reordered = local(0, None).unwrap();
    assert_eq!(reordered["arrangement"], json!(saved));
    let delayed = local(2, None).unwrap();
    assert!(delayed["arrangement"]["planning_s"].as_f64().unwrap() > saved.planning_s);
    assert_eq!(delayed["traversals"], plain["traversals"]);
    let disrupted = local(0, Some(1)).unwrap();
    for counter in ["lost", "collisions", "unresolved"] {
        assert!(disrupted["arrangement"][counter].as_u64().unwrap() > 0);
    }
    assert_eq!(disrupted["traversals"][0][1]["outcome"], "Incomplete");
    assert!(local(0, Some(1234)).is_err());
    println!("restored {root:?}");
}

#[test]
fn saved_chair_repeats_the_floor_exam_without_any_controller() {
    let live = Subject::Chair;
    let capture = super::run(live.clone());
    let index = capture.initial_selection();
    let actor = digest(b"seat redesign");
    let prepare = |i| {
        capture.prepare(
            &live,
            Selection {
                parent: None,
                actor,
                index: i,
                transaction: archive::transaction(actor, None, &capture, i).unwrap(),
            },
        )
    };
    assert!(prepare(0).is_err());
    let counter = prepare(1).unwrap();
    assert!(counter.products.contains_key(&Product::Binding));
    let repair = prepare(index).unwrap();
    assert!(!repair.products.contains_key(&Product::Binding));
    let home = tempfile::tempdir().unwrap();
    let root = Branch::open(home.path())
        .unwrap()
        .publish(&repair, |m| archive::revalidate(m, &live))
        .unwrap();
    let branch = Branch::open(home.path()).unwrap();
    let reopened = archive::reopen(&branch, root).unwrap();
    let Evidence::Chair(c) = reopened.report.evidence else {
        panic!()
    };
    let design: Design =
        serde_json::from_slice(&branch.product(root, Product::Scene).unwrap()).unwrap();
    let trials: Vec<Trial> =
        serde_json::from_slice(&branch.product(root, Product::State).unwrap()).unwrap();
    assert_ne!(design, Design::default());
    assert_eq!(c.branches[index].response, Response::Passive);
    assert_eq!(c.branches[index].passes_after_withdrawal, 8);
    assert_eq!(c.used.outriggers + c.remaining.outriggers, 2);
    assert_eq!(c.used.rubber_feet + c.remaining.rubber_feet, 4);
    assert_eq!(c.used.stiffeners + c.remaining.stiffeners, 2);
    let mut pushes = Vec::new();
    for magnitude in [20., 30.] {
        for floor in [Floor::Timber, Floor::Tile] {
            for height_m in [0.6, 0.9] {
                for force_n in [-magnitude, magnitude] {
                    pushes.push(Push {
                        floor,
                        height_m,
                        force_n,
                    });
                }
            }
        }
    }
    let result =
        evaluate(json!({"contact":{"design":design,"response":"Passive","pushes":pushes}}))
            .unwrap();
    let repeated = result["comparisons"].as_array().unwrap();
    assert_eq!(repeated.len(), 16);
    assert_eq!(trials.len(), 16);
    for (push, row) in pushes.iter().zip(repeated) {
        let trial = trials.iter().find(|trial| trial.push == *push).unwrap();
        assert_eq!(row["evidence"], json!(trial));
        assert_eq!(row["assisted"], row["withdrawn"]);
        assert_eq!(trial.assisted, trial.withdrawn);
        assert_eq!(trial.held_out, push.force_n.abs() == 30.);
        assert_eq!(trial.withdrawn.active_ns, 0);
        assert_eq!(trial.withdrawn.absolute_work_j, 0.);
        assert!(trial.withdrawn.max_reaction_n > 0.);
        assert!(trial.withdrawn.max_seat_acceleration > 0.);
        if !trial.held_out {
            assert_eq!(row["stable_without_help"], true);
            assert!(trial.withdrawn.max_tilt_deg <= 5. && trial.withdrawn.max_slip_m <= 0.02);
            assert!(trial.withdrawn.final_tilt_deg.abs() <= 1.);
        }
    }
    let none = evaluate(json!({"repair":{"outriggers":0,"rubber_feet":0,"stiffeners":0}})).unwrap();
    assert_eq!(none["feasible"], false);
    assert_eq!(none["candidates"], 1);
    assert_eq!(none["branches"][3]["design"], json!(Design::default()));
}

fn replay(drawing: &Drawing) -> Report {
    let mut authored = drawing.clone();
    authored.name = format!("Private copy of {}", authored.name);
    let answer = evaluate(json!({"drawing":authored})).unwrap();
    let report: Report = serde_json::from_value(answer["report"].clone()).unwrap();
    assert_eq!(report.comparisons.len(), 2);
    let [active, free] = &report.comparisons[..] else {
        panic!()
    };
    assert_eq!(active.withdrew_at, None);
    assert_eq!(free.withdrew_at, authored.release);
    let release = authored.release.unwrap() as usize;
    for branch in [&report.ordinary, active, free] {
        assert_eq!(branch.frames.len(), authored.horizon as usize);
        let check = evaluate(json!({"trace":{
            "experiment":answer["experiment"],"frames":branch.frames
        }}))
        .unwrap();
        assert_eq!(check["verdicts"], json!(branch.verdicts));
    }
    assert_eq!(
        json!(active.frames[..release]),
        json!(free.frames[..release])
    );
    assert!(
        free.frames[release..]
            .iter()
            .all(|f| f.actions.is_empty() && f.levels.iter().all(|v| *v == 0.))
    );
    report
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn the_nine_scale_drawings_face_the_declared_perturbations() {
    let catalog = portable::drawings().unwrap();
    let example = |name: &str| catalog.iter().find(|d| d.name == name).unwrap().clone();
    let run = |name: &str| {
        let report = replay(&example(name));
        assert!(report.comparisons[0].feasible, "{name}");
        report
    };

    let bells = run("Bell choir");
    for f in &bells.comparisons[0].frames {
        assert_eq!(f.levels, if f.step < 3 { [1., 0.] } else { [0., 1.] });
        assert_eq!(f.after[1], 1.);
    }
    assert!(!bells.comparisons[1].feasible);

    let shelf = run("Self-balancing shelf");
    for f in &shelf.comparisons[0].frames {
        let load = if f.step < 5 { 4. } else { 16. };
        close(f.levels[0] * 20., -load);
        close(f.after[1], 0.);
    }
    let mut lighter = example("Self-balancing shelf");
    lighter.dynamics = "x0,x0+10*x2".into();
    lighter.assumptions = "The replacement book produces 10 N of load instead of 20 N.".into();
    assert!(!replay(&lighter).comparisons[0].feasible);

    let greenhouse = run("Greenhouse");
    let mut dry = example("Greenhouse");
    dry.events.clear();
    let withheld = replay(&dry);
    for (f, d) in greenhouse.comparisons[0]
        .frames
        .iter()
        .zip(&withheld.comparisons[0].frames)
    {
        close(f.after.iter().sum(), if f.step < 8 { 140. } else { 150. });
        close(d.after.iter().sum(), 140.);
        close(d.before[0] - d.after[0], d.levels[0]);
        assert!(d.after[2] >= d.before[2]);
    }
    assert!(withheld.comparisons[0].feasible && !withheld.comparisons[1].feasible);

    let folding = run("Folding room");
    for f in &folding.comparisons[0].frames {
        assert!(f.before[0] <= f.after[0] && f.before[0] >= 0.);
        assert!(f.after[0] <= std::f64::consts::FRAC_PI_2);
        // The width is monotone on this interval, so the smaller endpoint
        // bounds clearance on the entire move.
        assert!(2. - f.before[0].cos() >= 1.);
        close(f.after[1], 2. - f.after[0].cos());
    }
    assert!(!folding.comparisons[1].feasible);

    let instrument = run("Electronic instrument");
    let spike = &instrument.ordinary.frames[20];
    assert!(spike.after[1].abs() > spike.after[2].abs());
    assert!(!instrument.ordinary.feasible);
    for f in &instrument.comparisons[0].frames {
        close(f.levels[0], -f.before[0]);
        close(f.after[1], 0.);
    }

    let courtyard = run("Responsive courtyard");
    assert_eq!(courtyard.comparisons[0].frames[4].after, [40., 0.]);
    let mut storm = example("Responsive courtyard");
    storm.events[0].2 = 45.;
    let runoff = replay(&storm);
    let overflow = &runoff.comparisons[0];
    assert!(!overflow.feasible);
    close(overflow.frames[4].after[1], 15.);
    for f in &overflow.frames[4..] {
        close(f.after[0] + f.after[1], 55.);
    }

    let lesson = run("A machine that teaches");
    for (a, b) in lesson.comparisons[0]
        .frames
        .iter()
        .zip(&lesson.ordinary.frames)
    {
        close(a.after[0], b.after[0]);
        close(a.after[0], a.after[1]);
        close(a.after[2], 0.);
    }
    assert!(!lesson.comparisons[1].feasible);

    let block = run("City block");
    for f in &block.comparisons[0].frames {
        let delivered = f.after[1] - f.before[1];
        assert!(delivered <= f.before[2] && delivered <= f.before[0]);
        close(f.after[0] + f.after[1], if f.step < 6 { 20. } else { 30. });
    }
    assert!(!block.comparisons[1].feasible);

    let population = run("Fictional ecosystem");
    for f in &population.comparisons[0].frames {
        close(f.after[0] + f.after[1], if f.step < 12 { 60. } else { 70. });
    }
    let mut weightless = example("Fictional ecosystem");
    weightless
        .events
        .iter_mut()
        .find(|(_, name, _)| name == "gravity")
        .unwrap()
        .2 = -9.81;
    let stopped = replay(&weightless);
    assert!(!stopped.comparisons[0].feasible);
    assert!(
        stopped.comparisons[0].frames[12..]
            .iter()
            .all(|f| f.levels[0] == 0.)
    );
}
