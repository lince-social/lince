use super::*;
use lince_ailuros_package::{Limits, read::Archive};
use lince_ailuros_project::{
    objects::Discipline,
    session::{Expectation, Seed},
};

fn apply(s: &mut Session, e: Edit) {
    let preview = s.preview(&e).unwrap();
    s.apply(preview).unwrap();
}
fn project() -> Session {
    let (mut s, _) = Session::new_project("Rover", Seed::Sheet).unwrap();
    s.install_writer(Discipline::Mechanical, super::super::super::part::writer);
    let mut h = lince_world::cad::history::plate(420., 210., 10., 2.).unwrap();
    h.features.pop();
    h.placement = None;
    let part = "mechanical/rover.json";
    apply(
        &mut s,
        Edit::Part {
            path: part.into(),
            features: h.to_json(),
        },
    );
    let zero = parse_decimal("0").unwrap();
    let (ops, _) = model::add_occurrence(s.scene(), part, [zero; 3], zero).unwrap();
    apply(&mut s, Edit::Scene(ops));
    s
}
fn inputs() -> [String; 14] {
    let weight = format!(
        "#1 {},0.001 50,0,5 0.01,0.04,0.049,0,0,0 scale-8",
        20. / 9.81
    );
    [
        "#1 0,100,0",
        "#1 0,-100,0",
        "#1 200,0,0",
        "50",
        "0,0,0",
        "0,0",
        "0.8,0,0.001",
        "10",
        "0 0 0;1 1 1;2 1 1",
        &weight,
        "#1",
        "",
        "#1 1,0,0",
        "",
    ]
    .map(str::to_owned)
}
fn record(s: &mut Session, id: &str, entry: [String; 14]) -> Key {
    let k = key(id).unwrap();
    let c = parse(s, entry).unwrap();
    apply(s, k.edit(&c).unwrap());
    let c = k.read::<Config>(s).unwrap();
    let job = Motion.prepare(s, k.clone(), c).unwrap();
    job().unwrap().stage(s).unwrap();
    k
}
#[test]
fn motion_timeline_compares_only_at_rest() {
    let mut s = project();
    let first = record(&mut s, "first", inputs());
    let c = first.read::<Config>(&s).unwrap();
    let mut heavier = inputs();
    heavier[9] = "#1 2.5,0.01 50,10,5 0.02,0.045,0.061,0,0,0 scale-9".into();
    record(&mut s, "second", heavier);
    let f = first.result::<Timeline>(&s).unwrap();
    assert!(Motion.inspect(&s, &c, &f, "10 second").is_err());
    let report = Motion.inspect(&s, &c, &f, "rest second").unwrap();
    assert!(report.contains("load change"));
    assert!(report.contains("314.15927"));
    assert_eq!(index(&f.data, "rest").unwrap(), 200);
    let mut bad = inputs();
    bad[2] = "#1 0,0,0".into();
    assert!(parse(&s, bad).is_err());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Motion.ailuros");
    s.save_revision(&file, Expectation::absent())
        .unwrap()
        .receipt()
        .unwrap();
    let mut a = Archive::open_path(&file).unwrap();
    let (s, _) = Session::open(&mut a, Limits::DEFAULT).unwrap();
    assert_eq!(
        Motion
            .inspect(
                &s,
                &c,
                &first.result::<Timeline>(&s).unwrap(),
                "rest second"
            )
            .unwrap(),
        report
    );
}

// Pick two real saved occurrence frames, then use the ordinary scene edit.
// The second component can be weighed independently of the first.
fn with_pod(kind: lince_scene::doc::mount::MateKind, limits: Option<[&str; 2]>) -> Session {
    let mut s = project();
    let path = "mechanical/pod.json";
    let mut h = lince_world::cad::history::plate(40., 30., 20., 1.).unwrap();
    h.features.pop();
    h.placement = None;
    apply(
        &mut s,
        Edit::Part {
            path: path.into(),
            features: h.to_json(),
        },
    );
    let d = |v: &str| parse_decimal(v).unwrap();
    let (ops, _) =
        model::add_occurrence(s.scene(), path, ["500", "0", "0"].map(d), d("0")).unwrap();
    apply(&mut s, Edit::Scene(ops));
    let g = snapshot(&s).unwrap();
    let pick = |x| model::pick(&g.boxes, [x, 0., 1000.], [0., 0., -1.], PickMode::Frame).unwrap();
    let block = |i: usize| {
        model::design(&s.project().0, s.generation().0, &s, &g.members[i].design)
            .unwrap()
            .blocks
            .remove(0)
    };
    let spec = model::MateSpec {
        kind,
        limits: limits.map(|[a, b]| (d(a), d(b))),
        play_mm: d("0"),
    };
    let ops = model::mate(
        s.scene(),
        g.root,
        &pick(1.),
        &block(0),
        &pick(501.),
        &block(1),
        &spec,
    )
    .unwrap();
    apply(&mut s, Edit::Scene(ops));
    s
}
fn pod_inputs(kg: f64) -> [String; 14] {
    let mut v = inputs();
    v[0] = "#2 0,0,0".into();
    v[1] = "#1 0,-200,0".into();
    v[2] = "#1 200,-100,0".into();
    v[9] = format!(
        "#1 {},0.001 50,-100,5 0.01,0.04,0.049,0,0,0 scale-8; #2 {kg},0.0001 0,0,0 0.0003,0.0006,0.0008,0,0,0 scale-pod-{kg}",
        20. / 9.81
    );
    v
}
#[test]
fn restoring_a_saved_motion_run_publishes_its_own_receipt() {
    use lince_ailuros_project::study::portable::Attempt;
    let mut session = project();
    let level = key("level").unwrap();
    let config = parse(&session, inputs()).unwrap();
    apply(&mut session, level.edit(&config).unwrap());
    let solve = Motion.prepare(&session, level.clone(), config).unwrap();
    let first = Attempt::start(&mut session, "motion", "level").unwrap();
    solve().unwrap().stage(&mut session).unwrap();
    first.end(&mut session, true).unwrap();
    let initial = level.result::<Timeline>(&session).unwrap().data;
    let original = session.require_current(&level.output()).unwrap().digest.clone();

    let job = replay::restore(&session, level.clone(), "", "50").unwrap();
    let second = Attempt::start(&mut session, "motion", "level").unwrap();
    assert!(level.result::<Timeline>(&session).is_err());
    job().unwrap().stage(&mut session).unwrap();
    assert!(level.result::<Timeline>(&session).is_err());
    second.end(&mut session, true).unwrap();
    let restored = level.result::<Timeline>(&session).unwrap().data;
    assert_eq!(restored.samples, initial.samples);
    assert_eq!(restored.samples.len(), 201);
    assert!(restored.report.contains("Restored level at 500000000 ns · 201 ordered samples identical"));
    assert_ne!(session.require_current(&level.output()).unwrap().digest, original);

    // A different command sequence cannot replace the pivot or the level trace.
    let mut turns = inputs();
    turns[8] = "0 0 0;1 -0.5 0.5".into();
    let pivot = record(&mut session, "pivot", turns);
    let before = session.require_current(&pivot.output()).unwrap().digest.clone();
    assert!(replay::restore(&session, pivot.clone(), "level", "50").is_err());
    assert_eq!(session.require_current(&pivot.output()).unwrap().digest, before);
    assert_eq!(level.result::<Timeline>(&session).unwrap().data.samples, initial.samples);
}

#[test]
fn base_motion() {
    use std::f64::consts::PI;
    for step in [10, 5] {
        for turn in [false, true] {
            let mut s = project();
            let mut v = inputs();
            v[7] = step.to_string();
            v[8] = if turn {
                "0 0 0; 1 -0.5 0.5"
            } else {
                "0 0 0; 1 1 1"
            }
            .into();
            let k = record(&mut s, "base", v);
            let timeline = trace(&s, "base", &mut Inputs::default()).unwrap();
            for sample in &timeline.samples {
                let [l, r, c] = sample.normal_n;
                assert!((l - 7.5).abs() < 0.01 && (r - 7.5).abs() < 0.01 && (c - 5.).abs() < 0.01);
                // Vertical balance and moments about the axle, independent of the solver.
                assert!((l + r + c - 20.).abs() < 0.01);
                assert!((0.1 * l - 0.1 * r).abs() < 0.002);
                assert!((0.2 * c - 0.05 * 20.).abs() < 0.002);
            }
            let last = timeline.sample(1_000_000_000).unwrap().pose;
            let [x, y] = last.at_m;
            if turn {
                assert!(x.hypot(y) < 0.0001);
                assert!((last.heading_rad - PI / 2.).abs() < 0.001);
            } else {
                assert!((x - 0.1 * PI).hypot(y) < 0.0001);
                assert!(last.heading_rad.abs() < 0.001);
            }
            let i = 500 / step;
            let job = replay::restore(&s, k.clone(), "", &i.to_string()).unwrap();
            job().unwrap().stage(&mut s).unwrap();
            let replayed = k.result::<Timeline>(&s).unwrap().data;
            assert_eq!(replayed.samples, timeline.samples);
            assert!(replayed.report.contains("ordered samples identical"));
        }
    }
    let mut s = with_pod(lince_scene::doc::mount::MateKind::Fixed, None);
    let light = record(&mut s, "light", pod_inputs(0.2));
    let original = s.bytes_of(&light.output()).unwrap().to_vec();
    let heavy = record(&mut s, "heavy", pod_inputs(0.5));
    let one = trace(&s, "light", &mut Inputs::default()).unwrap();
    let two = trace(&s, "heavy", &mut Inputs::default()).unwrap();
    let a = one.sample(1_000_000_000).unwrap();
    let b = two.sample(1_000_000_000).unwrap();
    assert!((b.normal_n[0] - a.normal_n[0] - 0.3 * 9.81).abs() < 0.01);
    for i in [1, 2] {
        assert!((b.normal_n[i] - a.normal_n[i]).abs() < 0.01)
    }
    assert!(
        replay::restore(&s, heavy, "light", "100")
            .err()
            .unwrap()
            .contains("assembly")
    );
    let site = |at: &str| {
        studies::Pick::parse(&format!("motion heavy {at} 1000000000"))
            .unwrap()
            .resolve(&s, &mut Inputs::default())
            .unwrap()
    };
    let (a, b) = (site("mate1-a"), site("mate1-b"));
    assert_ne!(a.occurrence, b.occurrence);
    assert!((a.force_n.unwrap()[2] - 7.5).abs() < 0.01);
    assert!((b.force_n.unwrap()[2] + 7.5).abs() < 0.01);
    assert_eq!(original, s.bytes_of(&light.output()).unwrap());
}

#[test]
fn rigid_children_use_their_own_poses_once() {
    use lince_specimen::properties::library::{self, Assigned, Change, Library};
    use lince_specimen::properties::material::{MaterialRevision, Property, Source};
    let mut s = project();
    let part = "mechanical/rover.json";
    let mut alloy = MaterialRevision::new("alloy", "1").unwrap();
    alloy
        .accept(
            Property::new(
                "density",
                "kg/m3",
                2500.,
                20.,
                (270., 340.),
                Source::Supplier {
                    reference: "control".into(),
                },
                "1",
            )
            .unwrap(),
        )
        .unwrap();
    let mut lib = Library::default();
    lib.apply(&Change::Start(alloy)).unwrap();
    lib.apply(&Change::Assign {
        region: part.into(),
        assigned: Assigned::parse("alloy@1").unwrap(),
    })
    .unwrap();
    apply(
        &mut s,
        Edit::Source {
            path: library::PATH.into(),
            bytes: lib.write(),
        },
    );
    let d = |v: &str| parse_decimal(v).unwrap();
    let (ops, _) =
        model::add_occurrence(s.scene(), part, ["500", "0", "0"].map(d), d("90")).unwrap();
    apply(&mut s, Edit::Scene(ops));
    let root = model::assembly(s.scene()).unwrap().unwrap();
    let (ops, _) = model::make_subassembly(s.scene(), root, "paired", &[1, 2]).unwrap();
    apply(&mut s, Edit::Scene(ops));
    let mut v = inputs();
    v[9].clear();
    let c = parse(&s, v.clone()).unwrap();
    let geometry = snapshot(&s).unwrap();
    let m = resolve(&s, &geometry, &c, &mut Inputs::default()).unwrap();
    let t = &m.assembly.transformed;
    let kg = 2500. * 0.42 * 0.21 * 0.01;
    assert!((t.total_mass_kg - 2. * kg).abs() < 1e-9);
    assert!((t.centre_m[0] - 0.25).abs() < 1e-9);
    // x and y exchange on the second part. Moving along x adds only to y and z.
    let expected = kg * (0.21 * 0.21 + 0.42 * 0.42 + 2. * 0.01 * 0.01) / 12.;
    assert!((t.inertia_kg_m2[0][0] - expected).abs() < 1e-9);
    assert!((t.inertia_kg_m2[1][1] - expected - 2. * kg * 0.25 * 0.25).abs() < 1e-9);
    v[9] = "#1/#2 1,0.1 0,0,0 0.01,0.02,0.025,0,0,0 scale".into();
    let q = parse(&s, v.clone()).unwrap();
    let m = resolve(&s, &geometry, &q, &mut Inputs::default()).unwrap();
    assert!((m.assembly.transformed.total_mass_kg - kg - 1.).abs() < 1e-9);
    v[9].push_str("; #1 3,0.2 0,0,0 0.1,0.2,0.25,0,0,0 parent");
    assert!(parse(&s, v).err().unwrap().contains("double count"));
}

#[test]
fn dragged_target_is_not_an_imposed_motion() {
    let mut s = with_pod(
        lince_scene::doc::mount::MateKind::Prismatic,
        Some(["0", "40"]),
    );
    let mut v = pod_inputs(0.5);
    v[0] = "#1 0,0,0".into();
    v[7] = "1".into();
    v[8] = "0 0 0; 0.2 0 0".into();
    let command = |n| format!("1 0.03 {n},1,2,0.001,8,500,0.9 0.15");
    v[11] = command(1);
    let weak = record(&mut s, "weak", v.clone())
        .result::<Timeline>(&s)
        .unwrap()
        .data;
    let at = weak.sample(100_000_000).unwrap();
    assert!(at.joints[0].q.abs() < 0.0005);
    assert_eq!(at.shafts[0].dragged, 0.03);
    v[11] = command(30);
    let strong = record(&mut s, "strong", v.clone())
        .result::<Timeline>(&s)
        .unwrap()
        .data;
    let at = strong.sample(100_000_000).unwrap();
    assert!(at.joints[0].q > 0.002 && at.joints[0].q <= 0.0405);
    assert!(at.shafts[0].work_j > 0. && at.shafts[0].loss_j > 0.);
    assert!(!strong.samples.last().unwrap().shafts[0].powered);
    v[11] = command(30).replace("0.03", "0.05");
    assert!(parse(&s, v).is_err());
}

#[test]
fn grip_and_threshold_are_predictions() {
    let mut s = project();
    let mut v = inputs();
    v[6] = "0.02,0,0.0001".into();
    let k = record(&mut s, "slick", v.clone());
    let f = k.result::<Timeline>(&s).unwrap();
    let p = f.data.sample(1_000_000_000).unwrap().contact.unwrap();
    assert!(p.slip && p.pose.body_travel_m < p.pose.wheel_travel_m * 0.5);
    let braking = f.data.sample(1_010_000_000).unwrap();
    assert_eq!(braking.wheel_rad_s, [0.; 2]);
    assert!(!braking.contact.unwrap().stopped && !braking.at_rest);
    for (i, force) in p.forces_n.iter().enumerate().take(2) {
        assert!(p.traction_n[i].abs() <= 0.02 * force[2] + 1e-8);
        assert!((p.impulse_ns[i][2] - force[2] * 0.01).abs() < 1e-8);
    }
    assert!(f.data.ground_report.contains("change in distance"));
    v[6] = "0.8,0,0.001".into();
    v[5] = "6,0.01".into();
    let slope = record(&mut s, "slope", v.clone())
        .result::<Timeline>(&s)
        .unwrap()
        .data;
    let a = slope.samples[0].contact.unwrap();
    assert!((a.sight[2] - 6f64.to_radians().sin()).abs() < 1e-6);
    assert!(
        (a.forces_n.iter().map(|f| f[2]).sum::<f64>() - 20. * 6f64.to_radians().cos()).abs() < 1e-5
    );
    v[5] = "0,0.01,250,4,80".into();
    let t = record(&mut s, "threshold", v.clone())
        .result::<Timeline>(&s)
        .unwrap()
        .data;
    assert!(
        t.samples
            .iter()
            .filter_map(|p| p.contact)
            .any(|p| p.pitch_rad > 0.015)
    );
    assert!(
        Motion
            .inspect(&s, &k.read(&s).unwrap(), &f, "grip 0 slope threshold")
            .unwrap()
            .contains("threshold")
    );
    v[5] = "40,0".into();
    v[9] = "#1 2,0.001 50,0,500 0.1,0.1,0.1,0,0,0 lifted".into();
    let tip = record(&mut s, "risk", v)
        .result::<Timeline>(&s)
        .unwrap()
        .data;
    assert!(tip.samples[0].contact.unwrap().tipping && tip.samples[1].contact.is_none());
}

#[test]
fn powered_down_swap_preserves_the_parent_and_origin() {
    let mut s = with_pod(lince_scene::doc::mount::MateKind::Fixed, None);
    let parent = record(&mut s, "stock", pod_inputs(0.2));
    let digest = s.sources()[&parent.output()].digest.clone();
    let mut v = pod_inputs(0.35);
    v[13] = "stock 0 left off measured".into();
    assert!(parse(&s, v.clone()).is_err());
    v[13] = "stock 50 left off measured".into();
    assert!(parse(&s, v.clone()).is_err());
    v[13] = "stock rest left measured".into();
    assert!(parse(&s, v.clone()).is_err());
    v[13] = "stock rest left off measured".into();
    let c = parse(&s, v.clone()).unwrap();
    assert!(Motion.destination(&s, &parent, &c).is_err());
    let child = record(&mut s, "new_drive", v);
    let old = parent.result::<Timeline>(&s).unwrap();
    let new = child.result::<Timeline>(&s).unwrap();
    let end = old.data.samples.last().unwrap();
    assert_eq!(end.pose, new.data.samples[0].pose);
    assert_eq!(
        end.contact.unwrap().pose,
        new.data.samples[0].contact.unwrap().pose
    );
    assert!((new.data.samples[0].normal_n[0] - end.normal_n[0] - 0.15 * 9.81).abs() < 0.01);
    assert!(new.inputs.0.contains_key(&parent.output()));
    assert_eq!(digest, s.sources()[&parent.output()].digest);
    assert!(replay::restore(&s, child, "stock", "rest").is_err());
}
