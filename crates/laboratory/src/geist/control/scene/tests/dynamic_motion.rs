//! Exercise the same arbitrary-document path used by Bench and Geist.
use super::*;
use crate::geist::control::trial;
use serde_json::json;

fn channel(list: &[Channel], name: &str) -> usize {
    list.iter().position(|c| c.name == name).unwrap()
}

fn settings(value: serde_json::Value) -> motion::Settings {
    serde_json::from_value(value).unwrap()
}

#[test]
fn ppo_keeps_sampled_choice_and_owner_bounded_action_separate() {
    use crate::geist::control::train::{Config, ppo};
    let (doc, ids) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let scene = Scene::new(&store, &[Selection::control(Occurrence::top(ids.base))]).unwrap();
    let plant = scene.physical(settings(json!({"max_force_n":2.}))).unwrap();
    let problem = plant.project(1_000_000, 4).unwrap().problem;
    let mut choices = vec![vec![0.; problem.binding.outputs]; 2];
    // Each component fits its channel. Only the owner can see that the
    // two together exceed the body's force cap.
    choices[0][..2].copy_from_slice(&[2., 2.]);
    choices[1][..2].copy_from_slice(&[2., -2.]);
    let report = ppo::Request {
        problem,
        config: Config { hidden: vec![4], epochs: 1, batch: 4, episodes: 1, ..Default::default() },
        settings: ppo::Settings { episodes: 1, choices: choices.clone(), ..Default::default() },
        resume: None,
    }
    .run(|| false)
    .unwrap();
    assert_eq!(report.first_trajectory.len(), 4);
    for sample in &report.first_trajectory {
        assert_eq!(sample.decision, Decision::Applied);
        let requested = &choices[sample.chosen];
        assert!((sample.applied[0].hypot(sample.applied[1]) - 2.).abs() < 1e-12);
        for i in 0..2 {
            assert!((sample.applied[i] - requested[i] / std::f64::consts::SQRT_2).abs() < 1e-12);
        }
    }
}

#[test]
fn root_area_and_drive_share_the_same_bound_with_or_without_named_fields() {
    let (_dir, _store, scene, rig) = contact_scene(&[[5., 0., 0.], [0.; 3]]);
    for mechanism in [None, Some(rig)] {
        for fields in [json!({}), json!({"inert":{}})] {
            let mut spec = settings(json!({
                "max_force_n":2.,
                "area":{"wave_force_n":1.5},
                "fields":fields
            }));
            spec.mechanism = mechanism.clone();
            let plant = scene.physical(spec).unwrap();
            let p = plant.project(1_000_000, 1).unwrap();
            let run =
                trial::constant(&p.problem, &[Command { port: 1, value: 2. }], || false).unwrap();
            let last = run.frames.last().unwrap();
            // The orthogonal wave and drive have norm 2.5 N. The shared
            // limit scales both by 0.8 and preserves the drive's attribution.
            assert!((last.state[6] - 0.0012).abs() < 1e-7);
            assert!((last.state[7] - 0.0016).abs() < 1e-7);
            assert!((last.ordinary[6] - 0.0015).abs() < 1e-7);
            assert!((last.action[1] - 1.6).abs() < 1e-12);
            assert_eq!(run.motion.unwrap().bounded, 1);
            let readback = scene
                .clone()
                .settle_motion_with_evidence(&plant, &last.state)
                .unwrap();
            let force = &readback.forces[0];
            assert_eq!(force.sum_n, [1.5, 2., 0.]);
            assert!((force.resultant_n[0] - 1.2).abs() < 1e-12);
            assert!((force.resultant_n[1] - 1.6).abs() < 1e-12);
        }
    }
}

#[test]
fn root_spatial_loads_require_a_coupled_joint_unless_excluded() {
    let (doc, ids) = relation::arm_mechanism();
    let (_dir, store) = store(doc);
    let scene = Scene::new(
        &store,
        &[
            Selection::control(Occurrence::top(ids.arm)),
            Selection::observe(Occurrence::top(ids.base)),
        ],
    )
    .unwrap();
    let mut spec = settings(json!({"area":{"scope":"Listed","drag_ns_per_m":1.}}));
    assert!(scene.physical(spec.clone()).is_err());
    spec.body.excluded = true;
    scene.physical(spec.clone()).unwrap();
    spec.body.excluded = false;
    spec.mechanism = Some(motion::Mechanism {
        boxes: [
            (0, motion::Collider::default()),
            (1, motion::Collider::default()),
        ]
        .into(),
        ..Default::default()
    });
    scene.physical(spec).unwrap().snapshot().unwrap();
}

#[test]
fn nested_area_controls_share_limits_and_real_body_readback_across_solvers() {
    let (_dir, _store, scene, rig) = contact_scene(&[[5., 0., 0.], [0.; 3]]);
    let mut spec = settings(json!({
        "max_force_n":2.,
        "fields":{
            "draft":{"area":{"scope":"Both"},"within":"room","listed":[1],
                "force_n":[5.,0.,0.],"max_force_n":4.,"driven":true},
            "blocked":{"excluded":[1],"force_n":[0.,5.,0.]},
            "room":{"force_n":[-3.,0.,0.]}
        }
    }));
    for mechanism in [None, Some(rig)] {
        spec.mechanism = mechanism;
        let plant = scene.physical(spec.clone()).unwrap();
        let p = plant.project(1_000_000, 2).unwrap();
        let schema = p.snapshot().unwrap().schema;
        let gain = channel(&schema.outputs, "field.draft.gain");
        let result = trial::constant(
            &p.problem,
            &[
                Command { port: 0, value: 2. },
                Command {
                    port: gain,
                    value: 1.,
                },
            ],
            || false,
        )
        .unwrap();
        let last = result.frames.last().unwrap();
        let v = |name: &str| last.state[channel(&schema.inputs, name)];
        assert_eq!(v("role1.field.draft.active"), 1.);
        assert_eq!(v("role1.field.blocked.active"), 0.);
        assert_eq!(v("role1.field.draft.gain"), 1.);
        assert_eq!(v("role1.field.blocked.gain"), 0.);
        assert_eq!(v("role1.field.room.gain"), 1.);
        let readback = scene
            .clone()
            .settle_motion_with_evidence(&plant, &last.state)
            .unwrap();
        for field in readback.fields {
            assert_eq!(field.gain, v(&format!("role{}.field.{}.gain", field.selection, field.field)));
        }
        assert_eq!(v("role1.force.sum.x"), 3.);
        assert_eq!(v("role1.force.resultant.x"), 2.);
        assert_eq!(v("role1.force.resultant.y"), 0.);
        assert!((last.state[6] - 0.004).abs() < 1e-7);
        assert!((last.ordinary[6] + 0.004).abs() < 1e-7);
        assert!((last.action[0] - 4. / 3.).abs() < 1e-12);
        assert_eq!(last.action[gain], 1.);
        assert!(result.motion.unwrap().bounded >= 4);
        // Re-offering the serialized plant preserves the exact same policy schema.
        let frozen: motion::Plant =
            serde_json::from_slice(&serde_json::to_vec(&plant).unwrap()).unwrap();
        assert_eq!(frozen.snapshot().unwrap().schema, schema);
        let mut values = vec!["0"; schema.outputs.len()];
        values[0] = "2";
        values[gain] = "1";
        let model = Model::rule(&values.join(","), p.binding().senses.len(), values.len()).unwrap();
        let policy =
            trial::rollout(&p.problem, &model, None, true, |_, _, _| Ok(()), || false).unwrap();
        assert_eq!(policy.frames.last().unwrap().state, last.state);
    }
    spec.fields.get_mut("room").unwrap().within = Some("draft".into());
    assert!(scene.physical(spec).is_err());
}

#[test]
fn swept_nested_areas_need_simultaneous_occupancy_and_a_fresh_decision() {
    let (_dir, _store, scene, _) = contact_scene(&[[5., 0., 0.], [0.; 3]]);
    let spec = settings(json!({"fields":{
        "parent":{"area":{"centre_m":[-3.,0.,0.],"velocity_m_s":[4000.,0.,0.],"half_m":[0.2,1.,1.]}},
        "same":{"within":"parent","area":{"centre_m":[-3.,0.,0.],"velocity_m_s":[4000.,0.,0.],"half_m":[0.2,1.,1.]}},
        "earlier":{"within":"parent","area":{"centre_m":[-1.,0.,0.],"velocity_m_s":[4000.,0.,0.],"half_m":[0.2,1.,1.]}},
        "arriving":{"driven":true,"force_n":[1.,0.,0.],"area":{"centre_m":[-1.1,0.,0.],"velocity_m_s":[200.,0.,0.]}}
    }}));
    let p = scene.physical(spec).unwrap().project(1_000_000, 4).unwrap();
    let mut sim = trial::Simulation::new(&p.problem, None).unwrap();
    let schema = sim.schema().unwrap();
    let gain = channel(&schema.outputs, "field.arriving.gain");
    let applied = channel(&schema.inputs, "role1.field.arriving.gain");
    let cmd = [Command {
        port: gain,
        value: 1.,
    }];
    sim.apply(&cmd).unwrap();
    sim.advance().unwrap();
    assert_eq!(
        sim.state()[channel(&schema.inputs, "role1.field.same.generation")],
        1.
    );
    assert_eq!(
        sim.state()[channel(&schema.inputs, "role1.field.earlier.generation")],
        0.
    );
    assert_eq!(
        sim.state()[channel(&schema.inputs, "role1.field.arriving.active")],
        1.
    );
    assert_eq!(sim.state()[applied], 0.);
    sim.advance().unwrap();
    assert_eq!(sim.state()[6], 0.);
    assert_eq!(sim.levels()[gain], 0.);
    sim.apply(&cmd).unwrap();
    sim.advance().unwrap();
    assert_eq!(sim.state()[applied], 1.);
    assert!((sim.state()[6] - 0.001).abs() < 1e-12);
    sim.release().unwrap();
    sim.advance().unwrap();
    assert_eq!(sim.state()[applied], 0.);
    assert!((sim.state()[6] - 0.001).abs() < 1e-12);
}

#[test]
fn driven_private_redesign_preserves_momentum_at_exact_time_and_keeps_one_reversible_edit() {
    let (dir, mut store, mut scene, _) = contact_scene(&[[5., 0., 0.], [0.; 3]]);
    let scale = port(&scene, ".local.scale");
    let key = scene.channels().outputs[scale].name.clone();
    let spec = settings(json!({"redesigns":[{
        "at_ns":1500000,"selection":1,"driven":true,"mass_kg":2.,"edits":{(key):2.}
    }]}));
    let plant = scene.physical(spec.clone()).unwrap();
    let p = plant.project(1_000_000, 3).unwrap();
    let schema = p.snapshot().unwrap().schema;
    let enable = channel(&schema.outputs, "redesign.0.apply");
    let grant = Command {
        port: enable,
        value: 1.,
    };
    let kick = Command { port: 6, value: 1. };
    let result = trial::constant(&p.problem, &[kick, grant], || false).unwrap();
    let last = result.frames.last().unwrap();
    let applied = channel(&schema.inputs, "redesign.0.applied");
    assert_eq!(result.motion.unwrap().steps, 4);
    assert_eq!(result.frames[0].action[enable], 0.);
    assert_eq!(result.frames[1].action[enable], 1.);
    assert_eq!(last.action[enable], 0.);
    assert_eq!(last.action[6], 0.);
    assert_eq!(last.state[applied], 1.);
    assert_eq!(last.ordinary[applied], 0.);
    assert_eq!(
        last.state[channel(&schema.inputs, "redesign.0.exchange")],
        -0.25
    );
    assert!((last.state[0] - 0.00225).abs() < 1e-12);
    assert_eq!(last.state[6], 0.5);
    let mut sim = trial::Simulation::new(&p.problem, None).unwrap();
    sim.apply(&[kick, grant]).unwrap();
    sim.advance().unwrap();
    sim.release().unwrap();
    sim.advance().unwrap();
    assert_eq!(sim.state()[applied], 0.);
    assert_eq!(sim.state()[6], 1.);
    let old = store.document().clone();
    let mut stale = scene.clone();
    stale
        .apply(&[Command {
            port: scale,
            value: 1.25,
        }])
        .unwrap();
    assert!(stale.settle_motion(&plant, &last.state).is_err());
    assert_eq!(stale.targets()[scale], 1.25);
    scene.settle_motion(&plant, &last.state).unwrap();
    assert_eq!(scene.targets()[scale], 2.);
    assert_eq!(store.document(), &old);
    scene
        .keep(&mut store, dir.path(), plant.digest().unwrap(), 4, || true)
        .unwrap();
    assert_ne!(store.document(), &old);
    undo(&mut store, dir.path(), || true).unwrap();
    assert_eq!(store.document(), &old);
    let mut bad = spec;
    bad.redesigns[0]
        .edits
        .insert(scene.channels().outputs[0].name.clone(), 0.);
    let original = scene.targets().to_vec();
    assert!(scene.physical(bad).is_err());
    assert_eq!(scene.targets(), original);
}

#[test]
fn exact_owner_volume_drives_real_momentum_transfer_and_loaded_reach_witness() {
    let mut doc = doc::grid(1, 1);
    let slot = *doc.placements.keys().next().unwrap();
    doc.placements.get_mut(&slot).unwrap().shape = Some(doc::finish::Shape {
        features: vec![doc::finish::Feature::Block {
            size: [1., 0.5, 0.5],
        }],
        anchors: Vec::new(),
    });
    let (_dir, store) = store(doc);
    let mut scene = Scene::new(&store, &[Selection::control(Occurrence::top(slot))]).unwrap();
    let length = port(&scene, ".block.0.length");
    let key = scene.channels().outputs[length].name.clone();
    let spec = settings(json!({
        "solid_density_kg_m3":{"0":4.},
        "body":{"mass_kg":9.,"velocity_m_s":[1.,0.,0.]},
        "redesigns":[{"at_ns":1000000,"selection":0,"edits":{(key):2.}}]
    }));
    let plant = scene.physical(spec).unwrap();
    let p = plant.project(1_000_000, 2).unwrap();
    let mut sim = trial::Simulation::new(&p.problem, None).unwrap();
    let mass = channel(&sim.schema().unwrap().inputs, "role0.mass");
    assert_eq!(sim.state()[mass], 1.);
    sim.advance().unwrap();
    assert_eq!(sim.state()[mass], 2.);
    assert_eq!(sim.state()[6], 0.5);
    sim.advance().unwrap();
    let mut forged = sim.state().to_vec();
    forged[mass] = 3.;
    assert!(scene.settle_motion(&plant, &forged).is_err());
    assert_eq!(scene.targets()[length], 1.);
    let actual = scene
        .settle_motion_with_evidence(&plant, sim.state())
        .unwrap();
    assert_eq!(actual.bodies[0].mass_kg, 2.);
    assert_eq!(actual.redesigns[0].exchange_j, -0.25);
    let report = scene
        .verify(&[
            verify::Requirement::Mass {
                selection: 0,
                density_kg_m3: 4.,
                limit_kg: 2.,
            },
            verify::Requirement::Reach {
                radius_port: length,
                payload_kg: 2.,
                acceleration_rad_s2: 1.,
                limit_nm: 3.,
            },
        ])
        .unwrap();
    assert_eq!(report.checks[0].value, sim.state()[mass]);
    assert!(report.checks[0].accepted);
    assert!(!report.accepted());
    let loaded = report.checks[1].loaded_motion.unwrap();
    assert_eq!(loaded.required_nm, 8.);
    assert!(loaded.observed.unwrap().rate < 0.1);
}

#[test]
fn coupled_redesign_keeps_the_offset_hinge_zero_and_publishes_projected_rates() {
    let (_dir, _store, mut scene, mut mechanism) = contact_scene(&[[0.; 3], [1., 0., 0.]]);
    mechanism.hinges.push(motion::Pin {
        name: "offset".into(),
        parts: [0, 1],
        anchors_m: [[0.; 3], [-1., 0., 0.]],
        axis: [0., 0., 1.],
        limits_rad: Some([-0.25, 0.25]),
    });
    let scale = port(&scene, ".local.scale");
    let label = scene.channels().outputs[scale].name.clone();
    let mut spec = settings(json!({
        "body":{"velocity_m_s":[0.,1.,0.],"omega_rad_s":[0.,0.,1.]},
        "redesigns":[{"selection":1,"at_ns":1000000,"mass_kg":2.,"inertia_kg_m2":2.,
            "driven":true,"edits":{(label):1.5}}]
    }));
    spec.mechanism = Some(mechanism);
    let plant = scene.physical(spec).unwrap();
    let p = plant.project(1_000_000, 1).unwrap();
    let schema = p.snapshot().unwrap().schema;
    let cmd = Command {
        port: channel(&schema.outputs, "redesign.0.apply"),
        value: 1.,
    };
    let result = trial::constant(&p.problem, &[cmd], || false).unwrap();
    let last = result.frames.last().unwrap();
    let angle = channel(&schema.inputs, "hinge.offset.angle");
    let speed = channel(&schema.inputs, "hinge.offset.speed");
    assert!(last.ordinary[angle].abs() > 0.0005);
    assert!((last.state[angle] - last.ordinary[angle]).abs() < 1e-7);
    assert!((last.state[speed] - 0.5 * last.ordinary[speed]).abs() < 1e-5);
    let graph = result.motion.unwrap().linkage.unwrap();
    assert_eq!(graph.joints[0].rate_rad_s, last.state[speed]);
    assert_eq!(graph.joints[0].angle_rad, last.state[angle]);
    assert_eq!(graph.final_freedom, 1);
    assert_eq!(last.state[channel(&schema.inputs, "role1.inertia.z")], 2.);
    assert_eq!(
        last.ordinary[channel(&schema.inputs, "role1.inertia.z")],
        1.
    );
    let actual = scene
        .settle_motion_with_evidence(&plant, &last.state)
        .unwrap();
    assert_eq!(actual.bodies[0].mass_kg, 2.);
    assert_eq!(actual.bodies[0].principal_inertia_kg_m2, Some([2.; 3]));
    assert!((actual.bodies[0].contact_half_m.unwrap()[0] - 0.15).abs() < 1e-12);
    assert!((actual.redesigns[0].exchange_j + 0.5).abs() < 1e-4);
    assert_eq!(scene.targets()[scale], 1.5);
}

#[test]
fn coupled_principal_momentum_is_transferred_once_then_integrated_by_the_rebuilt_world() {
    let (_dir, _store, scene, mut mechanism) = contact_scene(&[[5., 0., 0.], [0.; 3]]);
    mechanism.boxes.get_mut(&1).unwrap().inertia_kg_m2 = Some([2., 2., 3.]);
    let mut spec = settings(json!({
        "body":{"omega_rad_s":[0.,0.,2.]},
        "redesigns":[{"selection":1,"at_ns":500000,"principal_inertia_kg_m2":[4.,4.,6.]}]
    }));
    spec.mechanism = Some(mechanism);
    let p = scene.physical(spec).unwrap().project(1_000_000, 2).unwrap();
    let schema = p.snapshot().unwrap().schema;
    let result = trial::constant(&p.problem, &[], || false).unwrap();
    let last = result.frames.last().unwrap();
    assert_eq!(result.motion.unwrap().steps, 3);
    assert_eq!(last.state[channel(&schema.inputs, "role1.inertia.z")], 6.);
    assert!((last.state[11] - 1.).abs() < 1e-6);
    assert!((last.state[channel(&schema.inputs, "redesign.0.exchange")] + 3.).abs() < 1e-6);
    assert!((last.state[5] - 0.0025).abs() < 1e-6);
}

#[test]
fn rejected_contact_growth_preserves_the_running_world_and_pending_boundary() {
    let (_dir, _store, scene, mechanism) = contact_scene(&[[0.; 3], [0.25, 0., 0.]]);
    let mut spec = settings(json!({
        "redesigns":[{"selection":1,"at_ns":1500000,"driven":true,"mass_kg":2.,
            "contact_half_m":[0.2,0.1,0.1]}]
    }));
    spec.mechanism = Some(mechanism);
    let p = scene.physical(spec).unwrap().project(2_000_000, 1).unwrap();
    let schema = p.snapshot().unwrap().schema;
    let mut sim = trial::Simulation::new(&p.problem, None).unwrap();
    let initial = sim.state().to_vec();
    let cmd = Command {
        port: channel(&schema.outputs, "redesign.0.apply"),
        value: 1.,
    };
    sim.apply(&[cmd]).unwrap();
    for _ in 0..2 {
        assert!(sim.advance().unwrap_err().contains("penetrate"));
        assert_eq!(sim.now(), 0);
        assert_eq!(sim.state(), initial.as_slice());
    }
    sim.release().unwrap();
    sim.advance().unwrap();
    assert_eq!(sim.now(), 2_000_000);
    assert_eq!(sim.state()[channel(&schema.inputs, "role1.mass")], 1.);
    assert_eq!(
        sim.state()[channel(&schema.inputs, "redesign.0.applied")],
        0.
    );
}
